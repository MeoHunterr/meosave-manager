use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::{Duration, Utc};
use tempfile::Builder;

use crate::archive::{create_archive, extract_archive};
use crate::config::{
    load_config, normalize_unicode_key, save_config, slugify_game_id, update_config_locked,
};
use crate::error::{Result, SaveManagerError};
use crate::hasher::compute_path_hash;
use crate::model::{
    AppConfig, AppSettings, BackupVersion, DEFAULT_MAX_BACKUPS, GameEntry, VaultConfig,
    format_backup_timestamp, parse_timestamp_from_filename,
};
use crate::paths::{AppPaths, validate_safe_id};
use crate::storage::{CloudStorage, build_storage};
use crate::vault::{self, VaultPullReport, VaultPushReport};

const LOCAL_INDEX_FILE: &str = "index.json";

#[derive(Debug, Clone)]
pub struct GameSummary {
    pub entry: GameEntry,
    pub local_backups: Vec<BackupVersion>,
}

#[derive(Debug, Clone)]
pub enum BackupOutcome {
    Created {
        game_id: String,
        version: BackupVersion,
        archive_path: PathBuf,
        pruned_local: usize,
    },
    SkippedUnchanged {
        game_id: String,
        hash: String,
    },
    SkippedUnlinked {
        game_id: String,
    },
    Failed {
        game_id: String,
        error: String,
    },
}

#[derive(Debug, Clone)]
pub struct RestoreOutcome {
    pub game_id: String,
    pub restored_version: String,
    pub target_path: PathBuf,
    pub safety_snapshot: Option<PathBuf>,
    pub downloaded_from_cloud: bool,
}

/// Primary UI-agnostic facade for Save Manager (shared by CLI in Phase 1 and future GUI in Phase 2).
#[derive(Debug, Clone)]
pub struct SaveManager {
    paths: AppPaths,
}

impl SaveManager {
    pub fn from_env() -> Result<Self> {
        Ok(Self {
            paths: AppPaths::from_env()?,
        })
    }

    pub fn with_paths(paths: AppPaths) -> Self {
        Self { paths }
    }

    pub fn paths(&self) -> &AppPaths {
        &self.paths
    }

    pub fn load_config(&self) -> Result<AppConfig> {
        load_config(&self.paths)
    }

    pub fn save_config(&self, config: &AppConfig) -> Result<()> {
        save_config(&self.paths, config)
    }

    /// Configure cloud vault backend and optional encryption settings.
    pub fn set_vault_config(&self, vault_cfg: VaultConfig) -> Result<()> {
        validate_safe_id(&vault_cfg.vault_name, "vault_name")?;
        update_config_locked(&self.paths, |config| {
            config.vault = Some(vault_cfg);
            Ok(())
        })
    }

    /// Clear configured cloud vault while holding the config lock.
    pub fn clear_vault_config(&self) -> Result<()> {
        update_config_locked(&self.paths, |config| {
            config.vault = None;
            Ok(())
        })
    }

    /// Persist application UI/behavior settings to `config.json` (0600 atomic write).
    pub fn update_settings(&self, settings: AppSettings) -> Result<()> {
        update_config_locked(&self.paths, |config| {
            config.settings = settings;
            Ok(())
        })
    }

