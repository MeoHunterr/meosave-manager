pub mod chrome;
pub mod cloud;
pub mod library;
pub mod modals;
pub mod schedule;
pub mod settings;

use std::path::Path;

use eframe::egui::{
    self, Color32, CornerRadius, Frame, Margin, Mesh, Pos2, Rect, RichText, Sense, Shape, Stroke,
    Vec2,
};
use meosave_manager_core::GameSummary;

use crate::cover_cache::CoverCache;
use crate::i18n::T;
use crate::state::{SteamAutocompleteState, SyncBadge, ToastLevel, format_bytes};
use crate::theme::{
    self, ACCENT, BG_ELEVATED, BORDER_HOVER, BORDER_SUBTLE, DANGER, INFO, SUCCESS, TEXT_MUTED, WARN,
};

pub fn render_hydra_game_card(
    ui: &mut egui::Ui,
    summary: &GameSummary,
    badge: SyncBadge,
    covers_dir: &Path,
    cover_cache: &mut CoverCache,
    size: Vec2,
    t: T,
) -> bool {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    paint_cover_or_gradient(ui, rect, summary, covers_dir, cover_cache, true);
    paint_bottom_scrim(ui.painter(), rect);

    let border_color = if response.hovered() {
        ACCENT
    } else {
        BORDER_SUBTLE
    };
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(if response.hovered() { 1.5 } else { 1.0 }, border_color),
        egui::StrokeKind::Inside,
    );

    let (badge_text, badge_bg, badge_fg) = badge_style(badge, t);
    let badge_galley = ui.painter().layout_no_wrap(
        badge_text.to_string(),
        egui::FontId::proportional(11.0),
        badge_fg,
    );
    let badge_pad = Vec2::new(8.0, 3.0);
    let badge_size = badge_galley.size() + badge_pad * 2.0;
    let badge_rect = Rect::from_min_size(
        Pos2::new(rect.right() - badge_size.x - 10.0, rect.top() + 10.0),
        badge_size,
    );
    ui.painter()
        .rect_filled(badge_rect, CornerRadius::same(5), badge_bg);
    ui.painter()
        .galley(badge_rect.min + badge_pad, badge_galley, badge_fg);

    let total_bytes: u64 = summary.local_backups.iter().map(|b| b.size_bytes).sum();
    let last_backup = summary
        .entry
        .last_backup_at
        .map(|dt| dt.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| t.never().to_string());

    let subtitle = format!(
        "{last_backup}  •  {} ({}/{})",
        format_bytes(total_bytes),
        summary.local_backups.len(),
        summary.entry.max_backups
    );

    let max_text_w = (rect.width() - 24.0).max(80.0);
    let title_galley = ui.painter().layout(
        summary.entry.name.clone(),
        egui::FontId::proportional(15.5),
        Color32::WHITE,
        max_text_w,
    );
    let sub_galley = ui.painter().layout(
        subtitle,
        egui::FontId::proportional(11.5),
        Color32::from_rgb(203, 213, 225),
        max_text_w,
    );

    let sub_pos = Pos2::new(
        rect.left() + 12.0,
        rect.bottom() - sub_galley.size().y - 10.0,
    );
    let title_pos = Pos2::new(rect.left() + 12.0, sub_pos.y - title_galley.size().y - 3.0);

    ui.painter().galley(title_pos, title_galley, Color32::WHITE);
    ui.painter()
        .galley(sub_pos, sub_galley, Color32::from_rgb(203, 213, 225));

    response.clicked()
}

pub fn paint_cover_or_gradient(
    ui: &mut egui::Ui,
    rect: Rect,
    summary: &GameSummary,
    covers_dir: &Path,
    cover_cache: &mut CoverCache,
    draw_monogram: bool,
) {
    if let Some(tex_id) = cover_cache.banner_texture_id(ui.ctx(), summary, covers_dir) {
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        let mut mesh = Mesh::with_texture(tex_id);
        mesh.add_rect_with_uv(rect, uv, Color32::WHITE);
        ui.painter().add(Shape::mesh(mesh));
        return;
    }

    let (top_col, bot_col) = theme::placeholder_gradient(&summary.entry.id);
    ui.painter()
        .rect_filled(rect, CornerRadius::same(10), bot_col);
    let mut mesh = Mesh::default();
    let idx = mesh.vertices.len() as u32;
    mesh.colored_vertex(rect.left_top(), top_col);
    mesh.colored_vertex(rect.right_top(), top_col);
    mesh.colored_vertex(rect.right_bottom(), bot_col);
    mesh.colored_vertex(rect.left_bottom(), bot_col);
    mesh.add_triangle(idx, idx + 1, idx + 2);
    mesh.add_triangle(idx, idx + 2, idx + 3);
    ui.painter().add(Shape::mesh(mesh));

    if draw_monogram {
        let monogram: String = summary
            .entry
            .name
            .split_whitespace()
            .filter_map(|w| w.chars().next())
            .take(2)
            .collect::<String>()
            .to_uppercase();
        ui.painter().text(
            Pos2::new(rect.center().x, rect.top() + rect.height() * 0.38),
            egui::Align2::CENTER_CENTER,
            monogram,
            egui::FontId::proportional(34.0),
            Color32::from_rgba_unmultiplied(255, 255, 255, 42),
        );
    }
}

