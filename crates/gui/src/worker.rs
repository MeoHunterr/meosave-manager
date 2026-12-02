use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::process::Command;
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
                // Single-threaded Tokio runtime with minimal blocking pool to keep RAM footprint tiny.
                let rt = tokio::runtime::Builder::new_current_thread()
                    .max_blocking_threads(2)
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

async fn load_snapshot(fetch_cloud_manifest: bool) -> meosave_manager_core::Result<DashboardSnapshot> {
    let mgr = SaveManager::from_env()?;
    let games = mgr.list_games()?;
    let cfg = mgr.load_config()?;
    let sched = scheduler::schedule_status(mgr.paths()).ok();
    let storage_metrics = metrics::compute_storage_metrics(mgr.paths()).unwrap_or_default();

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
                tx,
                ctx,
                WorkerEvent::PathPicked {
                    purpose,
                    path: picked,
                },
            );
        }

        WorkerRequest::SearchSteam { for_edit, query } => {
            let items = steam::search_steam_games(&query).await.unwrap_or_default();
            emit(
                tx,
                ctx,
                WorkerEvent::SteamSearchResults {
                    for_edit,
                    query,
                    items,
                },
            );
        }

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
            emit(tx, ctx, WorkerEvent::Busy(Some(format!("Adding '{name}'..."))));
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
                    let mut saved_cover: Option<PathBuf> = None;
                    if let Some(custom) = custom_cover_path {
                        if let Ok(dest) = steam::install_custom_cover(mgr.paths(), &entry.id, &custom)
                        {
                            saved_cover = Some(dest);
                        }
                    } else if auto_fetch_cover
                        && let Some(appid) = steam_appid
                    {
                        emit(
                            tx,
                            ctx,
                            WorkerEvent::Busy(Some("Fetching Steam cover...".into())),
                        );
                        if let Ok(dest) = steam::download_steam_cover(
                            mgr.paths(),
                            &entry.id,
                            appid,
                            tiny_image_fallback.as_deref(),
                        )
                        .await
                        {
                            saved_cover = Some(dest);
                        }
                    }

                    if let Some(ref cpath) = saved_cover {
                        let _ = mgr.update_game_metadata(
                            &entry.id,
                            None,
                            None,
                            None,
                            None,
                            Some(Some(cpath.clone())),
                        );
                        emit(
                            tx,
                            ctx,
                            WorkerEvent::CoverUpdated {
                                game_id: entry.id.clone(),
                            },
                        );
                    }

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

                // If a per-game schedule interval (> 0h) was set, ensure the systemd user timer
                // runs at least as frequently (best-effort, non-fatal if systemd is unavailable).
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
                    let mut saved_cover: Option<PathBuf> = None;
                    if let Some(custom) = custom_cover_path {
                        if let Ok(dest) = steam::install_custom_cover(mgr.paths(), &entry.id, &custom)
                        {
                            saved_cover = Some(dest);
                        }
                    } else if fetch_steam_cover
                        && let Some(appid) = steam_appid
                        && let Ok(dest) = steam::download_steam_cover(
                            mgr.paths(),
                            &entry.id,
                            appid,
                            tiny_image_fallback.as_deref(),
                        )
                        .await
                    {
                        saved_cover = Some(dest);
                    }

                    if let Some(ref cpath) = saved_cover {
                        let _ = mgr.update_game_metadata(
                            &entry.id,
                            None,
                            None,
                            None,
                            None,
                            Some(Some(cpath.clone())),
                        );
                        emit(
                            tx,
                            ctx,
                            WorkerEvent::CoverUpdated {
                                game_id: entry.id.clone(),
                            },
                        );
                    }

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
                        BackupOutcome::SkippedUnchanged { .. } => {
                            emit_toast(
                                tx,
                                ctx,
                                ToastLevel::Info,
                                format!("'{game_id}' unchanged (BLAKE3 dedup skipped)"),
                            );
                        }
                        BackupOutcome::SkippedUnlinked { .. } => {
                            emit_toast(
                                tx,
                                ctx,
                                ToastLevel::Info,
                                format!("'{game_id}' is unlinked"),
                            );
                        }
                    }

                    if sync_after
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
                mgr.backup_all()
            })
            .await;

            match backup_res {
                Ok(Ok(outcomes)) => {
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

                    emit_toast(
                        tx,
                        ctx,
                        ToastLevel::Success,
                        format!(
                            "Backup complete: {created} created, {skipped} unchanged, {unlinked} unlinked"
                        ),
                    );

                    let has_vault = SaveManager::from_env()
                        .ok()
                        .and_then(|m| m.load_config().ok())
                        .and_then(|c| c.vault)
                        .is_some();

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
            let mut merged: BTreeMap<String, RestoreVersionItem> = BTreeMap::new();

            if let Ok(mgr) = SaveManager::from_env() {
                if let Ok(summaries) = mgr.list_games()
                    && let Some(g) = summaries.into_iter().find(|s| s.entry.id == game_id)
                {
                    for b in g.local_backups {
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
                }

                if let Ok(cfg) = mgr.load_config()
                    && let Some(v) = cfg.vault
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
                        Err(e) => emit_toast(
                            tx,
                            ctx,
                            ToastLevel::Error,
                            format!("Restore failed: {e}"),
                        ),
                    }
                }
                Err(e) => emit_toast(tx, ctx, ToastLevel::Error, format!("Init error: {e}")),
            }
            emit(tx, ctx, WorkerEvent::Busy(None));
        }

        WorkerRequest::SaveVaultConfig { config } => {
            emit(tx, ctx, WorkerEvent::Busy(Some("Saving cloud config...".into())));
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
                        emit_toast(tx, ctx, ToastLevel::Error, format!("Save config failed: {e}"));
                    } else {
                        match mgr.pull_configured_vault(Some(&vault_name)).await {
                            Ok(report) => {
                                // Best-effort auto-download Steam covers for newly pulled games with steam_appid.
                                if let Ok(app_cfg) = mgr.load_config()
                                    && app_cfg.settings.auto_fetch_steam_covers
                                {
                                    for g in &app_cfg.games {
                                        if let Some(appid) = g.steam_appid
                                            && !mgr.paths().game_cover_file(&g.id).exists()
                                            && let Ok(dest) = steam::download_steam_cover(
                                                mgr.paths(),
                                                &g.id,
                                                appid,
                                                None,
                                            )
                                            .await
                                        {
                                            let _ = mgr.update_game_metadata(
                                                &g.id,
                                                None,
                                                None,
                                                None,
                                                None,
                                                Some(Some(dest)),
                                            );
                                        }
                                    }
                                }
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
                    Err(e) => {
                        emit_toast(tx, ctx, ToastLevel::Error, format!("Cloud sync failed: {e}"))
                    }
                },
                Err(e) => emit_toast(tx, ctx, ToastLevel::Error, format!("Init error: {e}")),
            }
            emit(tx, ctx, WorkerEvent::Busy(None));
        }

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
                if let Err(e) = Command::new("xdg-open").arg(&dir).spawn() {
                    emit_toast(
                        tx,
                        ctx,
                        ToastLevel::Error,
                        format!("Could not open folder '{}': {e}", dir.display()),
                    );
                }
            }
        }

        WorkerRequest::OpenFolder { path } => {
            let target = if path.is_file() {
                path.parent().map(PathBuf::from).unwrap_or(path)
            } else {
                path
            };
            if let Err(e) = Command::new("xdg-open").arg(&target).spawn() {
                emit_toast(
                    tx,
                    ctx,
                    ToastLevel::Error,
                    format!("Could not open folder '{}': {e}", target.display()),
                );
            }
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
                    emit(tx, ctx, WorkerEvent::CoverCacheCleared);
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

        WorkerRequest::ExportSetupToken {
            options,
            master_passphrase,
        } => {
            emit(tx, ctx, WorkerEvent::Busy(Some("Generating setup token...".into())));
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
            emit(tx, ctx, WorkerEvent::Busy(Some("Decoding setup token...".into())));
            let res = tokio::task::spawn_blocking(move || {
                setup_token::decode_setup_token(&token, master_passphrase.as_deref())
            })
            .await;

            match res {
                Ok(Ok((payload, preview))) => {
                    emit(
                        tx,
                        ctx,
                        WorkerEvent::SetupTokenDecoded {
                            payload: Box::new(payload),
                            preview,
                        },
                    );
                }
                Ok(Err(e)) => emit_toast(tx, ctx, ToastLevel::Error, format!("Decode failed: {e}")),
                Err(e) => emit_toast(tx, ctx, ToastLevel::Error, format!("Worker panic: {e}")),
            }
            emit(tx, ctx, WorkerEvent::Busy(None));
        }

        WorkerRequest::ApplySetupToken { payload, mode } => {
            emit(tx, ctx, WorkerEvent::Busy(Some("Applying setup token...".into())));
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
                    "Chưa có GitHub OAuth Client ID (bật Developer Mode > Cài đặt để nhập Client ID hoặc đặt biến SAVE_MANAGER_GITHUB_CLIENT_ID)",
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
                    let _ = Command::new("xdg-open")
                        .arg(&challenge.verification_uri)
                        .spawn();
                    emit(tx, ctx, WorkerEvent::GitHubDeviceChallenge(challenge.clone()));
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

        WorkerRequest::QuickPullFromCloud => {
            emit(tx, ctx, WorkerEvent::Busy(Some("Loading games from cloud...".into())));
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
                                    if let Ok(app_cfg) = mgr.load_config()
                                        && app_cfg.settings.auto_fetch_steam_covers
                                    {
                                        for g in &app_cfg.games {
                                            if let Some(appid) = g.steam_appid
                                                && !mgr.paths().game_cover_file(&g.id).exists()
                                                && let Ok(dest) = steam::download_steam_cover(
                                                    mgr.paths(),
                                                    &g.id,
                                                    appid,
                                                    None,
                                                )
                                                .await
                                            {
                                                let _ = mgr.update_game_metadata(
                                                    &g.id,
                                                    None,
                                                    None,
                                                    None,
                                                    None,
                                                    Some(Some(dest)),
                                                );
                                            }
                                        }
                                    }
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
                                        emit(
                                            tx,
                                            ctx,
                                            WorkerEvent::SnapshotLoaded(Box::new(snap)),
                                        );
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
                let mut cfg = mgr.load_config()?;
                cfg.vault = None;
                mgr.save_config(&cfg)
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

        WorkerRequest::OpenUrl { url } => {
            let _ = Command::new("xdg-open").arg(&url).spawn();
        }
    }
}

async fn poll_game_exits(
    prev_running: &mut HashSet<String>,
    tx: &Sender<WorkerEvent>,
    ctx: &egui::Context,
) {
    let Ok(mgr) = SaveManager::from_env() else {
        return;
    };
    let Ok(cfg) = mgr.load_config() else {
        return;
    };
    if !cfg.games.iter().any(|g| g.is_linked() && g.backup_on_exit) {
        prev_running.clear();
        return;
    }

    let current = process_watch::detect_running_games(&cfg.games);
    let exited: Vec<String> = prev_running
        .iter()
        .filter(|id| !current.contains(*id))
        .cloned()
        .collect();
    *prev_running = current;

    if exited.is_empty() {
        return;
    }

    // Brief grace delay so the game finishes flushing save files to disk before archiving.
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
