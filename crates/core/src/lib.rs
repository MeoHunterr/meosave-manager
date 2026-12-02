pub mod archive;
pub mod config;
pub mod crypto;
pub mod error;
pub mod github_auth;
pub mod hasher;
pub mod manager;
pub mod metrics;
pub mod model;
pub mod paths;
pub mod process_watch;
pub mod scheduler;
pub mod setup_token;
pub mod steam;
pub mod storage;
pub mod vault;

pub use error::{Result, SaveManagerError};
pub use github_auth::{DeviceCodeChallenge, GitHubDeviceAuthResult};
pub use manager::{BackupOutcome, GameSummary, RestoreOutcome, SaveManager};
pub use metrics::{ProcessMemoryMetrics, StorageMetrics};
pub use model::{
    AppConfig, AppSettings, BackupVersion, CloudBackendConfig, EncryptionConfig, GameEntry,
    GameStatus, Language, VaultConfig, VaultManifest, ViewMode,
};
pub use paths::AppPaths;
pub use setup_token::{
    PortableSetupPayload, TokenApplyMode, TokenApplyReport, TokenExportOptions, TokenPreview,
};
pub use steam::SteamSearchItem;
pub use storage::{
    CloudStorage, GITHUB_RECOMMENDED_LIMIT_BYTES, GitHubQuotaInfo, GitHubStorage, OpendalStorage,
    build_storage,
};