    /// Update editable metadata for an existing game (name, ignore patterns, max backups, Steam AppID, cover path).
    pub fn update_game_metadata(
        &self,
        selector: &str,
        new_name: Option<String>,
        ignore_patterns: Option<Vec<String>>,
        max_backups: Option<usize>,
        steam_appid: Option<Option<u32>>,
        cover_path: Option<Option<PathBuf>>,
    ) -> Result<GameEntry> {
        if let Some(ref patterns) = ignore_patterns {
            crate::hasher::build_ignore_matcher(patterns)?;
        }

        update_config_locked(&self.paths, |config| {
            let idx = find_game_index(&config.games, selector)?;

            if let Some(name) = new_name {
                let trimmed = name.trim();
                if trimmed.is_empty() {
                    return Err(SaveManagerError::Config(
                        "Game name must not be empty".to_string(),
                    ));
                }
                let trimmed_norm = normalize_unicode_key(trimmed);
                if config
                    .games
                    .iter()
                    .enumerate()
                    .any(|(i, g)| i != idx && normalize_unicode_key(&g.name) == trimmed_norm)
                {
                    return Err(SaveManagerError::GameAlreadyExists(trimmed.to_string()));
                }
                config.games[idx].name = trimmed.to_string();
            }

            if let Some(patterns) = ignore_patterns {
                config.games[idx].ignore_patterns = patterns;
            }

            if let Some(max_b) = max_backups {
                config.games[idx].max_backups = max_b.max(1);
            }

            if let Some(appid) = steam_appid {
                config.games[idx].steam_appid = appid;
            }

            if let Some(cover) = cover_path {
                config.games[idx].cover_path = cover;
            }

            Ok(config.games[idx].clone())
        })
    }

    /// Update per-game cloud auto-push, per-game backup schedule, and backup-on-exit settings.
    pub fn update_game_sync_and_schedule(
        &self,
        selector: &str,
        auto_sync: Option<bool>,
        schedule_interval_hours: Option<u32>,
        backup_on_exit: bool,
        process_name: Option<String>,
    ) -> Result<GameEntry> {
        update_config_locked(&self.paths, |config| {
            let idx = find_game_index(&config.games, selector)?;
            config.games[idx].auto_sync = auto_sync;
            config.games[idx].schedule_interval_hours = schedule_interval_hours;
            config.games[idx].backup_on_exit = backup_on_exit;
            config.games[idx].process_name = process_name
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            Ok(config.games[idx].clone())
        })
    }

    /// Resolve effective encryption passphrase from explicit override, env var `MEOSAVE_PASSPHRASE`
    /// (or `SAVE_MANAGER_PASSPHRASE`), or `config.json` (when encryption is enabled).
    pub fn resolve_passphrase(&self, explicit: Option<&str>) -> Result<Option<String>> {
        if let Some(p) = explicit
            && !p.is_empty()
        {
            return Ok(Some(p.to_string()));
        }
        let config = self.load_config()?;
        let Some(vault) = config.vault else {
            return Ok(None);
        };
        if !vault.encryption.enabled {
            return Ok(None);
        }
        for key in ["MEOSAVE_PASSPHRASE", "SAVE_MANAGER_PASSPHRASE"] {
            if let Ok(env_pass) = std::env::var(key)
                && !env_pass.is_empty()
            {
                return Ok(Some(env_pass));
            }
        }
        if let Some(cfg_pass) = vault.encryption.passphrase
            && !cfg_pass.is_empty()
        {
            return Ok(Some(cfg_pass));
        }
        Err(SaveManagerError::Crypto(
            "Vault encryption is enabled, but no passphrase was provided (set MEOSAVE_PASSPHRASE or configure a passphrase)".to_string(),
        ))
    }

    /// Add a new game tracking either a single file or a directory.
    pub fn add_game(
        &self,
        name: &str,
        path: &Path,
        ignore_patterns: Vec<String>,
        max_backups: Option<usize>,
    ) -> Result<GameEntry> {
        let trimmed_name = name.trim();
        if trimmed_name.is_empty() {
            return Err(SaveManagerError::Config(
                "Game name must not be empty".to_string(),
            ));
        }
        if !path.exists() {
            return Err(SaveManagerError::InvalidPath {
                path: path.to_path_buf(),
                reason: "target save file or directory does not exist".to_string(),
            });
        }

        // Validate glob patterns eagerly so invalid patterns fail immediately on `add`.
        crate::hasher::build_ignore_matcher(&ignore_patterns)?;

        let canonical = fs::canonicalize(path)?;
        let is_dir = canonical.is_dir();
        let file_name = if is_dir {
            None
        } else {
            canonical
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
        };
        let trimmed_norm = normalize_unicode_key(trimmed_name);

        update_config_locked(&self.paths, |config| {
            if config
                .games
                .iter()
                .any(|g| normalize_unicode_key(&g.name) == trimmed_norm)
            {
                return Err(SaveManagerError::GameAlreadyExists(
                    trimmed_name.to_string(),
                ));
            }
            if config
                .games
                .iter()
                .any(|g| g.local_path.as_deref() == Some(canonical.as_path()))
            {
                return Err(SaveManagerError::GameAlreadyExists(format!(
                    "path already tracked: {}",
                    canonical.display()
                )));
            }

            let existing_ids: Vec<String> = config.games.iter().map(|g| g.id.clone()).collect();
            let id = slugify_game_id(trimmed_name, &existing_ids);

            let entry = GameEntry {
                id,
                name: trimmed_name.to_string(),
                local_path: Some(canonical),
                is_dir,
                file_name,
                ignore_patterns,
                max_backups: max_backups.unwrap_or(DEFAULT_MAX_BACKUPS).max(1),
                last_hash: None,
                last_backup_at: None,
                steam_appid: None,
                cover_path: None,
                auto_sync: None,
                schedule_interval_hours: None,
                backup_on_exit: false,
                process_name: None,
            };

            config.games.push(entry.clone());
            Ok(entry)
        })
    }

