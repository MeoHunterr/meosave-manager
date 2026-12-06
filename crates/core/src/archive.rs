use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use tempfile::Builder;

use crate::error::{Result, SaveManagerError};
use crate::hasher::collect_dir_entries;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

/// Default zstd compression level: fast with strong compression ratio.
pub const ZSTD_COMPRESSION_LEVEL: i32 = 3;

/// Create a `.tar.zst` archive of either a single file or a directory (honoring `ignore_patterns`),
/// written atomically via a temporary sibling file.
pub fn create_archive(
    src: &Path,
    is_dir: bool,
    ignore_patterns: &[String],
    dest: &Path,
) -> Result<u64> {
    if !src.exists() {
        return Err(SaveManagerError::InvalidPath {
            path: src.to_path_buf(),
            reason: "source path does not exist".to_string(),
        });
    }

    let dest_parent = dest.parent().ok_or_else(|| {
        SaveManagerError::Archive(format!(
            "Archive destination has no parent directory: {}",
            dest.display()
        ))
    })?;
    fs::create_dir_all(dest_parent)?;

    let tmp = Builder::new()
        .prefix(".archive-")
        .suffix(".tmp")
        .tempfile_in(dest_parent)?;

    {
        let encoder = zstd::stream::write::Encoder::new(tmp.as_file(), ZSTD_COMPRESSION_LEVEL)
            .map_err(|e| SaveManagerError::Archive(format!("Failed to init zstd encoder: {e}")))?;
        let mut tar_builder = tar::Builder::new(encoder);
        tar_builder.follow_symlinks(false);

        if !is_dir {
            if !src.is_file() {
                return Err(SaveManagerError::InvalidPath {
                    path: src.to_path_buf(),
                    reason: "expected a regular file".to_string(),
                });
            }
            let file_name = src
                .file_name()
                .ok_or_else(|| SaveManagerError::InvalidPath {
                    path: src.to_path_buf(),
                    reason: "file has no filename".to_string(),
                })?;
            tar_builder
                .append_path_with_name(src, file_name)
                .map_err(|e| {
                    SaveManagerError::Archive(format!("Failed adding file to tar: {e}"))
                })?;
        } else {
            if !src.is_dir() {
                return Err(SaveManagerError::InvalidPath {
                    path: src.to_path_buf(),
                    reason: "expected a directory".to_string(),
                });
            }
            let rel_entries = collect_dir_entries(src, ignore_patterns)?;
            for rel in rel_entries {
                let full = src.join(&rel);
                let meta = fs::symlink_metadata(&full)?;
                if meta.is_dir() {
                    tar_builder.append_dir(&rel, &full).map_err(|e| {
                        SaveManagerError::Archive(format!(
                            "Failed adding directory '{}' to tar: {e}",
                            rel.display()
                        ))
                    })?;
                } else {
                    tar_builder
                        .append_path_with_name(&full, &rel)
                        .map_err(|e| {
                            SaveManagerError::Archive(format!(
                                "Failed adding entry '{}' to tar: {e}",
                                rel.display()
                            ))
                        })?;
                }
            }
        }

        let encoder = tar_builder.into_inner().map_err(|e| {
            SaveManagerError::Archive(format!("Failed finalizing tar archive: {e}"))
        })?;
        let mut file = encoder.finish().map_err(|e| {
            SaveManagerError::Archive(format!("Failed finalizing zstd stream: {e}"))
        })?;
        file.flush()?;
        file.sync_all()?;
    }

    tmp.persist(dest).map_err(|e| e.error)?;
    let size = fs::metadata(dest)?.len();
    Ok(size)
}

/// Extract a `.tar.zst` archive safely to `dest`, preserving Unix permissions and
/// using a sibling staging directory/file in the same parent directory (with `EXDEV` fallback copy).
pub fn extract_archive(archive_path: &Path, dest: &Path, is_dir: bool) -> Result<()> {
    if !archive_path.exists() {
        return Err(SaveManagerError::BackupNotFound(
            archive_path.display().to_string(),
        ));
    }

    if is_dir {
        extract_dir_archive(archive_path, dest)
    } else {
        extract_single_file_archive(archive_path, dest)
    }
}

