use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use eframe::egui;
use meosave_manager_core::{
    AppSettings, BackupOutcome, CloudBackendConfig, DeviceCodeChallenge, GitHubQuotaInfo,
    GitHubStorage, PortableSetupPayload, SaveManager, SteamSearchItem, StorageMetrics,
    TokenApplyMode, TokenExportOptions, TokenPreview, VaultConfig, build_storage, github_auth,
    metrics, process_watch, scheduler, setup_token, steam, vault,
};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tokio::task::AbortHandle;

use crate::state::{
    DashboardSnapshot, PickerPurpose, RestoreVersionItem, ToastLevel, format_bytes,
    format_display_timestamp,
};

#[derive(Debug)]
pub enum WorkerRequest {
    RefreshAll {
        fetch_cloud_manifest: bool,
    },
    PickPath {
        purpose: PickerPurpose,
        pick_dir: bool,
        image_only: bool,
    },
    SearchSteam {
        for_edit: bool,
        query: String,
    },
    AddGame {
        name: String,
        path: PathBuf,
        ignore_patterns: Vec<String>,
        max_backups: usize,
        steam_appid: Option<u32>,
        tiny_image_fallback: Option<String>,
        custom_cover_path: Option<PathBuf>,
        auto_fetch_cover: bool,
    },
    UpdateGame {
        game_id: String,
        new_name: String,
        ignore_patterns: Vec<String>,
        max_backups: usize,
        auto_sync: Option<bool>,
        schedule_interval_hours: Option<u32>,
        backup_on_exit: bool,
        process_name: Option<String>,
        steam_appid: Option<u32>,
        tiny_image_fallback: Option<String>,
        custom_cover_path: Option<PathBuf>,
        fetch_steam_cover: bool,
    },
    RemoveGame {
        game_id: String,
        delete_backups: bool,
    },
    LinkGame {
        game_id: String,
        new_path: PathBuf,
    },
    BackupGame {
        game_id: String,
        sync_after: bool,
    },
    BackupAndSyncAll,
    LoadRestoreVersions {
        game_id: String,
    },
    RestoreGame {
        game_id: String,
        version: Option<String>,
        passphrase: Option<String>,
    },
    SaveVaultConfig {
        config: VaultConfig,
    },
    TestVaultConnection {
        config: VaultConfig,
    },
    DiscoverVaults {
        config: VaultConfig,
    },
    PullVault {
        config: VaultConfig,
        vault_name: String,
    },
    PushVault,
    PushGame {
        game_id: String,
    },
    SetSchedule {
        hours: u32,
    },
    DisableSchedule,
    RefreshSchedule,
    SaveSettings {
        settings: AppSettings,
    },
    RefreshMetrics,
    OpenDataFolder,
    OpenFolder {
        path: PathBuf,
    },
    ClearCoverCache,
    ClearSafetySnapshots,
    ExportSetupToken {
        options: TokenExportOptions,
        master_passphrase: Option<String>,
    },
    DecodeSetupToken {
        token: String,
        master_passphrase: Option<String>,
    },
    ApplySetupToken {
        payload: Box<PortableSetupPayload>,
        mode: TokenApplyMode,
    },
    StartGitHubDeviceFlow {
        client_id_override: Option<String>,
        vault_name: String,
    },
    CancelGitHubDeviceFlow,
    QuickPullFromCloud,
    DisconnectVault,
    OpenUrl {
        url: String,
    },
}

#[derive(Debug)]
pub enum WorkerEvent {
    Busy(Option<String>),
    SnapshotLoaded(Box<DashboardSnapshot>),
    PathPicked {
        purpose: PickerPurpose,
        path: Option<PathBuf>,
    },
    SteamSearchResults {
        for_edit: bool,
        query: String,
        items: Vec<SteamSearchItem>,
    },
    CoverUpdated {
        game_id: String,
    },
    CoverCacheCleared,
    RestoreVersionsLoaded {
        game_id: String,
        versions: Vec<RestoreVersionItem>,
    },
    VaultsDiscovered(Vec<String>),
    ScheduleLoaded(scheduler::ScheduleStatus),
    MetricsLoaded(StorageMetrics),
    SetupTokenGenerated(String),
    SetupTokenDecoded {
        payload: Box<PortableSetupPayload>,
        preview: TokenPreview,
    },
    SetupTokenApplied(Box<DashboardSnapshot>),
    GitHubDeviceChallenge(DeviceCodeChallenge),
    GitHubDeviceFlowFinished,
    GitHubQuotaLoaded(Option<GitHubQuotaInfo>),
    Toast {
        level: ToastLevel,
        message: String,
    },
}

pub struct BackgroundWorker {
    req_tx: UnboundedSender<WorkerRequest>,
    evt_rx: Receiver<WorkerEvent>,
}

impl BackgroundWorker {
    pub fn spawn(ctx: egui::Context) -> Self {
        let (req_tx, mut req_rx) = unbounded_channel::<WorkerRequest>();
        let (evt_tx, evt_rx) = mpsc::channel::<WorkerEvent>();

        std::thread::Builder::new()
            .name("meosave-manager-worker".to_string())
            .spawn(move || {
                // Single-threaded Tokio runtime with small blocking pool to keep GUI RAM footprint low.
                let rt = tokio::runtime::Builder::new_current_thread()
                    .max_blocking_threads(4)
                    .enable_all()
                    .build()
                    .expect("failed creating tokio runtime for GUI worker");

                rt.block_on(async move {
                    let mut device_flow_abort: Option<AbortHandle> = None;
                    let mut prev_running: HashSet<String> = HashSet::new();
                    let mut watch_tick = tokio::time::interval(Duration::from_secs(5));
                    watch_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

                    loop {
                        tokio::select! {
                            maybe_req = req_rx.recv() => {
                                let Some(req) = maybe_req else { break };
                                handle_request(req, &evt_tx, &ctx, &mut device_flow_abort).await;
                            }
                            _ = watch_tick.tick() => {
                                poll_game_exits(&mut prev_running, &evt_tx, &ctx).await;
                            }
                        }
                    }
                });
            })
            .expect("failed spawning meosave-manager worker thread");

        Self { req_tx, evt_rx }
    }

    pub fn send(&self, req: WorkerRequest) {
        let _ = self.req_tx.send(req);
    }

    pub fn poll_events(&self) -> Vec<WorkerEvent> {
        let mut out = Vec::new();
        while let Ok(evt) = self.evt_rx.try_recv() {
            out.push(evt);
        }
        out
    }
}

fn emit(tx: &Sender<WorkerEvent>, ctx: &egui::Context, evt: WorkerEvent) {
    let _ = tx.send(evt);
    ctx.request_repaint();
}

fn emit_toast(
    tx: &Sender<WorkerEvent>,
    ctx: &egui::Context,
    level: ToastLevel,
    msg: impl Into<String>,
) {
    emit(
        tx,
        ctx,
        WorkerEvent::Toast {
            level,
            message: msg.into(),
        },
    );
}

/// Spawn `xdg-open` asynchronously and reap the child process so zero zombie processes accumulate.
fn spawn_xdg_open(target: String, tx: &Sender<WorkerEvent>, ctx: &egui::Context) {
    let tx_bg = tx.clone();
    let ctx_bg = ctx.clone();
    tokio::spawn(async move {
        match tokio::process::Command::new("xdg-open")
            .arg(&target)
            .spawn()
        {
            Ok(mut child) => {
                let _ = child.wait().await;
            }
            Err(e) => emit_toast(
                &tx_bg,
                &ctx_bg,
                ToastLevel::Error,
                format!("Could not open '{target}': {e}"),
            ),
        }
    });
}