    /// Remove a tracked game by ID or name, optionally deleting its local backup directory.
    pub fn remove_game(&self, selector: &str, delete_backups: bool) -> Result<GameEntry> {
        let removed = update_config_locked(&self.paths, |config| {
            let idx = find_game_index(&config.games, selector)?;
            Ok(config.games.remove(idx))
        })?;

        if delete_backups {
            validate_safe_id(&removed.id, "game id")?;
            let dir = self.paths.game_backups_dir(&removed.id);
            if dir.exists() {
                fs::remove_dir_all(dir)?;
            }
        }
        Ok(removed)
    }

    /// List all tracked games along with their local backup versions.
    pub fn list_games(&self) -> Result<Vec<GameSummary>> {
        let config = self.load_config()?;
        let mut summaries = Vec::with_capacity(config.games.len());
        for entry in config.games {
            let local_backups = load_local_index(&self.paths, &entry.id)?;
            summaries.push(GameSummary {
                entry,
                local_backups,
            });
        }
        Ok(summaries)
    }

    /// Link (or re-link) a game (especially an `unlinked` game pulled from a cloud vault) to a new local path.
    pub fn link_game(&self, selector: &str, new_path: &Path) -> Result<GameEntry> {
        let abs_path = if new_path.is_absolute() {
            new_path.to_path_buf()
        } else {
            std::env::current_dir()?.join(new_path)
        };

        update_config_locked(&self.paths, |config| {
            let idx = find_game_index(&config.games, selector)?;
            let is_dir = config.games[idx].is_dir;
            if abs_path.exists() {
                if is_dir && !abs_path.is_dir() {
                    return Err(SaveManagerError::InvalidPath {
                        path: abs_path,
                        reason: "game expects a directory path, but target is a file".to_string(),
                    });
                }
                if !is_dir && !abs_path.is_file() {
                    return Err(SaveManagerError::InvalidPath {
                        path: abs_path,
                        reason: "game expects a file path, but target is a directory".to_string(),
                    });
                }
            }

            config.games[idx].local_path = Some(abs_path);
            Ok(config.games[idx].clone())
        })
    }

    /// Create a local backup for a single game, using BLAKE3 deduplication and rolling retention.
    pub fn backup_game(&self, selector: &str) -> Result<BackupOutcome> {
        update_config_locked(&self.paths, |config| {
            let idx = find_game_index(&config.games, selector)?;
            self.backup_game_entry(&mut config.games[idx])
        })
    }

    /// Back up all linked games locally. Unlinked games are skipped and individual failures
    /// are recorded as `BackupOutcome::Failed` without aborting or losing updates for other games.
    pub fn backup_all(&self) -> Result<Vec<BackupOutcome>> {
        update_config_locked(&self.paths, |config| {
            let mut outcomes = Vec::with_capacity(config.games.len());
            for game in &mut config.games {
                if !game.is_linked() {
                    outcomes.push(BackupOutcome::SkippedUnlinked {
                        game_id: game.id.clone(),
                    });
                    continue;
                }
                let outcome = match self.backup_game_entry(game) {
                    Ok(o) => o,
                    Err(e) => BackupOutcome::Failed {
                        game_id: game.id.clone(),
                        error: e.to_string(),
                    },
                };
                outcomes.push(outcome);
            }
            Ok(outcomes)
        })
    }

