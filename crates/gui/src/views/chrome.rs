use eframe::egui::{
    self, Align, Color32, CornerRadius, Frame, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke,
    Vec2,
};
use egui_phosphor::regular as icons;
use meosave_manager_core::{Language, metrics};

use crate::app::{SIDEBAR_WIDTH, SaveManagerApp};
use crate::state::{ActiveTab, AddGameModal};
use crate::theme::{
    ACCENT, BG_DEEP, BG_ELEVATED, BG_SIDEBAR, BORDER_HOVER, BORDER_SUBTLE, DANGER, INFO, SUCCESS,
    TEXT_MUTED, TEXT_PRIMARY, WARN,
};
use crate::views::{render_small_thumb, toast_color};
use crate::worker::WorkerRequest;

impl SaveManagerApp {
    pub(crate) fn render_sidebar(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        let mut clicked_game_id: Option<String> = None;

        egui::Panel::left("hydra_sidebar")
            .exact_size(SIDEBAR_WIDTH)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(BG_SIDEBAR)
                    .inner_margin(Margin::symmetric(14, 16))
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE)),
            )
            .show(ui, |ui| {
                ui.with_layout(Layout::top_down(Align::LEFT), |ui| {
                    ui.horizontal(|ui| {
                        Frame::new()
                            .fill(ACCENT)
                            .corner_radius(CornerRadius::same(7))
                            .inner_margin(Margin::symmetric(7, 4))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new("MS")
                                        .size(13.0)
                                        .strong()
                                        .color(Color32::WHITE),
                                );
                            });
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new("meosave-manager")
                                    .size(15.5)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.label(
                                RichText::new("Linux Vault & Sync")
                                    .size(10.5)
                                    .color(TEXT_MUTED),
                            );
                        });
                    });

                    ui.add_space(16.0);

                    self.nav_item(
                        ui,
                        ActiveTab::Library,
                        icons::GAME_CONTROLLER,
                        t.nav_library(),
                    );
                    self.nav_item(
                        ui,
                        ActiveTab::CloudVault,
                        icons::CLOUD_ARROW_UP,
                        t.nav_cloud_vault(),
                    );
                    self.nav_item(ui, ActiveTab::Schedule, icons::CLOCK, t.nav_schedule());
                    self.nav_item(ui, ActiveTab::Guides, icons::BOOK_OPEN_TEXT, t.nav_guides());
                    self.nav_item(ui, ActiveTab::Settings, icons::GEAR, t.nav_settings());

                    ui.add_space(12.0);
                    ui.separator();
                    ui.add_space(8.0);

                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(t.sidebar_my_games())
                                .size(11.0)
                                .strong()
                                .color(TEXT_MUTED),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("{}", self.games.len()))
                                    .size(11.0)
                                    .color(TEXT_MUTED),
                            );
                        });
                    });

                    ui.add_space(4.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.sidebar_filter)
                            .hint_text(t.sidebar_filter_hint())
                            .desired_width(f32::INFINITY),
                    );
                    ui.add_space(6.0);

                    let filter = self.sidebar_filter.trim().to_lowercase();
                    let active_gid = match &self.active_tab {
                        ActiveTab::GameDetail(id) => Some(id.as_str()),
                        _ => None,
                    };

                    egui::ScrollArea::vertical()
                        .id_salt("sidebar_games_scroll")
                        .show(ui, |ui| {
                            for g in &self.games {
                                if !filter.is_empty()
                                    && !g.entry.name.to_lowercase().contains(&filter)
                                    && !g.entry.id.to_lowercase().contains(&filter)
                                {
                                    continue;
                                }

                                let is_active = active_gid == Some(g.entry.id.as_str());
                                let row_resp = Frame::new()
                                    .fill(if is_active {
                                        BG_ELEVATED
                                    } else {
                                        Color32::TRANSPARENT
                                    })
                                    .corner_radius(CornerRadius::same(6))
                                    .inner_margin(Margin::symmetric(6, 5))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            render_small_thumb(
                                                ui,
                                                g,
                                                &self.covers_dir,
                                                &mut self.cover_cache,
                                                Vec2::splat(24.0),
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&g.entry.name).size(13.0).color(
                                                        if g.entry.is_linked() {
                                                            TEXT_PRIMARY
                                                        } else {
                                                            WARN
                                                        },
                                                    ),
                                                )
                                                .truncate(),
                                            );
                                        });
                                    })
                                    .response
                                    .interact(Sense::click());

                                if row_resp.hovered() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                if row_resp.clicked() {
                                    clicked_game_id = Some(g.entry.id.clone());
                                }
                            }
                        });
                });
            });

        if let Some(id) = clicked_game_id {
            self.open_game_detail(&id);
        }
    }

    fn nav_item(&mut self, ui: &mut egui::Ui, tab: ActiveTab, icon: &str, label: &str) {
        let selected = self.active_tab == tab;
        let desired = Vec2::new(ui.available_width(), 34.0);
        let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());

        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }

        let bg = if selected {
            BG_ELEVATED
        } else if resp.hovered() {
            Color32::from_rgb(30, 30, 36)
        } else {
            Color32::TRANSPARENT
        };
        if bg != Color32::TRANSPARENT {
            ui.painter().rect_filled(rect, CornerRadius::same(7), bg);
        }
        if selected {
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(7),
                Stroke::new(1.0, BORDER_HOVER),
                egui::StrokeKind::Inside,
            );
            let bar = Rect::from_min_max(
                Pos2::new(rect.left() + 2.0, rect.top() + 7.0),
                Pos2::new(rect.left() + 5.0, rect.bottom() - 7.0),
            );
            ui.painter().rect_filled(bar, CornerRadius::same(2), ACCENT);
        }

        let text_color = if selected || resp.hovered() {
            Color32::WHITE
        } else {
            TEXT_MUTED
        };
        let icon_color = if selected { ACCENT } else { text_color };

        ui.painter().text(
            Pos2::new(rect.left() + 14.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            icon,
            egui::FontId::proportional(16.0),
            icon_color,
        );
        ui.painter().text(
            Pos2::new(rect.left() + 40.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(14.0),
            text_color,
        );

        if resp.clicked() {
            self.active_tab = tab.clone();
            if tab == ActiveTab::Schedule {
                self.worker.send(WorkerRequest::RefreshSchedule);
            } else if tab == ActiveTab::Settings {
                self.mem_metrics = metrics::read_process_memory_metrics();
                self.worker.send(WorkerRequest::RefreshMetrics);
            }
        }
    }

    pub(crate) fn render_top_bar(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        let detail_info = if let ActiveTab::GameDetail(ref gid) = self.active_tab {
            self.games.iter().find(|g| &g.entry.id == gid).map(|g| {
                (
                    g.entry.id.clone(),
                    g.entry.name.clone(),
                    g.entry.is_linked(),
                    g.entry
                        .effective_auto_sync(self.settings.auto_sync_on_manual_backup),
                )
            })
        } else {
            None
        };

        let page_title = match &self.active_tab {
            ActiveTab::Library => t.nav_library().to_string(),
            ActiveTab::GameDetail(_) => detail_info
                .as_ref()
                .map(|(_, name, _, _)| name.clone())
                .unwrap_or_else(|| t.nav_library().to_string()),
            ActiveTab::CloudVault => t.nav_cloud_vault().to_string(),
            ActiveTab::Schedule => t.nav_schedule().to_string(),
            ActiveTab::Guides => t.nav_guides().to_string(),
            ActiveTab::Settings => t.nav_settings().to_string(),
        };

        egui::Panel::top("hydra_top_bar")
            .frame(
                Frame::new()
                    .fill(BG_DEEP)
                    .inner_margin(Margin::symmetric(20, 12))
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if let Some((gid, _, is_linked, sync_after)) = detail_info {
                        let back_btn = egui::Button::new(
                            RichText::new(format!(
                                "{}  {}",
                                icons::ARROW_LEFT,
                                t.btn_back_to_library()
                            ))
                            .strong()
                            .color(TEXT_PRIMARY),
                        )
                        .fill(BG_ELEVATED)
                        .corner_radius(CornerRadius::same(7));
                        if ui.add(back_btn).clicked() {
                            self.active_tab = ActiveTab::Library;
                        }

                        if let Some(ref msg) = self.busy_message {
                            ui.add_space(12.0);
                            ui.spinner();
                            ui.label(RichText::new(msg).small().color(INFO));
                        }

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let sync_btn = egui::Button::new(
                                RichText::new(format!(
                                    "{}  {}",
                                    icons::CLOUD_ARROW_UP,
                                    t.btn_sync_cloud()
                                ))
                                .strong()
                                .color(Color32::WHITE),
                            )
                            .fill(ACCENT)
                            .corner_radius(CornerRadius::same(7));
                            if ui.add_enabled(!self.is_busy(), sync_btn).clicked() {
                                self.worker.send(WorkerRequest::PushGame {
                                    game_id: gid.clone(),
                                });
                            }

                            if is_linked {
                                let bkp_btn = egui::Button::new(
                                    RichText::new(format!(
                                        "{}  {}",
                                        icons::FLOPPY_DISK,
                                        t.btn_backup_now()
                                    ))
                                    .strong()
                                    .color(Color32::WHITE),
                                )
                                .fill(SUCCESS)
                                .corner_radius(CornerRadius::same(7));
                                if ui.add_enabled(!self.is_busy(), bkp_btn).clicked() {
                                    self.worker.send(WorkerRequest::BackupGame {
                                        game_id: gid.clone(),
                                        sync_after,
                                    });
                                    self.worker
                                        .send(WorkerRequest::LoadRestoreVersions { game_id: gid });
                                }
                            }
                        });
                    } else {
                        ui.label(
                            RichText::new(&page_title)
                                .size(20.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );

                        if let Some(ref msg) = self.busy_message {
                            ui.add_space(12.0);
                            ui.spinner();
                            ui.label(RichText::new(msg).small().color(INFO));
                        }

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let sync_btn = egui::Button::new(
                                RichText::new(t.btn_backup_sync_all())
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(ACCENT)
                            .corner_radius(CornerRadius::same(7));
                            if ui.add_enabled(!self.is_busy(), sync_btn).clicked() {
                                self.worker.send(WorkerRequest::BackupAndSyncAll);
                            }

                            let add_btn = egui::Button::new(
                                RichText::new(t.btn_add_game())
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(SUCCESS)
                            .corner_radius(CornerRadius::same(7));
                            if ui.add_enabled(!self.is_busy(), add_btn).clicked() {
                                self.add_modal = AddGameModal::open_with_defaults(&self.settings);
                            }

                            if self.active_tab == ActiveTab::Library {
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.library_search)
                                        .hint_text(t.search_games_hint())
                                        .desired_width(210.0),
                                );
                            }
                        });
                    }
                });
            });
    }

    pub(crate) fn render_bottom_status_bar(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        egui::Panel::bottom("hydra_status_bar")
            .frame(
                Frame::new()
                    .fill(BG_SIDEBAR)
                    .inner_margin(Margin::symmetric(16, 6))
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let log_text = if let Some(last) = self.logs.last() {
                        (
                            format!("[{}] {}", last.time, last.text),
                            toast_color(last.level),
                        )
                    } else {
                        (t.status_ready().to_string(), TEXT_MUTED)
                    };

                    let resp = ui
                        .add(
                            egui::Label::new(RichText::new(log_text.0).small().color(log_text.1))
                                .sense(Sense::click()),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if resp.clicked() {
                        self.log_modal_open = true;
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                                .small()
                                .color(TEXT_MUTED),
                        );
                        ui.separator();

                        let (timer_label, timer_color) = match &self.schedule_status {
                            Some(st) if st.systemd_active == "active" => (
                                format!(
                                    "Timer: Active {}h",
                                    st.interval_hours.unwrap_or(self.schedule_hours)
                                ),
                                SUCCESS,
                            ),
                            _ => ("Timer: Inactive".to_string(), TEXT_MUTED),
                        };
                        if ui
                            .add(
                                egui::Label::new(
                                    RichText::new(timer_label).small().color(timer_color),
                                )
                                .sense(Sense::click()),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.active_tab = ActiveTab::Schedule;
                            self.worker.send(WorkerRequest::RefreshSchedule);
                        }

                        if let Some(ref quota) = self.github_quota {
                            ui.separator();
                            let ratio = quota.usage_ratio();
                            let q_color = if ratio >= 0.9 {
                                DANGER
                            } else if ratio >= 0.7 {
                                WARN
                            } else {
                                SUCCESS
                            };
                            let q_label = match self.settings.language {
                                Language::Vi => {
                                    format!("GitHub: còn ~{:.0} MB", quota.remaining_mb())
                                }
                                Language::En => {
                                    format!("GitHub: ~{:.0} MB left", quota.remaining_mb())
                                }
                            };
                            if ui
                                .add(
                                    egui::Label::new(RichText::new(q_label).small().color(q_color))
                                        .sense(Sense::click()),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.active_tab = ActiveTab::CloudVault;
                            }
                        }
                    });
                });
            });
    }
}
