use std::fs;
use std::process::Command;

use tempfile::TempDir;

#[test]
fn test_cli_end_to_end_xdg_add_backup_restore_remove() {
    let temp = TempDir::new().unwrap();
    let xdg_config = temp.path().join("xdg_config");
    let xdg_data = temp.path().join("xdg_data");
    let save_file = temp.path().join("my_game.sav");
    fs::write(&save_file, b"INITIAL_SAVE_STATE").unwrap();

    let bin = env!("CARGO_BIN_EXE_meosave-manager-cli");

    let run_cli = |args: &[&str]| {
        Command::new(bin)
            .args(args)
            .env("XDG_CONFIG_HOME", &xdg_config)
            .env("XDG_DATA_HOME", &xdg_data)
            .output()
            .expect("failed running meosave-manager-cli")
    };

    let out = run_cli(&["--version"]);
    assert!(out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("meosave-manager-cli"),
        "unexpected --version output"
    );

    let out = run_cli(&[
        "add",
        "Factorio",
        save_file.to_str().unwrap(),
        "--max-backups",
        "3",
    ]);
    assert!(
        out.status.success(),
        "add failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(xdg_config.join("meosave-manager/config.json").exists());

    let out = run_cli(&["list"]);
    assert!(out.status.success());
    let list_stdout = String::from_utf8_lossy(&out.stdout);
    assert!(list_stdout.contains("factorio"));
    assert!(list_stdout.contains("linked"));

    let out = run_cli(&["backup", "factorio"]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("[OK]"));

    let out = run_cli(&["backup", "factorio"]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("[SKIP]"));

    fs::write(&save_file, b"BROKEN_SAVE_STATE").unwrap();
    let out = run_cli(&["restore", "factorio"]);
    assert!(
        out.status.success(),
        "restore failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(fs::read(&save_file).unwrap(), b"INITIAL_SAVE_STATE");
    assert!(xdg_data.join("meosave-manager/safety-snapshots/factorio").exists());

    let out = run_cli(&["remove", "factorio", "--delete-backups"]);
    assert!(out.status.success());
    assert!(!xdg_data.join("meosave-manager/backups/factorio").exists());
}