    /// Back up linked games that are due according to their per-game schedule (or global schedule).
    /// Returns `(outcome, should_auto_sync)` for each processed game; failures never abort remaining games.
    pub fn backup_scheduled(&self) -> Result<Vec<(BackupOutcome, bool)>> {
        update_config_locked(&self.paths, |config| {
            let global_auto_sync = config.settings.auto_sync_on_manual_backup;
            let now = Utc::now();
            let mut results = Vec::new();
            for game in &mut config.games {
                if !game.is_linked() || !game.is_due_for_scheduled_backup(now) {
                    continue;
                }
                let should_sync = game.effective_auto_sync(global_auto_sync);
                let outcome = match self.backup_game_entry(game) {
                    Ok(o) => o,
                    Err(e) => BackupOutcome::Failed {
                        game_id: game.id.clone(),
                        error: e.to_string(),
                    },
                };
                results.push((outcome, should_sync));
            }
            Ok(results)
        })
    }

    fn backup_game_entry(&self, game: &mut GameEntry) -> Result<BackupOutcome> {
        validate_safe_id(&game.id, "game id")?;
        let local_path = game
            .local_path
            .clone()
            .ok_or_else(|| SaveManagerError::GameUnlinked(game.id.clone()))?;

        let hash = compute_path_hash(&local_path, game.is_dir, &game.ignore_patterns)?;
        if game.last_hash.as_deref() == Some(hash.as_str()) {
            return Ok(BackupOutcome::SkippedUnchanged {
                game_id: game.id.clone(),
                hash,
            });
        }

        let backups_dir = self.paths.game_backups_dir(&game.id);
        fs::create_dir_all(&backups_dir)?;

        let (version, archive_path, pruned_local, now) =
            with_local_index_lock(&self.paths, &game.id, |local_versions| {
                let now = next_monotonic_utc(local_versions);
                let timestamp = format_backup_timestamp(now);
                let filename = format!("{timestamp}.tar.zst");
                let archive_path = backups_dir.join(&filename);

                let size_bytes = create_archive(
                    &local_path,
                    game.is_dir,
                    &game.ignore_patterns,
                    &archive_path,
                )?;

                let version = BackupVersion {
                    timestamp,
                    hash: hash.clone(),
                    size_bytes,
                    filename,
                    encrypted: false,
                };

                local_versions.push(version.clone());
                local_versions.sort_by(|a, b| a.timestamp.cmp(&b.timestamp));

                let max_keep = game.max_backups.max(1);
                let mut pruned_local = 0usize;
                if local_versions.len() > max_keep {
                    let excess = local_versions.len() - max_keep;
                    let removed: Vec<BackupVersion> = local_versions.drain(..excess).collect();
                    for old in removed {
                        let old_path = backups_dir.join(&old.filename);
                        if old_path.exists() {
                            let _ = fs::remove_file(old_path);
                        }
                        pruned_local += 1;
                    }
                }

                Ok((version, archive_path, pruned_local, now))
            })?;

        game.last_hash = Some(hash);
        game.last_backup_at = Some(now);

        Ok(BackupOutcome::Created {
            game_id: game.id.clone(),
            version,
            archive_path,
            pruned_local,
        })
    }

