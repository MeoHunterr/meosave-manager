use std::io::Read;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};

use crate::config::update_config_locked;
use crate::crypto;
use crate::error::{Result, SaveManagerError};
use crate::model::{AppConfig, AppSettings, CloudBackendConfig, GameEntry, VaultConfig};
use crate::paths::{AppPaths, validate_safe_id};

pub const TOKEN_SCHEMA_VERSION: u32 = 1;
const PREFIX_ENCRYPTED: &str = "SMCFG1E.";
const PREFIX_PLAIN: &str = "SMCFG1P.";
const MAX_TOKEN_CHARS: usize = 256 * 1024;
const MAX_DECOMPRESSED_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenExportOptions {
    pub include_vault: bool,
    pub include_vault_passphrase: bool,
    pub include_settings: bool,
    pub include_games: bool,
}

impl Default for TokenExportOptions {
    fn default() -> Self {
        Self {
            include_vault: true,
            include_vault_passphrase: true,
            include_settings: true,
            include_games: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TokenApplyMode {
    #[default]
    Merge,
    Overwrite,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortableGameMetadata {
    pub id: String,
    pub name: String,
    pub is_dir: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    #[serde(default)]
    pub ignore_patterns: Vec<String>,
    pub max_backups: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steam_appid: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortableSetupPayload {
    #[serde(default = "default_token_version")]
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault: Option<VaultConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<AppSettings>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub games: Vec<PortableGameMetadata>,
}

fn default_token_version() -> u32 {
    TOKEN_SCHEMA_VERSION
}

#[derive(Debug, Clone)]
pub struct TokenPreview {
    pub version: u32,
    pub encrypted: bool,
    pub vault_summary: Option<String>,
    pub has_vault_passphrase: bool,
    pub has_settings: bool,
    pub game_count: usize,
    pub game_names: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct TokenApplyReport {
    pub applied_vault: bool,
    pub applied_settings: bool,
    pub added_games: usize,
    pub updated_games: usize,
}

/// Inspect the token prefix to determine whether a master passphrase is required.
pub fn is_token_encrypted(token: &str) -> Result<bool> {
    let trimmed = token.trim();
    if trimmed.starts_with(PREFIX_ENCRYPTED) {
        Ok(true)
    } else if trimmed.starts_with(PREFIX_PLAIN) {
        Ok(false)
    } else {
        Err(SaveManagerError::Config(
            "Invalid setup token format (expected prefix 'SMCFG1E.' or 'SMCFG1P.')".to_string(),
        ))
    }
}

/// Serialize, zstd-compress, optionally encrypt (`Argon2id + AES-256-GCM`), and Base64url-encode a setup token.
pub fn export_setup_token(
    config: &AppConfig,
    options: &TokenExportOptions,
    master_passphrase: Option<&str>,
) -> Result<String> {
    let vault = if options.include_vault {
        config.vault.clone().map(|mut v| {
            if !options.include_vault_passphrase {
                v.encryption.passphrase = None;
            }
            v
        })
    } else {
        None
    };

    let settings = if options.include_settings {
        Some(config.settings.clone())
    } else {
        None
    };

    let games = if options.include_games {
        config
            .games
            .iter()
            .map(|g| PortableGameMetadata {
                id: g.id.clone(),
                name: g.name.clone(),
                is_dir: g.is_dir,
                file_name: g.file_name.clone(),
                ignore_patterns: g.ignore_patterns.clone(),
                max_backups: g.max_backups,
                steam_appid: g.steam_appid,
            })
            .collect()
    } else {
        Vec::new()
    };

    if vault.is_none() && settings.is_none() && games.is_empty() {
        return Err(SaveManagerError::Config(
            "Nothing selected to export into setup token".to_string(),
        ));
    }

    let payload = PortableSetupPayload {
        version: TOKEN_SCHEMA_VERSION,
        vault,
        settings,
        games,
    };

    let json = serde_json::to_vec(&payload)?;
    let compressed = zstd::stream::encode_all(json.as_slice(), 6)
        .map_err(|e| SaveManagerError::Archive(format!("Token compression failed: {e}")))?;

    match master_passphrase {
        Some(pass) if !pass.is_empty() => {
            let encrypted = crypto::encrypt_bytes(&compressed, pass)?;
            Ok(format!(
                "{PREFIX_ENCRYPTED}{}",
                URL_SAFE_NO_PAD.encode(encrypted)
            ))
        }
        Some(_) => Err(SaveManagerError::Crypto(
            "Master passphrase must not be empty".to_string(),
        )),
        None => Ok(format!(
            "{PREFIX_PLAIN}{}",
            URL_SAFE_NO_PAD.encode(compressed)
        )),
    }
}

/// Decode, optionally decrypt, and preview a portable setup token in memory without modifying `config.json`.
pub fn decode_setup_token(
    token: &str,
    master_passphrase: Option<&str>,
) -> Result<(PortableSetupPayload, TokenPreview)> {
    let trimmed = token.trim();
    if trimmed.len() > MAX_TOKEN_CHARS {
        return Err(SaveManagerError::Config(format!(
            "Setup token exceeds maximum allowed size ({MAX_TOKEN_CHARS} bytes)"
        )));
    }
    let (encrypted, encoded) = if let Some(rest) = trimmed.strip_prefix(PREFIX_ENCRYPTED) {
        (true, rest)
    } else if let Some(rest) = trimmed.strip_prefix(PREFIX_PLAIN) {
        (false, rest)
    } else {
        return Err(SaveManagerError::Config(
            "Invalid setup token format (expected prefix 'SMCFG1E.' or 'SMCFG1P.')".to_string(),
        ));
    };

    let raw_bytes = URL_SAFE_NO_PAD
        .decode(encoded.trim())
        .map_err(|e| SaveManagerError::Config(format!("Invalid Base64 in setup token: {e}")))?;

    let compressed = if encrypted {
        let pass = master_passphrase.filter(|p| !p.is_empty()).ok_or_else(|| {
            SaveManagerError::Crypto(
                "This setup token is encrypted; a master passphrase is required".to_string(),
            )
        })?;
        crypto::decrypt_bytes(&raw_bytes, pass)?
    } else {
        raw_bytes
    };

    let json_bytes = decode_zstd_bounded(&compressed, MAX_DECOMPRESSED_BYTES)?;
    let payload: PortableSetupPayload = serde_json::from_slice(&json_bytes)?;
    validate_payload(&payload)?;
    let preview = build_preview(&payload, encrypted);
    Ok((payload, preview))
}

fn decode_zstd_bounded(compressed: &[u8], max_bytes: usize) -> Result<Vec<u8>> {
    let decoder = zstd::stream::read::Decoder::new(compressed)
        .map_err(|e| SaveManagerError::Archive(format!("Invalid compressed setup token: {e}")))?;
    let mut out = Vec::new();
    decoder
        .take((max_bytes + 1) as u64)
        .read_to_end(&mut out)
        .map_err(|e| SaveManagerError::Archive(format!("Invalid compressed setup token: {e}")))?;
    if out.len() > max_bytes {
        return Err(SaveManagerError::Archive(format!(
            "Setup token decompressed payload exceeds safety limit ({max_bytes} bytes)"
        )));
    }
    Ok(out)
}

fn validate_payload(payload: &PortableSetupPayload) -> Result<()> {
    if let Some(ref v) = payload.vault {
        validate_safe_id(&v.vault_name, "vault_name")?;
    }
    for g in &payload.games {
        validate_safe_id(&g.id, "game id")?;
        if g.name.trim().is_empty() {
            return Err(SaveManagerError::Config(
                "Setup token contains a game entry with an empty name".to_string(),
            ));
        }
        crate::hasher::build_ignore_matcher(&g.ignore_patterns)?;
    }
    Ok(())
}

/// Apply a decoded setup payload into local `config.json` (preserving `0600` permissions).
pub fn apply_setup_token(
    paths: &AppPaths,
    payload: &PortableSetupPayload,
    mode: TokenApplyMode,
) -> Result<TokenApplyReport> {
    validate_payload(payload)?;
    update_config_locked(paths, |config| {
        let mut applied_vault = false;
        if let Some(ref v) = payload.vault {
            config.vault = Some(v.clone());
            applied_vault = true;
        }

        let mut applied_settings = false;
        if let Some(ref s) = payload.settings {
            config.settings = s.clone();
            applied_settings = true;
        }

        let mut added_games = 0usize;
        let mut updated_games = 0usize;

        if !payload.games.is_empty() {
            match mode {
                TokenApplyMode::Overwrite => {
                    config.games = payload
                        .games
                        .iter()
                        .map(|g| GameEntry {
                            id: g.id.clone(),
                            name: g.name.clone(),
                            local_path: None,
                            is_dir: g.is_dir,
                            file_name: g.file_name.clone(),
                            ignore_patterns: g.ignore_patterns.clone(),
                            max_backups: g.max_backups.max(1),
                            last_hash: None,
                            last_backup_at: None,
                            steam_appid: g.steam_appid,
                            cover_path: None,
                            auto_sync: None,
                            schedule_interval_hours: None,
                            backup_on_exit: false,
                            process_name: None,
                        })
                        .collect();
                    added_games = config.games.len();
                }
                TokenApplyMode::Merge => {
                    for g in &payload.games {
                        if let Some(existing) = config.games.iter_mut().find(|e| e.id == g.id) {
                            existing.name = g.name.clone();
                            existing.ignore_patterns = g.ignore_patterns.clone();
                            existing.max_backups = g.max_backups.max(1);
                            if existing.steam_appid.is_none() {
                                existing.steam_appid = g.steam_appid;
                            }
                            if existing.file_name.is_none() {
                                existing.file_name = g.file_name.clone();
                            }
                            updated_games += 1;
                        } else {
                            config.games.push(GameEntry {
                                id: g.id.clone(),
                                name: g.name.clone(),
                                local_path: None,
                                is_dir: g.is_dir,
                                file_name: g.file_name.clone(),
                                ignore_patterns: g.ignore_patterns.clone(),
                                max_backups: g.max_backups.max(1),
                                last_hash: None,
                                last_backup_at: None,
                                steam_appid: g.steam_appid,
                                cover_path: None,
                                auto_sync: None,
                                schedule_interval_hours: None,
                                backup_on_exit: false,
                                process_name: None,
                            });
                            added_games += 1;
                        }
                    }
                }
            }
        }

        Ok(TokenApplyReport {
            applied_vault,
            applied_settings,
            added_games,
            updated_games,
        })
    })
}

fn build_preview(payload: &PortableSetupPayload, encrypted: bool) -> TokenPreview {
    let vault_summary = payload.vault.as_ref().map(|v| {
        let provider = match &v.backend {
            CloudBackendConfig::S3 { endpoint, .. } => {
                if endpoint.contains("r2.cloudflarestorage.com") {
                    "Cloudflare R2"
                } else if endpoint.contains("backblazeb2.com") {
                    "Backblaze B2"
                } else {
                    "S3-Compatible"
                }
            }
            CloudBackendConfig::WebDav { endpoint, .. } => {
                if endpoint.contains("koofr.net") {
                    "Koofr WebDAV"
                } else {
                    "WebDAV"
                }
            }
            CloudBackendConfig::GitHub { owner, repo, .. } => {
                return format!("GitHub {owner}/{repo} (vault: {})", v.vault_name);
            }
        };
        format!("{provider} (vault: {})", v.vault_name)
    });

    let has_vault_passphrase = payload.vault.as_ref().is_some_and(|v| {
        v.encryption
            .passphrase
            .as_deref()
            .is_some_and(|p| !p.is_empty())
    });

    TokenPreview {
        version: payload.version,
        encrypted,
        vault_summary,
        has_vault_passphrase,
        has_settings: payload.settings.is_some(),
        game_count: payload.games.len(),
        game_names: payload.games.iter().map(|g| g.name.clone()).collect(),
    }
}
