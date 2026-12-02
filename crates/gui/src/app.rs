use std::path::PathBuf;
use std::time::{Duration, Instant};

use chrono::Local;
use eframe::egui::{
    self, Align, Color32, CornerRadius, Frame, Layout, Margin, Mesh, Pos2, Rect, RichText, Sense,
    Shape, Stroke, Vec2,
};
use egui_phosphor::regular as icons;
use meosave_manager_core::{
    AppPaths, AppSettings, CloudBackendConfig, GameSummary, GitHubQuotaInfo, Language,
    ProcessMemoryMetrics, StorageMetrics, TokenApplyMode, VaultConfig, VaultManifest, ViewMode,
    metrics, scheduler::ScheduleStatus, setup_token,
};

use crate::cover_cache::CoverCache;
use crate::detail_view;
use crate::guides;
use crate::i18n::T;
use crate::state::{
    ActiveTab, AddGameModal, CloudProviderPreset, DeleteConfirmModal, DeviceFlowUiState,
    GameDetailPageState, LogEntry, PickerPurpose, RestoreConfirmModal, SetupTokenUiState,
    SteamAutocompleteState, SyncBadge, ToastLevel, ToastMessage, VaultFormState,
    compute_sync_badge, format_bytes, parse_ignore_csv,
};
use crate::theme::{
    self, ACCENT, BG_CARD, BG_DEEP, BG_ELEVATED, BG_SIDEBAR, BORDER_HOVER, BORDER_SUBTLE, DANGER,
    INFO, SUCCESS, TEXT_MUTED, TEXT_PRIMARY, WARN,
};
use crate::worker::{BackgroundWorker, WorkerEvent, WorkerRequest};

const SIDEBAR_WIDTH: f32 = 232.0;
const STEAM_DEBOUNCE_MS: u64 = 350;

pub struct SaveManagerApp {
    worker: BackgroundWorker,
    covers_dir: PathBuf,
    cover_cache: CoverCache,
    active_tab: ActiveTab,
    busy_message: Option<String>,

    games: Vec<GameSummary>,
    remote_manifest: Option<VaultManifest>,
    schedule_status: Option<ScheduleStatus>,
    settings: AppSettings,
    settings_ignores_draft: String,
    settings_gh_client_id_draft: String,
    settings_loaded_once: bool,

    connected_vault: Option<VaultConfig>,
    github_quota: Option<GitHubQuotaInfo>,
    device_flow: DeviceFlowUiState,
    vault_form: VaultFormState,
    vault_loaded_once: bool,
    token_ui: SetupTokenUiState,

    storage_metrics: StorageMetrics,
    mem_metrics: Option<ProcessMemoryMetrics>,
    last_rss_poll: Instant,

    sidebar_filter: String,
    library_search: String,
    schedule_hours: u32,

    add_modal: AddGameModal,
    detail_page: Option<GameDetailPageState>,
    restore_confirm: RestoreConfirmModal,
    delete_modal: DeleteConfirmModal,
    log_modal_open: bool,

