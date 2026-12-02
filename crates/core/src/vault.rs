use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::PathBuf;

use chrono::Utc;
use tempfile::Builder;

use crate::config::{load_config, save_config};
use crate::crypto;
use crate::error::{Result, SaveManagerError};
use crate::manager::{load_local_index, save_local_index};
use crate::model::{
    BackupVersion, GameEntry, ManifestGameEntry, VaultManifest, parse_timestamp_from_filename,
};
use crate::paths::AppPaths;
use crate::storage::CloudStorage;

#[derive(Debug, Clone)]
pub struct VaultPushReport {
    pub vault_name: String,
    pub games_synced: usize,
    pub uploaded_backups: usize,
    pub pruned_remote_backups: usize,
}

#[derive(Debug, Clone)]
pub struct VaultPullReport {
    pub vault_name: String,
    pub total_games_in_vault: usize,
    pub newly_added_unlinked: Vec<String>,
    pub already_present: Vec<String>,
}

pub fn manifest_remote_path(vault_name: &str) -> String {
    format!("vault/{vault_name}/manifest.json")
}

pub fn save_remote_path(vault_name: &str, game_id: &str, filename: &str) -> String {
    format!("vault/{vault_name}/saves/{game_id}/{filename}")
}

/// Discover all vaults present on the configured cloud backend under `vault/<name>/manifest.json`.
pub async fn list_vaults(storage: &dyn CloudStorage) -> Result<Vec<String>> {
    let entries = storage.list("vault/").await?;
    let mut names = BTreeSet::new();
    for path in entries {
        let trimmed = path.trim_start_matches('/');
        if let Some(rest) = trimmed.strip_prefix("vault/")
            && let Some((vault_name, tail)) = rest.split_once('/')
            && tail == "manifest.json"
            && !vault_name.is_empty()
        {
            names.insert(vault_name.to_string());
        }
    }
    Ok(names.into_iter().collect())
}

