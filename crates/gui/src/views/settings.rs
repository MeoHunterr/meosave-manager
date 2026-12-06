use eframe::egui::{self, Align, Layout, RichText};
use meosave_manager_core::{Language, ViewMode, metrics};

use crate::app::SaveManagerApp;
use crate::state::{DestructiveAction, format_bytes, parse_ignore_csv};
use crate::theme::{self, ACCENT, INFO, SUCCESS, TEXT_MUTED, TEXT_PRIMARY, WARN};
use crate::views::metric_tile;
use crate::worker::WorkerRequest;

impl SaveManagerApp {
    pub(crate) fn render_settings(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        let mut changed = false;
        let mut just_enabled_dev = false;
        let dev_mode = self.settings.developer_mode;

        egui::ScrollArea::vertical().show(ui, |ui| {
            theme::card_frame().show(ui, |ui| {
                ui.label(
                    RichText::new(t.settings_title())
                        .size(17.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(10.0);

                egui::Grid::new("settings_grid")
                    .num_columns(2)
                    .spacing([18.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(t.settings_language());
                        ui.horizontal(|ui| {
                            if ui
                                .selectable_label(
                                    self.settings.language == Language::Vi,
                                    "Tiếng Việt (VI)",
                                )
                                .clicked()
                                && self.settings.language != Language::Vi
                            {
                                self.settings.language = Language::Vi;
                                changed = true;
                            }
                            if ui
                                .selectable_label(
                                    self.settings.language == Language::En,
                                    "English (EN)",
                                )
                                .clicked()
                                && self.settings.language != Language::En
                            {
                                self.settings.language = Language::En;
                                changed = true;
                            }
                        });
                        ui.end_row();

                        ui.label(t.settings_view_mode());
                        ui.horizontal(|ui| {
                            if ui
                                .selectable_label(
                                    self.settings.view_mode == ViewMode::Grid,
                                    t.view_grid(),
                                )
                                .clicked()
                                && self.settings.view_mode != ViewMode::Grid
                            {
                                self.settings.view_mode = ViewMode::Grid;
                                changed = true;
                            }
                            if ui
                                .selectable_label(
                                    self.settings.view_mode == ViewMode::List,
                                    t.view_list(),
                                )
                                .clicked()
                                && self.settings.view_mode != ViewMode::List
                            {
                                self.settings.view_mode = ViewMode::List;
                                changed = true;
                            }
                        });
                        ui.end_row();

                        ui.label("");
                        if ui
                            .checkbox(
                                &mut self.settings.auto_sync_on_manual_backup,
                                t.settings_auto_sync(),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        ui.end_row();

                        ui.label("");
                        if ui
                            .checkbox(
                                &mut self.settings.auto_fetch_steam_covers,
                                t.settings_auto_covers(),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        ui.end_row();

                        if dev_mode {
                            ui.label(t.settings_default_max_backups());
                            let old_max = self.settings.default_max_backups;
                            ui.add(
                                egui::DragValue::new(&mut self.settings.default_max_backups)
                                    .range(1..=50),
                            );
                            if self.settings.default_max_backups != old_max {
                                changed = true;
                            }
                            ui.end_row();

                            ui.label(t.settings_default_ignores());
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut self.settings_ignores_draft)
                                    .desired_width(300.0)
                                    .hint_text("*.log, *.tmp"),
                            );
                            if resp.changed() || resp.lost_focus() {
                                self.settings.default_ignore_patterns =
                                    parse_ignore_csv(&self.settings_ignores_draft);
                                changed = true;
                            }
                            ui.end_row();

                            ui.label(t.settings_gh_client_id());
                            let gh_resp = ui.add(
                                egui::TextEdit::singleline(&mut self.settings_gh_client_id_draft)
                                    .desired_width(300.0)
                                    .hint_text("Ov23li... (GitHub OAuth App)"),
                            );
                            if gh_resp.changed() || gh_resp.lost_focus() {
                                let trimmed = self.settings_gh_client_id_draft.trim();
                                self.settings.github_oauth_client_id = if trimmed.is_empty() {
                                    None
                                } else {
                                    Some(trimmed.to_string())
                                };
                                changed = true;
                            }
                            ui.end_row();
                        }
                    });

                ui.add_space(12.0);
                ui.separator();
                ui.add_space(10.0);

                ui.vertical(|ui| {
                    if ui
                        .checkbox(
                            &mut self.settings.developer_mode,
                            RichText::new(t.settings_dev_mode_label())
                                .strong()
                                .color(TEXT_PRIMARY),
                        )
                        .changed()
                    {
                        changed = true;
                        if self.settings.developer_mode {
                            just_enabled_dev = true;
                        }
                    }
                    ui.label(
                        RichText::new(t.settings_dev_mode_desc())
                            .small()
                            .color(TEXT_MUTED),
                    );
                });
            });

            if changed {
                self.persist_settings();
            }
            if just_enabled_dev {
                self.mem_metrics = metrics::read_process_memory_metrics();
                self.worker.send(WorkerRequest::RefreshMetrics);
            }

            ui.add_space(12.0);

            if !self.settings.developer_mode {
                let m = &self.storage_metrics;
                theme::card_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(t.metrics_backups_label())
                                    .size(15.0)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "{}  •  {} games",
                                    format_bytes(m.backups_bytes),
                                    m.total_games
                                ))
                                .small()
                                .color(TEXT_MUTED),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button(t.btn_open_data_folder()).clicked() {
                                self.worker.send(WorkerRequest::OpenDataFolder);
                            }
                        });
                    });
                });
                return;
            }

            theme::card_frame().show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(t.metrics_title())
                            .size(17.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button(t.btn_refresh()).clicked() {
                            self.mem_metrics = metrics::read_process_memory_metrics();
                            self.worker.send(WorkerRequest::RefreshMetrics);
                        }
                    });
                });
                ui.add_space(12.0);

                let (ram_primary, ram_subtitle) = match self.mem_metrics {
                    Some(mm) => {
                        let actual = mm.private_bytes.or(mm.pss_bytes).unwrap_or(mm.rss_bytes);
                        let pss_str = mm
                            .pss_bytes
                            .map(format_bytes)
                            .unwrap_or_else(|| "-".to_string());
                        (
                            format_bytes(actual),
                            format!(
                                "PSS: {pss_str} | {}: {}",
                                t.metrics_rss_note(),
                                format_bytes(mm.rss_bytes)
                            ),
                        )
                    }
                    None => ("N/A".to_string(), "/proc/self/smaps_rollup".to_string()),
                };
                let m = &self.storage_metrics;

                ui.columns(4, |cols| {
                    metric_tile(
                        &mut cols[0],
                        t.metrics_ram_label(),
                        &ram_primary,
                        &ram_subtitle,
                        SUCCESS,
                    );
                    metric_tile(
                        &mut cols[1],
                        t.metrics_backups_label(),
                        &format_bytes(m.backups_bytes),
                        &format!("{} games • {} files", m.total_games, m.total_backup_files),
                        ACCENT,
                    );
                    metric_tile(
                        &mut cols[2],
                        t.metrics_snapshots_label(),
                        &format_bytes(m.safety_snapshots_bytes),
                        &format!("{} snapshot(s)", m.safety_snapshot_files),
                        INFO,
                    );
                    metric_tile(
                        &mut cols[3],
                        t.metrics_covers_label(),
                        &format_bytes(m.covers_bytes),
                        &format!("{} image(s)", m.cover_files),
                        WARN,
                    );
                });

                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    if ui.button(t.btn_open_data_folder()).clicked() {
                        self.worker.send(WorkerRequest::OpenDataFolder);
                    }
                    if ui
                        .add_enabled(!self.is_busy(), egui::Button::new(t.btn_clear_covers()))
                        .clicked()
                    {
                        self.worker.send(WorkerRequest::ClearCoverCache);
                    }
                    if ui
                        .add_enabled(!self.is_busy(), egui::Button::new(t.btn_clear_snapshots()))
                        .clicked()
                    {
                        self.confirm_action.action = Some(DestructiveAction::ClearSafetySnapshots);
                    }
                });
            });
        });
    }
}