    toasts: Vec<ToastMessage>,
    logs: Vec<LogEntry>,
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
            log_modal_open: false,
            toasts: Vec::new(),
            logs: Vec::new(),
        }
    }

    fn t(&self) -> T {
        T(self.settings.language)
    }

    fn is_busy(&self) -> bool {
        self.busy_message.is_some()
    }

    fn push_toast(&mut self, level: ToastLevel, text: impl Into<String>) {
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

    fn persist_settings(&self) {
        self.worker.send(WorkerRequest::SaveSettings {
            settings: self.settings.clone(),
        });
    }

    fn open_game_detail(&mut self, game_id: &str) {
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
                    self.settings_ignores_draft =
                        snap.settings.default_ignore_patterns.join(", ");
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

    fn render_sidebar(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        egui::Panel::left("hydra_sidebar")
            .exact_size(SIDEBAR_WIDTH)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(BG_SIDEBAR)
                    .inner_margin(Margin::symmetric(14, 16))
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE)),
            )
            .show(ui, |ui| {
                ui.with_layout(Layout::top_down(Align::LEFT), |ui| {
                    ui.horizontal(|ui| {
                        Frame::new()
                            .fill(ACCENT)
                            .corner_radius(CornerRadius::same(7))
                            .inner_margin(Margin::symmetric(7, 4))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new("MS").size(13.0).strong().color(Color32::WHITE),
                                );
                            });
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new("meosave-manager")
                                    .size(15.5)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.label(
                                RichText::new("Linux Vault & Sync")
                                    .size(10.5)
                                    .color(TEXT_MUTED),
                            );
                        });
                    });

                    ui.add_space(16.0);

                    self.nav_item(ui, ActiveTab::Library, icons::GAME_CONTROLLER, t.nav_library());
                    self.nav_item(
                        ui,
                        ActiveTab::CloudVault,
                        icons::CLOUD_ARROW_UP,
                        t.nav_cloud_vault(),
                    );
                    self.nav_item(ui, ActiveTab::Schedule, icons::CLOCK, t.nav_schedule());
                    self.nav_item(ui, ActiveTab::Guides, icons::BOOK_OPEN_TEXT, t.nav_guides());
                    self.nav_item(ui, ActiveTab::Settings, icons::GEAR, t.nav_settings());

                    ui.add_space(12.0);
                    ui.separator();
                    ui.add_space(8.0);

                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(t.sidebar_my_games())
                                .size(11.0)
                                .strong()
                                .color(TEXT_MUTED),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("{}", self.games.len()))
                                    .size(11.0)
                                    .color(TEXT_MUTED),
                            );
                        });
                    });

                    ui.add_space(4.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.sidebar_filter)
                            .hint_text(t.sidebar_filter_hint())
                            .desired_width(f32::INFINITY),
                    );
                    ui.add_space(6.0);

                    let filter = self.sidebar_filter.trim().to_ascii_lowercase();
                    let games_snapshot = self.games.clone();
                    let covers_dir = self.covers_dir.clone();

                    egui::ScrollArea::vertical()
                        .id_salt("sidebar_games_scroll")
                        .show(ui, |ui| {
                            for g in &games_snapshot {
                                if !filter.is_empty()
                                    && !g.entry.name.to_ascii_lowercase().contains(&filter)
                                    && !g.entry.id.to_ascii_lowercase().contains(&filter)
                                {
                                    continue;
                                }

                                let is_active = matches!(
                                    &self.active_tab,
                                    ActiveTab::GameDetail(id) if id == &g.entry.id
                                );

                                let row_resp = Frame::new()
                                    .fill(if is_active {
                                        BG_ELEVATED
                                    } else {
                                        Color32::TRANSPARENT
                                    })
                                    .corner_radius(CornerRadius::same(6))
                                    .inner_margin(Margin::symmetric(6, 5))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            render_small_thumb(
                                                ui,
                                                g,
                                                &covers_dir,
                                                &mut self.cover_cache,
                                                Vec2::splat(24.0),
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&g.entry.name).size(13.0).color(
                                                        if g.entry.is_linked() {
                                                            TEXT_PRIMARY
                                                        } else {
                                                            WARN
                                                        },
                                                    ),
                                                )
                                                .truncate(),
                                            );
                                        });
                                    })
                                    .response
                                    .interact(Sense::click());

                                if row_resp.hovered() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                if row_resp.clicked() {
                                    self.open_game_detail(&g.entry.id);
                                }
                            }
                        });
                });
            });
    }

    fn nav_item(&mut self, ui: &mut egui::Ui, tab: ActiveTab, icon: &str, label: &str) {
        let selected = self.active_tab == tab;
        let desired = Vec2::new(ui.available_width(), 34.0);
        let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());

        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }

        let bg = if selected {
            BG_ELEVATED
        } else if resp.hovered() {
            Color32::from_rgb(30, 30, 36)
        } else {
            Color32::TRANSPARENT
        };
        if bg != Color32::TRANSPARENT {
            ui.painter().rect_filled(rect, CornerRadius::same(7), bg);
        }
        if selected {
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(7),
                Stroke::new(1.0, BORDER_HOVER),
                egui::StrokeKind::Inside,
            );
            let bar = Rect::from_min_max(
                Pos2::new(rect.left() + 2.0, rect.top() + 7.0),
                Pos2::new(rect.left() + 5.0, rect.bottom() - 7.0),
            );
            ui.painter()
                .rect_filled(bar, CornerRadius::same(2), ACCENT);
        }

        let text_color = if selected || resp.hovered() {
            Color32::WHITE
        } else {
            TEXT_MUTED
        };
        let icon_color = if selected { ACCENT } else { text_color };

        ui.painter().text(
            Pos2::new(rect.left() + 14.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            icon,
            egui::FontId::proportional(16.0),
            icon_color,
        );
        ui.painter().text(
            Pos2::new(rect.left() + 40.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(14.0),
            text_color,
        );

        if resp.clicked() {
            self.active_tab = tab.clone();
            if tab == ActiveTab::Schedule {
                self.worker.send(WorkerRequest::RefreshSchedule);
            } else if tab == ActiveTab::Settings {
                self.mem_metrics = metrics::read_process_memory_metrics();
                self.worker.send(WorkerRequest::RefreshMetrics);
            }
        }
    }

    fn render_top_bar(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        let detail_game = if let ActiveTab::GameDetail(ref gid) = self.active_tab {
            self.games.iter().find(|g| &g.entry.id == gid).cloned()
        } else {
            None
        };

        let page_title = match &self.active_tab {
            ActiveTab::Library => t.nav_library().to_string(),
            ActiveTab::GameDetail(_) => detail_game
                .as_ref()
                .map(|g| g.entry.name.clone())
                .unwrap_or_else(|| t.nav_library().to_string()),
            ActiveTab::CloudVault => t.nav_cloud_vault().to_string(),
            ActiveTab::Schedule => t.nav_schedule().to_string(),
            ActiveTab::Guides => t.nav_guides().to_string(),
            ActiveTab::Settings => t.nav_settings().to_string(),
        };

        egui::Panel::top("hydra_top_bar")
            .frame(
                Frame::new()
                    .fill(BG_DEEP)
                    .inner_margin(Margin::symmetric(20, 12))
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if let Some(ref game) = detail_game {
                        let back_btn = egui::Button::new(
                            RichText::new(format!(
                                "{}  {}",
                                icons::ARROW_LEFT,
                                t.btn_back_to_library()
                            ))
                            .strong()
                            .color(TEXT_PRIMARY),
                        )
                        .fill(BG_ELEVATED)
                        .corner_radius(CornerRadius::same(7));
                        if ui.add(back_btn).clicked() {
                            self.active_tab = ActiveTab::Library;
                        }

                        if let Some(ref msg) = self.busy_message {
                            ui.add_space(12.0);
                            ui.spinner();
                            ui.label(RichText::new(msg).small().color(INFO));
                        }

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let sync_btn = egui::Button::new(
                                RichText::new(format!(
                                    "{}  {}",
                                    icons::CLOUD_ARROW_UP,
                                    t.btn_sync_cloud()
                                ))
                                .strong()
                                .color(Color32::WHITE),
                            )
                            .fill(ACCENT)
                            .corner_radius(CornerRadius::same(7));
                            if ui.add_enabled(!self.is_busy(), sync_btn).clicked() {
                                self.worker.send(WorkerRequest::PushGame {
                                    game_id: game.entry.id.clone(),
                                });
                            }

                            if game.entry.is_linked() {
                                let bkp_btn = egui::Button::new(
                                    RichText::new(format!(
                                        "{}  {}",
                                        icons::FLOPPY_DISK,
                                        t.btn_backup_now()
                                    ))
                                    .strong()
                                    .color(Color32::WHITE),
                                )
                                .fill(SUCCESS)
                                .corner_radius(CornerRadius::same(7));
                                if ui.add_enabled(!self.is_busy(), bkp_btn).clicked() {
                                    self.worker.send(WorkerRequest::BackupGame {
                                        game_id: game.entry.id.clone(),
                                        sync_after: game
                                            .entry
                                            .effective_auto_sync(self.settings.auto_sync_on_manual_backup),
                                    });
                                    self.worker.send(WorkerRequest::LoadRestoreVersions {
                                        game_id: game.entry.id.clone(),
                                    });
                                }
                            }
                        });
                    } else {
                        ui.label(
                            RichText::new(&page_title)
                                .size(20.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );

                        if let Some(ref msg) = self.busy_message {
                            ui.add_space(12.0);
                            ui.spinner();
                            ui.label(RichText::new(msg).small().color(INFO));
                        }

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let sync_btn = egui::Button::new(
                                RichText::new(t.btn_backup_sync_all())
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(ACCENT)
                            .corner_radius(CornerRadius::same(7));
                            if ui.add_enabled(!self.is_busy(), sync_btn).clicked() {
                                self.worker.send(WorkerRequest::BackupAndSyncAll);
                            }

                            let add_btn = egui::Button::new(
                                RichText::new(t.btn_add_game())
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(SUCCESS)
                            .corner_radius(CornerRadius::same(7));
                            if ui.add_enabled(!self.is_busy(), add_btn).clicked() {
                                self.add_modal = AddGameModal::open_with_defaults(&self.settings);
                            }

                            if self.active_tab == ActiveTab::Library {
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.library_search)
                                        .hint_text(t.search_games_hint())
                                        .desired_width(210.0),
                                );
                            }
                        });
                    }
                });
            });
    }

    fn render_bottom_status_bar(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        egui::Panel::bottom("hydra_status_bar")
            .frame(
                Frame::new()
                    .fill(BG_SIDEBAR)
                    .inner_margin(Margin::symmetric(16, 6))
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let log_text = if let Some(last) = self.logs.last() {
                        (
                            format!("[{}] {}", last.time, last.text),
                            toast_color(last.level),
                        )
                    } else {
                        (t.status_ready().to_string(), TEXT_MUTED)
                    };

                    let resp = ui
                        .add(
                            egui::Label::new(
                                RichText::new(log_text.0).small().color(log_text.1),
                            )
                            .sense(Sense::click()),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if resp.clicked() {
                        self.log_modal_open = true;
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                                .small()
                                .color(TEXT_MUTED),
                        );
                        ui.separator();

                        let (timer_label, timer_color) = match &self.schedule_status {
                            Some(st) if st.systemd_active == "active" => (
                                format!(
                                    "Timer: Active {}h",
                                    st.interval_hours.unwrap_or(self.schedule_hours)
                                ),
                                SUCCESS,
                            ),
                            _ => ("Timer: Inactive".to_string(), TEXT_MUTED),
                        };
                        if ui
                            .add(
                                egui::Label::new(
                                    RichText::new(timer_label).small().color(timer_color),
                                )
                                .sense(Sense::click()),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.active_tab = ActiveTab::Schedule;
                            self.worker.send(WorkerRequest::RefreshSchedule);
                        }

                        if let Some(ref quota) = self.github_quota {
                            ui.separator();
                            let ratio = quota.usage_ratio();
                            let q_color = if ratio >= 0.9 {
                                DANGER
                            } else if ratio >= 0.7 {
                                WARN
                            } else {
                                SUCCESS
                            };
                            let q_label = match self.settings.language {
                                Language::Vi => {
                                    format!("GitHub: còn ~{:.0} MB", quota.remaining_mb())
                                }
                                Language::En => {
                                    format!("GitHub: ~{:.0} MB left", quota.remaining_mb())
                                }
                            };
                            if ui
                                .add(
                                    egui::Label::new(
                                        RichText::new(q_label).small().color(q_color),
                                    )
                                    .sense(Sense::click()),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.active_tab = ActiveTab::CloudVault;
                            }
                        }
                    });
                });
            });
    }

    fn render_library(&mut self, ui: &mut egui::Ui) {
        let t = self.t();

        ui.horizontal(|ui| {
            let mut changed_view = false;
            let grid_selected = self.settings.view_mode == ViewMode::Grid;
            let list_selected = self.settings.view_mode == ViewMode::List;

            if ui
                .selectable_label(
                    grid_selected,
                    format!("{}  {}", icons::SQUARES_FOUR, t.view_grid()),
                )
                .clicked()
                && !grid_selected
            {
                self.settings.view_mode = ViewMode::Grid;
                changed_view = true;
            }
            if ui
                .selectable_label(
                    list_selected,
                    format!("{}  {}", icons::LIST_BULLETS, t.view_list()),
                )
                .clicked()
                && !list_selected
            {
                self.settings.view_mode = ViewMode::List;
                changed_view = true;
            }
            if changed_view {
                self.persist_settings();
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled(!self.is_busy(), egui::Button::new(t.btn_refresh()))
                    .clicked()
                {
                    self.worker.send(WorkerRequest::RefreshAll {
                        fetch_cloud_manifest: true,
                    });
                }
            });
        });

        ui.add_space(12.0);

        if self.games.is_empty() {
            theme::card_frame().show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(36.0);
                    ui.label(
                        RichText::new(t.empty_library_title())
                            .size(18.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(6.0);
                    ui.label(RichText::new(t.empty_library_desc()).color(TEXT_MUTED));
                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        if ui.button(t.btn_add_game()).clicked() {
                            self.add_modal = AddGameModal::open_with_defaults(&self.settings);
                        }
                        if ui.button(t.open_cloud_vault()).clicked() {
                            self.active_tab = ActiveTab::CloudVault;
                        }
                    });
                    ui.add_space(36.0);
                });
            });
            return;
        }

        let query = self.library_search.trim().to_ascii_lowercase();
        let filtered: Vec<GameSummary> = self
            .games
            .iter()
            .filter(|g| {
                query.is_empty()
                    || g.entry.name.to_ascii_lowercase().contains(&query)
                    || g.entry.id.to_ascii_lowercase().contains(&query)
            })
            .cloned()
            .collect();

        let manifest_snapshot = self.remote_manifest.clone();
        let covers_dir = self.covers_dir.clone();
        let mut clicked_game_id: Option<String> = None;
        let mut quick_backup_id: Option<String> = None;

        egui::ScrollArea::vertical()
            .id_salt("library_main_scroll")
            .show(ui, |ui| match self.settings.view_mode {
                ViewMode::Grid => {
                    let avail_w = ui.available_width().max(320.0);
                    let spacing = 14.0;
                    let cols = if avail_w >= 860.0 {
                        3
                    } else if avail_w >= 540.0 {
                        2
                    } else {
                        1
                    };
                    let card_w = ((avail_w - spacing * (cols as f32 - 1.0)) / cols as f32).floor();
                    let card_h = (card_w * 9.0 / 16.0).clamp(155.0, 235.0);

                    for chunk in filtered.chunks(cols) {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = spacing;
                            for summary in chunk {
                                let badge =
                                    compute_sync_badge(summary, manifest_snapshot.as_ref());
                                if render_hydra_game_card(
                                    ui,
                                    summary,
                                    badge,
                                    &covers_dir,
                                    &mut self.cover_cache,
                                    Vec2::new(card_w, card_h),
                                    t,
                                ) {
                                    clicked_game_id = Some(summary.entry.id.clone());
                                }
                            }
                        });
                        ui.add_space(spacing);
                    }
                }

                ViewMode::List => {
                    for summary in &filtered {
                        let badge = compute_sync_badge(summary, manifest_snapshot.as_ref());
                        let total_bytes: u64 =
                            summary.local_backups.iter().map(|b| b.size_bytes).sum();
                        let last_backup = summary
                            .entry
                            .last_backup_at
                            .map(|dt| dt.format("%Y-%m-%d %H:%M UTC").to_string())
                            .unwrap_or_else(|| t.never().to_string());

                        let frame_resp = theme::card_frame()
                            .inner_margin(Margin::symmetric(12, 10))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    render_small_thumb(
                                        ui,
                                        summary,
                                        &covers_dir,
                                        &mut self.cover_cache,
                                        Vec2::new(56.0, 32.0),
                                    );
                                    ui.add_space(6.0);
                                    ui.vertical(|ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(&summary.entry.name)
                                                    .size(15.0)
                                                    .strong()
                                                    .color(TEXT_PRIMARY),
                                            );
                                            theme::chip(
                                                ui,
                                                if summary.entry.is_dir {
                                                    t.type_folder()
                                                } else {
                                                    t.type_file()
                                                },
                                                BG_ELEVATED,
                                                TEXT_MUTED,
                                            );
                                            sync_badge_chip(ui, badge, t);
                                        });
                                        ui.label(
                                            RichText::new(format!(
                                                "{last_backup}  •  {}/{} backups  •  {}",
                                                summary.local_backups.len(),
                                                summary.entry.max_backups,
                                                format_bytes(total_bytes)
                                            ))
                                            .small()
                                            .color(TEXT_MUTED),
                                        );
                                    });

                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui.button(t.pick("Chi tiết", "Details")).clicked() {
                                            clicked_game_id = Some(summary.entry.id.clone());
                                        }
                                        if summary.entry.is_linked()
                                            && ui
                                                .add_enabled(
                                                    !self.is_busy(),
                                                    egui::Button::new(t.btn_backup_now()),
                                                )
                                                .clicked()
                                        {
                                            quick_backup_id = Some(summary.entry.id.clone());
                                        }
                                    });
                                });
                            })
                            .response;

                        if frame_resp.interact(Sense::click()).clicked() {
                            clicked_game_id = Some(summary.entry.id.clone());
                        }
                        ui.add_space(8.0);
                    }
                }
            });

        if let Some(id) = clicked_game_id {
            self.open_game_detail(&id);
        }
        if let Some(id) = quick_backup_id {
            let sync_after = self
                .games
                .iter()
                .find(|g| g.entry.id == id)
                .map(|g| g.entry.effective_auto_sync(self.settings.auto_sync_on_manual_backup))
                .unwrap_or(self.settings.auto_sync_on_manual_backup);
            self.worker.send(WorkerRequest::BackupGame {
                game_id: id,
                sync_after,
            });
        }
    }

    fn render_cloud_vault(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        let dev_mode = self.settings.developer_mode;

        egui::ScrollArea::vertical().show(ui, |ui| {
            self.render_github_quick_card(ui);

            if !dev_mode {
                ui.add_space(12.0);
                theme::card_frame().show(ui, |ui| {
                    egui::CollapsingHeader::new(
                        RichText::new(format!("{}  {}", icons::KEY, t.token_section_title()))
                            .size(15.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    )
                    .default_open(self.device_flow.show_token_drawer)
                    .show(ui, |ui| {
                        self.device_flow.show_token_drawer = true;
                        ui.add_space(6.0);
                        self.render_setup_token_inner(ui);
                    });
                });

                ui.add_space(12.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(t.dev_mode_hint_cloud()).small().color(TEXT_MUTED));
                    if ui
                        .small_button(t.pick("Mở Cài đặt", "Open Settings"))
                        .clicked()
                    {
                        self.active_tab = ActiveTab::Settings;
                        self.mem_metrics = metrics::read_process_memory_metrics();
                        self.worker.send(WorkerRequest::RefreshMetrics);
                    }
                });
                return;
            }

            ui.add_space(12.0);
            theme::card_frame().show(ui, |ui| {
                ui.label(
                    RichText::new(t.vault_config_title())
                        .size(17.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.label(RichText::new(t.vault_config_desc()).small().color(TEXT_MUTED));
                ui.add_space(12.0);

                egui::Grid::new("vault_form_grid")
                    .num_columns(2)
                    .spacing([14.0, 8.0])
                    .show(ui, |ui| {
                        ui.label(t.vault_provider());
                        let mut selected_preset = self.vault_form.preset;
                        egui::ComboBox::from_id_salt("cloud_provider_combo")
                            .width(340.0)
                            .selected_text(selected_preset.label())
                            .show_ui(ui, |ui| {
                                for preset in CloudProviderPreset::ALL {
                                    ui.selectable_value(&mut selected_preset, preset, preset.label());
                                }
                            });
                        if selected_preset != self.vault_form.preset {
                            self.vault_form.apply_preset_defaults(selected_preset);
                        }
                        ui.end_row();

                        ui.label(t.vault_name());
                        ui.add(
                            egui::TextEdit::singleline(&mut self.vault_form.vault_name)
                                .desired_width(340.0)
                                .hint_text("main-pc"),
                        );
                        ui.end_row();

                        match self.vault_form.preset {
                            CloudProviderPreset::CloudflareR2
                            | CloudProviderPreset::BackblazeB2
                            | CloudProviderPreset::CustomS3 => {
                                ui.label("S3 Endpoint URL");
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.vault_form.s3_endpoint)
                                        .desired_width(340.0),
                                );
                                ui.end_row();

                                ui.label("Region");
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.vault_form.s3_region)
                                        .desired_width(340.0),
                                );
                                ui.end_row();

                                ui.label("Bucket Name");
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.vault_form.s3_bucket)
                                        .desired_width(340.0),
                                );
                                ui.end_row();

                                ui.label("Access Key ID");
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.vault_form.s3_access_key)
                                        .desired_width(340.0),
                                );
                                ui.end_row();

                                ui.label("Secret Access Key");
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.vault_form.s3_secret_key)
                                        .password(!self.vault_form.show_secrets)
                                        .desired_width(340.0),
                                );
                                ui.end_row();

                                ui.label("Root Prefix");
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.vault_form.s3_root_path)
                                        .desired_width(340.0),
                                );
                                ui.end_row();
                            }

                            CloudProviderPreset::KoofrWebDav => {
                                ui.label("WebDAV Endpoint URL");
                                ui.add(
                                    egui::TextEdit::singleline(
                                        &mut self.vault_form.webdav_endpoint,
                                    )
                                    .desired_width(340.0),
                                );
                                ui.end_row();

                                ui.label("Username / Email");
                                ui.add(
                                    egui::TextEdit::singleline(
                                        &mut self.vault_form.webdav_username,
                                    )
                                    .desired_width(340.0),
                                );
                                ui.end_row();

                                ui.label("App Password");
                                ui.add(
                                    egui::TextEdit::singleline(
                                        &mut self.vault_form.webdav_password,
                                    )
                                    .password(!self.vault_form.show_secrets)
                                    .desired_width(340.0),
                                );
                                ui.end_row();

                                ui.label("Root Path");
                                ui.add(
                                    egui::TextEdit::singleline(
                                        &mut self.vault_form.webdav_root_path,
                                    )
                                    .desired_width(340.0),
                                );
                                ui.end_row();
                            }

                            CloudProviderPreset::GitHubRepo => {
                                ui.label("Fine-Grained PAT");
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.vault_form.github_token)
                                        .password(!self.vault_form.show_secrets)
                                        .desired_width(340.0),
                                );
                                ui.end_row();

                                ui.label("Owner");
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.vault_form.github_owner)
                                        .desired_width(340.0),
                                );
                                ui.end_row();

                                ui.label("Private Repo");
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.vault_form.github_repo)
                                        .desired_width(340.0),
                                );
                                ui.end_row();

                                ui.label("Branch");
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.vault_form.github_branch)
                                        .desired_width(340.0),
                                );
                                ui.end_row();
                            }
                        }

                        ui.label(t.vault_encryption_label());
                        ui.checkbox(
                            &mut self.vault_form.encryption_enabled,
                            t.vault_encryption_check(),
                        );
                        ui.end_row();

                        if self.vault_form.encryption_enabled {
                            ui.label(t.vault_passphrase());
                            ui.add(
                                egui::TextEdit::singleline(
                                    &mut self.vault_form.encryption_passphrase,
                                )
                                .password(!self.vault_form.show_secrets)
                                .desired_width(340.0),
                            );
                            ui.end_row();
                        }

                        ui.label("");
                        ui.checkbox(&mut self.vault_form.show_secrets, t.vault_show_secrets());
                        ui.end_row();
                    });

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let save_btn = egui::Button::new(
                        RichText::new(t.btn_save_config()).strong().color(Color32::WHITE),
                    )
                    .fill(ACCENT);
                    if ui.add_enabled(!self.is_busy(), save_btn).clicked() {
                        match self.vault_form.to_vault_config() {
                            Ok(cfg) => self.worker.send(WorkerRequest::SaveVaultConfig { config: cfg }),
                            Err(msg) => self.push_toast(ToastLevel::Error, msg),
                        }
                    }

                    if ui
                        .add_enabled(!self.is_busy(), egui::Button::new(t.btn_test_connection()))
                        .clicked()
                    {
                        match self.vault_form.to_vault_config() {
                            Ok(cfg) => self
                                .worker
                                .send(WorkerRequest::TestVaultConnection { config: cfg }),
                            Err(msg) => self.push_toast(ToastLevel::Error, msg),
                        }
                    }

                    if ui
                        .add_enabled(!self.is_busy(), egui::Button::new(t.btn_push_now()))
                        .clicked()
                    {
                        self.worker.send(WorkerRequest::PushVault);
                    }
                });
            });

            ui.add_space(12.0);

            theme::card_frame().show(ui, |ui| {
                ui.label(
                    RichText::new(t.vault_migration_title())
                        .size(16.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.label(RichText::new(t.vault_migration_desc()).small().color(TEXT_MUTED));
                ui.add_space(10.0);

                ui.horizontal(|ui| {
                    let discover_btn = egui::Button::new(
                        RichText::new(t.btn_discover_vault())
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(SUCCESS);
                    if ui.add_enabled(!self.is_busy(), discover_btn).clicked() {
                        match self.vault_form.to_vault_config() {
                            Ok(cfg) => {
                                self.worker.send(WorkerRequest::DiscoverVaults { config: cfg })
                            }
                            Err(msg) => self.push_toast(ToastLevel::Error, msg),
                        }
                    }

                    if !self.vault_form.discovered_vaults.is_empty()
                        && let Some(selected) = self.vault_form.selected_discovered_vault.clone()
                    {
                        let pull_btn = egui::Button::new(
                            RichText::new(format!("Pull Vault '{selected}'"))
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(ACCENT);
                        if ui.add_enabled(!self.is_busy(), pull_btn).clicked() {
                            match self.vault_form.to_vault_config() {
                                Ok(cfg) => self.worker.send(WorkerRequest::PullVault {
                                    config: cfg,
                                    vault_name: selected,
                                }),
                                Err(msg) => self.push_toast(ToastLevel::Error, msg),
                            }
                        }
                    }
                });

                if !self.vault_form.discovered_vaults.is_empty() {
                    ui.add_space(8.0);
                    for v in &self.vault_form.discovered_vaults {
                        let is_selected =
                            self.vault_form.selected_discovered_vault.as_deref() == Some(v.as_str());
                        if ui.radio(is_selected, format!("vault/{v}")).clicked() {
                            self.vault_form.selected_discovered_vault = Some(v.clone());
                            self.vault_form.vault_name = v.clone();
                        }
                    }
                }
            });

            ui.add_space(12.0);
            self.render_setup_token_card(ui);
        });
    }

    fn render_github_quick_card(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        let is_busy = self.is_busy();
        let mut copied_code: Option<String> = None;

        let connected_summary = self.connected_vault.as_ref().map(|v| match &v.backend {
            CloudBackendConfig::GitHub { owner, repo, .. } => {
                (true, format!("{owner}/{repo}"))
            }
            CloudBackendConfig::S3 { bucket, .. } => (false, format!("S3: {bucket}")),
            CloudBackendConfig::WebDav { endpoint, .. } => (false, format!("WebDAV: {endpoint}")),
        });

        theme::card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{}  {}", icons::CLOUD_ARROW_UP, t.gh_simple_title()))
                        .size(17.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                if let Some((_, ref label)) = connected_summary {
                    theme::chip(
                        ui,
                        &format!("{} {label}", icons::CHECK),
                        Color32::from_rgb(6, 78, 59),
                        SUCCESS,
                    );
                }
            });
            ui.add_space(4.0);
            ui.label(RichText::new(t.gh_simple_desc()).small().color(TEXT_MUTED));
            ui.add_space(12.0);

            if let Some(ref quota) = self.github_quota {
                let ratio = quota.usage_ratio();
                let bar_color = if ratio >= 0.9 {
                    DANGER
                } else if ratio >= 0.7 {
                    WARN
                } else {
                    SUCCESS
                };
                let used_display = if quota.used_bytes > 0 && quota.used_mb() < 0.1 {
                    format_bytes(quota.used_bytes)
                } else {
                    format!("{:.1} MB", quota.used_mb())
                };
                let quota_text = match self.settings.language {
                    Language::Vi => format!(
                        "Dung lượng GitHub ({}): Đã dùng {} / {:.0} MB — Còn lại ~{:.1} MB",
                        quota.repo_full_name,
                        used_display,
                        quota.limit_mb(),
                        quota.remaining_mb()
                    ),
                    Language::En => format!(
                        "GitHub Storage ({}): {} used / {:.0} MB — ~{:.1} MB remaining",
                        quota.repo_full_name,
                        used_display,
                        quota.limit_mb(),
                        quota.remaining_mb()
                    ),
                };
                ui.label(RichText::new(quota_text).small().strong().color(TEXT_PRIMARY));
                ui.add_space(4.0);
                ui.add(
                    egui::ProgressBar::new(ratio)
                        .desired_height(10.0)
                        .fill(bar_color)
                        .corner_radius(CornerRadius::same(5)),
                );
                ui.add_space(12.0);
            }

            if self.device_flow.active
                && let Some(challenge) = self.device_flow.challenge.clone()
            {
                Frame::new()
                    .fill(BG_ELEVATED)
                    .stroke(Stroke::new(1.5, ACCENT))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(t.gh_enter_code_hint())
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            Frame::new()
                                .fill(Color32::from_rgb(14, 14, 18))
                                .stroke(Stroke::new(1.0, BORDER_HOVER))
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::symmetric(16, 8))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(&challenge.user_code)
                                            .monospace()
                                            .size(22.0)
                                            .strong()
                                            .color(INFO),
                                    );
                                });
                            ui.add_space(8.0);
                            if ui.button(t.btn_copy_code()).clicked() {
                                ui.ctx().copy_text(challenge.user_code.clone());
                                copied_code = Some(challenge.user_code.clone());
                            }
                            let open_btn = egui::Button::new(
                                RichText::new(t.btn_open_github_page())
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(ACCENT);
                            if ui.add(open_btn).clicked() {
                                self.worker.send(WorkerRequest::OpenUrl {
                                    url: challenge.verification_uri.clone(),
                                });
                            }
                            if ui.button(t.btn_cancel()).clicked() {
                                self.worker.send(WorkerRequest::CancelGitHubDeviceFlow);
                            }
                        });
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(
                                RichText::new(t.pick(
                                    "Đang chờ bạn bấm Authorize trên trình duyệt...",
                                    "Waiting for browser authorization...",
                                ))
                                .small()
                                .color(TEXT_MUTED),
                            );
                        });
                    });
            } else {
                ui.horizontal_wrapped(|ui| {
                    if connected_summary.is_none() {
                        let login_btn = egui::Button::new(
                            RichText::new(format!(
                                "{}  {}",
                                icons::SIGN_IN,
                                t.btn_login_github()
                            ))
                            .size(14.5)
                            .strong()
                            .color(Color32::WHITE),
                        )
                        .fill(SUCCESS)
                        .corner_radius(CornerRadius::same(7));
                        if ui.add_enabled(!is_busy, login_btn).clicked() {
                            self.device_flow.active = true;
                            self.worker.send(WorkerRequest::StartGitHubDeviceFlow {
                                client_id_override: self.settings.github_oauth_client_id.clone(),
                                vault_name: self.vault_form.vault_name.clone(),
                            });
                        }
                    } else {
                        let push_btn = egui::Button::new(
                            RichText::new(format!(
                                "{}  {}",
                                icons::CLOUD_ARROW_UP,
                                t.btn_sync_cloud()
                            ))
                            .strong()
                            .color(Color32::WHITE),
                        )
                        .fill(ACCENT);
                        if ui.add_enabled(!is_busy, push_btn).clicked() {
                            self.worker.send(WorkerRequest::PushVault);
                        }

                        let pull_btn = egui::Button::new(
                            RichText::new(format!(
                                "{}  {}",
                                icons::CLOUD_ARROW_DOWN,
                                t.btn_load_from_cloud()
                            ))
                            .strong()
                            .color(Color32::WHITE),
                        )
                        .fill(SUCCESS);
                        if ui.add_enabled(!is_busy, pull_btn).clicked() {
                            self.worker.send(WorkerRequest::QuickPullFromCloud);
                        }

                        if ui
                            .add_enabled(!is_busy, egui::Button::new(t.btn_login_github()))
                            .clicked()
                        {
                            self.device_flow.active = true;
                            self.worker.send(WorkerRequest::StartGitHubDeviceFlow {
                                client_id_override: self.settings.github_oauth_client_id.clone(),
                                vault_name: self.vault_form.vault_name.clone(),
                            });
                        }

                        if ui
                            .add_enabled(
                                !is_busy,
                                egui::Button::new(
                                    RichText::new(t.btn_disconnect_cloud()).color(DANGER),
                                ),
                            )
                            .clicked()
                        {
                            self.worker.send(WorkerRequest::DisconnectVault);
                        }
                    }
                });
            }
        });

        if let Some(code) = copied_code {
            self.push_toast(
                ToastLevel::Info,
                match self.settings.language {
                    Language::Vi => format!("Đã sao chép mã: {code}"),
                    Language::En => format!("Copied code: {code}"),
                },
            );
        }
    }

    fn render_setup_token_card(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        theme::card_frame().show(ui, |ui| {
            ui.label(
                RichText::new(format!("{}  {}", icons::KEY, t.token_section_title()))
                    .size(16.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.label(RichText::new(t.token_section_desc()).small().color(TEXT_MUTED));
            ui.add_space(12.0);
            self.render_setup_token_inner(ui);
        });
    }

    fn render_setup_token_inner(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        let is_busy = self.is_busy();
        let mut toast_msg: Option<(ToastLevel, String)> = None;

        ui.columns(2, |cols| {
                cols[0].vertical(|ui| {
                    ui.label(
                        RichText::new(t.token_export_title())
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(6.0);

                    ui.checkbox(&mut self.token_ui.export_options.include_vault, t.token_opt_vault());
                    ui.add_enabled(
                        self.token_ui.export_options.include_vault,
                        egui::Checkbox::new(
                            &mut self.token_ui.export_options.include_vault_passphrase,
                            t.token_opt_vault_pass(),
                        ),
                    );
                    ui.checkbox(
                        &mut self.token_ui.export_options.include_settings,
                        t.token_opt_settings(),
                    );
                    ui.checkbox(&mut self.token_ui.export_options.include_games, t.token_opt_games());

                    ui.add_space(6.0);
                    ui.checkbox(&mut self.token_ui.encrypt_token, t.token_encrypt_check());

                    if self.token_ui.encrypt_token {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.token_ui.export_master_passphrase)
                                .password(!self.vault_form.show_secrets)
                                .desired_width(f32::INFINITY)
                                .hint_text(t.token_master_pass()),
                        );
                    } else {
                        ui.label(RichText::new(t.token_unencrypted_warn()).small().color(WARN));
                    }

                    ui.add_space(8.0);
                    let gen_btn = egui::Button::new(
                        RichText::new(t.btn_generate_token())
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(ACCENT);
                    if ui.add_enabled(!is_busy, gen_btn).clicked() {
                        let pass = if self.token_ui.encrypt_token {
                            let p = self.token_ui.export_master_passphrase.trim().to_string();
                            if p.is_empty() {
                                toast_msg = Some((
                                    ToastLevel::Error,
                                    t.pick(
                                        "Vui lòng nhập Master Passphrase để mã hóa token",
                                        "Please enter a Master Passphrase to encrypt the token",
                                    )
                                    .to_string(),
                                ));
                                None
                            } else {
                                Some(Some(p))
                            }
                        } else {
                            Some(None)
                        };

                        if let Some(master_passphrase) = pass {
                            self.worker.send(WorkerRequest::ExportSetupToken {
                                options: self.token_ui.export_options.clone(),
                                master_passphrase,
                            });
                        }
                    }

                    if !self.token_ui.generated_token.is_empty() {
                        ui.add_space(8.0);
                        let mut display = self.token_ui.generated_token.clone();
                        ui.add(
                            egui::TextEdit::multiline(&mut display)
                                .font(egui::TextStyle::Monospace)
                                .desired_rows(3)
                                .desired_width(f32::INFINITY)
                                .interactive(false),
                        );
                        ui.horizontal(|ui| {
                            if ui.small_button(t.btn_copy_token()).clicked() {
                                ui.ctx().copy_text(self.token_ui.generated_token.clone());
                                toast_msg = Some((
                                    ToastLevel::Info,
                                    t.pick(
                                        "Đã sao chép Setup Token vào clipboard",
                                        "Copied Setup Token to clipboard",
                                    )
                                    .to_string(),
                                ));
                            }
                            ui.label(
                                RichText::new(format!(
                                    "{} chars",
                                    self.token_ui.generated_token.len()
                                ))
                                .small()
                                .color(TEXT_MUTED),
                            );
                        });
                    }
                });

                cols[1].vertical(|ui| {
                    ui.label(
                        RichText::new(t.token_import_title())
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(6.0);

                    let token_resp = ui.add(
                        egui::TextEdit::multiline(&mut self.token_ui.import_token_input)
                            .font(egui::TextStyle::Monospace)
                            .desired_rows(3)
                            .desired_width(f32::INFINITY)
                            .hint_text("SMCFG1E...."),
                    );
                    if token_resp.changed() {
                        self.token_ui.decoded_payload = None;
                        self.token_ui.decoded_preview = None;
                    }

                    let needs_pass = setup_token::is_token_encrypted(&self.token_ui.import_token_input)
                        .unwrap_or(true);
                    if needs_pass {
                        ui.add_space(4.0);
                        ui.add(
                            egui::TextEdit::singleline(&mut self.token_ui.import_master_passphrase)
                                .password(!self.vault_form.show_secrets)
                                .desired_width(f32::INFINITY)
                                .hint_text(t.token_master_pass()),
                        );
                    }

                    ui.add_space(8.0);
                    let preview_btn = egui::Button::new(
                        RichText::new(t.btn_preview_token())
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(BG_ELEVATED);
                    if ui
                        .add_enabled(
                            !is_busy && !self.token_ui.import_token_input.trim().is_empty(),
                            preview_btn,
                        )
                        .clicked()
                    {
                        let pass = self.token_ui.import_master_passphrase.trim();
                        self.worker.send(WorkerRequest::DecodeSetupToken {
                            token: self.token_ui.import_token_input.clone(),
                            master_passphrase: if pass.is_empty() {
                                None
                            } else {
                                Some(pass.to_string())
                            },
                        });
                    }

                    if let Some(ref preview) = self.token_ui.decoded_preview {
                        ui.add_space(8.0);
                        Frame::new()
                            .fill(BG_ELEVATED)
                            .stroke(Stroke::new(1.0, SUCCESS))
                            .corner_radius(CornerRadius::same(7))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "Token v{} ({})",
                                        preview.version,
                                        if preview.encrypted {
                                            "Encrypted"
                                        } else {
                                            "Plain"
                                        }
                                    ))
                                    .strong()
                                    .color(SUCCESS),
                                );
                                if let Some(ref vs) = preview.vault_summary {
                                    ui.label(
                                        RichText::new(format!(
                                            "• Cloud: {vs}{}",
                                            if preview.has_vault_passphrase {
                                                " + Passphrase"
                                            } else {
                                                ""
                                            }
                                        ))
                                        .small(),
                                    );
                                }
                                if preview.has_settings {
                                    ui.label(RichText::new("• App Settings").small());
                                }
                                if preview.game_count > 0 {
                                    ui.label(
                                        RichText::new(format!(
                                            "• {} game(s): {}",
                                            preview.game_count,
                                            preview.game_names.join(", ")
                                        ))
                                        .small(),
                                    );
                                }

                                ui.add_space(6.0);
                                ui.radio_value(
                                    &mut self.token_ui.apply_mode,
                                    TokenApplyMode::Merge,
                                    t.token_mode_merge(),
                                );
                                ui.radio_value(
                                    &mut self.token_ui.apply_mode,
                                    TokenApplyMode::Overwrite,
                                    t.token_mode_overwrite(),
                                );
                            });

                        ui.add_space(8.0);
                        let apply_btn = egui::Button::new(
                            RichText::new(t.btn_apply_token())
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(SUCCESS);
                        if ui.add_enabled(!is_busy, apply_btn).clicked()
                            && let Some(payload) = self.token_ui.decoded_payload.clone()
                        {
                            self.worker.send(WorkerRequest::ApplySetupToken {
                                payload: Box::new(payload),
                                mode: self.token_ui.apply_mode,
                            });
                        }
                    }
                });
            });

        if let Some((lvl, msg)) = toast_msg {
            self.push_toast(lvl, msg);
        }
    }

    fn render_schedule(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        let dev_mode = self.settings.developer_mode;

        theme::card_frame().show(ui, |ui| {
            ui.label(
                RichText::new(if dev_mode {
                    t.schedule_title()
                } else {
                    t.nav_schedule()
                })
                .size(17.0)
                .strong()
                .color(TEXT_PRIMARY),
            );
            ui.label(
                RichText::new(if dev_mode {
                    t.schedule_desc()
                } else {
                    t.schedule_simple_desc()
                })
                .small()
                .color(TEXT_MUTED),
            );
            ui.add_space(14.0);

            if let Some(ref st) = self.schedule_status {
                let is_active = st.systemd_active == "active";
                ui.horizontal(|ui| {
                    ui.label(RichText::new(t.schedule_status_label()).strong());
                    theme::chip(
                        ui,
                        if is_active {
                            t.pick("ĐANG BẬT", "ACTIVE")
                        } else {
                            t.pick("ĐANG TẮT", "INACTIVE")
                        },
                        if is_active {
                            Color32::from_rgb(6, 78, 59)
                        } else {
                            BG_ELEVATED
                        },
                        if is_active { SUCCESS } else { TEXT_MUTED },
                    );
                    if dev_mode {
                        ui.label(
                            RichText::new(format!(
                                "enabled: {} | active: {} | interval: {}",
                                st.systemd_enabled,
                                st.systemd_active,
                                st.interval_hours
                                    .map(|h| format!("{h}h"))
                                    .unwrap_or_else(|| "-".to_string())
                            ))
                            .small()
                            .color(TEXT_MUTED),
                        );
                    } else if is_active
                        && let Some(h) = st.interval_hours
                    {
                        let interval_text = match self.settings.language {
                            Language::Vi => format!("Mỗi {h} giờ"),
                            Language::En => format!("Every {h}h"),
                        };
                        ui.label(RichText::new(interval_text).small().color(TEXT_MUTED));
                    }
                });

                if dev_mode {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!("Service: {}", st.service_path.display()))
                            .monospace()
                            .small()
                            .color(TEXT_MUTED),
                    );
                    ui.label(
                        RichText::new(format!("Timer:   {}", st.timer_path.display()))
                            .monospace()
                            .small()
                            .color(TEXT_MUTED),
                    );
                }
            }

            ui.add_space(14.0);
            ui.label(RichText::new(t.schedule_interval_label()).strong());
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                for preset in [1u32, 2, 6, 12] {
                    let selected = self.schedule_hours == preset;
                    let btn = egui::Button::new(format!("{preset}h")).fill(if selected {
                        ACCENT
                    } else {
                        BG_ELEVATED
                    });
                    if ui.add(btn).clicked() {
                        self.schedule_hours = preset;
                    }
                }
                if dev_mode {
                    ui.add_space(8.0);
                    ui.label(t.schedule_custom());
                    ui.add(
                        egui::DragValue::new(&mut self.schedule_hours)
                            .range(1..=168)
                            .suffix("h"),
                    );
                }
            });

            ui.add_space(14.0);
            ui.horizontal(|ui| {
                let enable_text = match self.settings.language {
                    Language::Vi => format!("Bật tự động (Mỗi {} giờ)", self.schedule_hours),
                    Language::En => format!("Enable Auto-Backup (Every {}h)", self.schedule_hours),
                };
                let enable_btn = egui::Button::new(
                    RichText::new(enable_text).strong().color(Color32::WHITE),
                )
                .fill(SUCCESS);
                if ui.add_enabled(!self.is_busy(), enable_btn).clicked() {
                    self.worker.send(WorkerRequest::SetSchedule {
                        hours: self.schedule_hours,
                    });
                }

                let disable_btn =
                    egui::Button::new(RichText::new(t.btn_disable_timer()).color(DANGER));
                if ui.add_enabled(!self.is_busy(), disable_btn).clicked() {
                    self.worker.send(WorkerRequest::DisableSchedule);
                }

                if dev_mode
                    && ui
                        .add_enabled(!self.is_busy(), egui::Button::new(t.btn_refresh()))
                        .clicked()
                {
                    self.worker.send(WorkerRequest::RefreshSchedule);
                }
            });
        });

        let custom_scheduled: Vec<(String, String, Option<u32>, bool)> = self
            .games
            .iter()
            .filter(|g| g.entry.schedule_interval_hours.is_some() || g.entry.backup_on_exit)
            .map(|g| {
                (
                    g.entry.id.clone(),
                    g.entry.name.clone(),
                    g.entry.schedule_interval_hours,
                    g.entry.backup_on_exit,
                )
            })
            .collect();

        ui.add_space(12.0);
        let mut open_gid: Option<String> = None;
        theme::card_frame().show(ui, |ui| {
            ui.label(
                RichText::new(t.pick("Lịch riêng từng game", "Per-Game Schedules"))
                    .size(15.5)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            if custom_scheduled.is_empty() {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(t.pick(
                        "Tất cả game đang dùng chung lịch ở trên. Bạn có thể đặt lịch riêng hoặc bật backup khi tắt game trong Cài đặt của từng game.",
                        "All games currently follow the global schedule above. You can set a custom schedule or Backup on Exit inside each game's Settings.",
                    ))
                    .small()
                    .color(TEXT_MUTED),
                );
            } else {
                ui.add_space(6.0);
                for (gid, gname, hours_opt, on_exit) in custom_scheduled {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&gname).strong().color(TEXT_PRIMARY));
                        if let Some(hours) = hours_opt {
                            let label = if hours == 0 {
                                t.pick("Đã tắt lịch", "Schedule off").to_string()
                            } else {
                                match self.settings.language {
                                    Language::Vi => format!("Mỗi {hours} giờ"),
                                    Language::En => format!("Every {hours}h"),
                                }
                            };
                            theme::chip(
                                ui,
                                &label,
                                if hours == 0 {
                                    BG_ELEVATED
                                } else {
                                    Color32::from_rgb(12, 74, 110)
                                },
                                if hours == 0 { TEXT_MUTED } else { INFO },
                            );
                        }
                        if on_exit {
                            theme::chip(
                                ui,
                                t.pick("Khi tắt game", "On Exit"),
                                Color32::from_rgb(6, 78, 59),
                                SUCCESS,
                            );
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button(t.pick("Chỉnh sửa", "Edit")).clicked() {
                                open_gid = Some(gid);
                            }
                        });
                    });
                    ui.add_space(4.0);
                }
            }
        });

        if let Some(gid) = open_gid {
            self.open_game_detail(&gid);
            if let Some(ref mut page) = self.detail_page {
                page.sub_tab = crate::state::GameDetailSubTab::Settings;
            }
        }
    }

    fn render_settings(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        let mut changed = false;
        let mut just_enabled_dev = false;
        let dev_mode = self.settings.developer_mode;

        egui::ScrollArea::vertical().show(ui, |ui| {
            theme::card_frame().show(ui, |ui| {
                ui.label(
                    RichText::new(t.settings_title())
                        .size(17.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(10.0);

                egui::Grid::new("settings_grid")
                    .num_columns(2)
                    .spacing([18.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(t.settings_language());
                        ui.horizontal(|ui| {
                            if ui
                                .selectable_label(
                                    self.settings.language == Language::Vi,
                                    "Tiếng Việt (VI)",
                                )
                                .clicked()
                                && self.settings.language != Language::Vi
                            {
                                self.settings.language = Language::Vi;
                                changed = true;
                            }
                            if ui
                                .selectable_label(
                                    self.settings.language == Language::En,
                                    "English (EN)",
                                )
                                .clicked()
                                && self.settings.language != Language::En
                            {
                                self.settings.language = Language::En;
                                changed = true;
                            }
                        });
                        ui.end_row();

                        ui.label(t.settings_view_mode());
                        ui.horizontal(|ui| {
                            if ui
                                .selectable_label(
                                    self.settings.view_mode == ViewMode::Grid,
                                    t.view_grid(),
                                )
                                .clicked()
                                && self.settings.view_mode != ViewMode::Grid
                            {
                                self.settings.view_mode = ViewMode::Grid;
                                changed = true;
                            }
                            if ui
                                .selectable_label(
                                    self.settings.view_mode == ViewMode::List,
                                    t.view_list(),
                                )
                                .clicked()
                                && self.settings.view_mode != ViewMode::List
                            {
                                self.settings.view_mode = ViewMode::List;
                                changed = true;
                            }
                        });
                        ui.end_row();

                        ui.label("");
                        if ui
                            .checkbox(
                                &mut self.settings.auto_sync_on_manual_backup,
                                t.settings_auto_sync(),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        ui.end_row();

                        ui.label("");
                        if ui
                            .checkbox(
                                &mut self.settings.auto_fetch_steam_covers,
                                t.settings_auto_covers(),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        ui.end_row();

                        if dev_mode {
                            ui.label(t.settings_default_max_backups());
                            let old_max = self.settings.default_max_backups;
                            ui.add(
                                egui::DragValue::new(&mut self.settings.default_max_backups)
                                    .range(1..=50),
                            );
                            if self.settings.default_max_backups != old_max {
                                changed = true;
                            }
                            ui.end_row();

                            ui.label(t.settings_default_ignores());
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut self.settings_ignores_draft)
                                    .desired_width(300.0)
                                    .hint_text("*.log, *.tmp"),
                            );
                            if resp.lost_focus() {
                                self.settings.default_ignore_patterns =
                                    parse_ignore_csv(&self.settings_ignores_draft);
                                changed = true;
                            }
                            ui.end_row();

                            ui.label(t.settings_gh_client_id());
                            let gh_resp = ui.add(
                                egui::TextEdit::singleline(&mut self.settings_gh_client_id_draft)
                                    .desired_width(300.0)
                                    .hint_text("Ov23li... (GitHub OAuth App)"),
                            );
                            if gh_resp.lost_focus() {
                                let trimmed = self.settings_gh_client_id_draft.trim();
                                self.settings.github_oauth_client_id = if trimmed.is_empty() {
                                    None
                                } else {
                                    Some(trimmed.to_string())
                                };
                                changed = true;
                            }
                            ui.end_row();
                        }
                    });

                ui.add_space(12.0);
                ui.separator();
                ui.add_space(10.0);

                ui.vertical(|ui| {
                    if ui
                        .checkbox(
                            &mut self.settings.developer_mode,
                            RichText::new(t.settings_dev_mode_label())
                                .strong()
                                .color(TEXT_PRIMARY),
                        )
                        .changed()
                    {
                        changed = true;
                        if self.settings.developer_mode {
                            just_enabled_dev = true;
                        }
                    }
                    ui.label(
                        RichText::new(t.settings_dev_mode_desc())
                            .small()
                            .color(TEXT_MUTED),
                    );
                });
            });

            if changed {
                self.persist_settings();
            }
            if just_enabled_dev {
                self.mem_metrics = metrics::read_process_memory_metrics();
                self.worker.send(WorkerRequest::RefreshMetrics);
            }

            ui.add_space(12.0);

            if !self.settings.developer_mode {
                let m = &self.storage_metrics;
                theme::card_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(t.metrics_backups_label())
                                    .size(15.0)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "{}  •  {} games",
                                    format_bytes(m.backups_bytes),
                                    m.total_games
                                ))
                                .small()
                                .color(TEXT_MUTED),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button(t.btn_open_data_folder()).clicked() {
                                self.worker.send(WorkerRequest::OpenDataFolder);
                            }
                        });
                    });
                });
                return;
            }

            theme::card_frame().show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(t.metrics_title())
                            .size(17.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button(t.btn_refresh()).clicked() {
                            self.mem_metrics = metrics::read_process_memory_metrics();
                            self.worker.send(WorkerRequest::RefreshMetrics);
                        }
                    });
                });
                ui.add_space(12.0);

                let (ram_primary, ram_subtitle) = match self.mem_metrics {
                    Some(mm) => {
                        let actual = mm.private_bytes.or(mm.pss_bytes).unwrap_or(mm.rss_bytes);
                        let pss_str = mm
                            .pss_bytes
                            .map(format_bytes)
                            .unwrap_or_else(|| "-".to_string());
                        (
                            format_bytes(actual),
                            format!(
                                "PSS: {pss_str} | {}: {}",
                                t.metrics_rss_note(),
                                format_bytes(mm.rss_bytes)
                            ),
                        )
                    }
                    None => ("N/A".to_string(), "/proc/self/smaps_rollup".to_string()),
                };
                let m = &self.storage_metrics;

                ui.columns(4, |cols| {
                    metric_tile(
                        &mut cols[0],
                        t.metrics_ram_label(),
                        &ram_primary,
                        &ram_subtitle,
                        SUCCESS,
                    );
                    metric_tile(
                        &mut cols[1],
                        t.metrics_backups_label(),
                        &format_bytes(m.backups_bytes),
                        &format!("{} games • {} files", m.total_games, m.total_backup_files),
                        ACCENT,
                    );
                    metric_tile(
                        &mut cols[2],
                        t.metrics_snapshots_label(),
                        &format_bytes(m.safety_snapshots_bytes),
                        &format!("{} snapshot(s)", m.safety_snapshot_files),
                        INFO,
                    );
                    metric_tile(
                        &mut cols[3],
                        t.metrics_covers_label(),
                        &format_bytes(m.covers_bytes),
                        &format!("{} image(s)", m.cover_files),
                        WARN,
                    );
                });

                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    if ui.button(t.btn_open_data_folder()).clicked() {
                        self.worker.send(WorkerRequest::OpenDataFolder);
                    }
                    if ui
                        .add_enabled(!self.is_busy(), egui::Button::new(t.btn_clear_covers()))
                        .clicked()
                    {
                        self.worker.send(WorkerRequest::ClearCoverCache);
                    }
                    if ui
                        .add_enabled(!self.is_busy(), egui::Button::new(t.btn_clear_snapshots()))
                        .clicked()
                    {
                        self.worker.send(WorkerRequest::ClearSafetySnapshots);
                    }
                });
            });
        });
    }

    fn render_modals(&mut self, ctx: &egui::Context) {
        self.render_add_game_modal(ctx);
        self.render_restore_confirm_modal(ctx);
        self.render_delete_modal(ctx);
        self.render_log_modal(ctx);
    }

    fn render_add_game_modal(&mut self, ctx: &egui::Context) {
        if !self.add_modal.open {
            return;
        }
        let t = self.t();
        let mut open = self.add_modal.open;
        let mut submit = false;
        let mut close_clicked = false;

        egui::Window::new(t.modal_add_game_title())
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_min_width(480.0);
                egui::Grid::new("add_game_grid")
                    .num_columns(2)
                    .spacing([12.0, 8.0])
                    .show(ui, |ui| {
                        ui.label(t.label_game_name());
                        ui.vertical(|ui| {
                            let name_resp = ui.add(
                                egui::TextEdit::singleline(&mut self.add_modal.name)
                                    .desired_width(330.0)
                                    .hint_text(t.hint_steam_search()),
                            );
                            if name_resp.changed() {
                                self.add_modal.steam.pending_query = self.add_modal.name.clone();
                                self.add_modal.steam.last_edit_at = Some(Instant::now());
                                self.add_modal.steam.selected_appid = None;
                                self.add_modal.steam.selected_tiny_image = None;
                            }

                            render_steam_dropdown(
                                ui,
                                &mut self.add_modal.name,
                                &mut self.add_modal.steam,
                                t,
                            );
                        });
                        ui.end_row();

                        ui.label(t.label_save_path());
                        ui.vertical(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.add_modal.path)
                                    .desired_width(330.0)
                                    .hint_text("/home/.../save_folder"),
                            );
                            ui.horizontal(|ui| {
                                if ui.button(t.btn_pick_folder()).clicked() {
                                    self.worker.send(WorkerRequest::PickPath {
                                        purpose: PickerPurpose::AddGame,
                                        pick_dir: true,
                                        image_only: false,
                                    });
                                }
                                if ui.button(t.btn_pick_file()).clicked() {
                                    self.worker.send(WorkerRequest::PickPath {
                                        purpose: PickerPurpose::AddGame,
                                        pick_dir: false,
                                        image_only: false,
                                    });
                                }
                            });
                        });
                        ui.end_row();

                        ui.label(t.label_cover_image());
                        ui.horizontal(|ui| {
                            if ui.button(t.btn_browse_image()).clicked() {
                                self.worker.send(WorkerRequest::PickPath {
                                    purpose: PickerPurpose::AddGameCover,
                                    pick_dir: false,
                                    image_only: true,
                                });
                            }
                            if let Some(ref p) = self.add_modal.custom_cover_path {
                                ui.label(
                                    RichText::new(
                                        p.file_name()
                                            .map(|n| n.to_string_lossy().to_string())
                                            .unwrap_or_default(),
                                    )
                                    .small()
                                    .color(SUCCESS),
                                );
                            } else if let Some(appid) = self.add_modal.steam.selected_appid {
                                ui.label(
                                    RichText::new(format!("Steam AppID: {appid}"))
                                        .small()
                                        .color(INFO),
                                );
                            }
                        });
                        ui.end_row();

                        if self.settings.developer_mode {
                            ui.label(t.label_max_backups());
                            ui.add(
                                egui::DragValue::new(&mut self.add_modal.max_backups).range(1..=50),
                            );
                            ui.end_row();

                            ui.label(t.label_ignore_patterns());
                            ui.add(
                                egui::TextEdit::singleline(
                                    &mut self.add_modal.ignore_patterns_text,
                                )
                                .desired_width(330.0)
                                .hint_text("*.log, *.tmp"),
                            );
                            ui.end_row();
                        }
                    });

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let add_btn = egui::Button::new(
                        RichText::new(t.btn_add_game()).strong().color(Color32::WHITE),
                    )
                    .fill(SUCCESS);
                    if ui.add_enabled(!self.is_busy(), add_btn).clicked() {
                        submit = true;
                    }
                    if ui.button(t.btn_cancel()).clicked() {
                        close_clicked = true;
                    }
                });
            });

        if close_clicked {
            open = false;
        }
        if submit {
            let name = self.add_modal.name.trim().to_string();
            let path_str = self.add_modal.path.trim().to_string();
            if name.is_empty() || path_str.is_empty() {
                self.push_toast(
                    ToastLevel::Error,
                    t.pick(
                        "Vui lòng nhập đầy đủ tên game và đường dẫn save",
                        "Please enter both game name and save path",
                    ),
                );
            } else {
                let patterns = self.add_modal.parsed_ignore_patterns();
                self.worker.send(WorkerRequest::AddGame {
                    name,
                    path: PathBuf::from(path_str),
                    ignore_patterns: patterns,
                    max_backups: self.add_modal.max_backups,
                    steam_appid: self.add_modal.steam.selected_appid,
                    tiny_image_fallback: self.add_modal.steam.selected_tiny_image.clone(),
                    custom_cover_path: self.add_modal.custom_cover_path.clone(),
                    auto_fetch_cover: self.settings.auto_fetch_steam_covers,
                });
                open = false;
            }
        }
        self.add_modal.open = open;
    }

    fn render_restore_confirm_modal(&mut self, ctx: &egui::Context) {
        if !self.restore_confirm.open {
            return;
        }
        let t = self.t();
        let mut open = self.restore_confirm.open;
        let mut confirmed = false;
        let mut close_clicked = false;

        egui::Window::new(t.confirm_restore_title())
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_min_width(400.0);
                ui.label(
                    RichText::new(format!(
                        "{} — {}",
                        self.restore_confirm.game_name, self.restore_confirm.version.display_time
                    ))
                    .strong()
                    .color(TEXT_PRIMARY),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(t.detail_safe_restore_note())
                        .small()
                        .color(INFO),
                );

                if self.restore_confirm.version.encrypted {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label(t.detail_passphrase_override());
                        ui.add(
                            egui::TextEdit::singleline(
                                &mut self.restore_confirm.passphrase_override,
                            )
                            .password(true)
                            .desired_width(200.0),
                        );
                    });
                }

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let btn = egui::Button::new(
                        RichText::new(t.btn_confirm_restore())
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(SUCCESS);
                    if ui.add_enabled(!self.is_busy(), btn).clicked() {
                        confirmed = true;
                    }
                    if ui.button(t.btn_cancel()).clicked() {
                        close_clicked = true;
                    }
                });
            });

        if close_clicked {
            open = false;
        }
        if confirmed {
            let pass = self.restore_confirm.passphrase_override.trim();
            self.worker.send(WorkerRequest::RestoreGame {
                game_id: self.restore_confirm.game_id.clone(),
                version: Some(self.restore_confirm.version.timestamp.clone()),
                passphrase: if pass.is_empty() {
                    None
                } else {
                    Some(pass.to_string())
                },
            });
            open = false;
        }
        self.restore_confirm.open = open;
    }

    fn render_delete_modal(&mut self, ctx: &egui::Context) {
        if !self.delete_modal.open {
            return;
        }
        let t = self.t();
        let mut open = self.delete_modal.open;
        let mut confirmed = false;
        let mut close_clicked = false;

        egui::Window::new(t.modal_delete_title())
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.label(format!(
                    "{} '{}'?",
                    t.pick("Xóa game", "Remove game"),
                    self.delete_modal.game_name
                ));
                ui.add_space(6.0);
                ui.checkbox(
                    &mut self.delete_modal.delete_backups,
                    t.modal_delete_confirm_check(),
                );
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let del_btn = egui::Button::new(
                        RichText::new(t.btn_confirm_delete())
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(DANGER);
                    if ui.add_enabled(!self.is_busy(), del_btn).clicked() {
                        confirmed = true;
                    }
                    if ui.button(t.btn_cancel()).clicked() {
                        close_clicked = true;
                    }
                });
            });

        if close_clicked {
            open = false;
        }
        if confirmed {
            let gid = self.delete_modal.game_id.clone();
            if matches!(&self.active_tab, ActiveTab::GameDetail(id) if id == &gid) {
                self.active_tab = ActiveTab::Library;
                self.detail_page = None;
            }
            self.worker.send(WorkerRequest::RemoveGame {
                game_id: gid,
                delete_backups: self.delete_modal.delete_backups,
            });
            open = false;
        }
        self.delete_modal.open = open;
    }

    fn render_log_modal(&mut self, ctx: &egui::Context) {
        if !self.log_modal_open {
            return;
        }
        let t = self.t();
        let mut open = self.log_modal_open;
        let mut clear = false;

        egui::Window::new(t.log_popup_title())
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([620.0, 340.0])
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .stick_to_bottom(true)
                    .max_height(260.0)
                    .show(ui, |ui| {
                        for entry in &self.logs {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(&entry.time)
                                        .monospace()
                                        .small()
                                        .color(TEXT_MUTED),
                                );
                                ui.label(
                                    RichText::new(&entry.text)
                                        .small()
                                        .color(toast_color(entry.level)),
                                );
                            });
                        }
                    });
                ui.add_space(8.0);
                if ui.button(t.btn_clear_logs()).clicked() {
                    clear = true;
                }
            });

        if clear {
            self.logs.clear();
        }
        self.log_modal_open = open;
    }

    fn render_toasts(&self, ctx: &egui::Context) {
        if self.toasts.is_empty() {
            return;
        }

        egui::Area::new(egui::Id::unique("toast_overlay"))
            .anchor(egui::Align2::RIGHT_BOTTOM, Vec2::new(-16.0, -40.0))
            .order(egui::Order::Foreground)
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
                    if let Some(summary) = self.games.iter().find(|g| g.entry.id == gid).cloned() {
                        let auto_sync_default = self.settings.auto_sync_on_manual_backup;
                        let page = self
                            .detail_page
                            .get_or_insert_with(|| {
                                GameDetailPageState::from_summary(&summary, auto_sync_default)
                            });
                        if page.game_id != gid {
                            *page = GameDetailPageState::from_summary(&summary, auto_sync_default);
                        }
                        let acts = detail_view::render_game_detail_page(
                            ui,
                            &summary,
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

/// Render a 16:9 Hydra-style Game Card with Steam Header Capsule, dark bottom gradient scrim,
/// status badge, and clean metadata overlay.
fn render_hydra_game_card(
    ui: &mut egui::Ui,
    summary: &GameSummary,
    badge: SyncBadge,
    covers_dir: &std::path::Path,
    cover_cache: &mut CoverCache,
    size: Vec2,
    t: T,
) -> bool {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    paint_cover_or_gradient(ui, rect, summary, covers_dir, cover_cache);
    paint_bottom_scrim(ui.painter(), rect);

    let border_color = if response.hovered() {
        ACCENT
    } else {
        BORDER_SUBTLE
    };
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(if response.hovered() { 1.5 } else { 1.0 }, border_color),
        egui::StrokeKind::Inside,
    );

    let (badge_text, badge_bg, badge_fg) = badge_style(badge, t);
    let badge_galley = ui.painter().layout_no_wrap(
        badge_text.to_string(),
        egui::FontId::proportional(11.0),
        badge_fg,
    );
    let badge_pad = Vec2::new(8.0, 3.0);
    let badge_size = badge_galley.size() + badge_pad * 2.0;
    let badge_rect = Rect::from_min_size(
        Pos2::new(rect.right() - badge_size.x - 10.0, rect.top() + 10.0),
        badge_size,
    );
    ui.painter()
        .rect_filled(badge_rect, CornerRadius::same(5), badge_bg);
    ui.painter().galley(
        badge_rect.min + badge_pad,
        badge_galley,
        badge_fg,
    );

    let total_bytes: u64 = summary.local_backups.iter().map(|b| b.size_bytes).sum();
    let last_backup = summary
        .entry
        .last_backup_at
        .map(|dt| dt.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| t.never().to_string());

    let subtitle = format!(
        "{last_backup}  •  {} ({}/{})",
        format_bytes(total_bytes),
        summary.local_backups.len(),
        summary.entry.max_backups
    );

    let max_text_w = (rect.width() - 24.0).max(80.0);
    let title_galley = ui.painter().layout(
        summary.entry.name.clone(),
        egui::FontId::proportional(15.5),
        Color32::WHITE,
        max_text_w,
    );
    let sub_galley = ui.painter().layout(
        subtitle,
        egui::FontId::proportional(11.5),
        Color32::from_rgb(203, 213, 225),
        max_text_w,
    );

    let sub_pos = Pos2::new(rect.left() + 12.0, rect.bottom() - sub_galley.size().y - 10.0);
    let title_pos = Pos2::new(
        rect.left() + 12.0,
        sub_pos.y - title_galley.size().y - 3.0,
    );

    ui.painter().galley(title_pos, title_galley, Color32::WHITE);
    ui.painter()
        .galley(sub_pos, sub_galley, Color32::from_rgb(203, 213, 225));

    response.clicked()
}

fn paint_cover_or_gradient(
    ui: &mut egui::Ui,
    rect: Rect,
    summary: &GameSummary,
    covers_dir: &std::path::Path,
    cover_cache: &mut CoverCache,
) {
    if let Some(tex_id) = cover_cache.banner_texture_id(ui.ctx(), summary, covers_dir) {
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        let mut mesh = Mesh::with_texture(tex_id);
        mesh.add_rect_with_uv(rect, uv, Color32::WHITE);
        ui.painter().add(Shape::mesh(mesh));
        return;
    }

    let (top_col, bot_col) = theme::placeholder_gradient(&summary.entry.id);
    ui.painter()
        .rect_filled(rect, CornerRadius::same(10), bot_col);
    let mut mesh = Mesh::default();
    let idx = mesh.vertices.len() as u32;
    mesh.colored_vertex(rect.left_top(), top_col);
    mesh.colored_vertex(rect.right_top(), top_col);
    mesh.colored_vertex(rect.right_bottom(), bot_col);
    mesh.colored_vertex(rect.left_bottom(), bot_col);
    mesh.add_triangle(idx, idx + 1, idx + 2);
    mesh.add_triangle(idx, idx + 2, idx + 3);
    ui.painter().add(Shape::mesh(mesh));

    let monogram: String = summary
        .entry
        .name
        .split_whitespace()
        .filter_map(|w| w.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase();
    ui.painter().text(
        Pos2::new(rect.center().x, rect.top() + rect.height() * 0.38),
        egui::Align2::CENTER_CENTER,
        monogram,
        egui::FontId::proportional(34.0),
        Color32::from_rgba_unmultiplied(255, 255, 255, 42),
    );
}

fn paint_bottom_scrim(painter: &egui::Painter, rect: Rect) {
    // Two-stop dark gradient over the lower 75% of the card: transparent -> rgba(12,12,14,0.68) -> rgba(12,12,14,0.94)
    let scrim_top = rect.top() + rect.height() * 0.25;
    let scrim_mid = rect.top() + rect.height() * 0.62;
    let transparent = Color32::from_rgba_unmultiplied(12, 12, 14, 0);
    let mid_dark = Color32::from_rgba_unmultiplied(12, 12, 14, 175);
    let deep_dark = Color32::from_rgba_unmultiplied(12, 12, 14, 240);

    let mut mesh = Mesh::default();
    let i = mesh.vertices.len() as u32;
    mesh.colored_vertex(Pos2::new(rect.left(), scrim_top), transparent);
    mesh.colored_vertex(Pos2::new(rect.right(), scrim_top), transparent);
    mesh.colored_vertex(Pos2::new(rect.right(), scrim_mid), mid_dark);
    mesh.colored_vertex(Pos2::new(rect.left(), scrim_mid), mid_dark);
    mesh.colored_vertex(Pos2::new(rect.right(), rect.bottom()), deep_dark);
    mesh.colored_vertex(Pos2::new(rect.left(), rect.bottom()), deep_dark);

    mesh.add_triangle(i, i + 1, i + 2);
    mesh.add_triangle(i, i + 2, i + 3);
    mesh.add_triangle(i + 3, i + 2, i + 4);
    mesh.add_triangle(i + 3, i + 4, i + 5);
    painter.add(Shape::mesh(mesh));
}

fn render_small_thumb(
    ui: &mut egui::Ui,
    summary: &GameSummary,
    covers_dir: &std::path::Path,
    cover_cache: &mut CoverCache,
    size: Vec2,
) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    if let Some(tex_id) = cover_cache.thumb_texture_id(ui.ctx(), summary, covers_dir) {
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        let mut mesh = Mesh::with_texture(tex_id);
        mesh.add_rect_with_uv(rect, uv, Color32::WHITE);
        ui.painter().add(Shape::mesh(mesh));
    } else {
        let (col, _) = theme::placeholder_gradient(&summary.entry.id);
        ui.painter().rect_filled(rect, CornerRadius::same(4), col);
        let initial = summary
            .entry
            .name
            .chars()
            .next()
            .unwrap_or('G')
            .to_uppercase()
            .to_string();
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            initial,
            egui::FontId::proportional(11.0),
            Color32::WHITE,
        );
    }
}

fn render_steam_dropdown(
    ui: &mut egui::Ui,
    name_field: &mut String,
    steam: &mut SteamAutocompleteState,
    t: T,
) {
    if steam.searching {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new("Steam...").small().color(TEXT_MUTED));
        });
        return;
    }
    if steam.results.is_empty() {
        return;
    }

    Frame::new()
        .fill(Color32::from_rgb(20, 20, 25))
        .stroke(Stroke::new(1.0, BORDER_HOVER))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::same(6))
        .show(ui, |ui| {
            ui.label(RichText::new(t.steam_suggestions()).small().color(TEXT_MUTED));
            let mut chosen: Option<(String, u32, Option<String>)> = None;
            egui::ScrollArea::vertical().max_height(130.0).show(ui, |ui| {
                for item in &steam.results {
                    let label = format!("{}  (AppID: {})", item.name, item.appid);
                    if ui.selectable_label(false, label).clicked() {
                        chosen = Some((item.name.clone(), item.appid, item.tiny_image.clone()));
                    }
                }
            });
            if let Some((name, appid, tiny)) = chosen {
                *name_field = name.clone();
                steam.last_query_sent = name;
                steam.selected_appid = Some(appid);
                steam.selected_tiny_image = tiny;
                steam.results.clear();
            }
        });
}

