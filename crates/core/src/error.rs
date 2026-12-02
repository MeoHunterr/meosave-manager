use std::path::PathBuf;
use thiserror::Error;

pub type Result<T> = std::result::Result<T, SaveManagerError>;

#[derive(Debug, Error)]
pub enum SaveManagerError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("Configuration error: {0}")]
    Config(String),

    #[error("Game not found: {0}")]
    GameNotFound(String),

    #[error("Game already exists: {0}")]
    GameAlreadyExists(String),

    #[error("Game '{0}' is unlinked; run `link <game> <new_path>` before restoring or backing up")]
    GameUnlinked(String),

    #[error("Invalid path '{path}': {reason}")]
    InvalidPath { path: PathBuf, reason: String },

    #[error("Invalid ignore glob pattern: {0}")]
    Glob(#[from] globset::Error),

    #[error("Archive error: {0}")]
    Archive(String),

    #[error("Encryption/decryption error: {0}")]
    Crypto(String),

    #[error("Cloud storage error: {0}")]
    Cloud(String),

    #[error("Cloud vault is not configured; run `vault config` first")]
    VaultNotConfigured,

    #[error("Vault not found on cloud: {0}")]
    VaultNotFound(String),

    #[error("Backup version not found: {0}")]
    BackupNotFound(String),

    #[error("Systemd schedule error: {0}")]
    Schedule(String),
}
