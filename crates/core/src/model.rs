use std::collections::BTreeMap;
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

pub const CONFIG_SCHEMA_VERSION: u32 = 1;
pub const MANIFEST_SCHEMA_VERSION: u32 = 1;
pub const DEFAULT_MAX_BACKUPS: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Vi,
    #[default]
    En,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ViewMode {
    #[default]
    Grid,
    List,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(default)]
    pub language: Language,
    #[serde(default)]
    pub view_mode: ViewMode,
    #[serde(default = "default_max_backups")]
    pub default_max_backups: usize,
    #[serde(default = "default_ignore_patterns")]
    pub default_ignore_patterns: Vec<String>,
    #[serde(default = "default_true")]
    pub auto_sync_on_manual_backup: bool,
    #[serde(default = "default_true")]
    pub auto_fetch_steam_covers: bool,
    #[serde(default)]
    pub developer_mode: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_oauth_client_id: Option<String>,
}

fn default_ignore_patterns() -> Vec<String> {
    vec!["*.log".to_string(), "*.tmp".to_string()]
}

fn default_true() -> bool {
    true
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            language: Language::default(),
            view_mode: ViewMode::default(),
            default_max_backups: DEFAULT_MAX_BACKUPS,
            default_ignore_patterns: default_ignore_patterns(),
            auto_sync_on_manual_backup: true,
            auto_fetch_steam_covers: true,
            developer_mode: false,
            github_oauth_client_id: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default = "default_config_version")]
    pub version: u32,
    #[serde(default)]
    pub games: Vec<GameEntry>,
    #[serde(default)]
    pub vault: Option<VaultConfig>,
    #[serde(default)]
    pub settings: AppSettings,
}

fn default_config_version() -> u32 {
    CONFIG_SCHEMA_VERSION
}

fn default_manifest_version() -> u32 {
    MANIFEST_SCHEMA_VERSION
}

