use std::env;
use std::path::{Path, PathBuf};

use directories::BaseDirs;

use crate::error::{Result, SaveManagerError};

pub const APP_NAME: &str = "meosave-manager";
pub const CLI_BIN_NAME: &str = "meosave-manager-cli";

/// Resolved XDG-compliant paths for Save Manager.
/// Never hardcodes `/usr`, `/opt`, or `/etc`.
#[derive(Debug, Clone)]
pub struct AppPaths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub systemd_user_dir: PathBuf,
    pub local_bin_dir: PathBuf,
}

impl AppPaths {
    /// Resolve paths strictly from XDG Base Directory environment variables / `$HOME`.
    pub fn from_env() -> Result<Self> {
        let base_dirs = BaseDirs::new().ok_or_else(|| {
            SaveManagerError::Config(
                "Could not determine user home directory ($HOME is not set)".to_string(),
            )
        })?;

        let xdg_config_root =
            env_abs_path("XDG_CONFIG_HOME").unwrap_or_else(|| base_dirs.config_dir().to_path_buf());
        let xdg_data_root =
            env_abs_path("XDG_DATA_HOME").unwrap_or_else(|| base_dirs.data_dir().to_path_buf());
        let local_bin_dir = base_dirs.home_dir().join(".local").join("bin");

        Ok(Self {
            config_dir: xdg_config_root.join(APP_NAME),
            data_dir: xdg_data_root.join(APP_NAME),
            systemd_user_dir: xdg_config_root.join("systemd").join("user"),
            local_bin_dir,
        })
    }

    /// Build isolated paths under a custom root directory (ideal for tests).
    pub fn from_root(root: impl AsRef<Path>) -> Self {
        let root = root.as_ref();
        Self {
            config_dir: root.join(".config").join(APP_NAME),
            data_dir: root.join(".local").join("share").join(APP_NAME),
            systemd_user_dir: root.join(".config").join("systemd").join("user"),
            local_bin_dir: root.join(".local").join("bin"),
        }
    }

    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.json")
    }

    pub fn backups_root(&self) -> PathBuf {
        self.data_dir.join("backups")
    }

    pub fn game_backups_dir(&self, game_id: &str) -> PathBuf {
        self.backups_root().join(game_id)
    }

    pub fn safety_snapshots_root(&self) -> PathBuf {
        self.data_dir.join("safety-snapshots")
    }

    pub fn safety_snapshots_dir(&self, game_id: &str) -> PathBuf {
        self.safety_snapshots_root().join(game_id)
    }

    pub fn covers_dir(&self) -> PathBuf {
        self.data_dir.join("covers")
    }

    pub fn game_cover_file(&self, game_id: &str) -> PathBuf {
        self.covers_dir().join(format!("{game_id}.jpg"))
    }

    pub fn systemd_service_file(&self) -> PathBuf {
        self.systemd_user_dir.join("meosave-manager.service")
    }

    pub fn systemd_timer_file(&self) -> PathBuf {
        self.systemd_user_dir.join("meosave-manager.timer")
    }

    /// Resolve CLI binary path for `systemd` `ExecStart`:
    /// 1. Prefer `~/.local/bin/meosave-manager-cli` if present.
    /// 2. Fall back to sibling `meosave-manager-cli` when invoked from `meosave-manager-gui`.
    /// 3. Fall back to `std::env::current_exe()`.
    pub fn resolve_cli_binary(&self) -> Result<PathBuf> {
        let preferred = self.local_bin_dir.join(CLI_BIN_NAME);
        if preferred.exists() {
            return Ok(preferred);
        }

        let current = env::current_exe().map_err(|e| {
            SaveManagerError::Schedule(format!("Failed to determine current executable path: {e}"))
        })?;
        if current
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n == "meosave-manager-gui")
        {
            if let Some(sibling) = current.parent().map(|p| p.join(CLI_BIN_NAME))
                && sibling.exists()
            {
                return Ok(sibling);
            }
            return Err(SaveManagerError::Schedule(format!(
                "Could not locate '{CLI_BIN_NAME}' next to GUI binary or in {}",
                self.local_bin_dir.display()
            )));
        }
        Ok(current)
    }
}

/// Validate a filesystem- and URL-safe identifier (`game_id`, `vault_name`, `timestamp`).
/// Rejects path traversal (`..`, `/`, `\`), empty strings, and control characters.
pub fn validate_safe_id(value: &str, field: &str) -> Result<()> {
    if value.is_empty() || value.len() > 128 {
        return Err(SaveManagerError::Config(format!(
            "Invalid {field} '{value}': length must be between 1 and 128 characters"
        )));
    }
    if value == "." || value == ".." {
        return Err(SaveManagerError::Config(format!(
            "Invalid {field} '{value}': relative path segments are not allowed"
        )));
    }
    if !value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(SaveManagerError::Config(format!(
            "Invalid {field} '{value}': only ASCII letters, digits, '-' and '_' are allowed"
        )));
    }
    Ok(())
}

/// Validate a remote or local backup archive filename (single path segment ending in `.tar.zst` or `.tar.zst.enc`).
pub fn validate_safe_archive_filename(filename: &str) -> Result<()> {
    if filename.is_empty() || filename.len() > 160 {
        return Err(SaveManagerError::Archive(format!(
            "Invalid archive filename '{filename}'"
        )));
    }
    let stem = filename
        .strip_suffix(".tar.zst.enc")
        .or_else(|| filename.strip_suffix(".tar.zst"))
        .ok_or_else(|| {
            SaveManagerError::Archive(format!(
                "Invalid archive filename '{filename}': must end with .tar.zst or .tar.zst.enc"
            ))
        })?;
    validate_safe_id(stem, "archive timestamp")
}

fn env_abs_path(var: &str) -> Option<PathBuf> {
    let val = env::var_os(var)?;
    if val.is_empty() {
        return None;
    }
    let path = PathBuf::from(val);
    if path.is_absolute() { Some(path) } else { None }
}
