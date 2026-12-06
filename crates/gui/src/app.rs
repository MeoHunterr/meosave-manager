use std::path::PathBuf;
use std::time::{Duration, Instant};

use chrono::Local;
use eframe::egui::{self, CornerRadius, Frame, Margin, RichText, Stroke, Vec2};
use meosave_manager_core::{
    AppPaths, AppSettings, GameSummary, GitHubQuotaInfo, Language, ProcessMemoryMetrics,
    StorageMetrics, VaultConfig, VaultManifest, metrics, scheduler::ScheduleStatus,
};

use crate::cover_cache::CoverCache;
use crate::detail_view;
use crate::guides;
use crate::i18n::T;
use crate::state::{
    ActiveTab, AddGameModal, ConfirmActionModal, DeleteConfirmModal, DeviceFlowUiState,
    GameDetailPageState, LogEntry, PickerPurpose, RestoreConfirmModal, SetupTokenUiState,
    SteamAutocompleteState, ToastLevel, ToastMessage, VaultFormState,
};
use crate::theme::{self, BG_CARD, BG_DEEP, TEXT_PRIMARY};
use crate::views::toast_color;
use crate::worker::{BackgroundWorker, WorkerEvent, WorkerRequest};

pub(crate) const SIDEBAR_WIDTH: f32 = 232.0;
const STEAM_DEBOUNCE_MS: u64 = 350;

pub struct SaveManagerApp {
    pub(crate) worker: BackgroundWorker,
    pub(crate) covers_dir: PathBuf,
    pub(crate) cover_cache: CoverCache,
    pub(crate) active_tab: ActiveTab,
    pub(crate) busy_message: Option<String>,

    pub(crate) games: Vec<GameSummary>,
    pub(crate) remote_manifest: Option<VaultManifest>,
    pub(crate) schedule_status: Option<ScheduleStatus>,
    pub(crate) settings: AppSettings,
    pub(crate) settings_ignores_draft: String,
    pub(crate) settings_gh_client_id_draft: String,
    settings_loaded_once: bool,

    pub(crate) connected_vault: Option<VaultConfig>,
    pub(crate) github_quota: Option<GitHubQuotaInfo>,
    pub(crate) device_flow: DeviceFlowUiState,
    pub(crate) vault_form: VaultFormState,
    vault_loaded_once: bool,
    pub(crate) token_ui: SetupTokenUiState,

    pub(crate) storage_metrics: StorageMetrics,
    pub(crate) mem_metrics: Option<ProcessMemoryMetrics>,
    last_rss_poll: Instant,

    pub(crate) sidebar_filter: String,
    pub(crate) library_search: String,
    pub(crate) schedule_hours: u32,

    pub(crate) add_modal: AddGameModal,
    pub(crate) detail_page: Option<GameDetailPageState>,
    pub(crate) restore_confirm: RestoreConfirmModal,
    pub(crate) delete_modal: DeleteConfirmModal,
    pub(crate) confirm_action: ConfirmActionModal,
    pub(crate) log_modal_open: bool,

    toasts: Vec<ToastMessage>,
    pub(crate) logs: Vec<LogEntry>,
}

