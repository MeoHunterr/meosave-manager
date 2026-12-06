use std::fs;
use std::path::Path;

use meosave_manager_core::archive::{copy_path_recursive, extract_archive};
use meosave_manager_core::crypto;
use meosave_manager_core::metrics;
use meosave_manager_core::setup_token;
use meosave_manager_core::storage::{CloudStorage, GitHubStorage, OpendalStorage};
use meosave_manager_core::{
    AppConfig, AppPaths, AppSettings, BackupOutcome, CloudBackendConfig, EncryptionConfig,
    GameStatus, Language, SaveManager, SaveManagerError, TokenApplyMode, TokenExportOptions,
    VaultConfig, ViewMode, scheduler, vault,
};
use tempfile::TempDir;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

fn create_complex_save_dir(dir: &Path) {
    fs::create_dir_all(dir.join("slot1/world")).unwrap();
    fs::create_dir_all(dir.join("cache/shaders")).unwrap();

    fs::write(
        dir.join("profile.dat"),
        b"PROFILE_V1_BINARY\x00\x01\x02\xFF",
    )
    .unwrap();
    fs::write(dir.join("slot1/save.sav"), b"LEVEL=42;GOLD=9999").unwrap();
    fs::write(dir.join("slot1/world/chunk_0.bin"), vec![0xAB; 4096]).unwrap();

    fs::write(dir.join("debug.log"), b"verbose log output").unwrap();
    fs::write(dir.join("slot1/crash.tmp"), b"temp dump").unwrap();
    fs::write(dir.join("cache/shaders/dxvk.bin"), b"cached shader").unwrap();

    #[cfg(unix)]
    {
        fs::set_permissions(dir.join("profile.dat"), fs::Permissions::from_mode(0o600)).unwrap();
        fs::set_permissions(
            dir.join("slot1/save.sav"),
            fs::Permissions::from_mode(0o640),
        )
        .unwrap();
        fs::set_permissions(
            dir.join("slot1/world/chunk_0.bin"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
    }
}

#[test]
fn test_add_single_file_and_complex_dir_with_ignores_and_0600_config() {
    let home = TempDir::new().unwrap();
    let paths = AppPaths::from_root(home.path());
    let mgr = SaveManager::with_paths(paths.clone());

    let single_file = home.path().join("games/celeste/0.celeste");
    fs::create_dir_all(single_file.parent().unwrap()).unwrap();
    fs::write(
        &single_file,
        b"<SaveData><Strawberries>175</Strawberries></SaveData>",
    )
    .unwrap();

    let g_file = mgr
        .add_game("Celeste", &single_file, vec![], None)
        .expect("add single file game");
    assert_eq!(g_file.id, "celeste");
    assert!(!g_file.is_dir);
    assert_eq!(g_file.max_backups, 5);
    assert_eq!(g_file.status(), GameStatus::Linked);

    let complex_dir = home.path().join("games/hollow-knight");
    create_complex_save_dir(&complex_dir);

    let g_dir = mgr
        .add_game(
            "Hollow Knight",
            &complex_dir,
            vec!["*.log".into(), "*.tmp".into(), "cache".into()],
            Some(4),
        )
        .expect("add complex dir game");
    assert_eq!(g_dir.id, "hollow-knight");
    assert!(g_dir.is_dir);
    assert_eq!(g_dir.max_backups, 4);

    let cfg_path = paths.config_file();
    assert!(cfg_path.exists());
    #[cfg(unix)]
    {
        let mode = fs::metadata(&cfg_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "config.json must have 0600 permissions");
    }

    let outcome = mgr.backup_game("hollow-knight").unwrap();
    let archive_path = match outcome {
        BackupOutcome::Created { archive_path, .. } => archive_path,
        other => panic!("expected Created, got {other:?}"),
    };

    let inspect_dir = TempDir::new().unwrap();
    let extracted = inspect_dir.path().join("extracted");
    extract_archive(&archive_path, &extracted, true).unwrap();

    assert!(extracted.join("profile.dat").exists());
    assert!(extracted.join("slot1/save.sav").exists());
    assert!(extracted.join("slot1/world/chunk_0.bin").exists());
    assert!(!extracted.join("debug.log").exists());
    assert!(!extracted.join("slot1/crash.tmp").exists());
    assert!(!extracted.join("cache").exists());
}

#[test]
fn test_blake3_deduplication_skips_unchanged_and_ignored_edits() {
    let home = TempDir::new().unwrap();
    let mgr = SaveManager::with_paths(AppPaths::from_root(home.path()));

    let save_dir = home.path().join("saves/elden-ring");
    create_complex_save_dir(&save_dir);

    mgr.add_game(
        "Elden Ring",
        &save_dir,
        vec!["*.log".into(), "*.tmp".into(), "cache".into()],
        Some(5),
    )
    .unwrap();

    let first = mgr.backup_game("elden-ring").unwrap();
    let first_hash = match first {
        BackupOutcome::Created { version, .. } => version.hash,
        other => panic!("expected Created on first backup, got {other:?}"),
    };

    let second = mgr.backup_game("elden-ring").unwrap();
    match second {
        BackupOutcome::SkippedUnchanged { hash, .. } => assert_eq!(hash, first_hash),
        other => panic!("expected SkippedUnchanged on second backup, got {other:?}"),
    }

    fs::write(
        save_dir.join("debug.log"),
        b"completely different log content",
    )
    .unwrap();
    fs::write(save_dir.join("new_temp.tmp"), b"new temp file").unwrap();
    fs::write(save_dir.join("cache/shaders/new.bin"), b"new shader").unwrap();

    let third = mgr.backup_game("elden-ring").unwrap();
    assert!(matches!(third, BackupOutcome::SkippedUnchanged { .. }));

    fs::write(save_dir.join("slot1/save.sav"), b"LEVEL=43;GOLD=12000").unwrap();
    let fourth = mgr.backup_game("elden-ring").unwrap();
    match fourth {
        BackupOutcome::Created { version, .. } => assert_ne!(version.hash, first_hash),
        other => panic!("expected Created after save modification, got {other:?}"),
    }

    let summary = mgr.list_games().unwrap();
    assert_eq!(summary[0].local_backups.len(), 2);
}

#[tokio::test]
async fn test_rolling_backup_keeps_exact_max_backups_local_and_cloud() {
    let home = TempDir::new().unwrap();
    let paths = AppPaths::from_root(home.path());
    let mgr = SaveManager::with_paths(paths.clone());
    let cloud = OpendalStorage::memory().unwrap();

    let save_file = home.path().join("saves/hades.sav");
    fs::create_dir_all(save_file.parent().unwrap()).unwrap();
    fs::write(&save_file, b"run-0").unwrap();

    mgr.add_game("Hades", &save_file, vec![], Some(3)).unwrap();

    let mut created_timestamps = Vec::new();
    for i in 1..=5 {
        fs::write(&save_file, format!("run-state-version-{i}")).unwrap();
        let outcome = mgr.backup_game("hades").unwrap();
        match outcome {
            BackupOutcome::Created { version, .. } => created_timestamps.push(version.timestamp),
            other => panic!("expected Created on iteration {i}, got {other:?}"),
        }
        vault::push_vault(&paths, &cloud, "main-vault", Some("hades"), None)
            .await
            .unwrap();
    }

    let expected_kept = &created_timestamps[2..5];
    let summaries = mgr.list_games().unwrap();
    let local_ts: Vec<String> = summaries[0]
        .local_backups
        .iter()
        .map(|b| b.timestamp.clone())
        .collect();
    assert_eq!(local_ts, expected_kept);

    let local_archive_count = fs::read_dir(paths.game_backups_dir("hades"))
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tar.zst"))
        .count();
    assert_eq!(local_archive_count, 3);

    let manifest = vault::fetch_manifest(&cloud, "main-vault")
        .await
        .unwrap()
        .expect("manifest exists");
    let remote_ts: Vec<String> = manifest.games["hades"]
        .backups
        .iter()
        .map(|b| b.timestamp.clone())
        .collect();
    assert_eq!(remote_ts, expected_kept);

    let remote_files = cloud.list("vault/main-vault/saves/hades/").await.unwrap();
    assert_eq!(remote_files.len(), 3);

    mgr.restore_game_with_storage("hades", Some(&expected_kept[0]), None, None, None)
        .await
        .unwrap();
    assert_eq!(
        fs::read_to_string(&save_file).unwrap(),
        "run-state-version-3"
    );
}

#[tokio::test]
async fn test_tar_zst_permissions_safe_restore_and_exdev_fallback_copy() {
    let home = TempDir::new().unwrap();
    let paths = AppPaths::from_root(home.path());
    let mgr = SaveManager::with_paths(paths.clone());

    let save_dir = home.path().join("saves/stardew");
    create_complex_save_dir(&save_dir);

    mgr.add_game(
        "Stardew Valley",
        &save_dir,
        vec!["*.log".into(), "*.tmp".into(), "cache".into()],
        Some(5),
    )
    .unwrap();
    mgr.backup_game("stardew-valley").unwrap();

    fs::write(save_dir.join("profile.dat"), b"CORRUPTED_DATA").unwrap();
    fs::write(
        save_dir.join("stray_file.txt"),
        b"should disappear on restore",
    )
    .unwrap();
    fs::remove_file(save_dir.join("slot1/save.sav")).unwrap();

    let restore = mgr
        .restore_game_with_storage("stardew-valley", None, None, None, None)
        .await
        .unwrap();

    assert_eq!(
        fs::read(save_dir.join("profile.dat")).unwrap(),
        b"PROFILE_V1_BINARY\x00\x01\x02\xFF"
    );
    assert_eq!(
        fs::read(save_dir.join("slot1/save.sav")).unwrap(),
        b"LEVEL=42;GOLD=9999"
    );
    assert_eq!(
        fs::read(save_dir.join("slot1/world/chunk_0.bin")).unwrap(),
        vec![0xAB; 4096]
    );
    assert!(!save_dir.join("stray_file.txt").exists());

    #[cfg(unix)]
    {
        assert_eq!(
            fs::metadata(save_dir.join("profile.dat"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(save_dir.join("slot1/save.sav"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o640
        );
        assert_eq!(
            fs::metadata(save_dir.join("slot1/world/chunk_0.bin"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o755
        );
    }

    let snap_path = restore
        .safety_snapshot
        .expect("safety snapshot should be created");
    assert!(snap_path.exists());
    assert!(snap_path.starts_with(paths.safety_snapshots_dir("stardew-valley")));

    let snap_verify_dir = TempDir::new().unwrap();
    let snap_extracted = snap_verify_dir.path().join("snap");
    extract_archive(&snap_path, &snap_extracted, true).unwrap();
    assert_eq!(
        fs::read(snap_extracted.join("profile.dat")).unwrap(),
        b"CORRUPTED_DATA"
    );
    assert_eq!(
        fs::read(snap_extracted.join("stray_file.txt")).unwrap(),
        b"should disappear on restore"
    );

    let copy_dst_root = TempDir::new().unwrap();
    let copy_dst = copy_dst_root.path().join("copied_save");
    copy_path_recursive(&save_dir, &copy_dst).unwrap();
    assert_eq!(
        fs::read(copy_dst.join("slot1/world/chunk_0.bin")).unwrap(),
        vec![0xAB; 4096]
    );
    #[cfg(unix)]
    {
        assert_eq!(
            fs::metadata(copy_dst.join("profile.dat"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(copy_dst.join("slot1/world/chunk_0.bin"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o755
        );
    }
}

#[tokio::test]
async fn test_optional_aes_gcm_argon2_cloud_encryption_roundtrip() {
    let machine_a_dir = TempDir::new().unwrap();
    let machine_b_dir = TempDir::new().unwrap();
    let paths_a = AppPaths::from_root(machine_a_dir.path());
    let paths_b = AppPaths::from_root(machine_b_dir.path());
    let mgr_a = SaveManager::with_paths(paths_a.clone());
    let mgr_b = SaveManager::with_paths(paths_b.clone());
    let cloud = OpendalStorage::memory().unwrap();

    let secret_save = machine_a_dir.path().join("saves/cyberpunk.dat");
    fs::create_dir_all(secret_save.parent().unwrap()).unwrap();
    fs::write(&secret_save, b"SENSITIVE_NIGHT_CITY_SAVE_PAYLOAD").unwrap();

    mgr_a
        .add_game("Cyberpunk", &secret_save, vec![], Some(5))
        .unwrap();
    mgr_a.backup_game("cyberpunk").unwrap();

    let passphrase = "correct-horse-battery-staple";
    vault::push_vault(&paths_a, &cloud, "encrypted-vault", None, Some(passphrase))
        .await
        .unwrap();

    let manifest = vault::fetch_manifest(&cloud, "encrypted-vault")
        .await
        .unwrap()
        .unwrap();
    let remote_ver = &manifest.games["cyberpunk"].backups[0];
    assert!(remote_ver.encrypted);
    assert!(remote_ver.filename.ends_with(".tar.zst.enc"));

    let remote_bytes = cloud
        .get(&vault::save_remote_path(
            "encrypted-vault",
            "cyberpunk",
            &remote_ver.filename,
        ))
        .await
        .unwrap();
    assert!(crypto::is_encrypted_payload(&remote_bytes));
    assert!(zstd::stream::decode_all(remote_bytes.as_slice()).is_err());

    vault::pull_vault(&paths_b, &cloud, "encrypted-vault")
        .await
        .unwrap();
    let dest_b = machine_b_dir.path().join("restored/cyberpunk.dat");
    mgr_b.link_game("cyberpunk", &dest_b).unwrap();

    let wrong_err = mgr_b
        .restore_game_with_storage(
            "cyberpunk",
            None,
            Some(&cloud),
            Some("encrypted-vault"),
            Some("wrong-passphrase"),
        )
        .await
        .unwrap_err();
    assert!(matches!(wrong_err, SaveManagerError::Crypto(_)));

    let missing_err = mgr_b
        .restore_game_with_storage(
            "cyberpunk",
            None,
            Some(&cloud),
            Some("encrypted-vault"),
            None,
        )
        .await
        .unwrap_err();
    assert!(matches!(missing_err, SaveManagerError::Crypto(_)));

    let ok = mgr_b
        .restore_game_with_storage(
            "cyberpunk",
            None,
            Some(&cloud),
            Some("encrypted-vault"),
            Some(passphrase),
        )
        .await
        .unwrap();
    assert!(ok.downloaded_from_cloud);
    assert_eq!(
        fs::read(&dest_b).unwrap(),
        b"SENSITIVE_NIGHT_CITY_SAVE_PAYLOAD"
    );
}

async fn run_cross_machine_sync_scenario(cloud: &dyn CloudStorage) {
    let machine_a = TempDir::new().unwrap();
    let machine_b = TempDir::new().unwrap();
    let paths_a = AppPaths::from_root(machine_a.path());
    let paths_b = AppPaths::from_root(machine_b.path());
    let mgr_a = SaveManager::with_paths(paths_a.clone());
    let mgr_b = SaveManager::with_paths(paths_b.clone());

    let file_a = machine_a.path().join("steam/terraria/player1.plr");
    fs::create_dir_all(file_a.parent().unwrap()).unwrap();
    fs::write(&file_a, b"TERRARIA_HERO_DATA_V9").unwrap();
    #[cfg(unix)]
    fs::set_permissions(&file_a, fs::Permissions::from_mode(0o600)).unwrap();

    let dir_a = machine_a.path().join("steam/bg3");
    create_complex_save_dir(&dir_a);

    mgr_a
        .add_game("Terraria", &file_a, vec![], Some(5))
        .unwrap();
    mgr_a
        .add_game(
            "Baldurs Gate 3",
            &dir_a,
            vec!["*.log".into(), "*.tmp".into(), "cache".into()],
            Some(5),
        )
        .unwrap();

    mgr_a.backup_all().unwrap();
    let push_report = vault::push_vault(&paths_a, cloud, "steamdeck-vault", None, None)
        .await
        .unwrap();
    assert_eq!(push_report.games_synced, 2);
    assert_eq!(push_report.uploaded_backups, 2);

    assert!(mgr_b.list_games().unwrap().is_empty());

    let vaults = vault::list_vaults(cloud).await.unwrap();
    assert_eq!(vaults, vec!["steamdeck-vault".to_string()]);

    let pull_report = vault::pull_vault(&paths_b, cloud, "steamdeck-vault")
        .await
        .unwrap();
    assert_eq!(pull_report.total_games_in_vault, 2);
    assert_eq!(pull_report.newly_added_unlinked.len(), 2);

    let games_b = mgr_b.list_games().unwrap();
    assert_eq!(games_b.len(), 2);
    for g in &games_b {
        assert_eq!(g.entry.status(), GameStatus::Unlinked);
        assert!(g.entry.local_path.is_none());
    }

    let unlinked_err = mgr_b
        .restore_game_with_storage("terraria", None, Some(cloud), Some("steamdeck-vault"), None)
        .await
        .unwrap_err();
    assert!(matches!(unlinked_err, SaveManagerError::GameUnlinked(_)));

    let new_file_b = machine_b.path().join("new_home/terraria/hero_restored.plr");
    let new_dir_b = machine_b.path().join("new_home/bg3_saves");
    mgr_b.link_game("terraria", &new_file_b).unwrap();
    mgr_b.link_game("baldurs-gate-3", &new_dir_b).unwrap();

    let res_file = mgr_b
        .restore_game_with_storage("terraria", None, Some(cloud), Some("steamdeck-vault"), None)
        .await
        .unwrap();
    assert!(res_file.downloaded_from_cloud);
    assert_eq!(fs::read(&new_file_b).unwrap(), b"TERRARIA_HERO_DATA_V9");
    #[cfg(unix)]
    assert_eq!(
        fs::metadata(&new_file_b).unwrap().permissions().mode() & 0o777,
        0o600
    );

    let res_dir = mgr_b
        .restore_game_with_storage(
            "baldurs-gate-3",
            None,
            Some(cloud),
            Some("steamdeck-vault"),
            None,
        )
        .await
        .unwrap();
    assert!(res_dir.downloaded_from_cloud);
    assert_eq!(
        fs::read(new_dir_b.join("profile.dat")).unwrap(),
        b"PROFILE_V1_BINARY\x00\x01\x02\xFF"
    );
    assert_eq!(
        fs::read(new_dir_b.join("slot1/save.sav")).unwrap(),
        b"LEVEL=42;GOLD=9999"
    );
    assert_eq!(
        fs::read(new_dir_b.join("slot1/world/chunk_0.bin")).unwrap(),
        vec![0xAB; 4096]
    );
    assert!(!new_dir_b.join("debug.log").exists());
    assert!(!new_dir_b.join("cache").exists());
}

#[tokio::test]
async fn test_cross_machine_vault_sync_with_memory_backend() {
    let cloud = OpendalStorage::memory().unwrap();
    cloud.test_connection().await.unwrap();
    run_cross_machine_sync_scenario(&cloud).await;
}

#[tokio::test]
async fn test_cross_machine_vault_sync_with_fs_backend() {
    let cloud_dir = TempDir::new().unwrap();
    let cloud = OpendalStorage::fs(cloud_dir.path()).unwrap();
    cloud.test_connection().await.unwrap();
    run_cross_machine_sync_scenario(&cloud).await;
}

#[tokio::test]
async fn test_vault_push_merges_existing_cloud_manifest_without_overwriting() {
    let machine_a = TempDir::new().unwrap();
    let machine_b = TempDir::new().unwrap();
    let paths_a = AppPaths::from_root(machine_a.path());
    let paths_b = AppPaths::from_root(machine_b.path());
    let mgr_a = SaveManager::with_paths(paths_a.clone());
    let mgr_b = SaveManager::with_paths(paths_b.clone());
    let cloud = OpendalStorage::memory().unwrap();

    let save_a = machine_a.path().join("game_a.sav");
    fs::write(&save_a, b"SAVE_FROM_MACHINE_A").unwrap();
    mgr_a.add_game("Game A", &save_a, vec![], Some(5)).unwrap();
    mgr_a.backup_game("game-a").unwrap();
    vault::push_vault(&paths_a, &cloud, "shared-vault", None, None)
        .await
        .unwrap();

    let save_b = machine_b.path().join("game_b.sav");
    fs::write(&save_b, b"SAVE_FROM_MACHINE_B").unwrap();
    mgr_b.add_game("Game B", &save_b, vec![], Some(5)).unwrap();
    mgr_b.backup_game("game-b").unwrap();
    vault::push_vault(&paths_b, &cloud, "shared-vault", None, None)
        .await
        .unwrap();

    let manifest = vault::fetch_manifest(&cloud, "shared-vault")
        .await
        .unwrap()
        .expect("merged manifest");
    assert!(manifest.games.contains_key("game-a"));
    assert!(manifest.games.contains_key("game-b"));
    assert_eq!(manifest.games["game-a"].backups.len(), 1);
    assert_eq!(manifest.games["game-b"].backups.len(), 1);
}

#[test]
fn test_systemd_unit_and_timer_generation_immutable_safe() {
    let home = TempDir::new().unwrap();
    let paths = AppPaths::from_root(home.path());

    fs::create_dir_all(&paths.local_bin_dir).unwrap();
    let expected_bin = paths.local_bin_dir.join("meosave-manager-cli");
    fs::write(&expected_bin, b"#!/bin/sh\n").unwrap();

    let units = scheduler::write_unit_files(&paths, 2, None).unwrap();
    assert!(units.service_path.exists());
    assert!(units.timer_path.exists());
    assert_eq!(units.exec_binary, expected_bin);

    assert!(units.service_content.contains("[Unit]"));
    assert!(units.service_content.contains("[Service]"));
    assert!(units.service_content.contains("Type=oneshot"));
    assert!(units.service_content.contains(&format!(
        "ExecStart={} backup --scheduled",
        expected_bin.display()
    )));
    assert!(!units.service_content.contains("/usr/"));
    assert!(!units.service_content.contains("/opt/"));
    assert!(!units.service_content.contains("/etc/"));

    assert!(units.timer_content.contains("[Unit]"));
    assert!(units.timer_content.contains("[Timer]"));
    assert!(units.timer_content.contains("OnBootSec=10min"));
    assert!(units.timer_content.contains("OnUnitActiveSec=2h"));
    assert!(units.timer_content.contains("Persistent=true"));
    assert!(units.timer_content.contains("[Install]"));
    assert!(units.timer_content.contains("WantedBy=timers.target"));

    let err = scheduler::write_unit_files(&paths, 0, None).unwrap_err();
    assert!(matches!(err, SaveManagerError::Schedule(_)));

    let appimage_service = scheduler::generate_service_unit_with_mode(
        Path::new("/home/gamer/Applications/meosave-manager-x86_64.AppImage"),
        true,
    )
    .unwrap();
    assert!(appimage_service.contains(
        "ExecStart=/home/gamer/Applications/meosave-manager-x86_64.AppImage cli backup --scheduled"
    ));
}

#[tokio::test]
async fn test_github_backend_downloads_large_raw_binary_with_github_raw_header() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let expected_payload: Vec<u8> = (0..(1536 * 1024)).map(|i| (i % 251) as u8).collect();
    let payload_for_server = expected_payload.clone();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server_task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut req_buf = vec![0u8; 4096];
        let n = socket.read(&mut req_buf).await.unwrap();
        let req_text = String::from_utf8_lossy(&req_buf[..n]).to_string();

        let lower = req_text.to_ascii_lowercase();
        assert!(
            lower.contains("accept: application/vnd.github.raw"),
            "Expected raw accept header, got:\n{req_text}"
        );
        assert!(
            lower.contains("authorization: bearer test-pat-token"),
            "Expected bearer token header, got:\n{req_text}"
        );

        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            payload_for_server.len()
        );
        socket.write_all(header.as_bytes()).await.unwrap();
        socket.write_all(&payload_for_server).await.unwrap();
        socket.shutdown().await.unwrap();
    });

    let gh = GitHubStorage::with_api_base(
        "test-pat-token",
        "octocat",
        "game-saves",
        "main",
        format!("http://{addr}"),
    )
    .unwrap();

    let downloaded = gh
        .get("vault/my-vault/saves/elden-ring/20261201T120000000Z.tar.zst")
        .await
        .unwrap();
    server_task.await.unwrap();

    assert_eq!(downloaded.len(), expected_payload.len());
    assert_eq!(downloaded, expected_payload);
}

#[test]
fn test_app_settings_backward_compat_and_persistence() {
    let legacy_json = r#"{
        "version": 1,
        "games": [
            {
                "id": "celeste",
                "name": "Celeste",
                "local_path": "/tmp/celeste.sav",
                "is_dir": false,
                "ignore_patterns": [],
                "max_backups": 5,
                "last_hash": null,
                "last_backup_at": null
            }
        ],
        "vault": null
    }"#;

    let parsed: AppConfig = serde_json::from_str(legacy_json).expect("legacy config must parse");
    assert_eq!(parsed.games.len(), 1);
    assert_eq!(parsed.games[0].steam_appid, None);
    assert_eq!(parsed.games[0].cover_path, None);
    assert_eq!(parsed.settings, AppSettings::default());
    assert!(!parsed.settings.developer_mode);
    assert_eq!(parsed.settings.github_oauth_client_id, None);

    let home = TempDir::new().unwrap();
    let paths = AppPaths::from_root(home.path());
    let mgr = SaveManager::with_paths(paths.clone());

    let custom = AppSettings {
        language: Language::En,
        view_mode: ViewMode::List,
        default_max_backups: 8,
        default_ignore_patterns: vec!["*.bak".into(), "cache".into()],
        auto_sync_on_manual_backup: false,
        auto_fetch_steam_covers: false,
        developer_mode: true,
        github_oauth_client_id: Some("Ov23liTestClient".into()),
    };
    mgr.update_settings(custom.clone()).unwrap();

    let reloaded = mgr.load_config().unwrap();
    assert_eq!(reloaded.settings, custom);

    #[cfg(unix)]
    {
        let mode = fs::metadata(paths.config_file())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
}

#[tokio::test]
async fn test_storage_metrics_rss_and_cleanup_utilities() {
    let home = TempDir::new().unwrap();
    let paths = AppPaths::from_root(home.path());
    let mgr = SaveManager::with_paths(paths.clone());

    let save_file = home.path().join("save.dat");
    fs::write(&save_file, b"GAME_SAVE_DATA_1234567890").unwrap();
    mgr.add_game("Metrics Game", &save_file, vec![], Some(5))
        .unwrap();
    mgr.backup_game("metrics-game").unwrap();
    fs::write(&save_file, b"MODIFIED_BEFORE_RESTORE").unwrap();
    mgr.restore_game_with_storage("metrics-game", None, None, None, None)
        .await
        .unwrap();

    fs::create_dir_all(paths.covers_dir()).unwrap();
    fs::write(paths.game_cover_file("metrics-game"), vec![0xFF; 2048]).unwrap();

    let m = metrics::compute_storage_metrics(&paths).unwrap();
    assert_eq!(m.total_games, 1);
    assert_eq!(m.total_backup_files, 1);
    assert!(m.backups_bytes > 0);
    assert_eq!(m.safety_snapshot_files, 1);
    assert!(m.safety_snapshots_bytes > 0);
    assert_eq!(m.cover_files, 1);
    assert_eq!(m.covers_bytes, 2048);

    let rss = metrics::read_process_rss_bytes().expect("VmRSS should be readable on Linux");
    assert!(rss > 0);

    let freed_covers = metrics::clear_cover_cache(&paths).unwrap();
    assert_eq!(freed_covers, 2048);
    let freed_snaps = metrics::clear_safety_snapshots(&paths).unwrap();
    assert!(freed_snaps > 0);

    let after = metrics::compute_storage_metrics(&paths).unwrap();
    assert_eq!(after.cover_files, 0);
    assert_eq!(after.safety_snapshot_files, 0);
    assert_eq!(after.total_backup_files, 1);
}

#[test]
fn test_portable_setup_token_encrypted_and_plain_roundtrip() {
    let home = TempDir::new().unwrap();
    let mgr = SaveManager::with_paths(AppPaths::from_root(home.path()));

    let save_file = home.path().join("hk.sav");
    fs::write(&save_file, b"hk").unwrap();
    mgr.add_game("Hollow Knight", &save_file, vec!["*.log".into()], Some(7))
        .unwrap();
    mgr.update_game_metadata("hollow-knight", None, None, None, Some(Some(367520)), None)
        .unwrap();
    mgr.set_vault_config(VaultConfig {
        vault_name: "main-pc".into(),
        backend: CloudBackendConfig::S3 {
            endpoint: "https://acct123.r2.cloudflarestorage.com".into(),
            region: "auto".into(),
            bucket: "game-saves".into(),
            access_key: "AKIA_TEST".into(),
            secret_key: "SECRET_TEST".into(),
            root_path: None,
        },
        encryption: EncryptionConfig {
            enabled: true,
            passphrase: Some("vault-secret-123".into()),
        },
    })
    .unwrap();

    let cfg = mgr.load_config().unwrap();
    let opts = TokenExportOptions {
        include_vault: true,
        include_vault_passphrase: true,
        include_settings: true,
        include_games: true,
    };

    let enc_token = setup_token::export_setup_token(&cfg, &opts, Some("master-pass")).unwrap();
    assert!(enc_token.starts_with("SMCFG1E."));
    assert!(setup_token::is_token_encrypted(&enc_token).unwrap());
    assert!(enc_token.len() < 1200, "token should stay compact");

    assert!(matches!(
        setup_token::decode_setup_token(&enc_token, None).unwrap_err(),
        SaveManagerError::Crypto(_)
    ));
    assert!(matches!(
        setup_token::decode_setup_token(&enc_token, Some("wrong")).unwrap_err(),
        SaveManagerError::Crypto(_)
    ));

    let (payload, preview) =
        setup_token::decode_setup_token(&enc_token, Some("master-pass")).unwrap();
    assert!(preview.encrypted);
    assert!(preview.has_vault_passphrase);
    assert!(preview.has_settings);
    assert_eq!(preview.game_count, 1);
    assert_eq!(
        preview.vault_summary.as_deref(),
        Some("Cloudflare R2 (vault: main-pc)")
    );
    assert_eq!(payload.games[0].steam_appid, Some(367520));

    let plain_opts = TokenExportOptions {
        include_vault: true,
        include_vault_passphrase: false,
        include_settings: false,
        include_games: false,
    };
    let plain_token = setup_token::export_setup_token(&cfg, &plain_opts, None).unwrap();
    assert!(plain_token.starts_with("SMCFG1P."));
    assert!(!setup_token::is_token_encrypted(&plain_token).unwrap());
    let (plain_payload, plain_preview) =
        setup_token::decode_setup_token(&plain_token, None).unwrap();
    assert!(!plain_preview.has_vault_passphrase);
    assert!(plain_payload.vault.unwrap().encryption.passphrase.is_none());
}

#[test]
fn test_portable_setup_token_apply_merge_and_overwrite_0600() {
    let machine_a = TempDir::new().unwrap();
    let machine_b = TempDir::new().unwrap();
    let mgr_a = SaveManager::with_paths(AppPaths::from_root(machine_a.path()));
    let paths_b = AppPaths::from_root(machine_b.path());
    let mgr_b = SaveManager::with_paths(paths_b.clone());

    let save_a = machine_a.path().join("elden.sav");
    fs::write(&save_a, b"er").unwrap();
    mgr_a
        .add_game("Elden Ring", &save_a, vec![], Some(5))
        .unwrap();
    mgr_a
        .update_settings(AppSettings {
            language: Language::En,
            view_mode: ViewMode::List,
            ..AppSettings::default()
        })
        .unwrap();

    let save_b = machine_b.path().join("celeste.sav");
    fs::write(&save_b, b"cel").unwrap();
    mgr_b.add_game("Celeste", &save_b, vec![], Some(5)).unwrap();

    let token = setup_token::export_setup_token(
        &mgr_a.load_config().unwrap(),
        &TokenExportOptions {
            include_vault: false,
            include_vault_passphrase: false,
            include_settings: true,
            include_games: true,
        },
        Some("sync-pass"),
    )
    .unwrap();

    let (payload, _) = setup_token::decode_setup_token(&token, Some("sync-pass")).unwrap();

    let report = setup_token::apply_setup_token(&paths_b, &payload, TokenApplyMode::Merge).unwrap();
    assert!(report.applied_settings);
    assert_eq!(report.added_games, 1);

    let cfg_b = mgr_b.load_config().unwrap();
    assert_eq!(cfg_b.settings.language, Language::En);
    assert_eq!(cfg_b.games.len(), 2);
    let celeste = cfg_b.games.iter().find(|g| g.id == "celeste").unwrap();
    let elden = cfg_b.games.iter().find(|g| g.id == "elden-ring").unwrap();
    assert!(celeste.is_linked());
    assert!(!elden.is_linked());

    #[cfg(unix)]
    {
        let mode = fs::metadata(paths_b.config_file())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    setup_token::apply_setup_token(&paths_b, &payload, TokenApplyMode::Overwrite).unwrap();
    let cfg_b_after = mgr_b.load_config().unwrap();
    assert_eq!(cfg_b_after.games.len(), 1);
    assert_eq!(cfg_b_after.games[0].id, "elden-ring");
    assert!(!cfg_b_after.games[0].is_linked());
}

#[tokio::test]
async fn test_github_repo_quota_and_client_id_resolution() {
    use meosave_manager_core::{GITHUB_RECOMMENDED_LIMIT_BYTES, GitHubStorage, github_auth};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    assert_eq!(
        github_auth::resolve_client_id(None),
        Some(github_auth::DEFAULT_GITHUB_CLIENT_ID.to_string())
    );
    assert_eq!(
        github_auth::resolve_client_id(Some("  Ov23liCustom  ")),
        Some("Ov23liCustom".to_string())
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        for _ in 0..2 {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 2048];
            let n = socket.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let body = if req.contains("/git/trees/") {
                r#"{"tree":[{"path":"vault/default/saves/g/1.tar.zst","type":"blob","size":26214400}]}"#
            } else {
                r#"{"size":0}"#
            };
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            socket.write_all(response.as_bytes()).await.unwrap();
        }
    });

    let storage = GitHubStorage::with_api_base(
        "gho_test_token",
        "meohunter",
        "meosave-manager-vault",
        "main",
        format!("http://{addr}"),
    )
    .unwrap();

    let quota = storage.fetch_repo_quota().await.unwrap();
    server.await.unwrap();

    assert_eq!(quota.repo_full_name, "meohunter/meosave-manager-vault");
    assert_eq!(quota.used_bytes, 25 * 1024 * 1024);
    assert_eq!(
        quota.recommended_limit_bytes,
        GITHUB_RECOMMENDED_LIMIT_BYTES
    );
    assert!((quota.used_mb() - 25.0).abs() < 0.01);
    assert!((quota.remaining_mb() - 999.0).abs() < 0.01);
    assert!((quota.usage_ratio() - (25.0 / 1024.0)).abs() < 0.001);
}

#[tokio::test]
async fn test_per_game_schedule_auto_sync_and_cloud_orphan_pruning() {
    let home = TempDir::new().unwrap();
    let paths = AppPaths::from_root(home.path());
    let mgr = SaveManager::with_paths(paths.clone());

    let save_a = home.path().join("a.sav");
    let save_b = home.path().join("b.sav");
    fs::write(&save_a, b"save-a-v1").unwrap();
    fs::write(&save_b, b"save-b-v1").unwrap();

    mgr.add_game("Game A", &save_a, vec![], Some(2)).unwrap();
    mgr.add_game("Game B", &save_b, vec![], Some(2)).unwrap();

    mgr.update_game_sync_and_schedule(
        "game-a",
        Some(false),
        Some(6),
        true,
        Some("gamea.exe".into()),
    )
    .unwrap();
    mgr.update_game_sync_and_schedule("game-b", Some(true), Some(0), false, None)
        .unwrap();

    let run1 = mgr.backup_scheduled().unwrap();
    assert_eq!(run1.len(), 1);
    assert!(!run1[0].1); // auto_sync = false

    let run2 = mgr.backup_scheduled().unwrap();
    assert!(run2.is_empty());

    let cloud = OpendalStorage::memory().unwrap();
    cloud
        .put(
            "vault/default/saves/game-a/20200101T000000000Z.tar.zst",
            b"orphan".to_vec(),
        )
        .await
        .unwrap();

    fs::write(&save_a, b"save-a-v2").unwrap();
    mgr.backup_game("game-a").unwrap();
    fs::write(&save_a, b"save-a-v3").unwrap();
    mgr.backup_game("game-a").unwrap();

    let report = vault::push_vault(&paths, &cloud, "default", Some("game-a"), None)
        .await
        .unwrap();
    assert!(report.pruned_remote_backups >= 1);

    let remote_files = cloud.list("vault/default/saves/game-a/").await.unwrap();
    assert_eq!(remote_files.len(), 2);
}

#[tokio::test]
async fn test_opendal_s3_and_webdav_http_transport_installed_and_https_enforced() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    // Non-local cleartext HTTP endpoints must be rejected.
    assert!(
        OpendalStorage::s3("http://example.com", "auto", "b", "ak", "sk", None).is_err(),
        "remote http:// S3 endpoint must be rejected"
    );
    assert!(
        OpendalStorage::webdav("http://example.com/dav", "u", "p", None).is_err(),
        "remote http:// WebDAV endpoint must be rejected"
    );

    // Localhost HTTP mock proves OpenDAL HTTP transport actually sends real HTTP requests (fixes F-01).
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let mut seen = Vec::new();
        for _ in 0..2 {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 2048];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            seen.push(String::from_utf8_lossy(&buf[..n]).to_string());
            let resp = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = sock.write_all(resp.as_bytes()).await;
        }
        seen
    });

    let s3 = OpendalStorage::s3(
        &format!("http://{addr}"),
        "us-east-1",
        "test-bucket",
        "ak",
        "sk",
        None,
    )
    .unwrap();
    let s3_err = s3.get("vault/default/manifest.json").await.unwrap_err();
    assert!(
        !s3_err
            .to_string()
            .contains("default HTTP transport is not installed"),
        "S3 must have HTTP transport installed, got: {s3_err}"
    );

    let dav = OpendalStorage::webdav(&format!("http://{addr}"), "u", "p", None).unwrap();
    let dav_err = dav.get("vault/default/manifest.json").await.unwrap_err();
    assert!(
        !dav_err
            .to_string()
            .contains("default HTTP transport is not installed"),
        "WebDAV must have HTTP transport installed, got: {dav_err}"
    );

    let requests = server.await.unwrap();
    assert_eq!(requests.len(), 2);
}

#[test]
fn test_extract_archive_blocks_tar_symlink_slip_and_strips_setuid() {
    let dir = TempDir::new().unwrap();
    let outside = dir.path().join("outside");
    let dest = dir.path().join("dest");
    fs::create_dir_all(&outside).unwrap();

    // Craft a malicious .tar.zst archive with a symlink pointing outside + a file written through it.
    let evil_archive = dir.path().join("evil.tar.zst");
    {
        let file = fs::File::create(&evil_archive).unwrap();
        let encoder = zstd::stream::write::Encoder::new(file, 3).unwrap();
        let mut builder = tar::Builder::new(encoder);

        let mut link_hdr = tar::Header::new_gnu();
        link_hdr.set_entry_type(tar::EntryType::Symlink);
        link_hdr.set_size(0);
        link_hdr.set_mode(0o777);
        builder
            .append_link(&mut link_hdr, "escape", &outside)
            .unwrap();

        let payload = b"PWNED";
        let mut file_hdr = tar::Header::new_gnu();
        file_hdr.set_entry_type(tar::EntryType::Regular);
        file_hdr.set_size(payload.len() as u64);
        file_hdr.set_mode(0o644);
        builder
            .append_data(&mut file_hdr, "escape/pwned.txt", &payload[..])
            .unwrap();

        builder.into_inner().unwrap().finish().unwrap();
    }

    let err = extract_archive(&evil_archive, &dest, true).unwrap_err();
    assert!(matches!(err, SaveManagerError::Archive(_)));
    assert!(!outside.join("pwned.txt").exists());

    // Craft a regular archive with setuid bit 0o4755 and verify setuid is stripped to 0o0755.
    let setuid_archive = dir.path().join("setuid.tar.zst");
    {
        let file = fs::File::create(&setuid_archive).unwrap();
        let encoder = zstd::stream::write::Encoder::new(file, 3).unwrap();
        let mut builder = tar::Builder::new(encoder);
        let payload = b"binary";
        let mut hdr = tar::Header::new_gnu();
        hdr.set_entry_type(tar::EntryType::Regular);
        hdr.set_size(payload.len() as u64);
        hdr.set_mode(0o4755);
        builder
            .append_data(&mut hdr, "tool.bin", &payload[..])
            .unwrap();
        builder.into_inner().unwrap().finish().unwrap();
    }
    let clean_dest = dir.path().join("clean_dest");
    extract_archive(&setuid_archive, &clean_dest, true).unwrap();
    #[cfg(unix)]
    {
        let mode = fs::metadata(clean_dest.join("tool.bin"))
            .unwrap()
            .permissions()
            .mode()
            & 0o7777;
        assert_eq!(mode, 0o0755, "setuid/setgid bits must be stripped");
    }
}

#[tokio::test]
async fn test_path_traversal_and_zstd_bomb_rejected_in_token_and_vault() {
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;

    // 1. Path traversal in Setup Token game.id must be rejected at decode time.
    let bad_json = br#"{"version":1,"games":[{"id":"../victim","name":"Evil","is_dir":true,"ignore_patterns":[],"max_backups":5}]}"#;
    let comp = zstd::stream::encode_all(&bad_json[..], 3).unwrap();
    let bad_tok = format!("SMCFG1P.{}", URL_SAFE_NO_PAD.encode(comp));
    assert!(setup_token::decode_setup_token(&bad_tok, None).is_err());

    // 2. Zstd decompression bomb (> 1 MiB) must be rejected without unbounded allocation.
    let bomb_raw = vec![0u8; 4 * 1024 * 1024];
    let bomb_comp = zstd::stream::encode_all(bomb_raw.as_slice(), 3).unwrap();
    let bomb_tok = format!("SMCFG1P.{}", URL_SAFE_NO_PAD.encode(bomb_comp));
    let bomb_err = setup_token::decode_setup_token(&bomb_tok, None).unwrap_err();
    assert!(matches!(bomb_err, SaveManagerError::Archive(_)));

    // 3. Path traversal in Cloud Manifest game id / backup filename must be rejected on fetch_manifest.
    let cloud = OpendalStorage::memory().unwrap();
    let malicious_manifest = br#"{
        "version": 1,
        "vault_name": "default",
        "updated_at": "2026-12-06T00:00:00Z",
        "games": {
            "legit": {
                "id": "legit",
                "name": "Legit",
                "is_dir": false,
                "ignore_patterns": [],
                "max_backups": 5,
                "backups": [{
                    "timestamp": "20261206T000000000Z",
                    "hash": "abc",
                    "size_bytes": 10,
                    "filename": "../../../escape.tar.zst",
                    "encrypted": false
                }]
            }
        }
    }"#;
    cloud
        .put("vault/default/manifest.json", malicious_manifest.to_vec())
        .await
        .unwrap();
    assert!(vault::fetch_manifest(&cloud, "default").await.is_err());
}

#[test]
fn test_concurrent_config_updates_zero_lost_updates_and_partial_backup_all_resilience() {
    let home = TempDir::new().unwrap();
    let paths = AppPaths::from_root(home.path());

    // 10 concurrent threads adding games simultaneously must persist all 10 games (fixes F-06).
    let mut handles = Vec::new();
    for i in 0..10 {
        let p = paths.clone();
        let save = home.path().join(format!("g{i}.sav"));
        fs::write(&save, format!("state-{i}")).unwrap();
        handles.push(std::thread::spawn(move || {
            let mgr = SaveManager::with_paths(p);
            mgr.add_game(&format!("Concurrent {i}"), &save, vec![], Some(3))
                .unwrap();
        }));
    }
    for h in handles {
        h.join().unwrap();
    }

    let mgr = SaveManager::with_paths(paths.clone());
    assert_eq!(mgr.list_games().unwrap().len(), 10);

    // Partial failure in backup_all must NOT drop Game 0's state or skip Game 2..9 (fixes F-07).
    fs::remove_file(home.path().join("g1.sav")).unwrap();
    let outcomes = mgr.backup_all().unwrap();
    let created = outcomes
        .iter()
        .filter(|o| matches!(o, BackupOutcome::Created { .. }))
        .count();
    let failed = outcomes
        .iter()
        .filter(|o| matches!(o, BackupOutcome::Failed { .. }))
        .count();
    assert_eq!(created, 9);
    assert_eq!(failed, 1);

    let cfg = mgr.load_config().unwrap();
    let with_hash = cfg.games.iter().filter(|g| g.last_hash.is_some()).count();
    assert_eq!(with_hash, 9);
}

#[tokio::test]
async fn test_push_vault_skips_redundant_manifest_write_and_preserves_old_on_put_failure() {
    use async_trait::async_trait;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    struct CountingStorage {
        inner: OpendalStorage,
        manifest_puts: AtomicUsize,
        fail_save_puts: AtomicBool,
    }

    #[async_trait]
    impl CloudStorage for CountingStorage {
        async fn put(&self, path: &str, data: Vec<u8>) -> meosave_manager_core::Result<()> {
            if path.ends_with("manifest.json") {
                self.manifest_puts.fetch_add(1, Ordering::SeqCst);
            } else if self.fail_save_puts.load(Ordering::SeqCst) {
                return Err(SaveManagerError::Cloud("injected upload failure".into()));
            }
            self.inner.put(path, data).await
        }
        async fn get(&self, path: &str) -> meosave_manager_core::Result<Vec<u8>> {
            self.inner.get(path).await
        }
        async fn delete(&self, path: &str) -> meosave_manager_core::Result<()> {
            self.inner.delete(path).await
        }
        async fn list(&self, prefix: &str) -> meosave_manager_core::Result<Vec<String>> {
            self.inner.list(prefix).await
        }
        async fn exists(&self, path: &str) -> meosave_manager_core::Result<bool> {
            self.inner.exists(path).await
        }
        async fn test_connection(&self) -> meosave_manager_core::Result<()> {
            self.inner.test_connection().await
        }
    }

    let home = TempDir::new().unwrap();
    let paths = AppPaths::from_root(home.path());
    let mgr = SaveManager::with_paths(paths.clone());
    let save = home.path().join("s.sav");
    fs::write(&save, b"v1").unwrap();
    mgr.add_game("Solo", &save, vec![], Some(1)).unwrap();
    mgr.backup_game("solo").unwrap();

    let storage = CountingStorage {
        inner: OpendalStorage::memory().unwrap(),
        manifest_puts: AtomicUsize::new(0),
        fail_save_puts: AtomicBool::new(false),
    };

    vault::push_vault(&paths, &storage, "default", None, None)
        .await
        .unwrap();
    assert_eq!(storage.manifest_puts.load(Ordering::SeqCst), 1);

    // Second push with zero changes must NOT write manifest.json again (prevents GitHub commit storm).
    vault::push_vault(&paths, &storage, "default", None, None)
        .await
        .unwrap();
    assert_eq!(storage.manifest_puts.load(Ordering::SeqCst), 1);

    // When a new backup upload fails, the existing remote backup MUST still exist (upload-before-prune).
    fs::write(&save, b"v2").unwrap();
    mgr.backup_game("solo").unwrap();
    storage.fail_save_puts.store(true, Ordering::SeqCst);
    assert!(
        vault::push_vault(&paths, &storage, "default", None, None)
            .await
            .is_err()
    );
    let remaining = storage.list("vault/default/saves/solo/").await.unwrap();
    assert_eq!(
        remaining.len(),
        1,
        "previous remote backup must not be deleted when new upload fails"
    );
}

#[test]
fn test_vietnamese_unicode_slug_lookup_and_scheduler_escaping() {
    let home = TempDir::new().unwrap();
    let paths = AppPaths::from_root(home.path());
    let mgr = SaveManager::with_paths(paths);

    let save = home.path().join("vn.sav");
    fs::write(&save, b"vietnam").unwrap();
    let entry = mgr
        .add_game(
            "Xin chào Đà Nẵng — Lập trình Tiếng Việt",
            &save,
            vec![],
            None,
        )
        .unwrap();
    assert_eq!(entry.id, "xin-chao-da-nang-lap-trinh-tieng-viet");

    // Case-insensitive Vietnamese lookup (Đ vs đ) and NFD decomposed lookup both succeed.
    assert!(
        mgr.backup_game("xin chào đà nẵng — lập trình tiếng việt")
            .is_ok()
    );
    let nfd = "Xin cha\u{0300}o \u{0110}a\u{0300} Na\u{0306}\u{0303}ng \u{2014} La\u{0323}\u{0302}p tri\u{0300}nh Tie\u{0302}\u{0301}ng Vie\u{0323}\u{0302}t";
    assert!(mgr.backup_game(nfd).is_ok());

    // Scheduler rejects newline injection and escapes `%` / spaces cleanly.
    assert!(scheduler::generate_service_unit(Path::new("/tmp/bad\nExecStart=/bin/sh")).is_err());
    let unit = scheduler::generate_service_unit(Path::new("/home/u/100% safe/meosave-manager-cli"))
        .unwrap();
    assert!(
        unit.contains("ExecStart=\"/home/u/100%% safe/meosave-manager-cli\" backup --scheduled")
    );
}
