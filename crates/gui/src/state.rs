use std::path::PathBuf;
use std::time::Instant;

use meosave_manager_core::{
    AppSettings, CloudBackendConfig, DeviceCodeChallenge, EncryptionConfig, GameSummary,
    GitHubQuotaInfo, PortableSetupPayload, SteamSearchItem, StorageMetrics, TokenApplyMode,
    TokenExportOptions, TokenPreview, VaultConfig, VaultManifest, scheduler::ScheduleStatus,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveTab {
    Library,
    GameDetail(String),
    CloudVault,
    Schedule,
    Guides,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GameDetailSubTab {
    #[default]
    Backups,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncBadge {
    Synced,
    LocalOnly,
    Unlinked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastLevel {
    Success,
    Info,
    Error,
}

#[derive(Debug, Clone)]
pub struct ToastMessage {
    pub level: ToastLevel,
    pub text: String,
    pub created_at: Instant,
}

#[derive(Debug, Clone)]
pub struct LogEntry {
    pub time: String,
    pub level: ToastLevel,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub struct RestoreVersionItem {
    pub timestamp: String,
    pub display_time: String,
    pub size_bytes: u64,
    pub hash: String,
    pub in_local: bool,
    pub in_cloud: bool,
    pub encrypted: bool,
}

#[derive(Debug, Clone)]
pub enum PickerPurpose {
    AddGame,
    AddGameCover,
    EditGameCover,
    LinkExistingGame { game_id: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloudProviderPreset {
    CloudflareR2,
    BackblazeB2,
    KoofrWebDav,
    GitHubRepo,
    CustomS3,
}

impl CloudProviderPreset {
    pub const ALL: [Self; 5] = [
        Self::GitHubRepo,
        Self::CloudflareR2,
        Self::BackblazeB2,
        Self::KoofrWebDav,
        Self::CustomS3,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::GitHubRepo => "GitHub (Free — Default)",
            Self::CloudflareR2 => "Cloudflare R2 (Free 10GB)",
            Self::BackblazeB2 => "Backblaze B2 (Free 10GB)",
            Self::KoofrWebDav => "Koofr / WebDAV (Free 10GB)",
            Self::CustomS3 => "Custom S3 / MinIO",
        }
    }
}

#[derive(Clone)]
pub struct VaultFormState {
    pub preset: CloudProviderPreset,
    pub vault_name: String,

    pub s3_endpoint: String,
    pub s3_region: String,
    pub s3_bucket: String,
    pub s3_access_key: String,
    pub s3_secret_key: String,
    pub s3_root_path: String,

    pub webdav_endpoint: String,
    pub webdav_username: String,
    pub webdav_password: String,
    pub webdav_root_path: String,

    pub github_token: String,
    pub github_owner: String,
    pub github_repo: String,
    pub github_branch: String,

    pub encryption_enabled: bool,
    pub encryption_passphrase: String,
    pub show_secrets: bool,

    pub discovered_vaults: Vec<String>,
    pub selected_discovered_vault: Option<String>,
}

impl std::fmt::Debug for VaultFormState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VaultFormState")
            .field("preset", &self.preset)
            .field("vault_name", &self.vault_name)
            .field("s3_endpoint", &self.s3_endpoint)
            .field("s3_bucket", &self.s3_bucket)
            .field("s3_secret_key", &"[REDACTED]")
            .field("webdav_endpoint", &self.webdav_endpoint)
            .field("webdav_password", &"[REDACTED]")
            .field("github_owner", &self.github_owner)
            .field("github_repo", &self.github_repo)
            .field("github_token", &"[REDACTED]")
            .field("encryption_enabled", &self.encryption_enabled)
            .field("encryption_passphrase", &"[REDACTED]")
            .finish()
    }
}

impl Default for VaultFormState {
    fn default() -> Self {
        Self {
            preset: CloudProviderPreset::GitHubRepo,
            vault_name: "default".to_string(),
            s3_endpoint: "https://<ACCOUNT_ID>.r2.cloudflarestorage.com".to_string(),
            s3_region: "auto".to_string(),
            s3_bucket: String::new(),
            s3_access_key: String::new(),
            s3_secret_key: String::new(),
            s3_root_path: String::new(),
            webdav_endpoint: "https://app.koofr.net/dav/Koofr".to_string(),
            webdav_username: String::new(),
            webdav_password: String::new(),
            webdav_root_path: "meosave-manager".to_string(),
            github_token: String::new(),
            github_owner: String::new(),
            github_repo: "meosave-manager-vault".to_string(),
            github_branch: "main".to_string(),
            encryption_enabled: false,
            encryption_passphrase: String::new(),
            show_secrets: false,
            discovered_vaults: Vec::new(),
            selected_discovered_vault: None,
        }
    }
}

impl VaultFormState {
    pub fn apply_preset_defaults(&mut self, preset: CloudProviderPreset) {
        self.preset = preset;
        match preset {
            CloudProviderPreset::CloudflareR2 => {
                if self.s3_endpoint.is_empty()
                    || self.s3_endpoint.contains("backblazeb2.com")
                    || self.s3_endpoint.contains("127.0.0.1")
                {
                    self.s3_endpoint = "https://<ACCOUNT_ID>.r2.cloudflarestorage.com".to_string();
                }
                self.s3_region = "auto".to_string();
            }
            CloudProviderPreset::BackblazeB2 => {
                if self.s3_endpoint.is_empty() || self.s3_endpoint.contains("cloudflarestorage.com")
                {
                    self.s3_endpoint = "https://s3.us-west-004.backblazeb2.com".to_string();
                }
                if self.s3_region == "auto" || self.s3_region.is_empty() {
                    self.s3_region = "us-west-004".to_string();
                }
            }
            CloudProviderPreset::KoofrWebDav => {
                if self.webdav_endpoint.is_empty() {
                    self.webdav_endpoint = "https://app.koofr.net/dav/Koofr".to_string();
                }
            }
            CloudProviderPreset::GitHubRepo => {
                if self.github_branch.is_empty() {
                    self.github_branch = "main".to_string();
                }
            }
            CloudProviderPreset::CustomS3 => {
                if self.s3_endpoint.contains("cloudflarestorage.com")
                    || self.s3_endpoint.contains("backblazeb2.com")
                {
                    self.s3_endpoint = "http://127.0.0.1:9000".to_string();
                }
                if self.s3_region == "auto" || self.s3_region.is_empty() {
                    self.s3_region = "us-east-1".to_string();
                }
            }
        }
    }

    pub fn load_from_vault_config(&mut self, cfg: &VaultConfig) {
        self.vault_name = cfg.vault_name.clone();
        self.encryption_enabled = cfg.encryption.enabled;
        self.encryption_passphrase = cfg.encryption.passphrase.clone().unwrap_or_default();

        match &cfg.backend {
            CloudBackendConfig::S3 {
                endpoint,
                region,
                bucket,
                access_key,
                secret_key,
                root_path,
            } => {
                self.preset = if endpoint.contains("r2.cloudflarestorage.com") {
                    CloudProviderPreset::CloudflareR2
                } else if endpoint.contains("backblazeb2.com") {
                    CloudProviderPreset::BackblazeB2
                } else {
                    CloudProviderPreset::CustomS3
                };
                self.s3_endpoint = endpoint.clone();
                self.s3_region = region.clone();
                self.s3_bucket = bucket.clone();
                self.s3_access_key = access_key.clone();
                self.s3_secret_key = secret_key.clone();
                self.s3_root_path = root_path.clone().unwrap_or_default();
            }
            CloudBackendConfig::WebDav {
                endpoint,
                username,
                password,
                root_path,
            } => {
                self.preset = CloudProviderPreset::KoofrWebDav;
                self.webdav_endpoint = endpoint.clone();
                self.webdav_username = username.clone();
                self.webdav_password = password.clone();
                self.webdav_root_path = root_path.clone().unwrap_or_default();
            }
            CloudBackendConfig::GitHub {
                token,
                owner,
                repo,
                branch,
            } => {
                self.preset = CloudProviderPreset::GitHubRepo;
                self.github_token = token.clone();
                self.github_owner = owner.clone();
                self.github_repo = repo.clone();
                self.github_branch = branch.clone();
            }
        }
    }

    pub fn to_vault_config(&self) -> Result<VaultConfig, String> {
        let vault_name = self.vault_name.trim();
        if vault_name.is_empty() {
            return Err("Vault name cannot be empty".to_string());
        }

        let backend = match self.preset {
            CloudProviderPreset::CloudflareR2
            | CloudProviderPreset::BackblazeB2
            | CloudProviderPreset::CustomS3 => {
                if self.s3_endpoint.trim().is_empty()
                    || self.s3_bucket.trim().is_empty()
                    || self.s3_access_key.trim().is_empty()
                    || self.s3_secret_key.trim().is_empty()
                {
                    return Err(
                        "Endpoint, Bucket, Access Key, and Secret Key are required for S3"
                            .to_string(),
                    );
                }
                CloudBackendConfig::S3 {
                    endpoint: self.s3_endpoint.trim().to_string(),
                    region: if self.s3_region.trim().is_empty() {
                        "auto".to_string()
                    } else {
                        self.s3_region.trim().to_string()
                    },
                    bucket: self.s3_bucket.trim().to_string(),
                    access_key: self.s3_access_key.trim().to_string(),
                    secret_key: self.s3_secret_key.trim().to_string(),
                    root_path: non_empty_opt(&self.s3_root_path),
                }
            }
            CloudProviderPreset::KoofrWebDav => {
                if self.webdav_endpoint.trim().is_empty()
                    || self.webdav_username.trim().is_empty()
                    || self.webdav_password.trim().is_empty()
                {
                    return Err("WebDAV URL, Username, and App Password are required".to_string());
                }
                CloudBackendConfig::WebDav {
                    endpoint: self.webdav_endpoint.trim().to_string(),
                    username: self.webdav_username.trim().to_string(),
                    password: self.webdav_password.trim().to_string(),
                    root_path: non_empty_opt(&self.webdav_root_path),
                }
            }
            CloudProviderPreset::GitHubRepo => {
                if self.github_token.trim().is_empty()
                    || self.github_owner.trim().is_empty()
                    || self.github_repo.trim().is_empty()
                {
                    return Err(
                        "Personal Access Token, Owner, and Repository are required for GitHub"
                            .to_string(),
                    );
                }
                CloudBackendConfig::GitHub {
                    token: self.github_token.trim().to_string(),
                    owner: self.github_owner.trim().to_string(),
                    repo: self.github_repo.trim().to_string(),
                    branch: if self.github_branch.trim().is_empty() {
                        "main".to_string()
                    } else {
                        self.github_branch.trim().to_string()
                    },
                }
            }
        };

        let passphrase = if self.encryption_enabled {
            let trimmed = self.encryption_passphrase.trim();
            if trimmed.is_empty() {
                return Err(
                    "Enter an encryption passphrase or disable cloud encryption".to_string()
                );
            }
            Some(trimmed.to_string())
        } else {
            None
        };

        Ok(VaultConfig {
            vault_name: vault_name.to_string(),
            backend,
            encryption: EncryptionConfig {
                enabled: self.encryption_enabled,
                passphrase,
            },
        })
    }
}

fn non_empty_opt(s: &str) -> Option<String> {
    let t = s.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

#[derive(Debug, Clone, Default)]
pub struct SteamAutocompleteState {
    pub last_query_sent: String,
    pub pending_query: String,
    pub last_edit_at: Option<Instant>,
    pub searching: bool,
    pub results: Vec<SteamSearchItem>,
    pub selected_appid: Option<u32>,
    pub selected_tiny_image: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AddGameModal {
    pub open: bool,
    pub name: String,
    pub path: String,
    pub max_backups: usize,
    pub ignore_patterns_text: String,
    pub custom_cover_path: Option<PathBuf>,
    pub steam: SteamAutocompleteState,
}

impl AddGameModal {
    pub fn open_with_defaults(settings: &AppSettings) -> Self {
        Self {
            open: true,
            name: String::new(),
            path: String::new(),
            max_backups: settings.default_max_backups,
            ignore_patterns_text: settings.default_ignore_patterns.join(", "),
            custom_cover_path: None,
            steam: SteamAutocompleteState::default(),
        }
    }

    pub fn parsed_ignore_patterns(&self) -> Vec<String> {
        parse_ignore_csv(&self.ignore_patterns_text)
    }
}

#[derive(Debug, Clone, Default)]
pub struct GameDetailPageState {
    pub game_id: String,
    pub sub_tab: GameDetailSubTab,
    pub loading_versions: bool,
    pub versions: Vec<RestoreVersionItem>,
    pub edit_name: String,
    pub edit_max_backups: usize,
    pub edit_ignore_patterns_text: String,
    pub edit_auto_sync: bool,
    pub edit_schedule_hours: Option<u32>,
    pub edit_backup_on_exit: bool,
    pub edit_process_name: String,
    pub custom_cover_path: Option<PathBuf>,
    pub steam: SteamAutocompleteState,
}

impl GameDetailPageState {
    pub fn from_summary(summary: &GameSummary, global_auto_sync: bool) -> Self {
        Self {
            game_id: summary.entry.id.clone(),
            sub_tab: GameDetailSubTab::Backups,
            loading_versions: true,
            versions: Vec::new(),
            edit_name: summary.entry.name.clone(),
            edit_max_backups: summary.entry.max_backups,
            edit_ignore_patterns_text: summary.entry.ignore_patterns.join(", "),
            edit_auto_sync: summary.entry.effective_auto_sync(global_auto_sync),
            edit_schedule_hours: summary.entry.schedule_interval_hours,
            edit_backup_on_exit: summary.entry.backup_on_exit,
            edit_process_name: summary.entry.process_name.clone().unwrap_or_default(),
            custom_cover_path: None,
            steam: SteamAutocompleteState {
                selected_appid: summary.entry.steam_appid,
                last_query_sent: summary.entry.name.clone(),
                ..Default::default()
            },
        }
    }

    pub fn parsed_ignore_patterns(&self) -> Vec<String> {
        parse_ignore_csv(&self.edit_ignore_patterns_text)
    }
}

#[derive(Debug, Clone, Default)]
pub struct RestoreConfirmModal {
    pub open: bool,
    pub game_id: String,
    pub game_name: String,
    pub version: RestoreVersionItem,
    pub passphrase_override: String,
}

#[derive(Debug, Clone, Default)]
pub struct DeleteConfirmModal {
    pub open: bool,
    pub game_id: String,
    pub game_name: String,
    pub delete_backups: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DestructiveAction {
    DisconnectVault,
    ClearSafetySnapshots,
}

#[derive(Debug, Clone, Default)]
pub struct ConfirmActionModal {
    pub action: Option<DestructiveAction>,
}

#[derive(Debug, Clone)]
pub struct SetupTokenUiState {
    pub export_options: TokenExportOptions,
    pub encrypt_token: bool,
    pub export_master_passphrase: String,
    pub generated_token: String,

    pub import_token_input: String,
    pub import_master_passphrase: String,
    pub decoded_payload: Option<PortableSetupPayload>,
    pub decoded_preview: Option<TokenPreview>,
    pub apply_mode: TokenApplyMode,
}

impl Default for SetupTokenUiState {
    fn default() -> Self {
        Self {
            export_options: TokenExportOptions::default(),
            encrypt_token: true,
            export_master_passphrase: String::new(),
            generated_token: String::new(),
            import_token_input: String::new(),
            import_master_passphrase: String::new(),
            decoded_payload: None,
            decoded_preview: None,
            apply_mode: TokenApplyMode::Merge,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct DeviceFlowUiState {
    pub active: bool,
    pub challenge: Option<DeviceCodeChallenge>,
    pub show_token_drawer: bool,
}

#[derive(Debug, Clone)]
pub struct DashboardSnapshot {
    pub games: Vec<GameSummary>,
    pub vault_config: Option<VaultConfig>,
    pub settings: AppSettings,
    pub remote_manifest: Option<VaultManifest>,
    pub schedule_status: Option<ScheduleStatus>,
    pub storage_metrics: StorageMetrics,
    pub github_quota: Option<GitHubQuotaInfo>,
}

pub fn parse_ignore_csv(raw: &str) -> Vec<String> {
    raw.split([',', '\n'])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

pub fn format_display_timestamp(ts: &str) -> String {
    if ts.is_ascii() && ts.len() >= 15 && ts.as_bytes().get(8) == Some(&b'T') {
        format!(
            "{}-{}-{} {}:{}:{} UTC",
            &ts[0..4],
            &ts[4..6],
            &ts[6..8],
            &ts[9..11],
            &ts[11..13],
            &ts[13..15]
        )
    } else {
        ts.to_string()
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;

    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.2} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

pub fn compute_sync_badge(
    summary: &GameSummary,
    remote_manifest: Option<&VaultManifest>,
) -> SyncBadge {
    if !summary.entry.is_linked() {
        return SyncBadge::Unlinked;
    }

    let Some(manifest) = remote_manifest else {
        return SyncBadge::LocalOnly;
    };
    let Some(remote_game) = manifest.games.get(&summary.entry.id) else {
        return SyncBadge::LocalOnly;
    };

    if remote_game.backups.is_empty() {
        return SyncBadge::LocalOnly;
    }

    match (&summary.entry.last_hash, &remote_game.last_hash) {
        (Some(local_h), Some(remote_h)) if local_h == remote_h => SyncBadge::Synced,
        (None, Some(_)) => SyncBadge::Synced,
        _ => SyncBadge::LocalOnly,
    }
}