impl SaveManagerApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::setup_fonts_and_theme(&cc.egui_ctx);

        let covers_dir = AppPaths::from_env()
            .map(|p| p.covers_dir())
            .unwrap_or_else(|_| PathBuf::from(".covers"));

        let worker = BackgroundWorker::spawn(cc.egui_ctx.clone());
        worker.send(WorkerRequest::RefreshAll {
            fetch_cloud_manifest: true,
        });

        let default_settings = AppSettings::default();
        let default_ignores = default_settings.default_ignore_patterns.join(", ");

        Self {
            worker,
            covers_dir,
            cover_cache: CoverCache::default(),
            active_tab: ActiveTab::Library,
            busy_message: Some("Loading...".to_string()),
            games: Vec::new(),
            remote_manifest: None,
            schedule_status: None,
            settings: default_settings,
            settings_ignores_draft: default_ignores,
            settings_gh_client_id_draft: String::new(),
            settings_loaded_once: false,
            connected_vault: None,
            github_quota: None,
            device_flow: DeviceFlowUiState::default(),
            vault_form: VaultFormState::default(),
            vault_loaded_once: false,
            token_ui: SetupTokenUiState::default(),
            storage_metrics: StorageMetrics::default(),
            mem_metrics: metrics::read_process_memory_metrics(),
            last_rss_poll: Instant::now(),
            sidebar_filter: String::new(),
            library_search: String::new(),
            schedule_hours: 2,
            add_modal: AddGameModal {
                open: false,
                name: String::new(),
                path: String::new(),
                max_backups: 5,
                ignore_patterns_text: "*.log, *.tmp".to_string(),
                custom_cover_path: None,
                steam: SteamAutocompleteState::default(),
            },
            detail_page: None,
            restore_confirm: RestoreConfirmModal::default(),
            delete_modal: DeleteConfirmModal::default(),
            confirm_action: ConfirmActionModal::default(),
            log_modal_open: false,
            toasts: Vec::new(),
            logs: Vec::new(),
        }
    }

    pub(crate) fn t(&self) -> T {
        T(self.settings.language)
    }

    pub(crate) fn is_busy(&self) -> bool {
        self.busy_message.is_some()
    }

    pub(crate) fn push_toast(&mut self, level: ToastLevel, text: impl Into<String>) {
        let text = text.into();
        let now = Local::now().format("%H:%M:%S").to_string();
        self.logs.push(LogEntry {
            time: now,
            level,
            text: text.clone(),
        });
        if self.logs.len() > 100 {
            let excess = self.logs.len() - 100;
            self.logs.drain(..excess);
        }
        self.toasts.push(ToastMessage {
            level,
            text,
            created_at: Instant::now(),
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    pub(crate) fn persist_settings(&self) {
        self.worker.send(WorkerRequest::SaveSettings {
            settings: self.settings.clone(),
        });
    }

    pub(crate) fn open_game_detail(&mut self, game_id: &str) {
        if let Some(summary) = self.games.iter().find(|g| g.entry.id == game_id) {
            self.detail_page = Some(GameDetailPageState::from_summary(
                summary,
                self.settings.auto_sync_on_manual_backup,
            ));
            self.active_tab = ActiveTab::GameDetail(game_id.to_string());
            self.worker.send(WorkerRequest::LoadRestoreVersions {
                game_id: game_id.to_string(),
            });
        }
    }

    fn poll_worker(&mut self, ctx: &egui::Context) {
        for evt in self.worker.poll_events() {
            match evt {
                WorkerEvent::Busy(msg) => {
                    self.busy_message = msg;
                }
                WorkerEvent::SnapshotLoaded(snap) => {
                    let snap = *snap;
                    self.games = snap.games;
                    self.storage_metrics = snap.storage_metrics;
                    self.connected_vault = snap.vault_config.clone();
                    if snap.vault_config.is_none() {
                        self.github_quota = None;
                        self.remote_manifest = None;
                    } else if snap.github_quota.is_some() {
                        self.github_quota = snap.github_quota;
                    }
                    if snap.remote_manifest.is_some() {
                        self.remote_manifest = snap.remote_manifest;
                    }
                    if let Some(sched) = snap.schedule_status {
                        if let Some(h) = sched.interval_hours {
                            self.schedule_hours = h;
                        }
                        self.schedule_status = Some(sched);
                    }
                    if !self.settings_loaded_once {
                        self.settings_ignores_draft =
                            snap.settings.default_ignore_patterns.join(", ");
                        self.settings_gh_client_id_draft = snap
                            .settings
                            .github_oauth_client_id
                            .clone()
                            .unwrap_or_default();
                        self.settings = snap.settings;
                        self.settings_loaded_once = true;
                    }
                    if let Some(vcfg) = snap.vault_config
                        && !self.vault_loaded_once
                    {
                        self.vault_form.load_from_vault_config(&vcfg);
                        self.vault_loaded_once = true;
                    }
                }
                WorkerEvent::PathPicked { purpose, path } => {
                    if let Some(p) = path {
                        match purpose {
                            PickerPurpose::AddGame => {
                                if self.add_modal.name.trim().is_empty()
                                    && let Some(stem) = p.file_stem()
                                {
                                    self.add_modal.name = stem.to_string_lossy().to_string();
                                }
                                self.add_modal.path = p.display().to_string();
                            }
                            PickerPurpose::AddGameCover => {
                                self.add_modal.custom_cover_path = Some(p);
                            }
                            PickerPurpose::EditGameCover => {
                                if let Some(ref mut page) = self.detail_page {
                                    page.custom_cover_path = Some(p);
                                }
                            }
                            PickerPurpose::LinkExistingGame { game_id } => {
                                self.worker.send(WorkerRequest::LinkGame {
                                    game_id,
                                    new_path: p,
                                });
                            }
                        }
                    }
                }
                WorkerEvent::SteamSearchResults {
                    for_edit,
                    query,
                    items,
                } => {
                    if for_edit {
                        if let Some(ref mut page) = self.detail_page
                            && page.steam.last_query_sent == query
                        {
                            page.steam.searching = false;
                            page.steam.results = items;
                        }
                    } else {
                        let target = &mut self.add_modal.steam;
                        if target.last_query_sent == query {
                            target.searching = false;
                            target.results = items;
                        }
                    }
                }
                WorkerEvent::CoverUpdated { game_id } => {
                    self.cover_cache.invalidate(&game_id);
                }
                WorkerEvent::CoverCacheCleared => {
                    self.cover_cache.clear();
                }
                WorkerEvent::RestoreVersionsLoaded { game_id, versions } => {
                    if let Some(ref mut page) = self.detail_page
                        && page.game_id == game_id
                    {
                        page.loading_versions = false;
                        page.versions = versions;
                    }
                }
                WorkerEvent::VaultsDiscovered(vaults) => {
                    self.vault_form.selected_discovered_vault = vaults.first().cloned();
                    self.vault_form.discovered_vaults = vaults;
                }
                WorkerEvent::ScheduleLoaded(status) => {
                    if let Some(h) = status.interval_hours {
                        self.schedule_hours = h;
                    }
                    self.schedule_status = Some(status);
                }
                WorkerEvent::MetricsLoaded(m) => {
                    self.storage_metrics = m;
                }
                WorkerEvent::SetupTokenGenerated(token) => {
                    self.token_ui.generated_token = token;
                }
                WorkerEvent::SetupTokenDecoded { payload, preview } => {
                    self.token_ui.decoded_payload = Some(*payload);
                    self.token_ui.decoded_preview = Some(preview);
                }
                WorkerEvent::SetupTokenApplied(snap) => {
                    let snap = *snap;
                    self.games = snap.games;
                    self.storage_metrics = snap.storage_metrics;
                    self.remote_manifest = snap.remote_manifest;
                    self.connected_vault = snap.vault_config.clone();
                    self.github_quota = snap.github_quota;
                    self.settings_ignores_draft = snap.settings.default_ignore_patterns.join(", ");
                    self.settings_gh_client_id_draft = snap
                        .settings
                        .github_oauth_client_id
                        .clone()
                        .unwrap_or_default();
                    self.settings = snap.settings;
                    if let Some(vcfg) = snap.vault_config {
                        self.vault_form.load_from_vault_config(&vcfg);
                        self.vault_loaded_once = true;
                    }
                    self.token_ui.decoded_payload = None;
                    self.token_ui.decoded_preview = None;
                    self.token_ui.import_token_input.clear();
                    self.token_ui.import_master_passphrase.clear();
                }
                WorkerEvent::GitHubDeviceChallenge(challenge) => {
                    ctx.copy_text(challenge.user_code.clone());
                    self.device_flow.active = true;
                    self.device_flow.challenge = Some(challenge);
                }
                WorkerEvent::GitHubDeviceFlowFinished => {
                    self.device_flow.active = false;
                    self.device_flow.challenge = None;
                }
                WorkerEvent::GitHubQuotaLoaded(quota) => {
                    self.github_quota = quota;
                }
                WorkerEvent::Toast { level, message } => {
                    self.push_toast(level, message);
                }
            }
        }

        self.tick_steam_debounce(ctx, false);
        self.tick_steam_debounce(ctx, true);

        if self.active_tab == ActiveTab::Settings && self.settings.developer_mode {
            if self.last_rss_poll.elapsed() >= Duration::from_secs(3) {
                self.mem_metrics = metrics::read_process_memory_metrics();
                self.last_rss_poll = Instant::now();
            }
            ctx.request_repaint_after(Duration::from_secs(3));
        }

        let now = Instant::now();
        self.toasts
            .retain(|t| now.duration_since(t.created_at) < Duration::from_millis(5500));
    }

    fn tick_steam_debounce(&mut self, ctx: &egui::Context, for_edit: bool) {
        let steam = if for_edit {
            let ActiveTab::GameDetail(_) = self.active_tab else {
                return;
            };
            let Some(ref mut page) = self.detail_page else {
                return;
            };
            &mut page.steam
        } else {
            if !self.add_modal.open {
                return;
            }
            &mut self.add_modal.steam
        };
        let Some(edited_at) = steam.last_edit_at else {
            return;
        };
        let elapsed = edited_at.elapsed();
        let threshold = Duration::from_millis(STEAM_DEBOUNCE_MS);
        if elapsed < threshold {
            ctx.request_repaint_after(threshold - elapsed);
            return;
        }
        steam.last_edit_at = None;
        let query = steam.pending_query.trim().to_string();
        if query.len() < 2 {
            steam.results.clear();
            steam.searching = false;
            return;
        }
        if query == steam.last_query_sent {
            return;
        }
        steam.last_query_sent = query.clone();
        steam.searching = true;
        self.worker
            .send(WorkerRequest::SearchSteam { for_edit, query });
    }

    fn render_toasts(&self, ctx: &egui::Context) {
        if self.toasts.is_empty() {
            return;
        }

        egui::Area::new(egui::Id::unique("toast_overlay"))
            .anchor(egui::Align2::RIGHT_BOTTOM, Vec2::new(-16.0, -40.0))
            .order(egui::Order::Tooltip)
            .show(ctx, |ui| {
                ui.set_max_width(420.0);
                for toast in &self.toasts {
                    let accent = toast_color(toast.level);
                    Frame::new()
                        .fill(BG_CARD)
                        .stroke(Stroke::new(1.5, accent))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.label(RichText::new(&toast.text).color(TEXT_PRIMARY));
                        });
                    ui.add_space(6.0);
                }
            });

        ctx.request_repaint_after(Duration::from_millis(500));
    }
}