    /// Restore a game from a local backup or automatically fetch the backup from cloud storage
    /// (with Safe Restore pre-restore snapshot and EXDEV-proof extraction).
    pub async fn restore_game_with_storage(
        &self,
        selector: &str,
        requested_version: Option<&str>,
        storage: Option<&dyn CloudStorage>,
        vault_name: Option<&str>,
        passphrase: Option<&str>,
    ) -> Result<RestoreOutcome> {
        let config = self.load_config()?;
        let idx = find_game_index(&config.games, selector)?;
        let game = config.games[idx].clone();

        let target_path = game
            .local_path
            .clone()
            .ok_or_else(|| SaveManagerError::GameUnlinked(game.id.clone()))?;

        let backups_dir = self.paths.game_backups_dir(&game.id);
        let local_versions = load_local_index(&self.paths, &game.id)?;

        // Determine whether we already have the target archive locally or should download from cloud.
        let mut downloaded_from_cloud = false;
        let (chosen_version, archive_path) = match requested_version {
            Some(ts) => {
                if let Some(found) = local_versions.iter().find(|b| b.timestamp == ts) {
                    let p = backups_dir.join(&found.filename);
                    if p.exists() {
                        (found.timestamp.clone(), p)
                    } else if let (Some(st), Some(vn)) = (storage, vault_name) {
                        let (ver, p) = vault::download_backup_to_local(
                            &self.paths,
                            st,
                            vn,
                            &game.id,
                            Some(ts),
                            passphrase,
                        )
                        .await?;
                        downloaded_from_cloud = true;
                        (ver.timestamp, p)
                    } else {
                        return Err(SaveManagerError::BackupNotFound(format!(
                            "{}@{ts}",
                            game.id
                        )));
                    }
                } else if let (Some(st), Some(vn)) = (storage, vault_name) {
                    let (ver, p) = vault::download_backup_to_local(
                        &self.paths,
                        st,
                        vn,
                        &game.id,
                        Some(ts),
                        passphrase,
                    )
                    .await?;
                    downloaded_from_cloud = true;
                    (ver.timestamp, p)
                } else {
                    return Err(SaveManagerError::BackupNotFound(format!(
                        "{}@{ts}",
                        game.id
                    )));
                }
            }
            None => {
                let latest_local = local_versions
                    .iter()
                    .rev()
                    .find(|b| backups_dir.join(&b.filename).exists())
                    .cloned();

                // If cloud storage is available, check whether cloud has a newer version than local.
                let mut use_cloud_latest = latest_local.is_none();
                if let (Some(st), Some(vn)) = (storage, vault_name)
                    && let Ok(Some(manifest)) = vault::fetch_manifest(st, vn).await
                    && let Some(remote_game) = manifest.games.get(&game.id)
                    && let Some(remote_latest) = remote_game
                        .backups
                        .iter()
                        .max_by(|a, b| a.timestamp.cmp(&b.timestamp))
                    && latest_local
                        .as_ref()
                        .is_none_or(|loc| remote_latest.timestamp > loc.timestamp)
                {
                    use_cloud_latest = true;
                }

                if use_cloud_latest {
                    let (st, vn) = match (storage, vault_name) {
                        (Some(st), Some(vn)) => (st, vn),
                        _ => {
                            return Err(SaveManagerError::BackupNotFound(format!(
                                "No local backups found for '{}'",
                                game.id
                            )));
                        }
                    };
                    let (ver, p) = vault::download_backup_to_local(
                        &self.paths,
                        st,
                        vn,
                        &game.id,
                        None,
                        passphrase,
                    )
                    .await?;
                    downloaded_from_cloud = true;
                    (ver.timestamp, p)
                } else {
                    let loc = latest_local.ok_or_else(|| {
                        SaveManagerError::BackupNotFound(format!(
                            "No local backups found for '{}'",
                            game.id
                        ))
                    })?;
                    let p = backups_dir.join(&loc.filename);
                    (loc.timestamp, p)
                }
            }
        };

        // Offload blocking snapshot creation, tar.zst extraction, and BLAKE3 hashing to blocking pool.
        let paths_clone = self.paths.clone();
        let game_id_clone = game.id.clone();
        let target_clone = target_path.clone();
        let archive_clone = archive_path.clone();
        let is_dir = game.is_dir;
        let ignore_patterns = game.ignore_patterns.clone();

        let (safety_snapshot, restored_hash) = tokio::task::spawn_blocking(move || {
            let safety_snapshot = if target_clone.exists() {
                let snap_dir = paths_clone.safety_snapshots_dir(&game_id_clone);
                fs::create_dir_all(&snap_dir)?;
                let snap_ts = format_backup_timestamp(Utc::now());
                let snap_path = snap_dir.join(format!("pre-restore-{snap_ts}.tar.zst"));
                create_archive(&target_clone, is_dir, &[], &snap_path)?;
                Some(snap_path)
            } else {
                None
            };

            extract_archive(&archive_clone, &target_clone, is_dir)?;
            let restored_hash = compute_path_hash(&target_clone, is_dir, &ignore_patterns).ok();
            Ok::<_, SaveManagerError>((safety_snapshot, restored_hash))
        })
        .await
        .map_err(|e| SaveManagerError::Archive(format!("Background restore task failed: {e}")))??;

        if let Some(hash) = restored_hash {
            let game_id_for_update = game.id.clone();
            update_config_locked(&self.paths, |cfg| {
                if let Some(entry) = cfg.games.iter_mut().find(|g| g.id == game_id_for_update) {
                    entry.last_hash = Some(hash);
                }
                Ok(())
            })?;
        }

        Ok(RestoreOutcome {
            game_id: game.id,
            restored_version: chosen_version,
            target_path,
            safety_snapshot,
            downloaded_from_cloud,
        })
    }

