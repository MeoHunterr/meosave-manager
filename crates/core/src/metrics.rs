use std::fs;
use std::path::Path;

use walkdir::WalkDir;

use crate::config::load_config;
use crate::error::Result;
use crate::paths::AppPaths;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StorageMetrics {
    pub backups_bytes: u64,
    pub total_games: usize,
    pub total_backup_files: usize,
    pub safety_snapshots_bytes: u64,
    pub safety_snapshot_files: usize,
    pub covers_bytes: u64,
    pub cover_files: usize,
}

impl StorageMetrics {
    pub fn total_bytes(&self) -> u64 {
        self.backups_bytes + self.safety_snapshots_bytes + self.covers_bytes
    }
}

/// Compute local storage breakdown across `backups/`, `safety-snapshots/`, and `covers/`.
pub fn compute_storage_metrics(paths: &AppPaths) -> Result<StorageMetrics> {
    let total_games = load_config(paths).map(|c| c.games.len()).unwrap_or(0);
    let (backups_bytes, total_backup_files) = dir_stats(&paths.backups_root(), Some(".tar.zst"));
    let (safety_snapshots_bytes, safety_snapshot_files) =
        dir_stats(&paths.safety_snapshots_root(), Some(".tar.zst"));
    let (covers_bytes, cover_files) = dir_stats(&paths.covers_dir(), None);

    Ok(StorageMetrics {
        backups_bytes,
        total_games,
        total_backup_files,
        safety_snapshots_bytes,
        safety_snapshot_files,
        covers_bytes,
        cover_files,
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProcessMemoryMetrics {
    /// Total resident set size (`VmRSS`, includes shared GPU/system libraries).
    pub rss_bytes: u64,
    /// Proportional Set Size (`Pss` from `/proc/self/smaps_rollup`, shares shared libs fairly).
    pub pss_bytes: Option<u64>,
    /// Strictly private memory (`Private_Clean + Private_Dirty` from `/proc/self/smaps_rollup`).
    pub private_bytes: Option<u64>,
}

/// Read current process resident memory (`VmRSS`) in bytes from `/proc/self/status` on Linux.
pub fn read_process_rss_bytes() -> Option<u64> {
    let content = fs::read_to_string("/proc/self/status").ok()?;
    parse_vm_rss_from_status(&content)
}

/// Read detailed process memory metrics (`VmRSS`, `Pss`, and `Private_Clean + Private_Dirty`)
/// from `/proc/self/status` and `/proc/self/smaps_rollup`.
pub fn read_process_memory_metrics() -> Option<ProcessMemoryMetrics> {
    let rss_bytes = read_process_rss_bytes()?;
    let (pss_bytes, private_bytes) = fs::read_to_string("/proc/self/smaps_rollup")
        .ok()
        .map(|s| parse_smaps_rollup(&s))
        .unwrap_or((None, None));
    Some(ProcessMemoryMetrics {
        rss_bytes,
        pss_bytes,
        private_bytes,
    })
}

/// Parse `VmRSS` line (in kB) from `/proc/self/status` content into bytes.
pub fn parse_vm_rss_from_status(status_content: &str) -> Option<u64> {
    for line in status_content.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
            return Some(kb.saturating_mul(1024));
        }
    }
    None
}

/// Parse `Pss`, `Private_Clean`, and `Private_Dirty` (in kB) from `/proc/self/smaps_rollup`.
pub fn parse_smaps_rollup(content: &str) -> (Option<u64>, Option<u64>) {
    let mut pss_kb: Option<u64> = None;
    let mut priv_clean_kb: Option<u64> = None;
    let mut priv_dirty_kb: Option<u64> = None;

    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("Pss:") {
            pss_kb = rest.split_whitespace().next().and_then(|v| v.parse().ok());
        } else if let Some(rest) = line.strip_prefix("Private_Clean:") {
            priv_clean_kb = rest.split_whitespace().next().and_then(|v| v.parse().ok());
        } else if let Some(rest) = line.strip_prefix("Private_Dirty:") {
            priv_dirty_kb = rest.split_whitespace().next().and_then(|v| v.parse().ok());
        }
    }

    let pss = pss_kb.map(|kb| kb.saturating_mul(1024));
    let private = match (priv_clean_kb, priv_dirty_kb) {
        (Some(c), Some(d)) => Some(c.saturating_add(d).saturating_mul(1024)),
        (Some(c), None) => Some(c.saturating_mul(1024)),
        (None, Some(d)) => Some(d.saturating_mul(1024)),
        (None, None) => None,
    };
    (pss, private)
}

/// Delete all cached cover images in `covers/` and return bytes freed.
pub fn clear_cover_cache(paths: &AppPaths) -> Result<u64> {
    let dir = paths.covers_dir();
    let (bytes, _) = dir_stats(&dir, None);
    if dir.exists() {
        fs::remove_dir_all(&dir)?;
    }
    Ok(bytes)
}

/// Delete all pre-restore safety snapshots in `safety-snapshots/` and return bytes freed.
pub fn clear_safety_snapshots(paths: &AppPaths) -> Result<u64> {
    let dir = paths.safety_snapshots_root();
    let (bytes, _) = dir_stats(&dir, None);
    if dir.exists() {
        fs::remove_dir_all(&dir)?;
    }
    Ok(bytes)
}

fn dir_stats(root: &Path, required_suffix: Option<&str>) -> (u64, usize) {
    if !root.exists() {
        return (0, 0);
    }
    let mut total_bytes = 0u64;
    let mut count = 0usize;
    for entry in WalkDir::new(root).follow_links(false).into_iter().flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy();
        let bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
        total_bytes = total_bytes.saturating_add(bytes);
        if required_suffix.is_none_or(|suf| name.ends_with(suf)) {
            count += 1;
        }
    }
    (total_bytes, count)
}

#[cfg(test)]
mod tests {
    use super::{parse_smaps_rollup, parse_vm_rss_from_status};

    #[test]
    fn parses_vm_rss_kb_to_bytes() {
        let sample =
            "Name:\tmeosave-manager-gui\nVmPeak:\t  123456 kB\nVmRSS:\t   42100 kB\nThreads:\t4\n";
        assert_eq!(parse_vm_rss_from_status(sample), Some(42_100 * 1024));
        assert_eq!(parse_vm_rss_from_status("Name:\tfoo\n"), None);
    }

    #[test]
    fn parses_smaps_rollup_pss_and_private_bytes() {
        let sample = "\
00400000-7fff00000000 ---p 00000000 00:00 0 [rollup]
Rss:              139000 kB
Pss:               48500 kB
Shared_Clean:      82000 kB
Shared_Dirty:       2000 kB
Private_Clean:      9000 kB
Private_Dirty:     36000 kB
";
        let (pss, priv_bytes) = parse_smaps_rollup(sample);
        assert_eq!(pss, Some(48_500 * 1024));
        assert_eq!(priv_bytes, Some(45_000 * 1024));
    }
}
