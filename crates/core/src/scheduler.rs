use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::error::{Result, SaveManagerError};
use crate::paths::AppPaths;

pub const SERVICE_UNIT_NAME: &str = "meosave-manager.service";
pub const TIMER_UNIT_NAME: &str = "meosave-manager.timer";

#[derive(Debug, Clone)]
pub struct GeneratedUnits {
    pub service_path: PathBuf,
    pub timer_path: PathBuf,
    pub service_content: String,
    pub timer_content: String,
    pub exec_binary: PathBuf,
}

#[derive(Debug, Clone)]
pub struct ScheduleStatus {
    pub units_installed: bool,
    pub interval_hours: Option<u32>,
    pub service_path: PathBuf,
    pub timer_path: PathBuf,
    pub systemd_enabled: String,
    pub systemd_active: String,
}

/// Generate the `save-manager.service` unit contents without hardcoding `/usr`, `/opt`, or `/etc`.
/// When `via_appimage` is true, invokes `<AppImage> cli backup --all --sync` so the timer works
/// cleanly after the AppImage FUSE mount exits.
pub fn generate_service_unit(exec_binary: &Path) -> Result<String> {
    generate_service_unit_with_mode(exec_binary, false)
}

pub fn generate_service_unit_with_mode(exec_binary: &Path, via_appimage: bool) -> Result<String> {
    let exec_str = exec_binary.to_string_lossy();
    if exec_str.trim().is_empty() {
        return Err(SaveManagerError::Schedule(
            "CLI binary path cannot be empty".to_string(),
        ));
    }
    if exec_str.contains('\n') || exec_str.contains('\r') || exec_str.contains('\0') {
        return Err(SaveManagerError::Schedule(
            "CLI binary path must not contain control characters or newlines".to_string(),
        ));
    }

    let escaped_specifiers = exec_str.replace('%', "%%");
    let needs_quoting = escaped_specifiers
        .chars()
        .any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '\\' | ';'));
    let formatted_exec = if needs_quoting {
        let escaped = escaped_specifiers
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        format!("\"{escaped}\"")
    } else {
        escaped_specifiers
    };

    let args = if via_appimage {
        "cli backup --scheduled"
    } else {
        "backup --scheduled"
    };

    Ok(format!(
        "[Unit]\n\
         Description=meosave-manager Automatic Game Save Backup\n\
         After=network-online.target\n\
         \n\
         [Service]\n\
         Type=oneshot\n\
         ExecStart={formatted_exec} {args}\n"
    ))
}

/// Generate the `save-manager.timer` unit contents with `OnBootSec=10min` and `Persistent=true`.
pub fn generate_timer_unit(hours: u32) -> Result<String> {
    if hours == 0 {
        return Err(SaveManagerError::Schedule(
            "Backup interval must be at least 1 hour".to_string(),
        ));
    }

    Ok(format!(
        "[Unit]\n\
         Description=meosave-manager Periodic Game Save Backup Timer\n\
         \n\
         [Timer]\n\
         OnBootSec=10min\n\
         OnUnitActiveSec={hours}h\n\
         Persistent=true\n\
         \n\
         [Install]\n\
         WantedBy=timers.target\n"
    ))
}

/// Write `save-manager.service` and `save-manager.timer` into `$XDG_CONFIG_HOME/systemd/user/`.
/// Does not invoke `systemctl`, allowing isolated testing without a live systemd user session.
pub fn write_unit_files(
    paths: &AppPaths,
    hours: u32,
    exec_override: Option<&Path>,
) -> Result<GeneratedUnits> {
    let (exec_binary, via_appimage) = match exec_override {
        Some(p) => (p.to_path_buf(), false),
        None => {
            if let Some(appimage) = std::env::var_os("APPIMAGE")
                && !appimage.is_empty()
            {
                (PathBuf::from(appimage), true)
            } else {
                (paths.resolve_cli_binary()?, false)
            }
        }
    };

    let service_content = generate_service_unit_with_mode(&exec_binary, via_appimage)?;
    let timer_content = generate_timer_unit(hours)?;

    fs::create_dir_all(&paths.systemd_user_dir)?;
    let service_path = paths.systemd_service_file();
    let timer_path = paths.systemd_timer_file();

    fs::write(&service_path, &service_content)?;
    fs::write(&timer_path, &timer_content)?;

    Ok(GeneratedUnits {
        service_path,
        timer_path,
        service_content,
        timer_content,
        exec_binary,
    })
}

/// Install unit files and enable + start `save-manager.timer` via `systemctl --user`.
pub fn set_schedule(paths: &AppPaths, hours: u32) -> Result<GeneratedUnits> {
    let units = write_unit_files(paths, hours, None)?;
    run_systemctl(&["--user", "daemon-reload"])?;
    run_systemctl(&["--user", "enable", "--now", TIMER_UNIT_NAME])?;
    Ok(units)
}

/// Disable and stop `save-manager.timer` via `systemctl --user`.
pub fn disable_schedule() -> Result<()> {
    run_systemctl(&["--user", "disable", "--now", TIMER_UNIT_NAME])
}

/// Inspect installed unit files and query `systemctl --user` status.
pub fn schedule_status(paths: &AppPaths) -> Result<ScheduleStatus> {
    let service_path = paths.systemd_service_file();
    let timer_path = paths.systemd_timer_file();
    let units_installed = service_path.exists() && timer_path.exists();

    let interval_hours = if timer_path.exists() {
        fs::read_to_string(&timer_path)
            .ok()
            .and_then(|content| parse_interval_hours(&content))
    } else {
        None
    };

    let systemd_enabled = query_systemctl_state(&["--user", "is-enabled", TIMER_UNIT_NAME]);
    let systemd_active = query_systemctl_state(&["--user", "is-active", TIMER_UNIT_NAME]);

    Ok(ScheduleStatus {
        units_installed,
        interval_hours,
        service_path,
        timer_path,
        systemd_enabled,
        systemd_active,
    })
}

fn parse_interval_hours(timer_content: &str) -> Option<u32> {
    for line in timer_content.lines() {
        let trimmed = line.trim();
        if let Some(val) = trimmed.strip_prefix("OnUnitActiveSec=")
            && let Some(num) = val.trim().strip_suffix('h')
        {
            return num.parse::<u32>().ok();
        }
    }
    None
}

fn run_systemctl(args: &[&str]) -> Result<()> {
    let output = Command::new("systemctl")
        .args(args)
        .output()
        .map_err(|e| SaveManagerError::Schedule(format!("Failed invoking systemctl: {e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(SaveManagerError::Schedule(format!(
            "systemctl {} failed: {}",
            args.join(" "),
            stderr
        )));
    }
    Ok(())
}

fn query_systemctl_state(args: &[&str]) -> String {
    match Command::new("systemctl").args(args).output() {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !stdout.is_empty() {
                stdout
            } else {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                if stderr.is_empty() {
                    "unknown".to_string()
                } else {
                    format!("unavailable ({stderr})")
                }
            }
        }
        Err(_) => "systemctl-not-found".to_string(),
    }
}