fn extract_dir_archive(archive_path: &Path, dest: &Path) -> Result<()> {
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    // Stage in the SAME parent directory so atomic `rename` stays on the same mount point (avoids EXDEV).
    let staging = Builder::new()
        .prefix(".meosave-manager-staging-")
        .tempdir_in(parent)?;
    let staging_path = staging.path().to_path_buf();

    unpack_tar_zst_into(archive_path, &staging_path)?;

    let mut backup_old_path: Option<PathBuf> = None;
    if dest.exists() {
        let old_holder = Builder::new()
            .prefix(".meosave-manager-prev-")
            .tempdir_in(parent)?;
        let old_target = old_holder.keep();
        // Remove the empty placeholder dir so rename can take its path cleanly.
        fs::remove_dir(&old_target)?;
        move_path_with_exdev_fallback(dest, &old_target)?;
        backup_old_path = Some(old_target);
    }

    // Persist staging directory so TempDir::drop doesn't delete it on success.
    let persisted_staging = staging.keep();
    match move_path_with_exdev_fallback(&persisted_staging, dest) {
        Ok(()) => {
            if let Some(old_path) = backup_old_path {
                let _ = fs::remove_dir_all(old_path);
            }
            Ok(())
        }
        Err(err) => {
            // Roll back original directory if swap failed.
            let _ = fs::remove_dir_all(&persisted_staging);
            if let Some(old_path) = backup_old_path {
                let _ = move_path_with_exdev_fallback(&old_path, dest);
            }
            Err(err)
        }
    }
}

fn extract_single_file_archive(archive_path: &Path, dest: &Path) -> Result<()> {
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    let file = File::open(archive_path)?;
    let decoder = zstd::stream::read::Decoder::new(file)
        .map_err(|e| SaveManagerError::Archive(format!("Failed opening zstd archive: {e}")))?;
    let mut archive = tar::Archive::new(decoder);
    archive.set_preserve_permissions(true);

    let entries = archive
        .entries()
        .map_err(|e| SaveManagerError::Archive(format!("Failed reading tar entries: {e}")))?;

    for entry_res in entries {
        let mut entry = entry_res
            .map_err(|e| SaveManagerError::Archive(format!("Failed reading tar entry: {e}")))?;
        let entry_path = entry
            .path()
            .map_err(|e| SaveManagerError::Archive(format!("Invalid entry path: {e}")))?;
        validate_safe_rel_path(&entry_path)?;

        if entry.header().entry_type().is_file() {
            #[cfg(unix)]
            let mode = entry.header().mode().ok();

            let mut tmp = Builder::new()
                .prefix(".meosave-manager-file-")
                .suffix(".tmp")
                .tempfile_in(parent)?;
            std::io::copy(&mut entry, &mut tmp)?;
            tmp.as_file().sync_all()?;

            #[cfg(unix)]
            if let Some(m) = mode {
                fs::set_permissions(tmp.path(), fs::Permissions::from_mode(m & 0o0777))?;
            }

            let tmp_path = tmp.into_temp_path();
            match tmp_path.persist(dest) {
                Ok(_) => return Ok(()),
                Err(persist_err) => {
                    // Fallback copy if persist fails across devices (EXDEV).
                    let persisted_tmp = persist_err.path;
                    let res = move_path_with_exdev_fallback(&persisted_tmp, dest);
                    let _ = persisted_tmp.close();
                    return res;
                }
            }
        }
    }

    Err(SaveManagerError::Archive(
        "Single-file archive did not contain any regular file entry".to_string(),
    ))
}

fn unpack_tar_zst_into(archive_path: &Path, target_dir: &Path) -> Result<()> {
    let file = File::open(archive_path)?;
    let decoder = zstd::stream::read::Decoder::new(file)
        .map_err(|e| SaveManagerError::Archive(format!("Failed opening zstd archive: {e}")))?;
    let mut archive = tar::Archive::new(decoder);
    archive.set_preserve_permissions(true);

    // Defer setting directory permissions until after children are extracted so read-only dirs work.
    #[cfg(unix)]
    let mut deferred_dir_modes: Vec<(PathBuf, u32)> = Vec::new();

    let entries = archive
        .entries()
        .map_err(|e| SaveManagerError::Archive(format!("Failed reading tar entries: {e}")))?;

    for entry_res in entries {
        let mut entry = entry_res
            .map_err(|e| SaveManagerError::Archive(format!("Failed reading tar entry: {e}")))?;
        let rel_path = entry
            .path()
            .map_err(|e| SaveManagerError::Archive(format!("Invalid entry path: {e}")))?
            .into_owned();
        validate_safe_rel_path(&rel_path)?;

        let out_path = target_dir.join(&rel_path);
        let entry_type = entry.header().entry_type();

        if entry_type.is_dir() {
            ensure_no_symlink_ancestors(target_dir, &rel_path)?;
            fs::create_dir_all(&out_path)?;
            #[cfg(unix)]
            if let Ok(mode) = entry.header().mode() {
                deferred_dir_modes.push((out_path, mode & 0o0777));
            }
        } else if entry_type.is_file() {
            ensure_no_symlink_ancestors(target_dir, &rel_path)?;
            if let Some(p) = out_path.parent() {
                fs::create_dir_all(p)?;
            }
            let mut out_file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&out_path)
                .map_err(|e| {
                    SaveManagerError::Archive(format!(
                        "Failed creating unpacked file '{}': {e}",
                        rel_path.display()
                    ))
                })?;
            std::io::copy(&mut entry, &mut out_file).map_err(|e| {
                SaveManagerError::Archive(format!(
                    "Failed unpacking '{}' to '{}': {e}",
                    rel_path.display(),
                    out_path.display()
                ))
            })?;
            #[cfg(unix)]
            if let Ok(mode) = entry.header().mode() {
                fs::set_permissions(&out_path, fs::Permissions::from_mode(mode & 0o0777))?;
            }
        } else {
            return Err(SaveManagerError::Archive(format!(
                "Disallowed archive entry type ({:?}) for '{}': symlinks, hardlinks, and special devices are rejected",
                entry_type,
                rel_path.display()
            )));
        }
    }

    #[cfg(unix)]
    {
        deferred_dir_modes.sort_by_key(|a| std::cmp::Reverse(a.0.components().count()));
        for (dir, mode) in deferred_dir_modes {
            fs::set_permissions(&dir, fs::Permissions::from_mode(mode))?;
        }
    }

    Ok(())
}