fn metric_tile(ui: &mut egui::Ui, title: &str, value: &str, subtitle: &str, accent: Color32) {
    Frame::new()
        .fill(BG_ELEVATED)
        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).small().color(TEXT_MUTED));
            ui.add_space(4.0);
            ui.label(RichText::new(value).size(20.0).strong().color(accent));
            ui.add_space(2.0);
            ui.label(RichText::new(subtitle).small().color(TEXT_MUTED));
        });
}

fn badge_style(badge: SyncBadge, t: T) -> (&'static str, Color32, Color32) {
    match badge {
        SyncBadge::Synced => (
            t.badge_synced(),
            Color32::from_rgba_unmultiplied(6, 78, 59, 230),
            SUCCESS,
        ),
        SyncBadge::LocalOnly => (
            t.badge_local_only(),
            Color32::from_rgba_unmultiplied(12, 74, 110, 230),
            INFO,
        ),
        SyncBadge::Unlinked => (
            t.badge_unlinked(),
            Color32::from_rgba_unmultiplied(120, 53, 15, 235),
            WARN,
        ),
    }
}

fn sync_badge_chip(ui: &mut egui::Ui, badge: SyncBadge, t: T) {
    let (label, bg, fg) = badge_style(badge, t);
    theme::chip(ui, label, bg, fg);
}

fn toast_color(level: ToastLevel) -> Color32 {
    match level {
        ToastLevel::Success => SUCCESS,
        ToastLevel::Info => INFO,
        ToastLevel::Error => DANGER,
    }
}