fn open_external_url(url: &str, tx: &Sender<WorkerEvent>, ctx: &egui::Context) {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") {
        emit_toast(
            tx,
            ctx,
            ToastLevel::Error,
            format!("Blocked non-HTTPS external URL: {trimmed}"),
        );
        return;
    }
    spawn_xdg_open(trimmed.to_string(), tx, ctx);
}

async fn load_snapshot(
    fetch_cloud_manifest: bool,
) -> meosave_manager_core::Result<DashboardSnapshot> {
    let (games, cfg, sched, storage_metrics) = tokio::task::spawn_blocking(|| {
        let mgr = SaveManager::from_env()?;
        let games = mgr.list_games()?;
        let cfg = mgr.load_config()?;
        let sched = scheduler::schedule_status(mgr.paths()).ok();
        let storage_metrics = metrics::compute_storage_metrics(mgr.paths()).unwrap_or_default();
        Ok::<_, meosave_manager_core::SaveManagerError>((games, cfg, sched, storage_metrics))
    })
    .await
    .map_err(|e| {
        meosave_manager_core::SaveManagerError::Config(format!("Worker join error: {e}"))
    })??;

    let (remote_manifest, github_quota) = if fetch_cloud_manifest {
        if let Some(ref v) = cfg.vault {
            let manifest = match build_storage(&v.backend) {
                Ok(storage) => vault::fetch_manifest(storage.as_ref(), &v.vault_name)
                    .await
                    .ok()
                    .flatten(),
                Err(_) => None,
            };
            let quota = if let CloudBackendConfig::GitHub {
                token,
                owner,
                repo,
                branch,
            } = &v.backend
            {
                match GitHubStorage::new(token, owner, repo, branch) {
                    Ok(gh) => gh.fetch_repo_quota().await.ok(),
                    Err(_) => None,
                }
            } else {
                None
            };
            (manifest, quota)
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };

    Ok(DashboardSnapshot {
        games,
        vault_config: cfg.vault,
        settings: cfg.settings,
        remote_manifest,
        schedule_status: sched,
        storage_metrics,
        github_quota,
    })
}

async fn handle_request(
    req: WorkerRequest,
    tx: &Sender<WorkerEvent>,
    ctx: &egui::Context,
    device_flow_abort: &mut Option<AbortHandle>,
) {
    match req {
        WorkerRequest::RefreshAll {
            fetch_cloud_manifest,
        } => {
            emit(tx, ctx, WorkerEvent::Busy(Some("Refreshing...".into())));
            match load_snapshot(fetch_cloud_manifest).await {
                Ok(snap) => emit(tx, ctx, WorkerEvent::SnapshotLoaded(Box::new(snap))),
                Err(e) => emit_toast(tx, ctx, ToastLevel::Error, format!("Refresh failed: {e}")),
            }
            emit(tx, ctx, WorkerEvent::Busy(None));
        }

        WorkerRequest::PickPath {
            purpose,
            pick_dir,
            image_only,
        } => {
            // Spawn the file dialog asynchronously so leaving it open never blocks the worker loop.
            let tx_bg = tx.clone();
            let ctx_bg = ctx.clone();
            tokio::spawn(async move {
                let picked = if pick_dir {
                    rfd::AsyncFileDialog::new()
                        .set_title("Select Game Save Folder")
                        .pick_folder()
                        .await
                        .map(|h| h.path().to_path_buf())
                } else if image_only {
                    rfd::AsyncFileDialog::new()
                        .set_title("Select Cover Image")
                        .add_filter("Images", &["jpg", "jpeg", "png", "webp"])
                        .pick_file()
                        .await
                        .map(|h| h.path().to_path_buf())
                } else {
                    rfd::AsyncFileDialog::new()
                        .set_title("Select Game Save File")
                        .pick_file()
                        .await
                        .map(|h| h.path().to_path_buf())
                };
                emit(
                    &tx_bg,
                    &ctx_bg,
                    WorkerEvent::PathPicked {
                        purpose,
                        path: picked,
                    },
                );
            });
        }

        WorkerRequest::SearchSteam { for_edit, query } => {
            let tx_bg = tx.clone();
            let ctx_bg = ctx.clone();
            tokio::spawn(async move {
                let items = steam::search_steam_games(&query).await.unwrap_or_default();
                emit(
                    &tx_bg,
                    &ctx_bg,
                    WorkerEvent::SteamSearchResults {
                        for_edit,
                        query,
                        items,
                    },
                );
            });
        }

        req @ (WorkerRequest::AddGame { .. }
        | WorkerRequest::UpdateGame { .. }
        | WorkerRequest::RemoveGame { .. }
        | WorkerRequest::LinkGame { .. }) => handle_game_request(req, tx, ctx).await,

        req @ (WorkerRequest::BackupGame { .. }
        | WorkerRequest::BackupAndSyncAll
        | WorkerRequest::LoadRestoreVersions { .. }
        | WorkerRequest::RestoreGame { .. }) => handle_backup_restore_request(req, tx, ctx).await,

        req @ (WorkerRequest::SaveVaultConfig { .. }
        | WorkerRequest::TestVaultConnection { .. }
        | WorkerRequest::DiscoverVaults { .. }
        | WorkerRequest::PullVault { .. }
        | WorkerRequest::PushVault
        | WorkerRequest::PushGame { .. }
        | WorkerRequest::QuickPullFromCloud
        | WorkerRequest::DisconnectVault) => handle_vault_request(req, tx, ctx).await,

        req @ (WorkerRequest::SetSchedule { .. }
        | WorkerRequest::DisableSchedule
        | WorkerRequest::RefreshSchedule
        | WorkerRequest::SaveSettings { .. }
        | WorkerRequest::RefreshMetrics
        | WorkerRequest::OpenDataFolder
        | WorkerRequest::OpenFolder { .. }
        | WorkerRequest::ClearCoverCache
        | WorkerRequest::ClearSafetySnapshots
        | WorkerRequest::OpenUrl { .. }) => handle_system_request(req, tx, ctx).await,

        req @ (WorkerRequest::ExportSetupToken { .. }
        | WorkerRequest::DecodeSetupToken { .. }
        | WorkerRequest::ApplySetupToken { .. }
        | WorkerRequest::StartGitHubDeviceFlow { .. }
        | WorkerRequest::CancelGitHubDeviceFlow) => {
            handle_token_and_github_request(req, tx, ctx, device_flow_abort).await
        }
    }
}

struct CoverTask<'a> {
    game_id: &'a str,
    steam_appid: Option<u32>,
    tiny_image_fallback: Option<&'a str>,
    custom_cover_path: Option<PathBuf>,
    allow_steam_fetch: bool,
}