pub fn paint_bottom_scrim(painter: &egui::Painter, rect: Rect) {
    let scrim_top = rect.top() + rect.height() * 0.25;
    let scrim_mid = rect.top() + rect.height() * 0.62;
    let transparent = Color32::from_rgba_unmultiplied(12, 12, 14, 0);
    let mid_dark = Color32::from_rgba_unmultiplied(12, 12, 14, 175);
    let deep_dark = Color32::from_rgba_unmultiplied(12, 12, 14, 240);

    let mut mesh = Mesh::default();
    let i = mesh.vertices.len() as u32;
    mesh.colored_vertex(Pos2::new(rect.left(), scrim_top), transparent);
    mesh.colored_vertex(Pos2::new(rect.right(), scrim_top), transparent);
    mesh.colored_vertex(Pos2::new(rect.right(), scrim_mid), mid_dark);
    mesh.colored_vertex(Pos2::new(rect.left(), scrim_mid), mid_dark);
    mesh.colored_vertex(Pos2::new(rect.right(), rect.bottom()), deep_dark);
    mesh.colored_vertex(Pos2::new(rect.left(), rect.bottom()), deep_dark);

    mesh.add_triangle(i, i + 1, i + 2);
    mesh.add_triangle(i, i + 2, i + 3);
    mesh.add_triangle(i + 3, i + 2, i + 4);
    mesh.add_triangle(i + 3, i + 4, i + 5);
    painter.add(Shape::mesh(mesh));
}

pub fn render_small_thumb(
    ui: &mut egui::Ui,
    summary: &GameSummary,
    covers_dir: &Path,
    cover_cache: &mut CoverCache,
    size: Vec2,
) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    if let Some(tex_id) = cover_cache.thumb_texture_id(ui.ctx(), summary, covers_dir) {
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        let mut mesh = Mesh::with_texture(tex_id);
        mesh.add_rect_with_uv(rect, uv, Color32::WHITE);
        ui.painter().add(Shape::mesh(mesh));
    } else {
        let (col, _) = theme::placeholder_gradient(&summary.entry.id);
        ui.painter().rect_filled(rect, CornerRadius::same(4), col);
        let initial = summary
            .entry
            .name
            .chars()
            .next()
            .unwrap_or('G')
            .to_uppercase()
            .to_string();
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            initial,
            egui::FontId::proportional(11.0),
            Color32::WHITE,
        );
    }
}

pub fn render_steam_dropdown(
    ui: &mut egui::Ui,
    name_field: &mut String,
    steam: &mut SteamAutocompleteState,
    t: T,
    max_height: f32,
) {
    if steam.searching {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new("Steam...").small().color(TEXT_MUTED));
        });
        return;
    }
    if steam.results.is_empty() {
        return;
    }

    Frame::new()
        .fill(Color32::from_rgb(20, 20, 25))
        .stroke(Stroke::new(1.0, BORDER_HOVER))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::same(6))
        .show(ui, |ui| {
            ui.label(
                RichText::new(t.steam_suggestions())
                    .small()
                    .color(TEXT_MUTED),
            );
            let mut chosen: Option<(String, u32, Option<String>)> = None;
            egui::ScrollArea::vertical()
                .max_height(max_height)
                .show(ui, |ui| {
                    for item in &steam.results {
                        let label = format!("{}  (AppID: {})", item.name, item.appid);
                        if ui.selectable_label(false, label).clicked() {
                            chosen = Some((item.name.clone(), item.appid, item.tiny_image.clone()));
                        }
                    }
                });
            if let Some((name, appid, tiny)) = chosen {
                *name_field = name.clone();
                steam.last_query_sent = name;
                steam.selected_appid = Some(appid);
                steam.selected_tiny_image = tiny;
                steam.results.clear();
            }
        });
}

pub fn metric_tile(ui: &mut egui::Ui, title: &str, value: &str, subtitle: &str, accent: Color32) {
    Frame::new()
        .fill(BG_ELEVATED)
        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).small().color(TEXT_MUTED));
            ui.add_space(4.0);
            ui.label(RichText::new(value).size(20.0).strong().color(accent));
            ui.add_space(2.0);
            ui.label(RichText::new(subtitle).small().color(TEXT_MUTED));
        });
}

pub fn badge_style(badge: SyncBadge, t: T) -> (&'static str, Color32, Color32) {
    match badge {
        SyncBadge::Synced => (
            t.badge_synced(),
            Color32::from_rgba_unmultiplied(6, 78, 59, 235),
            SUCCESS,
        ),
        SyncBadge::LocalOnly => (
            t.badge_local_only(),
            Color32::from_rgba_unmultiplied(12, 74, 110, 235),
            INFO,
        ),
        SyncBadge::Unlinked => (
            t.badge_unlinked(),
            Color32::from_rgba_unmultiplied(120, 53, 15, 235),
            WARN,
        ),
    }
}

pub fn sync_badge_chip(ui: &mut egui::Ui, badge: SyncBadge, t: T) {
    let (label, bg, fg) = badge_style(badge, t);
    theme::chip(ui, label, bg, fg);
}

pub fn toast_color(level: ToastLevel) -> Color32 {
    match level {
        ToastLevel::Success => SUCCESS,
        ToastLevel::Info => INFO,
        ToastLevel::Error => DANGER,
    }
}