    /// Convenience restore using the vault configured in `config.json` (if any).
    pub async fn restore_game(
        &self,
        selector: &str,
        requested_version: Option<&str>,
        explicit_passphrase: Option<&str>,
    ) -> Result<RestoreOutcome> {
        let config = self.load_config()?;
        match config.vault {
            Some(vault_cfg) => {
                let storage = build_storage(&vault_cfg.backend)?;
                let passphrase = self.resolve_passphrase(explicit_passphrase)?;
                self.restore_game_with_storage(
                    selector,
                    requested_version,
                    Some(storage.as_ref()),
                    Some(&vault_cfg.vault_name),
                    passphrase.as_deref(),
                )
                .await
            }
            None => {
                self.restore_game_with_storage(selector, requested_version, None, None, None)
                    .await
            }
        }
    }

    /// Push local backups to the configured cloud vault.
    pub async fn push_configured_vault(
        &self,
        game_filter: Option<&str>,
        explicit_passphrase: Option<&str>,
    ) -> Result<VaultPushReport> {
        let config = self.load_config()?;
        let vault_cfg = config.vault.ok_or(SaveManagerError::VaultNotConfigured)?;
        let storage = build_storage(&vault_cfg.backend)?;
        let passphrase = self.resolve_passphrase(explicit_passphrase)?;
        vault::push_vault(
            &self.paths,
            storage.as_ref(),
            &vault_cfg.vault_name,
            game_filter,
            passphrase.as_deref(),
        )
        .await
    }

    /// Pull a vault from the configured cloud backend.
    pub async fn pull_configured_vault(
        &self,
        vault_name_override: Option<&str>,
    ) -> Result<VaultPullReport> {
        let config = self.load_config()?;
        let vault_cfg = config
            .vault
            .clone()
            .ok_or(SaveManagerError::VaultNotConfigured)?;
        let target_vault = vault_name_override
            .map(ToString::to_string)
            .unwrap_or_else(|| vault_cfg.vault_name.clone());
        validate_safe_id(&target_vault, "vault_name")?;

        let storage = build_storage(&vault_cfg.backend)?;
        let report = vault::pull_vault(&self.paths, storage.as_ref(), &target_vault).await?;

        if vault_cfg.vault_name != target_vault {
            let tv = target_vault.clone();
            update_config_locked(&self.paths, |cfg| {
                if let Some(ref mut v) = cfg.vault {
                    v.vault_name = tv;
                }
                Ok(())
            })?;
        }

        Ok(report)
    }

    /// List vaults available on the configured cloud backend.
    pub async fn list_configured_vaults(&self) -> Result<Vec<String>> {
        let config = self.load_config()?;
        let vault_cfg = config.vault.ok_or(SaveManagerError::VaultNotConfigured)?;
        let storage = build_storage(&vault_cfg.backend)?;
        vault::list_vaults(storage.as_ref()).await
    }