async fn install_or_fetch_cover(
    mgr: &SaveManager,
    task: CoverTask<'_>,
    tx: &Sender<WorkerEvent>,
    ctx: &egui::Context,
) {
    let mut saved_cover: Option<PathBuf> = None;
    if let Some(custom) = task.custom_cover_path {
        let paths = mgr.paths().clone();
        let gid = task.game_id.to_string();
        if let Ok(Ok(dest)) =
            tokio::task::spawn_blocking(move || steam::install_custom_cover(&paths, &gid, &custom))
                .await
        {
            saved_cover = Some(dest);
        }
    } else if task.allow_steam_fetch
        && let Some(appid) = task.steam_appid
    {
        emit(
            tx,
            ctx,
            WorkerEvent::Busy(Some("Fetching Steam cover...".into())),
        );
        if let Ok(dest) =
            steam::download_steam_cover(mgr.paths(), task.game_id, appid, task.tiny_image_fallback)
                .await
        {
            saved_cover = Some(dest);
        }
    }

    if let Some(cpath) = saved_cover {
        let mgr_clone = mgr.clone();
        let gid = task.game_id.to_string();
        let _ = tokio::task::spawn_blocking(move || {
            mgr_clone.update_game_metadata(&gid, None, None, None, None, Some(Some(cpath)))
        })
        .await;
        emit(
            tx,
            ctx,
            WorkerEvent::CoverUpdated {
                game_id: task.game_id.to_string(),
            },
        );
    }
}

async fn handle_game_request(req: WorkerRequest, tx: &Sender<WorkerEvent>, ctx: &egui::Context) {
    match req {
        WorkerRequest::AddGame {
            name,
            path,
            ignore_patterns,
            max_backups,
            steam_appid,
            tiny_image_fallback,
            custom_cover_path,
            auto_fetch_cover,
        } => {
            emit(
                tx,
                ctx,
                WorkerEvent::Busy(Some(format!("Adding '{name}'..."))),
            );
            let add_res = tokio::task::spawn_blocking(move || {
                let mgr = SaveManager::from_env()?;
                let entry = mgr.add_game(&name, &path, ignore_patterns, Some(max_backups))?;
                if steam_appid.is_some() {
                    let _ = mgr.update_game_metadata(
                        &entry.id,
                        None,
                        None,
                        None,
                        Some(steam_appid),
                        None,
                    );
                }
                Ok::<_, meosave_manager_core::SaveManagerError>((mgr, entry))
            })
            .await;

            match add_res {
                Ok(Ok((mgr, entry))) => {
                    install_or_fetch_cover(
                        &mgr,
                        CoverTask {
                            game_id: &entry.id,
                            steam_appid,
                            tiny_image_fallback: tiny_image_fallback.as_deref(),
                            custom_cover_path,
                            allow_steam_fetch: auto_fetch_cover,
                        },
                        tx,
                        ctx,
                    )
                    .await;
                    emit_toast(
                        tx,
                        ctx,
                        ToastLevel::Success,
                        format!("Added game '{}' ({})", entry.name, entry.id),
                    );
                    if let Ok(snap) = load_snapshot(false).await {
                        emit(tx, ctx, WorkerEvent::SnapshotLoaded(Box::new(snap)));
                    }
                }
                Ok(Err(e)) => emit_toast(tx, ctx, ToastLevel::Error, format!("Add failed: {e}")),
                Err(e) => emit_toast(tx, ctx, ToastLevel::Error, format!("Worker panic: {e}")),
            }
            emit(tx, ctx, WorkerEvent::Busy(None));
        }

        WorkerRequest::UpdateGame {
            game_id,
            new_name,
            ignore_patterns,
            max_backups,
            auto_sync,
            schedule_interval_hours,
            backup_on_exit,
            process_name,
            steam_appid,
            tiny_image_fallback,
            custom_cover_path,
            fetch_steam_cover,
        } => {
            emit(
                tx,
                ctx,
                WorkerEvent::Busy(Some(format!("Updating '{game_id}'..."))),
            );
            let gid = game_id.clone();
            let update_res = tokio::task::spawn_blocking(move || {
                let mgr = SaveManager::from_env()?;
                let _ = mgr.update_game_metadata(
                    &gid,
                    Some(new_name),
                    Some(ignore_patterns),
                    Some(max_backups),
                    Some(steam_appid),
                    None,
                )?;
                let entry = mgr.update_game_sync_and_schedule(
                    &gid,
                    auto_sync,
                    schedule_interval_hours,
                    backup_on_exit,
                    process_name,
                )?;
                if let Some(h) = schedule_interval_hours
                    && h > 0
                    && let Ok(st) = scheduler::schedule_status(mgr.paths())
                {
                    let needs_timer = st.systemd_active != "active"
                        || st.interval_hours.is_none_or(|cur| cur > h);
                    if needs_timer {
                        let _ = scheduler::set_schedule(mgr.paths(), h);
                    }
                }
                Ok::<_, meosave_manager_core::SaveManagerError>((mgr, entry))
            })
            .await;

            match update_res {
                Ok(Ok((mgr, entry))) => {
                    install_or_fetch_cover(
                        &mgr,
                        CoverTask {
                            game_id: &entry.id,
                            steam_appid,
                            tiny_image_fallback: tiny_image_fallback.as_deref(),
                            custom_cover_path,
                            allow_steam_fetch: fetch_steam_cover,
                        },
                        tx,
                        ctx,
                    )
                    .await;
                    emit_toast(
                        tx,
                        ctx,
                        ToastLevel::Success,
                        format!("Updated '{}'", entry.name),
                    );
                    if let Ok(snap) = load_snapshot(false).await {
                        emit(tx, ctx, WorkerEvent::SnapshotLoaded(Box::new(snap)));
                    }
                }
                Ok(Err(e)) => emit_toast(tx, ctx, ToastLevel::Error, format!("Update failed: {e}")),
                Err(e) => emit_toast(tx, ctx, ToastLevel::Error, format!("Worker panic: {e}")),
            }
            emit(tx, ctx, WorkerEvent::Busy(None));
        }

        WorkerRequest::RemoveGame {
            game_id,
            delete_backups,
        } => {
            emit(
                tx,
                ctx,
                WorkerEvent::Busy(Some(format!("Removing '{game_id}'..."))),
            );
            let res = tokio::task::spawn_blocking(move || {
                let mgr = SaveManager::from_env()?;
                mgr.remove_game(&game_id, delete_backups)
            })
            .await;

            match res {
                Ok(Ok(entry)) => {
                    emit_toast(
                        tx,
                        ctx,
                        ToastLevel::Info,
                        format!("Removed '{}'", entry.name),
                    );
                    if let Ok(snap) = load_snapshot(false).await {
                        emit(tx, ctx, WorkerEvent::SnapshotLoaded(Box::new(snap)));
                    }
                }
                Ok(Err(e)) => emit_toast(tx, ctx, ToastLevel::Error, format!("Remove failed: {e}")),
                Err(e) => emit_toast(tx, ctx, ToastLevel::Error, format!("Worker panic: {e}")),
            }
            emit(tx, ctx, WorkerEvent::Busy(None));
        }

        WorkerRequest::LinkGame { game_id, new_path } => {
            emit(
                tx,
                ctx,
                WorkerEvent::Busy(Some(format!("Linking '{game_id}'..."))),
            );
            let res = tokio::task::spawn_blocking(move || {
                let mgr = SaveManager::from_env()?;
                mgr.link_game(&game_id, &new_path)
            })
            .await;

            match res {
                Ok(Ok(entry)) => {
                    emit_toast(
                        tx,
                        ctx,
                        ToastLevel::Success,
                        format!("Linked '{}' to local path", entry.name),
                    );
                    if let Ok(snap) = load_snapshot(true).await {
                        emit(tx, ctx, WorkerEvent::SnapshotLoaded(Box::new(snap)));
                    }
                }
                Ok(Err(e)) => emit_toast(tx, ctx, ToastLevel::Error, format!("Link failed: {e}")),
                Err(e) => emit_toast(tx, ctx, ToastLevel::Error, format!("Worker panic: {e}")),
            }
            emit(tx, ctx, WorkerEvent::Busy(None));
        }
        _ => {}
    }
}