fn ensure_no_symlink_ancestors(root: &Path, rel_path: &Path) -> Result<()> {
    let mut cursor = root.to_path_buf();
    for comp in rel_path.components() {
        if let Component::Normal(seg) = comp {
            cursor.push(seg);
            if let Ok(meta) = fs::symlink_metadata(&cursor)
                && meta.file_type().is_symlink()
            {
                return Err(SaveManagerError::Archive(format!(
                    "Symlink detected in extraction path: {}",
                    rel_path.display()
                )));
            }
        }
    }
    Ok(())
}

fn validate_safe_rel_path(path: &Path) -> Result<()> {
    for comp in path.components() {
        match comp {
            Component::Normal(_) | Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(SaveManagerError::Archive(format!(
                    "Unsafe path detected inside archive: {}",
                    path.display()
                )));
            }
        }
    }
    Ok(())
}

/// Move a file or directory from `src` to `dst`, falling back to a permission-preserving
/// copy + remove if `fs::rename` fails with `EXDEV` (cross-device link, e.g., `/run/media/...`).
pub fn move_path_with_exdev_fallback(src: &Path, dst: &Path) -> Result<()> {
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(err) if is_exdev(&err) => {
            copy_path_recursive(src, dst)?;
            if fs::symlink_metadata(src)?.is_dir() {
                fs::remove_dir_all(src)?;
            } else {
                fs::remove_file(src)?;
            }
            Ok(())
        }
        Err(err) => Err(err.into()),
    }
}

fn is_exdev(err: &std::io::Error) -> bool {
    #[cfg(unix)]
    {
        // EXDEV = 18 on Linux/Unix
        err.raw_os_error() == Some(18) || err.kind() == std::io::ErrorKind::CrossesDevices
    }
    #[cfg(not(unix))]
    {
        err.kind() == std::io::ErrorKind::CrossesDevices
    }
}

/// Recursively copy a file or directory while preserving Unix file permissions and symlinks.
pub fn copy_path_recursive(src: &Path, dst: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(src)?;

    if meta.file_type().is_symlink() {
        #[cfg(unix)]
        {
            let target = fs::read_link(src)?;
            std::os::unix::fs::symlink(target, dst)?;
            return Ok(());
        }
    }

    if meta.is_file() {
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(src, dst)?;
        #[cfg(unix)]
        {
            fs::set_permissions(dst, fs::Permissions::from_mode(meta.permissions().mode()))?;
        }
        return Ok(());
    }

    if meta.is_dir() {
        fs::create_dir_all(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            let child_src = entry.path();
            let child_dst = dst.join(entry.file_name());
            copy_path_recursive(&child_src, &child_dst)?;
        }
        #[cfg(unix)]
        {
            fs::set_permissions(dst, fs::Permissions::from_mode(meta.permissions().mode()))?;
        }
        return Ok(());
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::validate_safe_rel_path;
    use std::path::Path;

    #[test]
    fn rejects_zip_slip_traversal_paths() {
        assert!(validate_safe_rel_path(Path::new("slot1/save.dat")).is_ok());
        assert!(validate_safe_rel_path(Path::new("../escape.dat")).is_err());
        assert!(validate_safe_rel_path(Path::new("slot1/../../etc/passwd")).is_err());
        assert!(validate_safe_rel_path(Path::new("/etc/passwd")).is_err());
    }
}
