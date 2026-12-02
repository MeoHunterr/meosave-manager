use std::path::Path;
use std::time::Instant;

use eframe::egui::{
    self, Align, Color32, CornerRadius, Frame, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke,
    Vec2,
};
use egui_phosphor::regular as icons;
use meosave_manager_core::{GameSummary, Language, VaultManifest};

use crate::cover_cache::CoverCache;
use crate::i18n::T;
use crate::state::{
    DeleteConfirmModal, GameDetailPageState, GameDetailSubTab, PickerPurpose, RestoreConfirmModal,
    SteamAutocompleteState, SyncBadge, compute_sync_badge, format_bytes,
};
use crate::theme::{
    self, ACCENT, BG_CARD, BG_ELEVATED, BORDER_HOVER, BORDER_SUBTLE, DANGER, INFO, SUCCESS,
    TEXT_MUTED, TEXT_PRIMARY, WARN,
};
use crate::worker::WorkerRequest;

#[derive(Default)]
pub struct DetailViewActions {
    pub requests: Vec<WorkerRequest>,
    pub open_restore_confirm: Option<RestoreConfirmModal>,
    pub open_delete_confirm: Option<DeleteConfirmModal>,
    pub copied_toast: Option<String>,
    pub error_toast: Option<String>,
}

/// Render the full-page Hydra/Steam-style Game Detail View inside the central panel.
#[allow(clippy::too_many_arguments)]
pub fn render_game_detail_page(
    ui: &mut egui::Ui,
    summary: &GameSummary,
    page: &mut GameDetailPageState,
    remote_manifest: Option<&VaultManifest>,
    covers_dir: &Path,
    cover_cache: &mut CoverCache,
    is_busy: bool,
    auto_fetch_steam_covers: bool,
    developer_mode: bool,
    lang: Language,
) -> DetailViewActions {
    let t = T(lang);
    let mut actions = DetailViewActions::default();
    let badge = compute_sync_badge(summary, remote_manifest);

    egui::ScrollArea::vertical()
        .id_salt("game_detail_full_scroll")
        .show(ui, |ui| {
            let banner_w = ui.available_width().max(320.0);
            let banner_h = 196.0;
            let (rect, _) = ui.allocate_exact_size(Vec2::new(banner_w, banner_h), Sense::hover());

            paint_hero_banner(ui, rect, summary, covers_dir, cover_cache);
            paint_hero_gradient(ui.painter(), rect);
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(10),
                Stroke::new(1.0, BORDER_SUBTLE),
                egui::StrokeKind::Inside,
            );

            let badges_y = rect.bottom() - 28.0;
            let title_pos = Pos2::new(rect.left() + 20.0, badges_y - 34.0);
            ui.painter().text(
                title_pos,
                egui::Align2::LEFT_CENTER,
                &summary.entry.name,
                egui::FontId::proportional(24.0),
                Color32::WHITE,
            );

            let mut cursor_x = rect.left() + 20.0;
            let (badge_label, badge_bg, badge_fg) = detail_badge_style(badge, t);
            cursor_x = draw_banner_pill(ui.painter(), Pos2::new(cursor_x, badges_y), badge_label, badge_bg, badge_fg);
            cursor_x += 8.0;

            let type_label = if summary.entry.is_dir {
                t.type_folder()
            } else {
                t.type_file()
            };
            cursor_x = draw_banner_pill(
                ui.painter(),
                Pos2::new(cursor_x, badges_y),
                type_label,
                Color32::from_rgba_unmultiplied(36, 36, 43, 225),
                TEXT_PRIMARY,
            );
            cursor_x += 8.0;

            if let Some(appid) = summary.entry.steam_appid {
                draw_banner_pill(
                    ui.painter(),
                    Pos2::new(cursor_x, badges_y),
                    &format!("Steam #{appid}"),
                    Color32::from_rgba_unmultiplied(36, 36, 43, 225),
                    INFO,
                );
            }

            ui.add_space(14.0);

            ui.horizontal(|ui| {
                let backups_sel = page.sub_tab == GameDetailSubTab::Backups;
                let settings_sel = page.sub_tab == GameDetailSubTab::Settings;

                if sub_tab_btn(
                    ui,
                    backups_sel,
                    &format!("{}  {}", icons::CLOCK_COUNTER_CLOCKWISE, t.subtab_backups()),
                ) {
                    page.sub_tab = GameDetailSubTab::Backups;
                }
                if sub_tab_btn(
                    ui,
                    settings_sel,
                    &format!("{}  {}", icons::SLIDERS_HORIZONTAL, t.subtab_game_settings()),
                ) {
                    page.sub_tab = GameDetailSubTab::Settings;
                }
            });

            ui.add_space(4.0);
            ui.separator();
            ui.add_space(12.0);

            match page.sub_tab {
                GameDetailSubTab::Backups => {
                    render_backups_subtab(
                        ui,
                        summary,
                        page,
                        is_busy,
                        developer_mode,
                        t,
                        &mut actions,
                    );
                }
                GameDetailSubTab::Settings => {
                    render_game_settings_subtab(
                        ui,
                        summary,
                        page,
                        is_busy,
                        auto_fetch_steam_covers,
                        developer_mode,
                        t,
                        &mut actions,
                    );
                }
            }
        });

    actions
}

