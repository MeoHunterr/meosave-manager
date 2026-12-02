use std::fs;
use std::path::Path;

use save_manager_core::archive::{copy_path_recursive, extract_archive};
use save_manager_core::crypto;
use save_manager_core::metrics;
use save_manager_core::storage::{CloudStorage, GitHubStorage, OpendalStorage};
use save_manager_core::{
    AppConfig, AppPaths, AppSettings, BackupOutcome, GameStatus, Language, SaveManager,
    SaveManagerError, ViewMode, scheduler, vault,
};
use tempfile::TempDir;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

fn create_complex_save_dir(dir: &Path) {
    fs::create_dir_all(dir.join("slot1/world")).unwrap();
    fs::create_dir_all(dir.join("cache/shaders")).unwrap();

    fs::write(dir.join("profile.dat"), b"PROFILE_V1_BINARY\x00\x01\x02\xFF").unwrap();
    fs::write(dir.join("slot1/save.sav"), b"LEVEL=42;GOLD=9999").unwrap();
    fs::write(dir.join("slot1/world/chunk_0.bin"), vec![0xAB; 4096]).unwrap();

    // Ignored files & directories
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

    // 1. Single file game
    let single_file = home.path().join("games/celeste/0.celeste");
    fs::create_dir_all(single_file.parent().unwrap()).unwrap();
    fs::write(&single_file, b"<SaveData><Strawberries>175</Strawberries></SaveData>").unwrap();

    let g_file = mgr
        .add_game("Celeste", &single_file, vec![], None)
        .expect("add single file game");
    assert_eq!(g_file.id, "celeste");
    assert!(!g_file.is_dir);
    assert_eq!(g_file.max_backups, 5);
    assert_eq!(g_file.status(), GameStatus::Linked);

    // 2. Complex directory game with ignore patterns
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

    // Verify config.json is in XDG path and has strict 0600 permissions on Unix.
    let cfg_path = paths.config_file();
    assert!(cfg_path.exists());
    #[cfg(unix)]
    {
        let mode = fs::metadata(&cfg_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "config.json must have 0600 permissions");
    }

    // Back up complex dir and verify ignored files are excluded from archive.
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

    // First backup must succeed.
    let first = mgr.backup_game("elden-ring").unwrap();
    let first_hash = match first {
        BackupOutcome::Created { version, .. } => version.hash,
        other => panic!("expected Created on first backup, got {other:?}"),
    };

    // Second consecutive backup with unchanged files must be skipped.
    let second = mgr.backup_game("elden-ring").unwrap();
    match second {
        BackupOutcome::SkippedUnchanged { hash, .. } => assert_eq!(hash, first_hash),
        other => panic!("expected SkippedUnchanged on second backup, got {other:?}"),
    }

    // Modifying ONLY ignored files must still skip backup.
    fs::write(save_dir.join("debug.log"), b"completely different log content").unwrap();
    fs::write(save_dir.join("new_temp.tmp"), b"new temp file").unwrap();
    fs::write(save_dir.join("cache/shaders/new.bin"), b"new shader").unwrap();

    let third = mgr.backup_game("elden-ring").unwrap();
    assert!(matches!(third, BackupOutcome::SkippedUnchanged { .. }));

    // Modifying a real save file must trigger a new backup.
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

    // Exactly the 3 newest backups must remain locally (versions 3, 4, 5).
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

    // Exactly the 3 newest backups must remain on cloud storage and in manifest.json.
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

    // Restore specific kept version (#3) and verify content.
    mgr.restore_game_with_storage("hades", Some(&expected_kept[0]), None, None, None)
        .await
        .unwrap();
    assert_eq!(fs::read_to_string(&save_file).unwrap(), "run-state-version-3");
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

    // Corrupt existing save directory before restoring.
    fs::write(save_dir.join("profile.dat"), b"CORRUPTED_DATA").unwrap();
    fs::write(save_dir.join("stray_file.txt"), b"should disappear on restore").unwrap();
    fs::remove_file(save_dir.join("slot1/save.sav")).unwrap();

    // Safe Restore.
    let restore = mgr
        .restore_game_with_storage("stardew-valley", None, None, None, None)
        .await
        .unwrap();

    // 1. Verify original contents and permissions are restored 100%, and stray file is gone.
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

    // 2. Verify safety snapshot was stored in separate `safety-snapshots/` dir (not `backups/`),
    //    and contains the pre-restore state (`CORRUPTED_DATA` + `stray_file.txt`).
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

    // 3. Verify EXDEV fallback recursive copy preserves content & Unix permissions.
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

    // Verify raw cloud payload is genuinely encrypted (SMENC01 header, not readable as zstd).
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

    // Machine B pulls vault and links game.
    vault::pull_vault(&paths_b, &cloud, "encrypted-vault")
        .await
        .unwrap();
    let dest_b = machine_b_dir.path().join("restored/cyberpunk.dat");
    mgr_b.link_game("cyberpunk", &dest_b).unwrap();

    // Wrong passphrase must fail cleanly with Crypto error.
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

    // Missing passphrase must fail cleanly with Crypto error.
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

    // Correct passphrase decrypts and restores 100%.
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

    // Machine A creates both a single-file game and a nested directory game.
    let file_a = machine_a.path().join("steam/terraria/player1.plr");
    fs::create_dir_all(file_a.parent().unwrap()).unwrap();
    fs::write(&file_a, b"TERRARIA_HERO_DATA_V9").unwrap();
    #[cfg(unix)]
    fs::set_permissions(&file_a, fs::Permissions::from_mode(0o600)).unwrap();

    let dir_a = machine_a.path().join("steam/bg3");
    create_complex_save_dir(&dir_a);

    mgr_a.add_game("Terraria", &file_a, vec![], Some(5)).unwrap();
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

    // Machine B starts with completely empty config.
    assert!(mgr_b.list_games().unwrap().is_empty());

    // Discover vault on cloud.
    let vaults = vault::list_vaults(cloud).await.unwrap();
    assert_eq!(vaults, vec!["steamdeck-vault".to_string()]);

    // Pull vault -> all games arrive in `unlinked` state.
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

    // Attempting restore while unlinked must return GameUnlinked.
    let unlinked_err = mgr_b
        .restore_game_with_storage("terraria", None, Some(cloud), Some("steamdeck-vault"), None)
        .await
        .unwrap_err();
    assert!(matches!(unlinked_err, SaveManagerError::GameUnlinked(_)));

    // Link both games to brand-new non-existent paths on Machine B and restore.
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

    // Machine A pushes Game A.
    let save_a = machine_a.path().join("game_a.sav");
    fs::write(&save_a, b"SAVE_FROM_MACHINE_A").unwrap();
    mgr_a.add_game("Game A", &save_a, vec![], Some(5)).unwrap();
    mgr_a.backup_game("game-a").unwrap();
    vault::push_vault(&paths_a, &cloud, "shared-vault", None, None)
        .await
        .unwrap();

    // Machine B (independent config, does NOT know about Game A) pushes Game B.
    let save_b = machine_b.path().join("game_b.sav");
    fs::write(&save_b, b"SAVE_FROM_MACHINE_B").unwrap();
    mgr_b.add_game("Game B", &save_b, vec![], Some(5)).unwrap();
    mgr_b.backup_game("game-b").unwrap();
    vault::push_vault(&paths_b, &cloud, "shared-vault", None, None)
        .await
        .unwrap();

    // Manifest on cloud MUST contain BOTH Game A and Game B.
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

    // Create `~/.local/bin/save-manager-cli` so resolver picks it over `current_exe()`.
    fs::create_dir_all(&paths.local_bin_dir).unwrap();
    let expected_bin = paths.local_bin_dir.join("save-manager-cli");
    fs::write(&expected_bin, b"#!/bin/sh\n").unwrap();

    let units = scheduler::write_unit_files(&paths, 2, None).unwrap();
    assert!(units.service_path.exists());
    assert!(units.timer_path.exists());
    assert_eq!(units.exec_binary, expected_bin);

    // Validate .service syntax and zero hardcoded root read-only paths.
    assert!(units.service_content.contains("[Unit]"));
    assert!(units.service_content.contains("[Service]"));
    assert!(units.service_content.contains("Type=oneshot"));
    assert!(units.service_content.contains(&format!(
        "ExecStart={} backup --all --sync",
        expected_bin.display()
    )));
    assert!(!units.service_content.contains("/usr/"));
    assert!(!units.service_content.contains("/opt/"));
    assert!(!units.service_content.contains("/etc/"));

    // Validate .timer syntax including OnBootSec=10min and Persistent=true.
    assert!(units.timer_content.contains("[Unit]"));
    assert!(units.timer_content.contains("[Timer]"));
    assert!(units.timer_content.contains("OnBootSec=10min"));
    assert!(units.timer_content.contains("OnUnitActiveSec=2h"));
    assert!(units.timer_content.contains("Persistent=true"));
    assert!(units.timer_content.contains("[Install]"));
    assert!(units.timer_content.contains("WantedBy=timers.target"));

    // Interval 0 must fail validation.
    let err = scheduler::write_unit_files(&paths, 0, None).unwrap_err();
    assert!(matches!(err, SaveManagerError::Schedule(_)));

    // Verify AppImage mode generates `<AppImage> cli backup --all --sync`.
    let appimage_service = scheduler::generate_service_unit_with_mode(
        Path::new("/home/gamer/Applications/SaveManager-x86_64.AppImage"),
        true,
    )
    .unwrap();
    assert!(appimage_service.contains(
        "ExecStart=/home/gamer/Applications/SaveManager-x86_64.AppImage cli backup --all --sync"
    ));
}