async fn handle_backup_restore_request(
    req: WorkerRequest,
    tx: &Sender<WorkerEvent>,
    ctx: &egui::Context,
) {
    match req {
        WorkerRequest::BackupGame {
            game_id,
            sync_after,
        } => {
            emit(
                tx,
                ctx,
                WorkerEvent::Busy(Some(format!("Backing up '{game_id}'..."))),
            );
            let gid_clone = game_id.clone();
            let backup_res = tokio::task::spawn_blocking(move || {
                let mgr = SaveManager::from_env()?;
                mgr.backup_game(&gid_clone)
            })
            .await;

            match backup_res {
                Ok(Ok(outcome)) => {
                    match &outcome {
                        BackupOutcome::Created {
                            version,
                            pruned_local,
                            ..
                        } => {
                            let extra = if *pruned_local > 0 {
                                format!(", pruned {pruned_local} old")
                            } else {
                                String::new()
                            };
                            emit_toast(
                                tx,
                                ctx,
                                ToastLevel::Success,
                                format!(
                                    "Backed up '{game_id}' ({}{extra})",
                                    format_display_timestamp(&version.timestamp)
                                ),
                            );
                        }
                        BackupOutcome::SkippedUnchanged { .. } => emit_toast(
                            tx,
                            ctx,
                            ToastLevel::Info,
                            format!("'{game_id}' unchanged (BLAKE3 dedup skipped)"),
                        ),
                        BackupOutcome::SkippedUnlinked { .. } => emit_toast(
                            tx,
                            ctx,
                            ToastLevel::Info,
                            format!("'{game_id}' is unlinked"),
                        ),
                        BackupOutcome::Failed { error, .. } => emit_toast(
                            tx,
                            ctx,
                            ToastLevel::Error,
                            format!("Backup failed for '{game_id}': {error}"),
                        ),
                    }

                    if sync_after
                        && !matches!(outcome, BackupOutcome::Failed { .. })
                        && let Ok(mgr) = SaveManager::from_env()
                        && mgr.load_config().ok().and_then(|c| c.vault).is_some()
                    {
                        emit(
                            tx,
                            ctx,
                            WorkerEvent::Busy(Some(format!("Syncing '{game_id}' to cloud..."))),
                        );
                        match mgr.push_configured_vault(Some(&game_id), None).await {
                            Ok(report) => emit_toast(
                                tx,
                                ctx,
                                ToastLevel::Success,
                                format!(
                                    "Cloud sync '{}': {} uploaded, {} pruned",
                                    report.vault_name,
                                    report.uploaded_backups,
                                    report.pruned_remote_backups
                                ),
                            ),
                            Err(e) => emit_toast(
                                tx,
                                ctx,
                                ToastLevel::Error,
                                format!("Cloud sync failed: {e}"),
                            ),
                        }
                    }

                    if let Ok(snap) = load_snapshot(sync_after).await {
                        emit(tx, ctx, WorkerEvent::SnapshotLoaded(Box::new(snap)));
                    }
                }
                Ok(Err(e)) => emit_toast(tx, ctx, ToastLevel::Error, format!("Backup failed: {e}")),
                Err(e) => emit_toast(tx, ctx, ToastLevel::Error, format!("Worker panic: {e}")),
            }
            emit(tx, ctx, WorkerEvent::Busy(None));
        }

        WorkerRequest::BackupAndSyncAll => {
            emit(
                tx,
                ctx,
                WorkerEvent::Busy(Some("Backing up all linked games...".into())),
            );
            let backup_res = tokio::task::spawn_blocking(|| {
                let mgr = SaveManager::from_env()?;
                let outcomes = mgr.backup_all()?;
                let has_vault = mgr.load_config().ok().and_then(|c| c.vault).is_some();
                Ok::<_, meosave_manager_core::SaveManagerError>((outcomes, has_vault))
            })
            .await;

            match backup_res {
                Ok(Ok((outcomes, has_vault))) => {
                    let created = outcomes
                        .iter()
                        .filter(|o| matches!(o, BackupOutcome::Created { .. }))
                        .count();
                    let skipped = outcomes
                        .iter()
                        .filter(|o| matches!(o, BackupOutcome::SkippedUnchanged { .. }))
                        .count();
                    let unlinked = outcomes
                        .iter()
                        .filter(|o| matches!(o, BackupOutcome::SkippedUnlinked { .. }))
                        .count();
                    let failed = outcomes
                        .iter()
                        .filter(|o| matches!(o, BackupOutcome::Failed { .. }))
                        .count();

                    let level = if failed > 0 {
                        ToastLevel::Error
                    } else {
                        ToastLevel::Success
                    };
                    emit_toast(
                        tx,
                        ctx,
                        level,
                        format!(
                            "Backup complete: {created} created, {skipped} unchanged, {unlinked} unlinked, {failed} failed"
                        ),
                    );

                    if has_vault {
                        emit(
                            tx,
                            ctx,
                            WorkerEvent::Busy(Some("Syncing all games to cloud vault...".into())),
                        );
                        if let Ok(mgr) = SaveManager::from_env() {
                            match mgr.push_configured_vault(None, None).await {
                                Ok(report) => emit_toast(
                                    tx,
                                    ctx,
                                    ToastLevel::Success,
                                    format!(
                                        "Cloud vault '{}' synced: {} uploaded, {} pruned",
                                        report.vault_name,
                                        report.uploaded_backups,
                                        report.pruned_remote_backups
                                    ),
                                ),
                                Err(e) => emit_toast(
                                    tx,
                                    ctx,
                                    ToastLevel::Error,
                                    format!("Cloud sync failed: {e}"),
                                ),
                            }
                        }
                    }

                    if let Ok(snap) = load_snapshot(has_vault).await {
                        emit(tx, ctx, WorkerEvent::SnapshotLoaded(Box::new(snap)));
                    }
                }
                Ok(Err(e)) => emit_toast(
                    tx,
                    ctx,
                    ToastLevel::Error,
                    format!("Backup all failed: {e}"),
                ),
                Err(e) => emit_toast(tx, ctx, ToastLevel::Error, format!("Worker panic: {e}")),
            }
            emit(tx, ctx, WorkerEvent::Busy(None));
        }

        WorkerRequest::LoadRestoreVersions { game_id } => {
            let gid_for_local = game_id.clone();
            let local_and_vault = tokio::task::spawn_blocking(move || {
                let mgr = SaveManager::from_env().ok()?;
                let local_backups = mgr
                    .list_games()
                    .ok()
                    .and_then(|s| s.into_iter().find(|g| g.entry.id == gid_for_local))
                    .map(|g| g.local_backups)
                    .unwrap_or_default();
                let vault = mgr.load_config().ok().and_then(|c| c.vault);
                Some((local_backups, vault))
            })
            .await
            .ok()
            .flatten();

            let mut merged: BTreeMap<String, RestoreVersionItem> = BTreeMap::new();
            if let Some((local_backups, vault_opt)) = local_and_vault {
                for b in local_backups {
                    merged.insert(
                        b.timestamp.clone(),
                        RestoreVersionItem {
                            display_time: format_display_timestamp(&b.timestamp),
                            timestamp: b.timestamp,
                            size_bytes: b.size_bytes,
                            hash: b.hash,
                            in_local: true,
                            in_cloud: false,
                            encrypted: b.encrypted,
                        },
                    );
                }

                if let Some(v) = vault_opt
                    && let Ok(storage) = build_storage(&v.backend)
                    && let Ok(Some(manifest)) =
                        vault::fetch_manifest(storage.as_ref(), &v.vault_name).await
                    && let Some(remote_game) = manifest.games.get(&game_id)
                {
                    for b in &remote_game.backups {
                        merged
                            .entry(b.timestamp.clone())
                            .and_modify(|item| {
                                item.in_cloud = true;
                                item.encrypted = item.encrypted || b.encrypted;
                                if item.hash.is_empty() {
                                    item.hash = b.hash.clone();
                                }
                            })
                            .or_insert_with(|| RestoreVersionItem {
                                display_time: format_display_timestamp(&b.timestamp),
                                timestamp: b.timestamp.clone(),
                                size_bytes: b.size_bytes,
                                hash: b.hash.clone(),
                                in_local: false,
                                in_cloud: true,
                                encrypted: b.encrypted,
                            });
                    }
                }
            }

            let mut versions: Vec<RestoreVersionItem> = merged.into_values().collect();
            versions.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
            emit(
                tx,
                ctx,
                WorkerEvent::RestoreVersionsLoaded { game_id, versions },
            );
        }

        WorkerRequest::RestoreGame {
            game_id,
            version,
            passphrase,
        } => {
            emit(
                tx,
                ctx,
                WorkerEvent::Busy(Some(format!("Safely restoring '{game_id}'..."))),
            );
            match SaveManager::from_env() {
                Ok(mgr) => {
                    match mgr
                        .restore_game(&game_id, version.as_deref(), passphrase.as_deref())
                        .await
                    {
                        Ok(out) => {
                            let snap_note = out
                                .safety_snapshot
                                .as_ref()
                                .map(|p| format!(" (snapshot: {})", p.display()))
                                .unwrap_or_default();
                            emit_toast(
                                tx,
                                ctx,
                                ToastLevel::Success,
                                format!(
                                    "Restored '{}' ({}){snap_note}",
                                    out.game_id,
                                    format_display_timestamp(&out.restored_version)
                                ),
                            );
                            if let Ok(snap) = load_snapshot(true).await {
                                emit(tx, ctx, WorkerEvent::SnapshotLoaded(Box::new(snap)));
                            }
                        }
                        Err(e) => {
                            emit_toast(tx, ctx, ToastLevel::Error, format!("Restore failed: {e}"))
                        }
                    }
                }
                Err(e) => emit_toast(tx, ctx, ToastLevel::Error, format!("Init error: {e}")),
            }
            emit(tx, ctx, WorkerEvent::Busy(None));
        }
        _ => {}
    }
}

