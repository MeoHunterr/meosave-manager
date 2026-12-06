use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

use globset::{Glob, GlobSet, GlobSetBuilder};
use walkdir::WalkDir;

use crate::error::{Result, SaveManagerError};

const HASH_BUFFER_SIZE: usize = 64 * 1024;

/// Build a `GlobSet` matcher from user ignore patterns (e.g., `*.log`, `*.tmp`, `cache/*`).
pub fn build_ignore_matcher(patterns: &[String]) -> Result<GlobSet> {
    let mut builder = GlobSetBuilder::new();
    for raw in patterns {
        let pat = raw.trim();
        if pat.is_empty() {
            continue;
        }
        builder.add(Glob::new(pat)?);
        // Also match nested paths for basename-only patterns like `*.log` or `cache`.
        if !pat.contains('/') {
            builder.add(Glob::new(&format!("**/{pat}"))?);
            builder.add(Glob::new(&format!("**/{pat}/**"))?);
            builder.add(Glob::new(&format!("{pat}/**"))?);
        } else {
            let trimmed = pat.trim_end_matches('/');
            builder.add(Glob::new(&format!("{trimmed}/**"))?);
        }
    }
    Ok(builder.build()?)
}

/// Check whether a relative path (or any of its path segments) matches the ignore matcher.
pub fn is_path_ignored(matcher: &GlobSet, rel_path: &Path) -> bool {
    if matcher.is_empty() {
        return false;
    }
    if matcher.is_match(rel_path) {
        return true;
    }
    if let Some(name) = rel_path.file_name()
        && matcher.is_match(name)
    {
        return true;
    }
    for ancestor in rel_path.ancestors() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        if matcher.is_match(ancestor) {
            return true;
        }
    }
    false
}

/// Collect all non-ignored relative paths inside `root`, sorted lexicographically for deterministic hashing and archiving.
pub fn collect_dir_entries(root: &Path, ignore_patterns: &[String]) -> Result<Vec<PathBuf>> {
    let matcher = build_ignore_matcher(ignore_patterns)?;
    let mut entries = Vec::new();

    let walker = WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            if entry.depth() == 0 {
                return true;
            }
            match entry.path().strip_prefix(root) {
                Ok(rel) => !is_path_ignored(&matcher, rel),
                Err(_) => true,
            }
        });

    for entry in walker {
        let entry = entry.map_err(|e| {
            SaveManagerError::Archive(format!(
                "Failed walking directory '{}': {e}",
                root.display()
            ))
        })?;
        if entry.depth() == 0 {
            continue;
        }
        let rel = entry
            .path()
            .strip_prefix(root)
            .map_err(|e| SaveManagerError::Archive(format!("Strip prefix failed: {e}")))?;
        entries.push(rel.to_path_buf());
    }

    entries.sort_by_key(|a| path_to_normalized_key(a));
    Ok(entries)
}

/// Compute a deterministic BLAKE3 hex hash for a single file or an entire directory (respecting `ignore_patterns`).
pub fn compute_path_hash(path: &Path, is_dir: bool, ignore_patterns: &[String]) -> Result<String> {
    if !path.exists() {
        return Err(SaveManagerError::InvalidPath {
            path: path.to_path_buf(),
            reason: "path does not exist".to_string(),
        });
    }

    let mut hasher = blake3::Hasher::new();

    if !is_dir {
        if !path.is_file() {
            return Err(SaveManagerError::InvalidPath {
                path: path.to_path_buf(),
                reason: "expected a regular file".to_string(),
            });
        }
        hasher.update(b"SINGLE_FILE\0");
        hash_file_contents(&mut hasher, path)?;
        return Ok(hasher.finalize().to_hex().to_string());
    }

    if !path.is_dir() {
        return Err(SaveManagerError::InvalidPath {
            path: path.to_path_buf(),
            reason: "expected a directory".to_string(),
        });
    }

    hasher.update(b"DIRECTORY\0");
    let rel_entries = collect_dir_entries(path, ignore_patterns)?;

    for rel in rel_entries {
        let full = path.join(&rel);
        let key = path_to_normalized_key(&rel);
        let meta = std::fs::symlink_metadata(&full)?;

        if meta.file_type().is_symlink() {
            hasher.update(b"L\0");
            hasher.update(key.as_bytes());
            hasher.update(b"\0");
            let target = std::fs::read_link(&full)?;
            hasher.update(target.to_string_lossy().as_bytes());
            hasher.update(b"\0");
        } else if meta.is_dir() {
            hasher.update(b"D\0");
            hasher.update(key.as_bytes());
            hasher.update(b"\0");
        } else if meta.is_file() {
            hasher.update(b"F\0");
            hasher.update(key.as_bytes());
            hasher.update(b"\0");
            hasher.update(&meta.len().to_le_bytes());
            hash_file_contents(&mut hasher, &full)?;
        }
    }

    Ok(hasher.finalize().to_hex().to_string())
}

fn hash_file_contents(hasher: &mut blake3::Hasher, path: &Path) -> Result<()> {
    let file = File::open(path)?;
    let mut reader = BufReader::with_capacity(HASH_BUFFER_SIZE, file);
    let mut buf = [0u8; HASH_BUFFER_SIZE];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(())
}

fn path_to_normalized_key(path: &Path) -> String {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}