impl eframe::App for SaveManagerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll_worker(ui.ctx());

        self.render_sidebar(ui);
        self.render_bottom_status_bar(ui);
        self.render_top_bar(ui);

        let mut copied_toast: Option<String> = None;
        let mut detail_actions: Option<detail_view::DetailViewActions> = None;
        let mut detail_missing = false;
        let mut enable_dev_mode = false;

        egui::CentralPanel::default()
            .frame(Frame::new().fill(BG_DEEP).inner_margin(Margin::same(20)))
            .show(ui, |ui| match self.active_tab.clone() {
                ActiveTab::Library => self.render_library(ui),
                ActiveTab::GameDetail(gid) => {
                    let is_busy = self.is_busy();
                    if let Some(summary) = self.games.iter().find(|g| g.entry.id == gid) {
                        let auto_sync_default = self.settings.auto_sync_on_manual_backup;
                        let page = self.detail_page.get_or_insert_with(|| {
                            GameDetailPageState::from_summary(summary, auto_sync_default)
                        });
                        if page.game_id != gid {
                            *page = GameDetailPageState::from_summary(summary, auto_sync_default);
                        }
                        let acts = detail_view::render_game_detail_page(
                            ui,
                            summary,
                            page,
                            self.remote_manifest.as_ref(),
                            &self.covers_dir,
                            &mut self.cover_cache,
                            is_busy,
                            self.settings.auto_fetch_steam_covers,
                            self.settings.developer_mode,
                            self.settings.language,
                        );
                        detail_actions = Some(acts);
                    } else {
                        detail_missing = true;
                    }
                }
                ActiveTab::CloudVault => self.render_cloud_vault(ui),
                ActiveTab::Schedule => self.render_schedule(ui),
                ActiveTab::Guides => guides::render_guides(
                    ui,
                    self.settings.language,
                    self.settings.developer_mode,
                    &mut copied_toast,
                    &mut enable_dev_mode,
                ),
                ActiveTab::Settings => self.render_settings(ui),
            });

        if enable_dev_mode {
            self.settings.developer_mode = true;
            self.persist_settings();
            self.mem_metrics = metrics::read_process_memory_metrics();
            self.worker.send(WorkerRequest::RefreshMetrics);
        }

        if detail_missing {
            self.active_tab = ActiveTab::Library;
            self.detail_page = None;
        }
        if let Some(acts) = detail_actions {
            for req in acts.requests {
                self.worker.send(req);
            }
            if let Some(rm) = acts.open_restore_confirm {
                self.restore_confirm = rm;
            }
            if let Some(dm) = acts.open_delete_confirm {
                self.delete_modal = dm;
            }
            if let Some(c) = acts.copied_toast {
                copied_toast = Some(c);
            }
            if let Some(err) = acts.error_toast {
                self.push_toast(ToastLevel::Error, err);
            }
        }

        if let Some(copied) = copied_toast {
            let msg = match self.settings.language {
                Language::Vi => format!("Đã sao chép: {copied}"),
                Language::En => format!("Copied: {copied}"),
            };
            self.push_toast(ToastLevel::Info, msg);
        }

        self.render_modals(ui.ctx());
        self.render_toasts(ui.ctx());
    }
}
