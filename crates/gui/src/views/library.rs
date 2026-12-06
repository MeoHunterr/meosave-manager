use eframe::egui::{self, Align, Layout, Margin, RichText, Sense, Vec2};
use egui_phosphor::regular as icons;
use meosave_manager_core::ViewMode;

use crate::app::SaveManagerApp;
use crate::state::{ActiveTab, AddGameModal, compute_sync_badge, format_bytes};
use crate::theme::{self, BG_ELEVATED, TEXT_MUTED, TEXT_PRIMARY};
use crate::views::{render_hydra_game_card, render_small_thumb, sync_badge_chip};
use crate::worker::WorkerRequest;

impl SaveManagerApp {
    pub(crate) fn render_library(&mut self, ui: &mut egui::Ui) {
        let t = self.t();

        ui.horizontal(|ui| {
            let mut changed_view = false;
            let grid_selected = self.settings.view_mode == ViewMode::Grid;
            let list_selected = self.settings.view_mode == ViewMode::List;

            if ui
                .selectable_label(
                    grid_selected,
                    format!("{}  {}", icons::SQUARES_FOUR, t.view_grid()),
                )
                .clicked()
                && !grid_selected
            {
                self.settings.view_mode = ViewMode::Grid;
                changed_view = true;
            }
            if ui
                .selectable_label(
                    list_selected,
                    format!("{}  {}", icons::LIST_BULLETS, t.view_list()),
                )
                .clicked()
                && !list_selected
            {
                self.settings.view_mode = ViewMode::List;
                changed_view = true;
            }
            if changed_view {
                self.persist_settings();
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled(!self.is_busy(), egui::Button::new(t.btn_refresh()))
                    .clicked()
                {
                    self.worker.send(WorkerRequest::RefreshAll {
                        fetch_cloud_manifest: true,
                    });
                }
            });
        });

        ui.add_space(12.0);

        if self.games.is_empty() {
            theme::card_frame().show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(36.0);
                    ui.label(
                        RichText::new(t.empty_library_title())
                            .size(18.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(6.0);
                    ui.label(RichText::new(t.empty_library_desc()).color(TEXT_MUTED));
                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        if ui.button(t.btn_add_game()).clicked() {
                            self.add_modal = AddGameModal::open_with_defaults(&self.settings);
                        }
                        if ui.button(t.open_cloud_vault()).clicked() {
                            self.active_tab = ActiveTab::CloudVault;
                        }
                    });
                    ui.add_space(36.0);
                });
            });
            return;
        }

        // Index-based filtering avoids cloning GameSummary vecs and VaultManifest on every rendered frame.
        let query = self.library_search.trim().to_lowercase();
        let filtered_indices: Vec<usize> = self
            .games
            .iter()
            .enumerate()
            .filter(|(_, g)| {
                query.is_empty()
                    || g.entry.name.to_lowercase().contains(&query)
                    || g.entry.id.to_lowercase().contains(&query)
            })
            .map(|(i, _)| i)
            .collect();

        let is_busy = self.is_busy();
        let view_mode = self.settings.view_mode;
        let mut clicked_game_id: Option<String> = None;
        let mut quick_backup_id: Option<String> = None;

        egui::ScrollArea::vertical()
            .id_salt("library_main_scroll")
            .show(ui, |ui| match view_mode {
                ViewMode::Grid => {
                    let avail_w = ui.available_width().max(320.0);
                    let spacing = 14.0;
                    let cols = if avail_w >= 860.0 {
                        3
                    } else if avail_w >= 540.0 {
                        2
                    } else {
                        1
                    };
                    let card_w = ((avail_w - spacing * (cols as f32 - 1.0)) / cols as f32).floor();
                    let card_h = (card_w * 9.0 / 16.0).clamp(155.0, 235.0);

                    for chunk in filtered_indices.chunks(cols) {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = spacing;
                            for &idx in chunk {
                                let summary = &self.games[idx];
                                let badge =
                                    compute_sync_badge(summary, self.remote_manifest.as_ref());
                                if render_hydra_game_card(
                                    ui,
                                    summary,
                                    badge,
                                    &self.covers_dir,
                                    &mut self.cover_cache,
                                    Vec2::new(card_w, card_h),
                                    t,
                                ) {
                                    clicked_game_id = Some(summary.entry.id.clone());
                                }
                            }
                        });
                        ui.add_space(spacing);
                    }
                }

                ViewMode::List => {
                    for &idx in &filtered_indices {
                        let summary = &self.games[idx];
                        let badge = compute_sync_badge(summary, self.remote_manifest.as_ref());
                        let total_bytes: u64 =
                            summary.local_backups.iter().map(|b| b.size_bytes).sum();
                        let last_backup = summary
                            .entry
                            .last_backup_at
                            .map(|dt| dt.format("%Y-%m-%d %H:%M UTC").to_string())
                            .unwrap_or_else(|| t.never().to_string());

                        let frame_resp = theme::card_frame()
                            .inner_margin(Margin::symmetric(12, 10))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    render_small_thumb(
                                        ui,
                                        summary,
                                        &self.covers_dir,
                                        &mut self.cover_cache,
                                        Vec2::new(56.0, 32.0),
                                    );
                                    ui.add_space(6.0);
                                    ui.vertical(|ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(&summary.entry.name)
                                                    .size(15.0)
                                                    .strong()
                                                    .color(TEXT_PRIMARY),
                                            );
                                            theme::chip(
                                                ui,
                                                if summary.entry.is_dir {
                                                    t.type_folder()
                                                } else {
                                                    t.type_file()
                                                },
                                                BG_ELEVATED,
                                                TEXT_MUTED,
                                            );
                                            sync_badge_chip(ui, badge, t);
                                        });
                                        ui.label(
                                            RichText::new(format!(
                                                "{last_backup}  •  {}/{} backups  •  {}",
                                                summary.local_backups.len(),
                                                summary.entry.max_backups,
                                                format_bytes(total_bytes)
                                            ))
                                            .small()
                                            .color(TEXT_MUTED),
                                        );
                                    });

                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui.button(t.pick("Chi tiết", "Details")).clicked() {
                                            clicked_game_id = Some(summary.entry.id.clone());
                                        }
                                        if summary.entry.is_linked()
                                            && ui
                                                .add_enabled(
                                                    !is_busy,
                                                    egui::Button::new(t.btn_backup_now()),
                                                )
                                                .clicked()
                                        {
                                            quick_backup_id = Some(summary.entry.id.clone());
                                        }
                                    });
                                });
                            })
                            .response;

                        if frame_resp.interact(Sense::click()).clicked() {
                            clicked_game_id = Some(summary.entry.id.clone());
                        }
                        ui.add_space(8.0);
                    }
                }
            });

        if let Some(id) = clicked_game_id {
            self.open_game_detail(&id);
        }
        if let Some(id) = quick_backup_id {
            let sync_after = self
                .games
                .iter()
                .find(|g| g.entry.id == id)
                .map(|g| {
                    g.entry
                        .effective_auto_sync(self.settings.auto_sync_on_manual_backup)
                })
                .unwrap_or(self.settings.auto_sync_on_manual_backup);
            self.worker.send(WorkerRequest::BackupGame {
                game_id: id,
                sync_after,
            });
        }
    }
}
