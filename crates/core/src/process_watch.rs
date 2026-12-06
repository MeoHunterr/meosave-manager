use std::collections::HashSet;
use std::fs;

use crate::model::GameEntry;

/// Snapshot of currently running game IDs among games with `backup_on_exit == true`.
/// Scans Linux `/proc/<pid>/comm` and `/proc/<pid>/cmdline` without spawning subprocesses.
pub fn detect_running_games(games: &[GameEntry]) -> HashSet<String> {
    let watched: Vec<&GameEntry> = games
        .iter()
        .filter(|g| g.is_linked() && g.backup_on_exit && has_watch_matcher(g))
        .collect();

    if watched.is_empty() {
        return HashSet::new();
    }

    let self_pid = std::process::id().to_string();
    let mut running = HashSet::new();
    let Ok(entries) = fs::read_dir("/proc") else {
        return running;
    };

    for entry in entries.flatten() {
        let fname = entry.file_name();
        let Some(name_str) = fname.to_str() else {
            continue;
        };
        if !name_str.bytes().all(|b| b.is_ascii_digit()) || name_str == self_pid {
            continue;
        }

        let pid_dir = entry.path();
        let comm = fs::read_to_string(pid_dir.join("comm"))
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let argv: Vec<String> = fs::read(pid_dir.join("cmdline"))
            .ok()
            .map(|bytes| {
                bytes
                    .split(|&b| b == 0)
                    .filter(|seg| !seg.is_empty())
                    .map(|seg| String::from_utf8_lossy(seg).to_ascii_lowercase())
                    .collect()
            })
            .unwrap_or_default();

        for game in &watched {
            if running.contains(&game.id) {
                continue;
            }
            if matches_process_argv(game, &comm, &argv) {
                running.insert(game.id.clone());
            }
        }

        if running.len() == watched.len() {
            break;
        }
    }

    running
}

pub fn has_watch_matcher(game: &GameEntry) -> bool {
    game.process_name
        .as_deref()
        .is_some_and(|p| !p.trim().is_empty())
        || game.steam_appid.is_some()
}

pub(crate) fn matches_process_argv(
    game: &GameEntry,
    comm_lower: &str,
    argv_lower: &[String],
) -> bool {
    if let Some(ref proc_name) = game.process_name {
        let needle = proc_name.trim().to_ascii_lowercase();
        if !needle.is_empty() {
            if comm_lower == needle {
                return true;
            }
            // Check exact executable basename of argv entries (handles native binaries and Wine/Proton `.exe` args)
            // without matching arbitrary substrings inside unrelated shell/browser command lines.
            for (idx, arg) in argv_lower.iter().enumerate() {
                if arg_basename(arg) == needle
                    && (idx == 0 || looks_like_executable_path(arg, &needle))
                {
                    return true;
                }
            }
        }
    }
    if let Some(appid) = game.steam_appid {
        let appid_arg = format!("appid={appid}");
        let compat_seg = format!("compatdata/{appid}");
        for arg in argv_lower {
            if contains_bounded_token(arg, &appid_arg) || contains_bounded_token(arg, &compat_seg) {
                return true;
            }
        }
    }
    false
}

fn arg_basename(arg: &str) -> &str {
    arg.rsplit(['/', '\\']).next().unwrap_or(arg)
}

fn looks_like_executable_path(arg: &str, needle: &str) -> bool {
    arg == needle
        || arg.contains('/')
        || arg.contains('\\')
        || needle.ends_with(".exe")
        || needle.ends_with(".x86_64")
        || needle.ends_with(".bin")
}

/// Match `needle` in `haystack` ensuring the token is not followed by another digit
/// (so `appid=123` never falsely matches `appid=1234`).
fn contains_bounded_token(haystack: &str, needle: &str) -> bool {
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(needle) {
        let abs = start + pos;
        let after = abs + needle.len();
        let next_is_digit = haystack
            .as_bytes()
            .get(after)
            .is_some_and(u8::is_ascii_digit);
        if !next_is_digit {
            return true;
        }
        start = after;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn sample_game(proc_name: Option<&str>, appid: Option<u32>) -> GameEntry {
        GameEntry {
            id: "elden-ring".into(),
            name: "Elden Ring".into(),
            local_path: Some(PathBuf::from("/tmp/er")),
            is_dir: true,
            file_name: None,
            ignore_patterns: vec![],
            max_backups: 5,
            last_hash: None,
            last_backup_at: None,
            steam_appid: appid,
            cover_path: None,
            auto_sync: None,
            schedule_interval_hours: None,
            backup_on_exit: true,
            process_name: proc_name.map(ToString::to_string),
        }
    }

    #[test]
    fn matches_by_process_name_or_steam_proton_cmdline() {
        let g1 = sample_game(Some("eldenring.exe"), None);
        assert!(matches_process_argv(
            &g1,
            "eldenring.exe",
            &["z:\\games\\eldenring.exe".into()]
        ));
        assert!(matches_process_argv(
            &g1,
            "wine64-preloader",
            &["wine64-preloader".into(), "z:\\games\\eldenring.exe".into()]
        ));
        assert!(!matches_process_argv(
            &g1,
            "bash",
            &[
                "/usr/bin/bash".into(),
                "-c".into(),
                "echo eldenring.exe".into()
            ]
        ));

        let g2 = sample_game(None, Some(1245620));
        assert!(matches_process_argv(
            &g2,
            "reaper",
            &[
                "/home/u/.steam/reaper".into(),
                "steamlaunch".into(),
                "appid=1245620".into(),
                "--".into(),
                "proton".into()
            ]
        ));
        assert!(matches_process_argv(
            &g2,
            "wine64-preloader",
            &[
                "steam_compat_data_path=/home/u/.local/share/steam/steamapps/compatdata/1245620"
                    .into()
            ]
        ));
        assert!(!matches_process_argv(
            &g2,
            "reaper",
            &["appid=12456209".into()]
        ));
        assert!(!matches_process_argv(
            &g2,
            "wine64-preloader",
            &["compatdata/12456201/pfx".into()]
        ));
    }
}