async fn fetch_missing_steam_covers(mgr: &SaveManager) {
    let Ok(app_cfg) = mgr.load_config() else {
        return;
    };
    if !app_cfg.settings.auto_fetch_steam_covers {
        return;
    }
    for g in &app_cfg.games {
        if let Some(appid) = g.steam_appid
            && !mgr.paths().game_cover_file(&g.id).exists()
            && let Ok(dest) = steam::download_steam_cover(mgr.paths(), &g.id, appid, None).await
        {
            let _ = mgr.update_game_metadata(&g.id, None, None, None, None, Some(Some(dest)));
        }
    }
}

async fn handle_vault_request(req: WorkerRequest, tx: &Sender<WorkerEvent>, ctx: &egui::Context) {
    match req {
        WorkerRequest::SaveVaultConfig { config } => {
            emit(
                tx,
                ctx,
                WorkerEvent::Busy(Some("Saving cloud config...".into())),
            );
            let res = tokio::task::spawn_blocking(move || {
                let mgr = SaveManager::from_env()?;
                mgr.set_vault_config(config)
            })
            .await;

            match res {
                Ok(Ok(())) => {
                    emit_toast(
                        tx,
                        ctx,
                        ToastLevel::Success,
                        "Cloud vault configuration saved (0600 permissions)",
                    );
                    if let Ok(snap) = load_snapshot(true).await {
                        emit(tx, ctx, WorkerEvent::SnapshotLoaded(Box::new(snap)));
                    }
                }
                Ok(Err(e)) => emit_toast(tx, ctx, ToastLevel::Error, format!("Save failed: {e}")),
                Err(e) => emit_toast(tx, ctx, ToastLevel::Error, format!("Worker panic: {e}")),
            }
            emit(tx, ctx, WorkerEvent::Busy(None));
        }

        WorkerRequest::TestVaultConnection { config } => {
            emit(
                tx,
                ctx,
                WorkerEvent::Busy(Some("Testing cloud connection...".into())),
            );
            match build_storage(&config.backend) {
                Ok(storage) => match storage.test_connection().await {
                    Ok(()) => emit_toast(
                        tx,
                        ctx,
                        ToastLevel::Success,
                        "Cloud connection test succeeded!",
                    ),
                    Err(e) => emit_toast(
                        tx,
                        ctx,
                        ToastLevel::Error,
                        format!("Connection failed: {e}"),
                    ),
                },
                Err(e) => emit_toast(
                    tx,
                    ctx,
                    ToastLevel::Error,
                    format!("Invalid backend config: {e}"),
                ),
            }
            emit(tx, ctx, WorkerEvent::Busy(None));
        }

        WorkerRequest::DiscoverVaults { config } => {
            emit(
                tx,
                ctx,
                WorkerEvent::Busy(Some("Discovering vaults on cloud...".into())),
            );
            match build_storage(&config.backend) {
                Ok(storage) => match vault::list_vaults(storage.as_ref()).await {
                    Ok(vaults) => {
                        if vaults.is_empty() {
                            emit_toast(
                                tx,
                                ctx,
                                ToastLevel::Info,
                                "No existing vaults found on cloud yet",
                            );
                        } else {
                            emit_toast(
                                tx,
                                ctx,
                                ToastLevel::Success,
                                format!("Discovered {} vault(s) on cloud", vaults.len()),
                            );
                        }
                        emit(tx, ctx, WorkerEvent::VaultsDiscovered(vaults));
                    }
                    Err(e) => emit_toast(
                        tx,
                        ctx,
                        ToastLevel::Error,
                        format!("Vault discovery failed: {e}"),
                    ),
                },
                Err(e) => emit_toast(
                    tx,
                    ctx,
                    ToastLevel::Error,
                    format!("Invalid backend config: {e}"),
                ),
            }
            emit(tx, ctx, WorkerEvent::Busy(None));
        }

        WorkerRequest::PullVault {
            mut config,
            vault_name,
        } => {
            emit(
                tx,
                ctx,
                WorkerEvent::Busy(Some(format!("Pulling vault '{vault_name}'..."))),
            );
            config.vault_name = vault_name.clone();
            match SaveManager::from_env() {
                Ok(mgr) => {
                    if let Err(e) = mgr.set_vault_config(config) {
                        emit_toast(
                            tx,
                            ctx,
                            ToastLevel::Error,
                            format!("Save config failed: {e}"),
                        );
                    } else {
                        match mgr.pull_configured_vault(Some(&vault_name)).await {
                            Ok(report) => {
                                fetch_missing_steam_covers(&mgr).await;
                                emit_toast(
                                    tx,
                                    ctx,
                                    ToastLevel::Success,
                                    format!(
                                        "Pulled vault '{}': {} new unlinked game(s), {} existing",
                                        report.vault_name,
                                        report.newly_added_unlinked.len(),
                                        report.already_present.len()
                                    ),
                                );
                                if let Ok(snap) = load_snapshot(true).await {
                                    emit(tx, ctx, WorkerEvent::SnapshotLoaded(Box::new(snap)));
                                }
                            }
                            Err(e) => emit_toast(
                                tx,
                                ctx,
                                ToastLevel::Error,
                                format!("Vault pull failed: {e}"),
                            ),
                        }
                    }
                }
                Err(e) => emit_toast(tx, ctx, ToastLevel::Error, format!("Init error: {e}")),
            }
            emit(tx, ctx, WorkerEvent::Busy(None));
        }

        WorkerRequest::PushVault => {
            emit(
                tx,
                ctx,
                WorkerEvent::Busy(Some("Pushing local backups to cloud...".into())),
            );
            match SaveManager::from_env() {
                Ok(mgr) => match mgr.push_configured_vault(None, None).await {
                    Ok(report) => {
                        emit_toast(
                            tx,
                            ctx,
                            ToastLevel::Success,
                            format!(
                                "Pushed '{}': {} game(s), {} uploaded, {} pruned",
                                report.vault_name,
                                report.games_synced,
                                report.uploaded_backups,
                                report.pruned_remote_backups
                            ),
                        );
                        if let Ok(snap) = load_snapshot(true).await {
                            emit(tx, ctx, WorkerEvent::SnapshotLoaded(Box::new(snap)));
                        }
                    }
                    Err(e) => emit_toast(tx, ctx, ToastLevel::Error, format!("Push failed: {e}")),
                },
                Err(e) => emit_toast(tx, ctx, ToastLevel::Error, format!("Init error: {e}")),
            }
            emit(tx, ctx, WorkerEvent::Busy(None));
        }

        WorkerRequest::PushGame { game_id } => {
            emit(
                tx,
                ctx,
                WorkerEvent::Busy(Some(format!("Syncing '{game_id}' to cloud..."))),
            );
            match SaveManager::from_env() {
                Ok(mgr) => match mgr.push_configured_vault(Some(&game_id), None).await {
                    Ok(report) => {
                        emit_toast(
                            tx,
                            ctx,
                            ToastLevel::Success,
                            format!(
                                "Synced '{game_id}' to '{}': {} uploaded, {} pruned",
                                report.vault_name,
                                report.uploaded_backups,
                                report.pruned_remote_backups
                            ),
                        );
                        if let Ok(snap) = load_snapshot(true).await {
                            emit(tx, ctx, WorkerEvent::SnapshotLoaded(Box::new(snap)));
                        }
                    }
                    Err(e) => emit_toast(
                        tx,
                        ctx,
                        ToastLevel::Error,
                        format!("Cloud sync failed: {e}"),
                    ),
                },
                Err(e) => emit_toast(tx, ctx, ToastLevel::Error, format!("Init error: {e}")),
            }
            emit(tx, ctx, WorkerEvent::Busy(None));
        }

        WorkerRequest::QuickPullFromCloud => {
            emit(
                tx,
                ctx,
                WorkerEvent::Busy(Some("Loading games from cloud...".into())),
            );
            match SaveManager::from_env() {
                Ok(mgr) => match mgr.list_configured_vaults().await {
                    Ok(vaults) => {
                        let chosen = mgr
                            .load_config()
                            .ok()
                            .and_then(|c| c.vault)
                            .map(|v| v.vault_name)
                            .filter(|vn| vaults.iter().any(|x| x == vn))
                            .or_else(|| vaults.into_iter().next());

                        if let Some(target_vault) = chosen {
                            match mgr.pull_configured_vault(Some(&target_vault)).await {
                                Ok(report) => {
                                    fetch_missing_steam_covers(&mgr).await;
                                    emit_toast(
                                        tx,
                                        ctx,
                                        ToastLevel::Success,
                                        format!(
                                            "Loaded {} game(s) from cloud vault '{}'",
                                            report.total_games_in_vault, report.vault_name
                                        ),
                                    );
                                    if let Ok(snap) = load_snapshot(true).await {
                                        emit(tx, ctx, WorkerEvent::SnapshotLoaded(Box::new(snap)));
                                    }
                                }
                                Err(e) => emit_toast(
                                    tx,
                                    ctx,
                                    ToastLevel::Error,
                                    format!("Cloud pull failed: {e}"),
                                ),
                            }
                        } else {
                            emit_toast(
                                tx,
                                ctx,
                                ToastLevel::Info,
                                "No saved games found on cloud yet",
                            );
                        }
                    }
                    Err(e) => emit_toast(
                        tx,
                        ctx,
                        ToastLevel::Error,
                        format!("Could not read cloud: {e}"),
                    ),
                },
                Err(e) => emit_toast(tx, ctx, ToastLevel::Error, format!("Init error: {e}")),
            }
            emit(tx, ctx, WorkerEvent::Busy(None));
        }

        WorkerRequest::DisconnectVault => {
            let res = tokio::task::spawn_blocking(|| {
                let mgr = SaveManager::from_env()?;
                mgr.clear_vault_config()
            })
            .await;
            if let Ok(Ok(())) = res {
                emit(tx, ctx, WorkerEvent::GitHubQuotaLoaded(None));
                emit_toast(tx, ctx, ToastLevel::Info, "Disconnected cloud account");
                if let Ok(snap) = load_snapshot(false).await {
                    emit(tx, ctx, WorkerEvent::SetupTokenApplied(Box::new(snap)));
                }
            }
        }
        _ => {}
    }
}