    /// Test connectivity and permissions on the configured cloud backend.
    pub async fn test_configured_vault(&self) -> Result<()> {
        let config = self.load_config()?;
        let vault_cfg = config.vault.ok_or(SaveManagerError::VaultNotConfigured)?;
        let storage = build_storage(&vault_cfg.backend)?;
        storage.test_connection().await
    }
}

fn find_game_index(games: &[GameEntry], selector: &str) -> Result<usize> {
    let sel_norm = normalize_unicode_key(selector);
    games
        .iter()
        .position(|g| g.id == selector || normalize_unicode_key(&g.name) == sel_norm)
        .ok_or_else(|| SaveManagerError::GameNotFound(selector.to_string()))
}

/// Guarantee strictly increasing millisecond timestamps even across rapid consecutive backups.
fn next_monotonic_utc(existing: &[BackupVersion]) -> chrono::DateTime<Utc> {
    let mut now = Utc::now();
    if let Some(last) = existing.last() {
        while format_backup_timestamp(now) <= last.timestamp {
            now += Duration::milliseconds(2);
        }
    }
    now
}

fn with_local_index_lock<T>(
    paths: &AppPaths,
    game_id: &str,
    f: impl FnOnce(&mut Vec<BackupVersion>) -> Result<T>,
) -> Result<T> {
    validate_safe_id(game_id, "game id")?;
    let dir = paths.game_backups_dir(game_id);
    fs::create_dir_all(&dir)?;
    let lock_file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(dir.join(".index.lock"))?;
    lock_file.lock()?;

    let mut versions = load_local_index(paths, game_id)?;
    let res = f(&mut versions)?;
    save_local_index(paths, game_id, &versions)?;
    Ok(res)
}

pub(crate) fn upsert_local_index_entry(
    paths: &AppPaths,
    game_id: &str,
    entry: BackupVersion,
) -> Result<()> {
    with_local_index_lock(paths, game_id, |versions| {
        if !versions.iter().any(|b| b.timestamp == entry.timestamp) {
            versions.push(entry);
            versions.sort_by(|a, b| a.timestamp.cmp(&b.timestamp));
        }
        Ok(())
    })
}

/// Load and reconcile local backup metadata for `game_id`.
pub(crate) fn load_local_index(paths: &AppPaths, game_id: &str) -> Result<Vec<BackupVersion>> {
    let dir = paths.game_backups_dir(game_id);
    if !dir.exists() {
        return Ok(Vec::new());
    }

    let index_path = dir.join(LOCAL_INDEX_FILE);
    let mut versions: Vec<BackupVersion> = if index_path.exists() {
        let raw = fs::read_to_string(&index_path)?;
        serde_json::from_str(&raw).unwrap_or_default()
    } else {
        Vec::new()
    };

    versions.retain(|v| dir.join(&v.filename).exists());

    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().to_string()) else {
            continue;
        };
        if !name.ends_with(".tar.zst") {
            continue;
        }
        if let Some(ts) = parse_timestamp_from_filename(&name)
            && !versions.iter().any(|v| v.timestamp == ts)
        {
            let size_bytes = entry.metadata()?.len();
            versions.push(BackupVersion {
                timestamp: ts,
                hash: String::new(),
                size_bytes,
                filename: name,
                encrypted: false,
            });
        }
    }

    versions.sort_by(|a, b| a.timestamp.cmp(&b.timestamp));
    Ok(versions)
}

pub(crate) fn save_local_index(
    paths: &AppPaths,
    game_id: &str,
    versions: &[BackupVersion],
) -> Result<()> {
    let dir = paths.game_backups_dir(game_id);
    fs::create_dir_all(&dir)?;
    let index_path = dir.join(LOCAL_INDEX_FILE);
    let json = serde_json::to_string_pretty(versions)?;

    let mut tmp = Builder::new()
        .prefix(".index-")
        .suffix(".tmp")
        .tempfile_in(&dir)?;
    tmp.write_all(json.as_bytes())?;
    tmp.write_all(b"\n")?;
    tmp.as_file().sync_all()?;
    tmp.persist(&index_path).map_err(|e| e.error)?;
    Ok(())
}