fn default_max_backups() -> usize {
    DEFAULT_MAX_BACKUPS
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            version: CONFIG_SCHEMA_VERSION,
            games: Vec::new(),
            vault: None,
            settings: AppSettings::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GameStatus {
    Linked,
    Unlinked,
}

impl std::fmt::Display for GameStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GameStatus::Linked => write!(f, "linked"),
            GameStatus::Unlinked => write!(f, "unlinked"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameEntry {
    pub id: String,
    pub name: String,
    /// `None` when pulled from a cloud vault onto a new machine before `link`.
    pub local_path: Option<PathBuf>,
    pub is_dir: bool,
    /// Original file name when `is_dir == false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    #[serde(default)]
    pub ignore_patterns: Vec<String>,
    #[serde(default = "default_max_backups")]
    pub max_backups: usize,
    #[serde(default)]
    pub last_hash: Option<String>,
    #[serde(default)]
    pub last_backup_at: Option<DateTime<Utc>>,
    /// Optional Steam AppID for automatic Header Capsule cover art fetching.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steam_appid: Option<u32>,
    /// Optional cached cover image path (Steam cover or user-selected local image).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_path: Option<PathBuf>,
    /// Per-game cloud auto-push override (`None` = follow global `auto_sync_on_manual_backup`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_sync: Option<bool>,
    /// Per-game schedule interval in hours (`None` = follow global schedule, `Some(0)` = disabled).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_interval_hours: Option<u32>,
    /// Automatically back up (and auto-sync if enabled) whenever this game exits.
    #[serde(default)]
    pub backup_on_exit: bool,
    /// Optional process/executable name to watch for `backup_on_exit` (auto-detected via `steam_appid` if omitted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_name: Option<String>,
}

impl GameEntry {
    pub fn is_linked(&self) -> bool {
        self.local_path.is_some()
    }

    pub fn status(&self) -> GameStatus {
        if self.is_linked() {
            GameStatus::Linked
        } else {
            GameStatus::Unlinked
        }
    }

    pub fn effective_auto_sync(&self, global_auto_sync: bool) -> bool {
        self.auto_sync.unwrap_or(global_auto_sync)
    }

    pub fn is_due_for_scheduled_backup(&self, now: DateTime<Utc>) -> bool {
        match self.schedule_interval_hours {
            Some(0) => false,
            None => true,
            Some(hours) => match self.last_backup_at {
                None => true,
                Some(last) => {
                    let due_secs = (hours as i64 * 3600).saturating_sub(120);
                    now.signed_duration_since(last).num_seconds() >= due_secs
                }
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupVersion {
    /// Lexicographically sortable UTC timestamp, e.g. `20261201T225001123Z`.
    pub timestamp: String,
    pub hash: String,
    pub size_bytes: u64,
    /// Archive filename, e.g. `20261201T225001123Z.tar.zst` or `.tar.zst.enc`.
    pub filename: String,
    #[serde(default)]
    pub encrypted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultManifest {
    #[serde(default = "default_manifest_version")]
    pub version: u32,
    pub vault_name: String,
    pub updated_at: DateTime<Utc>,
    #[serde(default)]
    pub games: BTreeMap<String, ManifestGameEntry>,
}

impl VaultManifest {
    pub fn new(vault_name: impl Into<String>) -> Self {
        Self {
            version: MANIFEST_SCHEMA_VERSION,
            vault_name: vault_name.into(),
            updated_at: Utc::now(),
            games: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestGameEntry {
    pub id: String,
    pub name: String,
    pub is_dir: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    #[serde(default)]
    pub ignore_patterns: Vec<String>,
    #[serde(default = "default_max_backups")]
    pub max_backups: usize,
    #[serde(default)]
    pub last_hash: Option<String>,
    #[serde(default)]
    pub last_backup_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steam_appid: Option<u32>,
    #[serde(default)]
    pub backups: Vec<BackupVersion>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultConfig {
    pub vault_name: String,
    pub backend: CloudBackendConfig,
    #[serde(default)]
    pub encryption: EncryptionConfig,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct EncryptionConfig {
    #[serde(default)]
    pub enabled: bool,
    /// Optional stored passphrase (protected by 0600 config.json) for unattended systemd sync.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passphrase: Option<String>,
}

impl std::fmt::Debug for EncryptionConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EncryptionConfig")
            .field("enabled", &self.enabled)
            .field(
                "passphrase",
                &self.passphrase.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum CloudBackendConfig {
    S3 {
        endpoint: String,
        region: String,
        bucket: String,
        access_key: String,
        secret_key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        root_path: Option<String>,
    },
    WebDav {
        endpoint: String,
        username: String,
        password: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        root_path: Option<String>,
    },
    GitHub {
        token: String,
        owner: String,
        repo: String,
        branch: String,
    },
}

impl std::fmt::Debug for CloudBackendConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::S3 {
                endpoint,
                region,
                bucket,
                access_key,
                root_path,
                ..
            } => f
                .debug_struct("S3")
                .field("endpoint", endpoint)
                .field("region", region)
                .field("bucket", bucket)
                .field("access_key", access_key)
                .field("secret_key", &"[REDACTED]")
                .field("root_path", root_path)
                .finish(),
            Self::WebDav {
                endpoint,
                username,
                root_path,
                ..
            } => f
                .debug_struct("WebDav")
                .field("endpoint", endpoint)
                .field("username", username)
                .field("password", &"[REDACTED]")
                .field("root_path", root_path)
                .finish(),
            Self::GitHub {
                owner,
                repo,
                branch,
                ..
            } => f
                .debug_struct("GitHub")
                .field("token", &"[REDACTED]")
                .field("owner", owner)
                .field("repo", repo)
                .field("branch", branch)
                .finish(),
        }
    }
}

/// Format a UTC timestamp suitable for filenames and chronological sorting.
pub fn format_backup_timestamp(dt: DateTime<Utc>) -> String {
    dt.format("%Y%m%dT%H%M%S%3fZ").to_string()
}

/// Parse a backup archive filename into its timestamp component if valid.
pub fn parse_timestamp_from_filename(filename: &str) -> Option<String> {
    filename
        .strip_suffix(".tar.zst.enc")
        .or_else(|| filename.strip_suffix(".tar.zst"))
        .map(ToString::to_string)
}