async fn handle_system_request(req: WorkerRequest, tx: &Sender<WorkerEvent>, ctx: &egui::Context) {
    match req {
        WorkerRequest::SetSchedule { hours } => {
            emit(
                tx,
                ctx,
                WorkerEvent::Busy(Some(format!("Enabling {hours}h systemd timer..."))),
            );
            let res = tokio::task::spawn_blocking(move || {
                let mgr = SaveManager::from_env()?;
                scheduler::set_schedule(mgr.paths(), hours)?;
                scheduler::schedule_status(mgr.paths())
            })
            .await;

            match res {
                Ok(Ok(status)) => {
                    emit_toast(
                        tx,
                        ctx,
                        ToastLevel::Success,
                        format!("Enabled automatic backup every {hours}h via systemd --user"),
                    );
                    emit(tx, ctx, WorkerEvent::ScheduleLoaded(status));
                }
                Ok(Err(e)) => emit_toast(
                    tx,
                    ctx,
                    ToastLevel::Error,
                    format!("Schedule enable failed: {e}"),
                ),
                Err(e) => emit_toast(tx, ctx, ToastLevel::Error, format!("Worker panic: {e}")),
            }
            emit(tx, ctx, WorkerEvent::Busy(None));
        }

        WorkerRequest::DisableSchedule => {
            emit(
                tx,
                ctx,
                WorkerEvent::Busy(Some("Disabling systemd timer...".into())),
            );
            let res = tokio::task::spawn_blocking(|| {
                let mgr = SaveManager::from_env()?;
                scheduler::disable_schedule()?;
                scheduler::schedule_status(mgr.paths())
            })
            .await;

            match res {
                Ok(Ok(status)) => {
                    emit_toast(
                        tx,
                        ctx,
                        ToastLevel::Info,
                        "Disabled automatic systemd --user timer",
                    );
                    emit(tx, ctx, WorkerEvent::ScheduleLoaded(status));
                }
                Ok(Err(e)) => emit_toast(
                    tx,
                    ctx,
                    ToastLevel::Error,
                    format!("Disable schedule failed: {e}"),
                ),
                Err(e) => emit_toast(tx, ctx, ToastLevel::Error, format!("Worker panic: {e}")),
            }
            emit(tx, ctx, WorkerEvent::Busy(None));
        }

        WorkerRequest::RefreshSchedule => {
            let res = tokio::task::spawn_blocking(|| {
                let mgr = SaveManager::from_env()?;
                scheduler::schedule_status(mgr.paths())
            })
            .await;
            if let Ok(Ok(status)) = res {
                emit(tx, ctx, WorkerEvent::ScheduleLoaded(status));
            }
        }

        WorkerRequest::SaveSettings { settings } => {
            let res = tokio::task::spawn_blocking(move || {
                let mgr = SaveManager::from_env()?;
                mgr.update_settings(settings)
            })
            .await;
            if let Ok(Err(e)) = res {
                emit_toast(
                    tx,
                    ctx,
                    ToastLevel::Error,
                    format!("Failed saving settings: {e}"),
                );
            }
        }

        WorkerRequest::RefreshMetrics => {
            let res = tokio::task::spawn_blocking(|| {
                let mgr = SaveManager::from_env()?;
                metrics::compute_storage_metrics(mgr.paths())
            })
            .await;
            if let Ok(Ok(m)) = res {
                emit(tx, ctx, WorkerEvent::MetricsLoaded(m));
            }
        }

        WorkerRequest::OpenDataFolder => {
            if let Ok(mgr) = SaveManager::from_env() {
                let dir = mgr.paths().data_dir.clone();
                let _ = std::fs::create_dir_all(&dir);
                spawn_xdg_open(dir.to_string_lossy().into_owned(), tx, ctx);
            }
        }

        WorkerRequest::OpenFolder { path } => {
            let target = resolve_open_folder_target(&path);
            spawn_xdg_open(target.to_string_lossy().into_owned(), tx, ctx);
        }

        WorkerRequest::ClearCoverCache => {
            let res = tokio::task::spawn_blocking(|| {
                let mgr = SaveManager::from_env()?;
                let freed = metrics::clear_cover_cache(mgr.paths())?;
                let m = metrics::compute_storage_metrics(mgr.paths())?;
                Ok::<_, meosave_manager_core::SaveManagerError>((freed, m))
            })
            .await;
            match res {
                Ok(Ok((freed, m))) => {
                    emit(tx, ctx, WorkerEvent::CoverCacheCleared);
                    emit(tx, ctx, WorkerEvent::MetricsLoaded(m));
                    emit_toast(
                        tx,
                        ctx,
                        ToastLevel::Success,
                        format!("Cleared cover cache ({} freed)", format_bytes(freed)),
                    );
                }
                Ok(Err(e)) => emit_toast(tx, ctx, ToastLevel::Error, format!("Clear failed: {e}")),
                Err(e) => emit_toast(tx, ctx, ToastLevel::Error, format!("Worker panic: {e}")),
            }
        }

        WorkerRequest::ClearSafetySnapshots => {
            let res = tokio::task::spawn_blocking(|| {
                let mgr = SaveManager::from_env()?;
                let freed = metrics::clear_safety_snapshots(mgr.paths())?;
                let m = metrics::compute_storage_metrics(mgr.paths())?;
                Ok::<_, meosave_manager_core::SaveManagerError>((freed, m))
            })
            .await;
            match res {
                Ok(Ok((freed, m))) => {
                    emit(tx, ctx, WorkerEvent::MetricsLoaded(m));
                    emit_toast(
                        tx,
                        ctx,
                        ToastLevel::Success,
                        format!("Cleaned safety snapshots ({} freed)", format_bytes(freed)),
                    );
                }
                Ok(Err(e)) => emit_toast(tx, ctx, ToastLevel::Error, format!("Clean failed: {e}")),
                Err(e) => emit_toast(tx, ctx, ToastLevel::Error, format!("Worker panic: {e}")),
            }
        }

        WorkerRequest::OpenUrl { url } => open_external_url(&url, tx, ctx),
        _ => {}
    }
}

