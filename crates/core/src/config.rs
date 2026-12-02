use std::fs;
use std::io::Write;
use std::path::Path;

use tempfile::Builder;

use crate::error::Result;
use crate::model::AppConfig;
use crate::paths::AppPaths;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

/// Load `config.json`, returning an empty default configuration if it does not exist yet.
pub fn load_config(paths: &AppPaths) -> Result<AppConfig> {
    let config_file = paths.config_file();
    if !config_file.exists() {
        return Ok(AppConfig::default());
    }
    let content = fs::read_to_string(&config_file)?;
    let config: AppConfig = serde_json::from_str(&content)?;
    Ok(config)
}

/// Atomically persist `config.json` with strict `0600` permissions on Unix.
pub fn save_config(paths: &AppPaths, config: &AppConfig) -> Result<()> {
    ensure_dir_private(&paths.config_dir)?;
    let config_file = paths.config_file();
    let json = serde_json::to_string_pretty(config)?;

    let mut tmp = Builder::new()
        .prefix(".config-")
        .suffix(".tmp")
        .tempfile_in(&paths.config_dir)?;

    #[cfg(unix)]
    {
        fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o600))?;
    }

    tmp.write_all(json.as_bytes())?;
    tmp.write_all(b"\n")?;
    tmp.as_file().sync_all()?;
    tmp.persist(&config_file).map_err(|e| e.error)?;

    #[cfg(unix)]
    {
        fs::set_permissions(&config_file, fs::Permissions::from_mode(0o600))?;
    }

    Ok(())
}

fn ensure_dir_private(dir: &Path) -> Result<()> {
    if !dir.exists() {
        fs::create_dir_all(dir)?;
        #[cfg(unix)]
        {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(())
}

/// Generate a deterministic, URL/filesystem-safe slug ID from a game name.
pub fn slugify_game_id(name: &str, existing_ids: &[String]) -> String {
    let mut base = String::new();
    let mut prev_dash = false;

    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            base.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !base.is_empty() {
            base.push('-');
            prev_dash = true;
        }
    }

    let base = base.trim_matches('-').to_string();
    let base = if base.is_empty() {
        "game".to_string()
    } else {
        base
    };

    if !existing_ids.iter().any(|id| id == &base) {
        return base;
    }

    let mut suffix = 2usize;
    loop {
        let candidate = format!("{base}-{suffix}");
        if !existing_ids.iter().any(|id| id == &candidate) {
            return candidate;
        }
        suffix += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::slugify_game_id;

    #[test]
    fn slugify_handles_symbols_and_collisions() {
        assert_eq!(slugify_game_id("Baldur's Gate 3!", &[]), "baldur-s-gate-3");
        assert_eq!(
            slugify_game_id("Hades", &["hades".to_string()]),
            "hades-2"
        );
        assert_eq!(
            slugify_game_id("Hades", &["hades".to_string(), "hades-2".to_string()]),
            "hades-3"
        );
        assert_eq!(slugify_game_id("!!!", &[]), "game");
    }
}
