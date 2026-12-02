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

    let bin = env!("CARGO_BIN_EXE_save-manager-cli");

    let run_cli = |args: &[&str]| {
        Command::new(bin)
            .args(args)
            .env("XDG_CONFIG_HOME", &xdg_config)
            .env("XDG_DATA_HOME", &xdg_data)
            .output()
            .expect("failed running save-manager-cli")
    };

    // --version
    let out = run_cli(&["--version"]);
    assert!(out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("save-manager-cli"),
        "unexpected --version output"
    );

    // add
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
    assert!(xdg_config.join("save-manager/config.json").exists());

    // list
    let out = run_cli(&["list"]);
    assert!(out.status.success());
    let list_stdout = String::from_utf8_lossy(&out.stdout);
    assert!(list_stdout.contains("factorio"));
    assert!(list_stdout.contains("linked"));

    // backup #1 -> Created
    let out = run_cli(&["backup", "factorio"]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("[OK]"));

    // backup #2 unchanged -> Skipped
    let out = run_cli(&["backup", "factorio"]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("[SKIP]"));

    // Modify save file, then restore via CLI
    fs::write(&save_file, b"BROKEN_SAVE_STATE").unwrap();
    let out = run_cli(&["restore", "factorio"]);
    assert!(
        out.status.success(),
        "restore failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(fs::read(&save_file).unwrap(), b"INITIAL_SAVE_STATE");
    assert!(xdg_data.join("save-manager/safety-snapshots/factorio").exists());

    // remove --delete-backups
    let out = run_cli(&["remove", "factorio", "--delete-backups"]);
    assert!(out.status.success());
    assert!(!xdg_data.join("save-manager/backups/factorio").exists());
}