fn resolve_open_folder_target(path: &Path) -> PathBuf {
    if path.is_file() {
        path.parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| path.to_path_buf())
    } else {
        path.to_path_buf()
    }
}

async fn handle_token_and_github_request(
    req: WorkerRequest,
    tx: &Sender<WorkerEvent>,
    ctx: &egui::Context,
    device_flow_abort: &mut Option<AbortHandle>,
) {
    match req {
        WorkerRequest::ExportSetupToken {
            options,
            master_passphrase,
        } => {
            emit(
                tx,
                ctx,
                WorkerEvent::Busy(Some("Generating setup token...".into())),
            );
            let res = tokio::task::spawn_blocking(move || {
                let mgr = SaveManager::from_env()?;
                let cfg = mgr.load_config()?;
                setup_token::export_setup_token(&cfg, &options, master_passphrase.as_deref())
            })
            .await;

            match res {
                Ok(Ok(token)) => {
                    emit(tx, ctx, WorkerEvent::SetupTokenGenerated(token));
                    emit_toast(
                        tx,
                        ctx,
                        ToastLevel::Success,
                        "Setup Token generated successfully",
                    );
                }
                Ok(Err(e)) => emit_toast(tx, ctx, ToastLevel::Error, format!("Export failed: {e}")),
                Err(e) => emit_toast(tx, ctx, ToastLevel::Error, format!("Worker panic: {e}")),
            }
            emit(tx, ctx, WorkerEvent::Busy(None));
        }

        WorkerRequest::DecodeSetupToken {
            token,
            master_passphrase,
        } => {
            emit(
                tx,
                ctx,
                WorkerEvent::Busy(Some("Decoding setup token...".into())),
            );
            let res = tokio::task::spawn_blocking(move || {
                setup_token::decode_setup_token(&token, master_passphrase.as_deref())
            })
            .await;

            match res {
                Ok(Ok((payload, preview))) => emit(
                    tx,
                    ctx,
                    WorkerEvent::SetupTokenDecoded {
                        payload: Box::new(payload),
                        preview,
                    },
                ),
                Ok(Err(e)) => emit_toast(tx, ctx, ToastLevel::Error, format!("Decode failed: {e}")),
                Err(e) => emit_toast(tx, ctx, ToastLevel::Error, format!("Worker panic: {e}")),
            }
            emit(tx, ctx, WorkerEvent::Busy(None));
        }

        WorkerRequest::ApplySetupToken { payload, mode } => {
            emit(
                tx,
                ctx,
                WorkerEvent::Busy(Some("Applying setup token...".into())),
            );
            let res = tokio::task::spawn_blocking(move || {
                let mgr = SaveManager::from_env()?;
                setup_token::apply_setup_token(mgr.paths(), &payload, mode)
            })
            .await;

            match res {
                Ok(Ok(report)) => {
                    emit_toast(
                        tx,
                        ctx,
                        ToastLevel::Success,
                        format!(
                            "Applied Setup Token (vault: {}, settings: {}, +{} games)",
                            report.applied_vault, report.applied_settings, report.added_games
                        ),
                    );
                    if let Ok(snap) = load_snapshot(true).await {
                        emit(tx, ctx, WorkerEvent::SetupTokenApplied(Box::new(snap)));
                    }
                }
                Ok(Err(e)) => emit_toast(tx, ctx, ToastLevel::Error, format!("Apply failed: {e}")),
                Err(e) => emit_toast(tx, ctx, ToastLevel::Error, format!("Worker panic: {e}")),
            }
            emit(tx, ctx, WorkerEvent::Busy(None));
        }

        WorkerRequest::StartGitHubDeviceFlow {
            client_id_override,
            vault_name,
        } => {
            if let Some(handle) = device_flow_abort.take() {
                handle.abort();
            }

            let resolved_id = SaveManager::from_env()
                .ok()
                .and_then(|m| m.load_config().ok())
                .and_then(|c| {
                    github_auth::resolve_client_id(
                        client_id_override
                            .as_deref()
                            .or(c.settings.github_oauth_client_id.as_deref()),
                    )
                })
                .or_else(|| github_auth::resolve_client_id(client_id_override.as_deref()));

            let Some(client_id) = resolved_id else {
                emit(tx, ctx, WorkerEvent::GitHubDeviceFlowFinished);
                emit_toast(
                    tx,
                    ctx,
                    ToastLevel::Error,
                    "Missing GitHub OAuth Client ID (configure in Developer Mode > Settings or set MEOSAVE_GITHUB_CLIENT_ID)",
                );
                return;
            };

            emit(
                tx,
                ctx,
                WorkerEvent::Busy(Some("Connecting to GitHub...".into())),
            );
            match github_auth::request_device_code(&client_id).await {
                Ok(challenge) => {
                    open_external_url(&challenge.verification_uri, tx, ctx);
                    emit(
                        tx,
                        ctx,
                        WorkerEvent::GitHubDeviceChallenge(challenge.clone()),
                    );
                    emit(tx, ctx, WorkerEvent::Busy(None));

                    let tx_bg = tx.clone();
                    let ctx_bg = ctx.clone();
                    let vname = if vault_name.trim().is_empty() {
                        "default".to_string()
                    } else {
                        vault_name
                    };
                    let join = tokio::spawn(async move {
                        match github_auth::poll_and_provision_vault(&client_id, &challenge, None)
                            .await
                        {
                            Ok(auth) => {
                                if let Ok(mgr) = SaveManager::from_env() {
                                    let existing_enc = mgr
                                        .load_config()
                                        .ok()
                                        .and_then(|c| c.vault)
                                        .map(|v| v.encryption)
                                        .unwrap_or_default();
                                    let vcfg = VaultConfig {
                                        vault_name: vname.clone(),
                                        backend: CloudBackendConfig::GitHub {
                                            token: auth.token,
                                            owner: auth.owner.clone(),
                                            repo: auth.repo.clone(),
                                            branch: auth.branch,
                                        },
                                        encryption: existing_enc,
                                    };
                                    if let Err(e) = mgr.set_vault_config(vcfg) {
                                        emit_toast(
                                            &tx_bg,
                                            &ctx_bg,
                                            ToastLevel::Error,
                                            format!("Save config failed: {e}"),
                                        );
                                    } else {
                                        emit_toast(
                                            &tx_bg,
                                            &ctx_bg,
                                            ToastLevel::Success,
                                            format!(
                                                "Connected GitHub: {}/{}",
                                                auth.owner, auth.repo
                                            ),
                                        );
                                        if let Ok(snap) = load_snapshot(true).await {
                                            emit(
                                                &tx_bg,
                                                &ctx_bg,
                                                WorkerEvent::SetupTokenApplied(Box::new(snap)),
                                            );
                                        }
                                    }
                                }
                                emit(&tx_bg, &ctx_bg, WorkerEvent::GitHubDeviceFlowFinished);
                            }
                            Err(e) => {
                                emit(&tx_bg, &ctx_bg, WorkerEvent::GitHubDeviceFlowFinished);
                                emit_toast(
                                    &tx_bg,
                                    &ctx_bg,
                                    ToastLevel::Error,
                                    format!("GitHub login failed: {e}"),
                                );
                            }
                        }
                    });
                    *device_flow_abort = Some(join.abort_handle());
                }
                Err(e) => {
                    emit(tx, ctx, WorkerEvent::GitHubDeviceFlowFinished);
                    emit(tx, ctx, WorkerEvent::Busy(None));
                    emit_toast(
                        tx,
                        ctx,
                        ToastLevel::Error,
                        format!("GitHub login error: {e}"),
                    );
                }
            }
        }

        WorkerRequest::CancelGitHubDeviceFlow => {
            if let Some(handle) = device_flow_abort.take() {
                handle.abort();
            }
            emit(tx, ctx, WorkerEvent::GitHubDeviceFlowFinished);
        }
        _ => {}
    }
}