#[tokio::test]
async fn test_github_backend_downloads_large_raw_binary_with_github_raw_header() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    // 1.5 MiB binary payload (> GitHub's 1 MiB JSON base64 content limit).
    let expected_payload: Vec<u8> = (0..(1536 * 1024)).map(|i| (i % 251) as u8).collect();
    let payload_for_server = expected_payload.clone();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server_task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut req_buf = vec![0u8; 4096];
        let n = socket.read(&mut req_buf).await.unwrap();
        let req_text = String::from_utf8_lossy(&req_buf[..n]).to_string();

        // Assert GitHub raw Accept header & Bearer auth were sent.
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
    // 1. Legacy Phase 1 config.json without `settings`, `steam_appid`, or `cover_path`.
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

    // 2. Persist updated AppSettings and verify roundtrip + 0600 permissions.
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

    // Create a game, back it up, then trigger Safe Restore so a safety snapshot is created.
    let save_file = home.path().join("save.dat");
    fs::write(&save_file, b"GAME_SAVE_DATA_1234567890").unwrap();
    mgr.add_game("Metrics Game", &save_file, vec![], Some(5))
        .unwrap();
    mgr.backup_game("metrics-game").unwrap();
    fs::write(&save_file, b"MODIFIED_BEFORE_RESTORE").unwrap();
    mgr.restore_game_with_storage("metrics-game", None, None, None, None)
        .await
        .unwrap();

    // Add a cached cover image.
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

    // Real-time Linux `/proc/self/status` VmRSS must be readable and > 0.
    let rss = metrics::read_process_rss_bytes().expect("VmRSS should be readable on Linux");
    assert!(rss > 0);

    // Clear cover cache and safety snapshots while leaving game backups untouched.
    let freed_covers = metrics::clear_cover_cache(&paths).unwrap();
    assert_eq!(freed_covers, 2048);
    let freed_snaps = metrics::clear_safety_snapshots(&paths).unwrap();
    assert!(freed_snaps > 0);

    let after = metrics::compute_storage_metrics(&paths).unwrap();
    assert_eq!(after.cover_files, 0);
    assert_eq!(after.safety_snapshot_files, 0);
    assert_eq!(after.total_backup_files, 1);
}