fn render_backups_subtab(
    ui: &mut egui::Ui,
    summary: &GameSummary,
    page: &GameDetailPageState,
    is_busy: bool,
    developer_mode: bool,
    t: T,
    actions: &mut DetailViewActions,
) {
    theme::card_frame()
        .inner_margin(Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_max_width((ui.available_width() - 96.0).max(180.0));
                    ui.label(
                        RichText::new(t.detail_local_path())
                            .small()
                            .strong()
                            .color(TEXT_MUTED),
                    );
                    ui.add_space(2.0);
                    match &summary.entry.local_path {
                        Some(p) => {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(p.display().to_string())
                                        .monospace()
                                        .small()
                                        .color(TEXT_PRIMARY),
                                )
                                .wrap(),
                            );
                        }
                        None => {
                            ui.label(RichText::new(t.unlinked_path_hint()).small().color(WARN));
                        }
                    }
                });

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(ref p) = summary.entry.local_path {
                        if ui
                            .small_button(icons::COPY)
                            .on_hover_text(t.btn_copy())
                            .clicked()
                        {
                            let s = p.display().to_string();
                            ui.ctx().copy_text(s.clone());
                            actions.copied_toast = Some(s);
                        }
                        if ui
                            .small_button(icons::FOLDER_OPEN)
                            .on_hover_text(t.btn_open_folder())
                            .clicked()
                        {
                            actions.requests.push(WorkerRequest::OpenFolder {
                                path: p.clone(),
                            });
                        }
                    } else if ui
                        .add_enabled(
                            !is_busy,
                            egui::Button::new(
                                RichText::new(t.btn_link_path())
                                    .strong()
                                    .color(Color32::BLACK),
                            )
                            .fill(WARN),
                        )
                        .clicked()
                    {
                        actions.requests.push(WorkerRequest::PickPath {
                            purpose: PickerPurpose::LinkExistingGame {
                                game_id: summary.entry.id.clone(),
                            },
                            pick_dir: summary.entry.is_dir,
                            image_only: false,
                        });
                    }
                });
            });
        });

    ui.add_space(8.0);
    ui.label(
        RichText::new(format!("{}  {}", icons::SHIELD_CHECK, t.detail_safe_restore_note()))
            .small()
            .color(INFO),
    );
    ui.add_space(10.0);

    if page.loading_versions {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(t.detail_loading_versions());
        });
        return;
    }

    if page.versions.is_empty() {
        theme::card_frame().show(ui, |ui| {
            ui.label(RichText::new(t.detail_no_backups()).color(WARN));
        });
        return;
    }

    for v in &page.versions {
        let card_resp = Frame::new()
            .fill(BG_CARD)
            .stroke(Stroke::new(1.0, BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(&v.display_time)
                                    .size(14.0)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            let (loc_text, loc_bg, loc_fg) = match (v.in_local, v.in_cloud) {
                                (true, true) => (
                                    "Local + Cloud",
                                    Color32::from_rgb(6, 78, 59),
                                    SUCCESS,
                                ),
                                (true, false) => (
                                    "Local",
                                    Color32::from_rgb(12, 74, 110),
                                    INFO,
                                ),
                                (false, true) => (
                                    "Cloud",
                                    Color32::from_rgb(49, 46, 129),
                                    Color32::from_rgb(165, 180, 252),
                                ),
                                _ => ("-", BG_ELEVATED, TEXT_MUTED),
                            };
                            theme::chip(ui, loc_text, loc_bg, loc_fg);

                            if v.encrypted {
                                theme::chip(
                                    ui,
                                    "Encrypted",
                                    Color32::from_rgb(88, 28, 135),
                                    Color32::from_rgb(233, 213, 255),
                                );
                            }
                        });

                        let meta_line = if developer_mode && !v.hash.is_empty() {
                            format!(
                                "{}  •  #{}",
                                format_bytes(v.size_bytes),
                                &v.hash[..10.min(v.hash.len())]
                            )
                        } else {
                            format_bytes(v.size_bytes)
                        };
                        ui.label(RichText::new(meta_line).small().color(TEXT_MUTED));
                    });

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let can_restore = !is_busy && summary.entry.is_linked();
                        let restore_btn = egui::Button::new(
                            RichText::new(format!(
                                "{}  {}",
                                icons::ARROW_COUNTER_CLOCKWISE,
                                t.btn_restore_short()
                            ))
                            .strong()
                            .color(Color32::WHITE),
                        )
                        .fill(SUCCESS)
                        .corner_radius(CornerRadius::same(6));

                        if ui.add_enabled(can_restore, restore_btn).clicked() {
                            actions.open_restore_confirm = Some(RestoreConfirmModal {
                                open: true,
                                game_id: summary.entry.id.clone(),
                                game_name: summary.entry.name.clone(),
                                version: v.clone(),
                                passphrase_override: String::new(),
                            });
                        }
                    });
                });
            })
            .response;

        if card_resp.hovered() {
            ui.painter().rect_stroke(
                card_resp.rect,
                CornerRadius::same(8),
                Stroke::new(1.0, BORDER_HOVER),
                egui::StrokeKind::Inside,
            );
        }
        ui.add_space(6.0);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_game_settings_subtab(
    ui: &mut egui::Ui,
    summary: &GameSummary,
    page: &mut GameDetailPageState,
    is_busy: bool,
    auto_fetch_steam_covers: bool,
    developer_mode: bool,
    t: T,
    actions: &mut DetailViewActions,
) {
    let mut submit_save = false;
    let mut refetch_steam_cover = false;

    theme::card_frame().show(ui, |ui| {
        egui::Grid::new("game_detail_settings_grid")
            .num_columns(2)
            .spacing([20.0, 12.0])
            .show(ui, |ui| {
                ui.label(t.label_game_name());
                ui.vertical(|ui| {
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut page.edit_name)
                            .desired_width(360.0)
                            .hint_text(t.hint_steam_search()),
                    );
                    if resp.changed() {
                        page.steam.pending_query = page.edit_name.clone();
                        page.steam.last_edit_at = Some(Instant::now());
                    }
                    render_inline_steam_dropdown(ui, &mut page.edit_name, &mut page.steam, t);
                });
                ui.end_row();

                ui.label(t.label_cover_image());
                ui.horizontal(|ui| {
                    if ui.button(t.btn_browse_image()).clicked() {
                        actions.requests.push(WorkerRequest::PickPath {
                            purpose: PickerPurpose::EditGameCover,
                            pick_dir: false,
                            image_only: true,
                        });
                    }
                    if page.steam.selected_appid.is_some()
                        && ui.button(t.btn_refetch_steam_cover()).clicked()
                    {
                        refetch_steam_cover = true;
                        submit_save = true;
                    }
                    if let Some(ref p) = page.custom_cover_path {
                        ui.label(
                            RichText::new(
                                p.file_name()
                                    .map(|n| n.to_string_lossy().to_string())
                                    .unwrap_or_default(),
                            )
                            .small()
                            .color(SUCCESS),
                        );
                    }
                });
                ui.end_row();

                ui.label(t.label_save_path());
                ui.horizontal(|ui| {
                    let path_str = summary
                        .entry
                        .local_path
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| t.unlinked_path_hint().to_string());
                    ui.add(
                        egui::Label::new(
                            RichText::new(path_str)
                                .monospace()
                                .small()
                                .color(if summary.entry.is_linked() {
                                    TEXT_PRIMARY
                                } else {
                                    WARN
                                }),
                        )
                        .truncate(),
                    );
                    if ui
                        .add_enabled(!is_busy, egui::Button::new(t.btn_change_path()))
                        .clicked()
                    {
                        actions.requests.push(WorkerRequest::PickPath {
                            purpose: PickerPurpose::LinkExistingGame {
                                game_id: summary.entry.id.clone(),
                            },
                            pick_dir: summary.entry.is_dir,
                            image_only: false,
                        });
                    }
                });
                ui.end_row();

                ui.label(t.label_max_backups());
                ui.horizontal(|ui| {
                    if ui.small_button(" - ").clicked() && page.edit_max_backups > 1 {
                        page.edit_max_backups -= 1;
                    }
                    ui.add(egui::DragValue::new(&mut page.edit_max_backups).range(1..=50));
                    if ui.small_button(" + ").clicked() && page.edit_max_backups < 50 {
                        page.edit_max_backups += 1;
                    }
                });
                ui.end_row();

                ui.label(t.pick("Tự đẩy lên Cloud", "Auto-push to Cloud"));
                ui.checkbox(
                    &mut page.edit_auto_sync,
                    t.pick(
                        "Tự động đẩy lên Cloud ngay sau khi Backup game này",
                        "Automatically push to Cloud after backing up this game",
                    ),
                );
                ui.end_row();

                ui.label(t.pick("Lịch backup riêng", "Per-game Schedule"));
                let schedule_label = |opt: Option<u32>| -> &'static str {
                    match opt {
                        None => t.pick("Theo lịch chung", "Follow global schedule"),
                        Some(0) => t.pick("Tắt lịch tự động", "Disabled"),
                        Some(1) => t.pick("Mỗi 1 giờ", "Every 1h"),
                        Some(2) => t.pick("Mỗi 2 giờ", "Every 2h"),
                        Some(6) => t.pick("Mỗi 6 giờ", "Every 6h"),
                        Some(12) => t.pick("Mỗi 12 giờ", "Every 12h"),
                        Some(24) => t.pick("Mỗi 24 giờ", "Every 24h"),
                        Some(_) => t.pick("Tùy chỉnh", "Custom"),
                    }
                };
                egui::ComboBox::from_id_salt("game_schedule_combo")
                    .width(220.0)
                    .selected_text(schedule_label(page.edit_schedule_hours))
                    .show_ui(ui, |ui| {
                        for opt in [None, Some(0), Some(1), Some(2), Some(6), Some(12), Some(24)] {
                            ui.selectable_value(
                                &mut page.edit_schedule_hours,
                                opt,
                                schedule_label(opt),
                            );
                        }
                    });
                ui.end_row();

                ui.label(t.pick("Backup khi tắt game", "Backup on Exit"));
                ui.checkbox(
                    &mut page.edit_backup_on_exit,
                    t.pick(
                        "Tự động sao lưu mỗi lần thoát game này",
                        "Automatically back up every time this game closes",
                    ),
                );
                ui.end_row();

                if page.edit_backup_on_exit {
                    ui.label(t.pick("Tên tiến trình", "Process Name"));
                    ui.vertical(|ui| {
                        let hint = if page.steam.selected_appid.is_some() {
                            t.pick(
                                "Tự nhận theo Steam AppID (hoặc nhập vd: eldenring.exe)",
                                "Auto-detected via Steam AppID (or enter e.g. eldenring.exe)",
                            )
                        } else {
                            t.pick(
                                "Nhập tên file chạy, vd: eldenring.exe, Celeste.bin.x86_64",
                                "Executable name, e.g. eldenring.exe, Celeste.bin.x86_64",
                            )
                        };
                        ui.add(
                            egui::TextEdit::singleline(&mut page.edit_process_name)
                                .desired_width(360.0)
                                .hint_text(hint),
                        );
                        let launch_opt = format!(
                            "meosave-manager-cli run {} -- %command%",
                            summary.entry.id
                        );
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(t.pick(
                                    "Steam Launch Options (chạy cả khi đóng app):",
                                    "Steam Launch Options (works even when app is closed):",
                                ))
                                .small()
                                .color(TEXT_MUTED),
                            );
                            if ui.small_button(t.btn_copy()).clicked() {
                                ui.ctx().copy_text(launch_opt.clone());
                                actions.copied_toast = Some(launch_opt);
                            }
                        });
                    });
                    ui.end_row();
                }

                if developer_mode {
                    ui.label(t.label_ignore_patterns());
                    ui.add(
                        egui::TextEdit::singleline(&mut page.edit_ignore_patterns_text)
                            .desired_width(360.0)
                            .hint_text("*.log, *.tmp"),
                    );
                    ui.end_row();
                }
            });

        ui.add_space(14.0);
        let save_btn = egui::Button::new(
            RichText::new(t.btn_save()).strong().color(Color32::WHITE),
        )
        .fill(ACCENT);
        if ui.add_enabled(!is_busy, save_btn).clicked() {
            submit_save = true;
        }
    });

    if submit_save {
        let new_name = page.edit_name.trim().to_string();
        if new_name.is_empty() {
            actions.error_toast = Some("Game name cannot be empty".to_string());
        } else {
            let fetch_steam = refetch_steam_cover
                || (auto_fetch_steam_covers
                    && page.steam.selected_appid.is_some()
                    && page.custom_cover_path.is_none());
            actions.requests.push(WorkerRequest::UpdateGame {
                game_id: summary.entry.id.clone(),
                new_name,
                ignore_patterns: page.parsed_ignore_patterns(),
                max_backups: page.edit_max_backups,
                auto_sync: Some(page.edit_auto_sync),
                schedule_interval_hours: page.edit_schedule_hours,
                backup_on_exit: page.edit_backup_on_exit,
                process_name: {
                    let trimmed = page.edit_process_name.trim();
                    if trimmed.is_empty() {
                        None
                    } else {
                        Some(trimmed.to_string())
                    }
                },
                steam_appid: page.steam.selected_appid,
                tiny_image_fallback: page.steam.selected_tiny_image.clone(),
                custom_cover_path: page.custom_cover_path.clone(),
                fetch_steam_cover: fetch_steam,
            });
            page.custom_cover_path = None;
        }
    }

    ui.add_space(14.0);

    Frame::new()
        .fill(Color32::from_rgb(28, 20, 22))
        .stroke(Stroke::new(1.0, Color32::from_rgb(153, 27, 27)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(t.danger_zone_title())
                    .size(15.0)
                    .strong()
                    .color(DANGER),
            );
            ui.add_space(4.0);
            ui.label(RichText::new(t.danger_zone_desc()).small().color(TEXT_MUTED));
            ui.add_space(10.0);

            let del_btn = egui::Button::new(
                RichText::new(format!(
                    "{}  {}",
                    icons::TRASH,
                    t.btn_remove_game_from_list()
                ))
                .strong()
                .color(Color32::WHITE),
            )
            .fill(DANGER);
            if ui.add_enabled(!is_busy, del_btn).clicked() {
                actions.open_delete_confirm = Some(DeleteConfirmModal {
                    open: true,
                    game_id: summary.entry.id.clone(),
                    game_name: summary.entry.name.clone(),
                    delete_backups: false,
                });
            }
        });
}