async fn poll_game_exits(
    prev_running: &mut HashSet<String>,
    tx: &Sender<WorkerEvent>,
    ctx: &egui::Context,
) {
    let scan = tokio::task::spawn_blocking(|| {
        let mgr = SaveManager::from_env().ok()?;
        let cfg = mgr.load_config().ok()?;
        if !cfg.games.iter().any(|g| g.is_linked() && g.backup_on_exit) {
            return Some((cfg, None));
        }
        let current = process_watch::detect_running_games(&cfg.games);
        Some((cfg, Some(current)))
    })
    .await
    .ok()
    .flatten();

    let Some((cfg, current_opt)) = scan else {
        return;
    };
    let Some(current) = current_opt else {
        prev_running.clear();
        return;
    };

    let exited: Vec<String> = prev_running
        .iter()
        .filter(|id| !current.contains(*id))
        .cloned()
        .collect();
    *prev_running = current;

    if exited.is_empty() {
        return;
    }

    tokio::time::sleep(Duration::from_secs(2)).await;

    let mut did_sync = false;
    for gid in exited {
        let game_opt = cfg.games.iter().find(|g| g.id == gid);
        let should_sync = game_opt
            .map(|g| g.effective_auto_sync(cfg.settings.auto_sync_on_manual_backup))
            .unwrap_or(cfg.settings.auto_sync_on_manual_backup)
            && cfg.vault.is_some();

        let gid_clone = gid.clone();
        let backup_res = tokio::task::spawn_blocking(move || {
            let mgr = SaveManager::from_env()?;
            mgr.backup_game(&gid_clone)
        })
        .await;

        if let Ok(Ok(BackupOutcome::Created { version, .. })) = backup_res {
            emit_toast(
                tx,
                ctx,
                ToastLevel::Success,
                format!(
                    "Game exited — auto-backed up '{gid}' ({})",
                    format_display_timestamp(&version.timestamp)
                ),
            );
            if should_sync && let Ok(mgr) = SaveManager::from_env() {
                match mgr.push_configured_vault(Some(&gid), None).await {
                    Ok(report) => {
                        did_sync = true;
                        emit_toast(
                            tx,
                            ctx,
                            ToastLevel::Success,
                            format!(
                                "Auto-synced '{gid}' ({} uploaded, {} pruned)",
                                report.uploaded_backups, report.pruned_remote_backups
                            ),
                        );
                    }
                    Err(e) => emit_toast(
                        tx,
                        ctx,
                        ToastLevel::Error,
                        format!("Auto-sync failed for '{gid}': {e}"),
                    ),
                }
            }
        }
    }

    if let Ok(snap) = load_snapshot(did_sync).await {
        emit(tx, ctx, WorkerEvent::SnapshotLoaded(Box::new(snap)));
    }
}
