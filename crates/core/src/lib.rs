pub mod archive;
pub mod config;
pub mod crypto;
pub mod error;
pub mod hasher;
pub mod manager;
pub mod metrics;
pub mod model;
pub mod paths;
pub mod scheduler;
pub mod steam;
pub mod storage;
pub mod vault;

pub use error::{Result, SaveManagerError};
pub use manager::{BackupOutcome, GameSummary, RestoreOutcome, SaveManager};
pub use metrics::{ProcessMemoryMetrics, StorageMetrics};
pub use model::{
    AppConfig, AppSettings, BackupVersion, CloudBackendConfig, EncryptionConfig, GameEntry,
    GameStatus, Language, VaultConfig, VaultManifest, ViewMode,
};
pub use paths::AppPaths;
pub use steam::SteamSearchItem;
pub use storage::{CloudStorage, GitHubStorage, OpendalStorage, build_storage};