fn sub_tab_btn(ui: &mut egui::Ui, selected: bool, label: &str) -> bool {
    let btn = egui::Button::new(RichText::new(label).strong().color(if selected {
        Color32::WHITE
    } else {
        TEXT_MUTED
    }))
    .fill(if selected {
        BG_ELEVATED
    } else {
        Color32::TRANSPARENT
    })
    .stroke(if selected {
        Stroke::new(1.0, ACCENT)
    } else {
        Stroke::new(1.0, BORDER_SUBTLE)
    })
    .corner_radius(CornerRadius::same(6));
    ui.add(btn).clicked()
}

fn render_inline_steam_dropdown(
    ui: &mut egui::Ui,
    name_field: &mut String,
    steam: &mut SteamAutocompleteState,
    t: T,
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
            ui.label(RichText::new(t.steam_suggestions()).small().color(TEXT_MUTED));
            let mut chosen: Option<(String, u32, Option<String>)> = None;
            egui::ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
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

fn paint_hero_banner(
    ui: &mut egui::Ui,
    rect: Rect,
    summary: &GameSummary,
    covers_dir: &Path,
    cover_cache: &mut CoverCache,
) {
    if let Some(tex_id) = cover_cache.banner_texture_id(ui.ctx(), summary, covers_dir) {
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        let mut mesh = egui::Mesh::with_texture(tex_id);
        mesh.add_rect_with_uv(rect, uv, Color32::WHITE);
        ui.painter().add(egui::Shape::mesh(mesh));
        return;
    }

    let (top_col, bot_col) = theme::placeholder_gradient(&summary.entry.id);
    ui.painter().rect_filled(rect, CornerRadius::same(10), bot_col);
    let mut mesh = egui::Mesh::default();
    let idx = mesh.vertices.len() as u32;
    mesh.colored_vertex(rect.left_top(), top_col);
    mesh.colored_vertex(rect.right_top(), top_col);
    mesh.colored_vertex(rect.right_bottom(), bot_col);
    mesh.colored_vertex(rect.left_bottom(), bot_col);
    mesh.add_triangle(idx, idx + 1, idx + 2);
    mesh.add_triangle(idx, idx + 2, idx + 3);
    ui.painter().add(egui::Shape::mesh(mesh));
}

fn paint_hero_gradient(painter: &egui::Painter, rect: Rect) {
    let mid_y = rect.top() + rect.height() * 0.25;
    let transparent = Color32::from_rgba_unmultiplied(12, 12, 14, 0);
    let dark = Color32::from_rgba_unmultiplied(12, 12, 14, 235);

    let mut mesh = egui::Mesh::default();
    let idx = mesh.vertices.len() as u32;
    mesh.colored_vertex(Pos2::new(rect.left(), mid_y), transparent);
    mesh.colored_vertex(Pos2::new(rect.right(), mid_y), transparent);
    mesh.colored_vertex(rect.right_bottom(), dark);
    mesh.colored_vertex(rect.left_bottom(), dark);
    mesh.add_triangle(idx, idx + 1, idx + 2);
    mesh.add_triangle(idx, idx + 2, idx + 3);
    painter.add(egui::Shape::mesh(mesh));
}

fn draw_banner_pill(
    painter: &egui::Painter,
    left_center: Pos2,
    text: &str,
    bg: Color32,
    fg: Color32,
) -> f32 {
    let galley = painter.layout_no_wrap(text.to_string(), egui::FontId::proportional(11.5), fg);
    let pad = Vec2::new(9.0, 3.0);
    let size = galley.size() + pad * 2.0;
    let rect = Rect::from_min_size(
        Pos2::new(left_center.x, left_center.y - size.y * 0.5),
        size,
    );
    painter.rect_filled(rect, CornerRadius::same(5), bg);
    painter.galley(rect.min + pad, galley, fg);
    rect.right()
}

fn detail_badge_style(badge: SyncBadge, t: T) -> (&'static str, Color32, Color32) {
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
