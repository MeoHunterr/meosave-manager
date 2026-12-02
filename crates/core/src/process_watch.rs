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

    let mut running = HashSet::new();
    let Ok(entries) = fs::read_dir("/proc") else {
        return running;
    };

    for entry in entries.flatten() {
        let fname = entry.file_name();
        let Some(name_str) = fname.to_str() else {
            continue;
        };
        if !name_str.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }

        let pid_dir = entry.path();
        let comm = fs::read_to_string(pid_dir.join("comm"))
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let cmdline = fs::read(pid_dir.join("cmdline"))
            .ok()
            .map(|bytes| {
                bytes
                    .into_iter()
                    .map(|b| if b == 0 { b' ' } else { b })
                    .collect::<Vec<u8>>()
            })
            .and_then(|v| String::from_utf8(v).ok())
            .unwrap_or_default()
            .to_ascii_lowercase();

        for game in &watched {
            if running.contains(&game.id) {
                continue;
            }
            if matches_process(game, &comm, &cmdline) {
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

pub(crate) fn matches_process(game: &GameEntry, comm_lower: &str, cmdline_lower: &str) -> bool {
    if let Some(ref proc_name) = game.process_name {
        let needle = proc_name.trim().to_ascii_lowercase();
        if !needle.is_empty() && (comm_lower == needle || cmdline_lower.contains(&needle)) {
            return true;
        }
    }
    if let Some(appid) = game.steam_appid {
        let appid_arg = format!("appid={appid}");
        let compat_seg = format!("compatdata/{appid}");
        if cmdline_lower.contains(&appid_arg) || cmdline_lower.contains(&compat_seg) {
            return true;
        }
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
        assert!(matches_process(
            &g1,
            "eldenring.exe",
            "z:\\games\\eldenring.exe"
        ));
        assert!(!matches_process(&g1, "bash", "/usr/bin/bash"));

        let g2 = sample_game(None, Some(1245620));
        assert!(matches_process(
            &g2,
            "reaper",
            "/home/u/.steam/reaper steamlaunch appid=1245620 -- proton"
        ));
        assert!(matches_process(
            &g2,
            "wine64-preloader",
            "steam_compat_data_path=/home/u/.local/share/steam/steamapps/compatdata/1245620"
        ));
        assert!(!matches_process(&g2, "reaper", "appid=570"));
    }
}
