use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc::{self, Receiver, Sender};

use eframe::egui;
use save_manager_core::{
    AppSettings, BackupOutcome, SaveManager, SteamSearchItem, StorageMetrics, VaultConfig,
    build_storage, metrics, scheduler, steam, vault,
};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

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
            .name("save-manager-worker".to_string())
            .spawn(move || {
                // Single-threaded Tokio runtime with minimal blocking pool to keep RAM footprint tiny.
                let rt = tokio::runtime::Builder::new_current_thread()
                    .max_blocking_threads(2)
                    .enable_all()
                    .build()
                    .expect("failed creating tokio runtime for GUI worker");

                rt.block_on(async move {
                    while let Some(req) = req_rx.recv().await {
                        handle_request(req, &evt_tx, &ctx).await;
                    }
                });
            })
            .expect("failed spawning save-manager worker thread");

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

async fn load_snapshot(fetch_cloud_manifest: bool) -> save_manager_core::Result<DashboardSnapshot> {
    let mgr = SaveManager::from_env()?;
    let games = mgr.list_games()?;
    let cfg = mgr.load_config()?;
    let sched = scheduler::schedule_status(mgr.paths()).ok();
    let storage_metrics = metrics::compute_storage_metrics(mgr.paths()).unwrap_or_default();

    let remote_manifest = if fetch_cloud_manifest {
        if let Some(ref v) = cfg.vault {
            match build_storage(&v.backend) {
                Ok(storage) => vault::fetch_manifest(storage.as_ref(), &v.vault_name)
                    .await
                    .ok()
                    .flatten(),
                Err(_) => None,
            }
        } else {
            None
        }
    } else {
        None
    };

    Ok(DashboardSnapshot {
        games,
        vault_config: cfg.vault,
        settings: cfg.settings,
        remote_manifest,
        schedule_status: sched,
        storage_metrics,
    })
}

async fn handle_request(req: WorkerRequest, tx: &Sender<WorkerEvent>, ctx: &egui::Context) {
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
                Ok::<_, save_manager_core::SaveManagerError>((mgr, entry))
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
                let entry = mgr.update_game_metadata(
                    &gid,
                    Some(new_name),
                    Some(ignore_patterns),
                    Some(max_backups),
                    Some(steam_appid),
                    None,
                )?;
                Ok::<_, save_manager_core::SaveManagerError>((mgr, entry))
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
                Ok::<_, save_manager_core::SaveManagerError>((freed, m))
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
                Ok::<_, save_manager_core::SaveManagerError>((freed, m))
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
    }
}
