use std::path::PathBuf;
use std::time::Instant;

use eframe::egui::{self, Color32, RichText, Sense, Vec2};

use crate::app::SaveManagerApp;
use crate::state::{ActiveTab, DestructiveAction, PickerPurpose, ToastLevel};
use crate::theme::{DANGER, INFO, SUCCESS, TEXT_MUTED, TEXT_PRIMARY};
use crate::views::{render_steam_dropdown, toast_color};
use crate::worker::WorkerRequest;

impl SaveManagerApp {
    pub(crate) fn any_modal_open(&self) -> bool {
        self.add_modal.open
            || self.restore_confirm.open
            || self.delete_modal.open
            || self.confirm_action.action.is_some()
            || self.log_modal_open
    }

    pub(crate) fn render_modals(&mut self, ctx: &egui::Context) {
        if !self.any_modal_open() {
            return;
        }

        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.add_modal.open = false;
            self.restore_confirm.open = false;
            self.delete_modal.open = false;
            self.confirm_action.action = None;
            self.log_modal_open = false;
            return;
        }

        // Dimmed backdrop blocks unintended clicks on background controls while a modal is active.
        let screen_rect = ctx.content_rect();
        egui::Area::new(egui::Id::unique("modal_backdrop"))
            .fixed_pos(screen_rect.min)
            .order(egui::Order::Middle)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(screen_rect.size(), Sense::click());
                ui.painter()
                    .rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(0, 0, 0, 140));
            });

        self.render_add_game_modal(ctx);
        self.render_restore_confirm_modal(ctx);
        self.render_delete_modal(ctx);
        self.render_confirm_action_modal(ctx);
        self.render_log_modal(ctx);
    }

    fn render_add_game_modal(&mut self, ctx: &egui::Context) {
        if !self.add_modal.open {
            return;
        }
        let t = self.t();
        let mut open = self.add_modal.open;
        let mut submit = false;
        let mut close_clicked = false;

        egui::Window::new(t.modal_add_game_title())
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_min_width(480.0);
                egui::Grid::new("add_game_grid")
                    .num_columns(2)
                    .spacing([12.0, 8.0])
                    .show(ui, |ui| {
                        ui.label(t.label_game_name());
                        ui.vertical(|ui| {
                            let name_resp = ui.add(
                                egui::TextEdit::singleline(&mut self.add_modal.name)
                                    .desired_width(330.0)
                                    .hint_text(t.hint_steam_search()),
                            );
                            if name_resp.changed() {
                                self.add_modal.steam.pending_query = self.add_modal.name.clone();
                                self.add_modal.steam.last_edit_at = Some(Instant::now());
                                self.add_modal.steam.selected_appid = None;
                                self.add_modal.steam.selected_tiny_image = None;
                            }

                            render_steam_dropdown(
                                ui,
                                &mut self.add_modal.name,
                                &mut self.add_modal.steam,
                                t,
                                130.0,
                            );
                        });
                        ui.end_row();

                        ui.label(t.label_save_path());
                        ui.vertical(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.add_modal.path)
                                    .desired_width(330.0)
                                    .hint_text("/home/.../save_folder"),
                            );
                            ui.horizontal(|ui| {
                                if ui.button(t.btn_pick_folder()).clicked() {
                                    self.worker.send(WorkerRequest::PickPath {
                                        purpose: PickerPurpose::AddGame,
                                        pick_dir: true,
                                        image_only: false,
                                    });
                                }
                                if ui.button(t.btn_pick_file()).clicked() {
                                    self.worker.send(WorkerRequest::PickPath {
                                        purpose: PickerPurpose::AddGame,
                                        pick_dir: false,
                                        image_only: false,
                                    });
                                }
                            });
                        });
                        ui.end_row();

                        ui.label(t.label_cover_image());
                        ui.horizontal(|ui| {
                            if ui.button(t.btn_browse_image()).clicked() {
                                self.worker.send(WorkerRequest::PickPath {
                                    purpose: PickerPurpose::AddGameCover,
                                    pick_dir: false,
                                    image_only: true,
                                });
                            }
                            if let Some(ref p) = self.add_modal.custom_cover_path {
                                ui.label(
                                    RichText::new(
                                        p.file_name()
                                            .map(|n| n.to_string_lossy().to_string())
                                            .unwrap_or_default(),
                                    )
                                    .small()
                                    .color(SUCCESS),
                                );
                            } else if let Some(appid) = self.add_modal.steam.selected_appid {
                                ui.label(
                                    RichText::new(format!("Steam AppID: {appid}"))
                                        .small()
                                        .color(INFO),
                                );
                            }
                        });
                        ui.end_row();

                        if self.settings.developer_mode {
                            ui.label(t.label_max_backups());
                            ui.add(
                                egui::DragValue::new(&mut self.add_modal.max_backups).range(1..=50),
                            );
                            ui.end_row();

                            ui.label(t.label_ignore_patterns());
                            ui.add(
                                egui::TextEdit::singleline(
                                    &mut self.add_modal.ignore_patterns_text,
                                )
                                .desired_width(330.0)
                                .hint_text("*.log, *.tmp"),
                            );
                            ui.end_row();
                        }
                    });

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let add_btn = egui::Button::new(
                        RichText::new(t.btn_add_game())
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(SUCCESS);
                    if ui.add_enabled(!self.is_busy(), add_btn).clicked() {
                        submit = true;
                    }
                    if ui.button(t.btn_cancel()).clicked() {
                        close_clicked = true;
                    }
                });
            });

        if close_clicked {
            open = false;
        }
        if submit {
            let name = self.add_modal.name.trim().to_string();
            let path_str = self.add_modal.path.trim().to_string();
            if name.is_empty() || path_str.is_empty() {
                self.push_toast(
                    ToastLevel::Error,
                    t.pick(
                        "Vui lòng nhập đầy đủ tên game và đường dẫn save",
                        "Please enter both game name and save path",
                    ),
                );
            } else {
                let patterns = self.add_modal.parsed_ignore_patterns();
                self.worker.send(WorkerRequest::AddGame {
                    name,
                    path: PathBuf::from(path_str),
                    ignore_patterns: patterns,
                    max_backups: self.add_modal.max_backups,
                    steam_appid: self.add_modal.steam.selected_appid,
                    tiny_image_fallback: self.add_modal.steam.selected_tiny_image.clone(),
                    custom_cover_path: self.add_modal.custom_cover_path.clone(),
                    auto_fetch_cover: self.settings.auto_fetch_steam_covers,
                });
                open = false;
            }
        }
        self.add_modal.open = open;
    }

    fn render_restore_confirm_modal(&mut self, ctx: &egui::Context) {
        if !self.restore_confirm.open {
            return;
        }
        let t = self.t();
        let mut open = self.restore_confirm.open;
        let mut confirmed = false;
        let mut close_clicked = false;

        egui::Window::new(t.confirm_restore_title())
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_min_width(400.0);
                ui.label(
                    RichText::new(format!(
                        "{} — {}",
                        self.restore_confirm.game_name, self.restore_confirm.version.display_time
                    ))
                    .strong()
                    .color(TEXT_PRIMARY),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(t.detail_safe_restore_note())
                        .small()
                        .color(INFO),
                );

                if self.restore_confirm.version.encrypted {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label(t.detail_passphrase_override());
                        ui.add(
                            egui::TextEdit::singleline(
                                &mut self.restore_confirm.passphrase_override,
                            )
                            .password(true)
                            .desired_width(200.0),
                        );
                    });
                }

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let btn = egui::Button::new(
                        RichText::new(t.btn_confirm_restore())
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(SUCCESS);
                    if ui.add_enabled(!self.is_busy(), btn).clicked() {
                        confirmed = true;
                    }
                    if ui.button(t.btn_cancel()).clicked() {
                        close_clicked = true;
                    }
                });
            });

        if close_clicked {
            open = false;
        }
        if confirmed {
            let pass = self.restore_confirm.passphrase_override.trim();
            self.worker.send(WorkerRequest::RestoreGame {
                game_id: self.restore_confirm.game_id.clone(),
                version: Some(self.restore_confirm.version.timestamp.clone()),
                passphrase: if pass.is_empty() {
                    None
                } else {
                    Some(pass.to_string())
                },
            });
            open = false;
        }
        self.restore_confirm.open = open;
    }

    fn render_delete_modal(&mut self, ctx: &egui::Context) {
        if !self.delete_modal.open {
            return;
        }
        let t = self.t();
        let mut open = self.delete_modal.open;
        let mut confirmed = false;
        let mut close_clicked = false;

        egui::Window::new(t.modal_delete_title())
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.label(format!(
                    "{} '{}'?",
                    t.pick("Xóa game", "Remove game"),
                    self.delete_modal.game_name
                ));
                ui.add_space(6.0);
                ui.checkbox(
                    &mut self.delete_modal.delete_backups,
                    t.modal_delete_confirm_check(),
                );
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let del_btn = egui::Button::new(
                        RichText::new(t.btn_confirm_delete())
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(DANGER);
                    if ui.add_enabled(!self.is_busy(), del_btn).clicked() {
                        confirmed = true;
                    }
                    if ui.button(t.btn_cancel()).clicked() {
                        close_clicked = true;
                    }
                });
            });

        if close_clicked {
            open = false;
        }
        if confirmed {
            let gid = self.delete_modal.game_id.clone();
            if matches!(&self.active_tab, ActiveTab::GameDetail(id) if id == &gid) {
                self.active_tab = ActiveTab::Library;
                self.detail_page = None;
            }
            self.worker.send(WorkerRequest::RemoveGame {
                game_id: gid,
                delete_backups: self.delete_modal.delete_backups,
            });
            open = false;
        }
        self.delete_modal.open = open;
    }

    fn render_confirm_action_modal(&mut self, ctx: &egui::Context) {
        let Some(action) = self.confirm_action.action else {
            return;
        };
        let t = self.t();
        let (title, desc) = match action {
            DestructiveAction::DisconnectVault => {
                (t.confirm_disconnect_title(), t.confirm_disconnect_desc())
            }
            DestructiveAction::ClearSafetySnapshots => (
                t.confirm_clear_snapshots_title(),
                t.confirm_clear_snapshots_desc(),
            ),
        };

        let mut open = true;
        let mut confirmed = false;
        let mut cancelled = false;

        egui::Window::new(title)
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_max_width(420.0);
                ui.label(RichText::new(desc).color(TEXT_MUTED));
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let btn = egui::Button::new(
                        RichText::new(t.btn_confirm())
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(DANGER);
                    if ui.add_enabled(!self.is_busy(), btn).clicked() {
                        confirmed = true;
                    }
                    if ui.button(t.btn_cancel()).clicked() {
                        cancelled = true;
                    }
                });
            });

        if confirmed {
            match action {
                DestructiveAction::DisconnectVault => {
                    self.worker.send(WorkerRequest::DisconnectVault);
                }
                DestructiveAction::ClearSafetySnapshots => {
                    self.worker.send(WorkerRequest::ClearSafetySnapshots);
                }
            }
            self.confirm_action.action = None;
        } else if cancelled || !open {
            self.confirm_action.action = None;
        }
    }

    fn render_log_modal(&mut self, ctx: &egui::Context) {
        if !self.log_modal_open {
            return;
        }
        let t = self.t();
        let mut open = self.log_modal_open;
        let mut clear = false;

        egui::Window::new(t.log_popup_title())
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .order(egui::Order::Foreground)
            .default_size([620.0, 340.0])
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .stick_to_bottom(true)
                    .max_height(260.0)
                    .show(ui, |ui| {
                        for entry in &self.logs {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(&entry.time)
                                        .monospace()
                                        .small()
                                        .color(TEXT_MUTED),
                                );
                                ui.label(
                                    RichText::new(&entry.text)
                                        .small()
                                        .color(toast_color(entry.level)),
                                );
                            });
                        }
                    });
                ui.add_space(8.0);
                if ui.button(t.btn_clear_logs()).clicked() {
                    clear = true;
                }
            });

        if clear {
            self.logs.clear();
        }
        self.log_modal_open = open;
    }
}
