use std::collections::HashMap;
use std::path::{Path, PathBuf};

use eframe::egui::{self, ColorImage, TextureHandle, TextureId, TextureOptions};
use image::imageops::FilterType;
use meosave_manager_core::GameSummary;

const MAX_BANNER_WIDTH: u32 = 460;
const THUMB_SIZE: u32 = 48;

struct CachedTextures {
    path: PathBuf,
    banner: Option<TextureHandle>,
    thumb: Option<TextureHandle>,
    failed: bool,
}

/// Minimal texture cache holding only GPU `TextureHandle`s (no duplicate raw file bytes in RAM).
#[derive(Default)]
pub struct CoverCache {
    entries: HashMap<String, CachedTextures>,
}

impl CoverCache {
    pub fn banner_texture_id(
        &mut self,
        ctx: &egui::Context,
        summary: &GameSummary,
        covers_dir: &Path,
    ) -> Option<TextureId> {
        let path = resolve_cover_file(summary, covers_dir)?;
        self.ensure_loaded(ctx, &summary.entry.id, &path, false);
        self.entries
            .get(&summary.entry.id)
            .and_then(|e| e.banner.as_ref().map(TextureHandle::id))
    }

    pub fn thumb_texture_id(
        &mut self,
        ctx: &egui::Context,
        summary: &GameSummary,
        covers_dir: &Path,
    ) -> Option<TextureId> {
        let path = resolve_cover_file(summary, covers_dir)?;
        self.ensure_loaded(ctx, &summary.entry.id, &path, true);
        self.entries
            .get(&summary.entry.id)
            .and_then(|e| e.thumb.as_ref().map(TextureHandle::id))
    }

    pub fn invalidate(&mut self, game_id: &str) {
        self.entries.remove(game_id);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    fn ensure_loaded(&mut self, ctx: &egui::Context, game_id: &str, path: &Path, need_thumb: bool) {
        let path_changed = self.entries.get(game_id).is_some_and(|e| e.path != path);
        if path_changed {
            self.entries.remove(game_id);
        }

        let already_resolved = self.entries.get(game_id).is_some_and(|e| {
            e.failed
                || if need_thumb {
                    e.thumb.is_some()
                } else {
                    e.banner.is_some()
                }
        });
        if already_resolved {
            return;
        }

        let decoded = std::fs::read(path)
            .ok()
            .and_then(|raw| image::load_from_memory(&raw).ok());

        let Some(img) = decoded else {
            // Remember failed decode for this path so we do not re-read corrupted files every frame.
            self.entries.insert(
                game_id.to_string(),
                CachedTextures {
                    path: path.to_path_buf(),
                    banner: None,
                    thumb: None,
                    failed: true,
                },
            );
            return;
        };

        let entry = self
            .entries
            .entry(game_id.to_string())
            .or_insert_with(|| CachedTextures {
                path: path.to_path_buf(),
                banner: None,
                thumb: None,
                failed: false,
            });

        if !need_thumb && entry.banner.is_none() {
            let resized = if img.width() > MAX_BANNER_WIDTH {
                let h = ((img.height() as f32) * (MAX_BANNER_WIDTH as f32 / img.width() as f32))
                    .round()
                    .max(1.0) as u32;
                img.resize_exact(MAX_BANNER_WIDTH, h, FilterType::Triangle)
            } else {
                img.clone()
            };
            let rgba = resized.to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            let color_img = ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
            entry.banner = Some(ctx.load_texture(
                format!("cover_banner_{game_id}"),
                color_img,
                TextureOptions::LINEAR,
            ));
        }

        if need_thumb && entry.thumb.is_none() {
            let resized = img.resize_to_fill(THUMB_SIZE, THUMB_SIZE, FilterType::Triangle);
            let rgba = resized.to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            let color_img = ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
            entry.thumb = Some(ctx.load_texture(
                format!("cover_thumb_{game_id}"),
                color_img,
                TextureOptions::LINEAR,
            ));
        }
    }
}

pub fn resolve_cover_file(summary: &GameSummary, covers_dir: &Path) -> Option<PathBuf> {
    if let Some(ref p) = summary.entry.cover_path
        && p.exists()
    {
        return Some(p.clone());
    }
    for ext in ["jpg", "png", "webp", "jpeg"] {
        let candidate = covers_dir.join(format!("{}.{ext}", summary.entry.id));
        if candidate.exists() {
            return Some(candidate);
        }
    }
    None
}