/// Fetch `vault/<vault_name>/manifest.json` from cloud storage, returning `Ok(None)` if absent.
pub async fn fetch_manifest(
    storage: &dyn CloudStorage,
    vault_name: &str,
) -> Result<Option<VaultManifest>> {
    let path = manifest_remote_path(vault_name);
    match storage.get(&path).await {
        Ok(bytes) => {
            let manifest: VaultManifest = serde_json::from_slice(&bytes)?;
            Ok(Some(manifest))
        }
        Err(SaveManagerError::BackupNotFound(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Persist `manifest.json` to cloud storage.
pub async fn write_manifest(storage: &dyn CloudStorage, manifest: &VaultManifest) -> Result<()> {
    let path = manifest_remote_path(&manifest.vault_name);
    let data = serde_json::to_vec_pretty(manifest)?;
    storage.put(&path, data).await
}

/// Push local backups to the cloud vault.
/// Always reads and merges the existing cloud `manifest.json` before writing back so games
/// synced from other machines are preserved.
pub async fn push_vault(
    paths: &AppPaths,
    storage: &dyn CloudStorage,
    vault_name: &str,
    game_filter: Option<&str>,
    passphrase: Option<&str>,
) -> Result<VaultPushReport> {
    let config = load_config(paths)?;

    // Always read & merge existing cloud manifest before overwriting.
    let mut manifest = fetch_manifest(storage, vault_name)
        .await?
        .unwrap_or_else(|| VaultManifest::new(vault_name));
    manifest.vault_name = vault_name.to_string();

    let target_games: Vec<&GameEntry> = match game_filter {
        Some(sel) => {
            let found = config
                .games
                .iter()
                .find(|g| g.id == sel || g.name.eq_ignore_ascii_case(sel))
                .ok_or_else(|| SaveManagerError::GameNotFound(sel.to_string()))?;
            vec![found]
        }
        None => config.games.iter().collect(),
    };

    let mut uploaded_backups = 0usize;
    let mut pruned_remote_backups = 0usize;
    let mut games_synced = 0usize;

    for game in target_games {
        let local_versions = load_local_index(paths, &game.id)?;
        if local_versions.is_empty() && !manifest.games.contains_key(&game.id) {
            // Still register game metadata in manifest even if no backups yet, only if linked.
            if !game.is_linked() {
                continue;
            }
        }

        let entry = manifest
            .games
            .entry(game.id.clone())
            .or_insert_with(|| ManifestGameEntry {
                id: game.id.clone(),
                name: game.name.clone(),
                is_dir: game.is_dir,
                file_name: game.file_name.clone(),
                ignore_patterns: game.ignore_patterns.clone(),
                max_backups: game.max_backups,
                last_hash: game.last_hash.clone(),
                last_backup_at: game.last_backup_at,
                steam_appid: game.steam_appid,
                backups: Vec::new(),
            });

        // Merge metadata without losing remote backups from other machines.
        entry.name = game.name.clone();
        entry.is_dir = game.is_dir;
        if game.file_name.is_some() {
            entry.file_name = game.file_name.clone();
        }
        if game.steam_appid.is_some() {
            entry.steam_appid = game.steam_appid;
        }
        entry.ignore_patterns = game.ignore_patterns.clone();
        entry.max_backups = game.max_backups;

        let mut merged_by_ts: BTreeMap<String, BackupVersion> = entry
            .backups
            .iter()
            .cloned()
            .map(|b| (b.timestamp.clone(), b))
            .collect();

        let max_keep = game.max_backups.max(1);
        let backups_dir = paths.game_backups_dir(&game.id);

        // Determine the newest `max_keep` timestamps across remote + uploadable local backups.
        let mut all_timestamps: BTreeSet<String> = merged_by_ts.keys().cloned().collect();
        for local_ver in &local_versions {
            if backups_dir.join(&local_ver.filename).exists() {
                all_timestamps.insert(local_ver.timestamp.clone());
            }
        }
        let keep_timestamps: BTreeSet<String> = all_timestamps
            .into_iter()
            .rev()
            .take(max_keep)
            .collect();

        // Prune older remote backups before uploading new ones so cloud stays within `max_backups`.
        let stale_remote_keys: Vec<String> = merged_by_ts
            .keys()
            .filter(|ts| !keep_timestamps.contains(*ts))
            .cloned()
            .collect();
        for ts in stale_remote_keys {
            if let Some(old) = merged_by_ts.remove(&ts) {
                let remote_key = save_remote_path(vault_name, &game.id, &old.filename);
                storage.delete(&remote_key).await?;
                pruned_remote_backups += 1;
            }
        }

        for local_ver in &local_versions {
            if !keep_timestamps.contains(&local_ver.timestamp)
                || merged_by_ts.contains_key(&local_ver.timestamp)
            {
                continue;
            }
            let local_file = backups_dir.join(&local_ver.filename);
            if !local_file.exists() {
                continue;
            }

            let raw_bytes = fs::read(&local_file)?;
            let (payload, remote_filename, encrypted) = match passphrase {
                Some(pass) => {
                    let enc = crypto::encrypt_bytes(&raw_bytes, pass)?;
                    (enc, format!("{}.tar.zst.enc", local_ver.timestamp), true)
                }
                None => (raw_bytes, format!("{}.tar.zst", local_ver.timestamp), false),
            };

            let remote_key = save_remote_path(vault_name, &game.id, &remote_filename);
            let uploaded_size = payload.len() as u64;
            storage.put(&remote_key, payload).await?;
            uploaded_backups += 1;

            merged_by_ts.insert(
                local_ver.timestamp.clone(),
                BackupVersion {
                    timestamp: local_ver.timestamp.clone(),
                    hash: local_ver.hash.clone(),
                    size_bytes: uploaded_size,
                    filename: remote_filename,
                    encrypted,
                },
            );
        }

        let mut all_versions: Vec<BackupVersion> = merged_by_ts.into_values().collect();
        all_versions.sort_by(|a, b| a.timestamp.cmp(&b.timestamp));

        if all_versions.len() > max_keep {
            let excess = all_versions.len() - max_keep;
            let to_delete: Vec<BackupVersion> = all_versions.drain(..excess).collect();
            for old in to_delete {
                let remote_key = save_remote_path(vault_name, &game.id, &old.filename);
                storage.delete(&remote_key).await?;
                pruned_remote_backups += 1;
            }
        }

        // Reconcile any orphaned remote archives for this game not in the kept `max_keep` set.
        let kept_remote_keys: BTreeSet<String> = all_versions
            .iter()
            .map(|v| save_remote_path(vault_name, &game.id, &v.filename))
            .collect();
        let game_remote_prefix = format!("vault/{vault_name}/saves/{}/", game.id);
        if let Ok(remote_files) = storage.list(&game_remote_prefix).await {
            for remote_path in remote_files {
                let norm = remote_path.trim_start_matches('/');
                if (norm.ends_with(".tar.zst") || norm.ends_with(".tar.zst.enc"))
                    && !kept_remote_keys.contains(norm)
                {
                    let _ = storage.delete(norm).await;
                    pruned_remote_backups += 1;
                }
            }
        }

        if let Some(latest) = all_versions.last() {
            entry.last_hash = Some(latest.hash.clone());
            // Keep whichever timestamp is newer between existing manifest and local game.
            match (entry.last_backup_at, game.last_backup_at) {
                (Some(a), Some(b)) => entry.last_backup_at = Some(a.max(b)),
                (None, Some(b)) => entry.last_backup_at = Some(b),
                _ => {}
            }
        }
        entry.backups = all_versions;
        games_synced += 1;
    }

    manifest.updated_at = Utc::now();
    write_manifest(storage, &manifest).await?;

    Ok(VaultPushReport {
        vault_name: vault_name.to_string(),
        games_synced,
        uploaded_backups,
        pruned_remote_backups,
    })
}

/// Pull a vault's `manifest.json` onto the current machine.
/// Games not yet registered locally are added in the `unlinked` state (`local_path: None`).
pub async fn pull_vault(
    paths: &AppPaths,
    storage: &dyn CloudStorage,
    vault_name: &str,
) -> Result<VaultPullReport> {
    let manifest = fetch_manifest(storage, vault_name)
        .await?
        .ok_or_else(|| SaveManagerError::VaultNotFound(vault_name.to_string()))?;

    let mut config = load_config(paths)?;
    let mut newly_added_unlinked = Vec::new();
    let mut already_present = Vec::new();

    for (game_id, remote) in &manifest.games {
        if let Some(existing) = config.games.iter_mut().find(|g| &g.id == game_id) {
            // Preserve existing `local_path`; refresh shared config metadata.
            existing.name = remote.name.clone();
            existing.ignore_patterns = remote.ignore_patterns.clone();
            existing.max_backups = remote.max_backups;
            if existing.file_name.is_none() {
                existing.file_name = remote.file_name.clone();
            }
            if existing.steam_appid.is_none() {
                existing.steam_appid = remote.steam_appid;
            }
            if existing.local_path.is_none() {
                existing.last_hash = remote.last_hash.clone();
                existing.last_backup_at = remote.last_backup_at;
            }
            already_present.push(game_id.clone());
        } else {
            config.games.push(GameEntry {
                id: remote.id.clone(),
                name: remote.name.clone(),
                local_path: None,
                is_dir: remote.is_dir,
                file_name: remote.file_name.clone(),
                ignore_patterns: remote.ignore_patterns.clone(),
                max_backups: remote.max_backups,
                last_hash: remote.last_hash.clone(),
                last_backup_at: remote.last_backup_at,
                steam_appid: remote.steam_appid,
                cover_path: None,
                auto_sync: None,
                schedule_interval_hours: None,
                backup_on_exit: false,
                process_name: None,
            });
            newly_added_unlinked.push(game_id.clone());
        }
    }

    save_config(paths, &config)?;

    Ok(VaultPullReport {
        vault_name: vault_name.to_string(),
        total_games_in_vault: manifest.games.len(),
        newly_added_unlinked,
        already_present,
    })
}

/// Download a specific (or latest) backup archive for `game_id` from cloud storage to the local
/// backups cache, decrypting transparently if encrypted.
pub async fn download_backup_to_local(
    paths: &AppPaths,
    storage: &dyn CloudStorage,
    vault_name: &str,
    game_id: &str,
    requested_version: Option<&str>,
    passphrase: Option<&str>,
) -> Result<(BackupVersion, PathBuf)> {
    let manifest = fetch_manifest(storage, vault_name)
        .await?
        .ok_or_else(|| SaveManagerError::VaultNotFound(vault_name.to_string()))?;

    let remote_game = manifest
        .games
        .get(game_id)
        .ok_or_else(|| SaveManagerError::GameNotFound(game_id.to_string()))?;

    let remote_ver = match requested_version {
        Some(ts) => remote_game
            .backups
            .iter()
            .find(|b| b.timestamp == ts)
            .ok_or_else(|| SaveManagerError::BackupNotFound(format!("{game_id}@{ts}")))?,
        None => remote_game
            .backups
            .iter()
            .max_by(|a, b| a.timestamp.cmp(&b.timestamp))
            .ok_or_else(|| {
                SaveManagerError::BackupNotFound(format!("No cloud backups for '{game_id}'"))
            })?,
    };

    let remote_key = save_remote_path(vault_name, game_id, &remote_ver.filename);
    let raw_bytes = storage.get(&remote_key).await?;

    let plaintext_archive = if remote_ver.encrypted || crypto::is_encrypted_payload(&raw_bytes) {
        let pass = passphrase.ok_or_else(|| {
            SaveManagerError::Crypto(
                "Backup is encrypted; provide a passphrase via config or SAVE_MANAGER_PASSPHRASE"
                    .to_string(),
            )
        })?;
        crypto::decrypt_bytes(&raw_bytes, pass)?
    } else {
        raw_bytes
    };

    let backups_dir = paths.game_backups_dir(game_id);
    fs::create_dir_all(&backups_dir)?;

    let ts = parse_timestamp_from_filename(&remote_ver.filename)
        .unwrap_or_else(|| remote_ver.timestamp.clone());
    let local_filename = format!("{ts}.tar.zst");
    let local_dest = backups_dir.join(&local_filename);

    let mut tmp = Builder::new()
        .prefix(".dl-")
        .suffix(".tmp")
        .tempfile_in(&backups_dir)?;
    tmp.write_all(&plaintext_archive)?;
    tmp.as_file().sync_all()?;
    tmp.persist(&local_dest).map_err(|e| e.error)?;

    let local_ver = BackupVersion {
        timestamp: ts,
        hash: remote_ver.hash.clone(),
        size_bytes: plaintext_archive.len() as u64,
        filename: local_filename,
        encrypted: false,
    };

    let mut local_index = load_local_index(paths, game_id)?;
    if !local_index.iter().any(|b| b.timestamp == local_ver.timestamp) {
        local_index.push(local_ver.clone());
        local_index.sort_by(|a, b| a.timestamp.cmp(&b.timestamp));
        save_local_index(paths, game_id, &local_index)?;
    }

    Ok((local_ver, local_dest))
}
