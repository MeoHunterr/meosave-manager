use eframe::egui::{self, Align, Color32, Layout, RichText};
use meosave_manager_core::Language;

use crate::app::SaveManagerApp;
use crate::state::GameDetailSubTab;
use crate::theme::{self, ACCENT, BG_ELEVATED, DANGER, INFO, SUCCESS, TEXT_MUTED, TEXT_PRIMARY};
use crate::worker::WorkerRequest;

impl SaveManagerApp {
    pub(crate) fn render_schedule(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        let dev_mode = self.settings.developer_mode;

        theme::card_frame().show(ui, |ui| {
            ui.label(
                RichText::new(if dev_mode {
                    t.schedule_title()
                } else {
                    t.nav_schedule()
                })
                .size(17.0)
                .strong()
                .color(TEXT_PRIMARY),
            );
            ui.label(
                RichText::new(if dev_mode {
                    t.schedule_desc()
                } else {
                    t.schedule_simple_desc()
                })
                .small()
                .color(TEXT_MUTED),
            );
            ui.add_space(14.0);

            if let Some(ref st) = self.schedule_status {
                let is_active = st.systemd_active == "active";
                ui.horizontal(|ui| {
                    ui.label(RichText::new(t.schedule_status_label()).strong());
                    theme::chip(
                        ui,
                        if is_active {
                            t.pick("ĐANG BẬT", "ACTIVE")
                        } else {
                            t.pick("ĐANG TẮT", "INACTIVE")
                        },
                        if is_active {
                            Color32::from_rgb(6, 78, 59)
                        } else {
                            BG_ELEVATED
                        },
                        if is_active { SUCCESS } else { TEXT_MUTED },
                    );
                    if dev_mode {
                        ui.label(
                            RichText::new(format!(
                                "enabled: {} | active: {} | interval: {}",
                                st.systemd_enabled,
                                st.systemd_active,
                                st.interval_hours
                                    .map(|h| format!("{h}h"))
                                    .unwrap_or_else(|| "-".to_string())
                            ))
                            .small()
                            .color(TEXT_MUTED),
                        );
                    } else if is_active && let Some(h) = st.interval_hours {
                        let interval_text = match self.settings.language {
                            Language::Vi => format!("Mỗi {h} giờ"),
                            Language::En => format!("Every {h}h"),
                        };
                        ui.label(RichText::new(interval_text).small().color(TEXT_MUTED));
                    }
                });

                if dev_mode {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!("Service: {}", st.service_path.display()))
                            .monospace()
                            .small()
                            .color(TEXT_MUTED),
                    );
                    ui.label(
                        RichText::new(format!("Timer:   {}", st.timer_path.display()))
                            .monospace()
                            .small()
                            .color(TEXT_MUTED),
                    );
                }
            }

            ui.add_space(14.0);
            ui.label(RichText::new(t.schedule_interval_label()).strong());
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                for preset in [1u32, 2, 6, 12] {
                    let selected = self.schedule_hours == preset;
                    let btn = egui::Button::new(format!("{preset}h")).fill(if selected {
                        ACCENT
                    } else {
                        BG_ELEVATED
                    });
                    if ui.add(btn).clicked() {
                        self.schedule_hours = preset;
                    }
                }
                if dev_mode {
                    ui.add_space(8.0);
                    ui.label(t.schedule_custom());
                    ui.add(
                        egui::DragValue::new(&mut self.schedule_hours)
                            .range(1..=168)
                            .suffix("h"),
                    );
                }
            });

            ui.add_space(14.0);
            ui.horizontal(|ui| {
                let enable_text = match self.settings.language {
                    Language::Vi => format!("Bật tự động (Mỗi {} giờ)", self.schedule_hours),
                    Language::En => format!("Enable Auto-Backup (Every {}h)", self.schedule_hours),
                };
                let enable_btn =
                    egui::Button::new(RichText::new(enable_text).strong().color(Color32::WHITE))
                        .fill(SUCCESS);
                if ui.add_enabled(!self.is_busy(), enable_btn).clicked() {
                    self.worker.send(WorkerRequest::SetSchedule {
                        hours: self.schedule_hours,
                    });
                }

                let disable_btn =
                    egui::Button::new(RichText::new(t.btn_disable_timer()).color(DANGER));
                if ui.add_enabled(!self.is_busy(), disable_btn).clicked() {
                    self.worker.send(WorkerRequest::DisableSchedule);
                }

                if dev_mode
                    && ui
                        .add_enabled(!self.is_busy(), egui::Button::new(t.btn_refresh()))
                        .clicked()
                {
                    self.worker.send(WorkerRequest::RefreshSchedule);
                }
            });
        });

        let custom_scheduled: Vec<(String, String, Option<u32>, bool)> = self
            .games
            .iter()
            .filter(|g| g.entry.schedule_interval_hours.is_some() || g.entry.backup_on_exit)
            .map(|g| {
                (
                    g.entry.id.clone(),
                    g.entry.name.clone(),
                    g.entry.schedule_interval_hours,
                    g.entry.backup_on_exit,
                )
            })
            .collect();

        ui.add_space(12.0);
        let mut open_gid: Option<String> = None;
        theme::card_frame().show(ui, |ui| {
            ui.label(
                RichText::new(t.pick("Lịch riêng từng game", "Per-Game Schedules"))
                    .size(15.5)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            if custom_scheduled.is_empty() {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(t.pick(
                        "Tất cả game đang dùng chung lịch ở trên. Bạn có thể đặt lịch riêng hoặc bật backup khi tắt game trong Cài đặt của từng game.",
                        "All games currently follow the global schedule above. You can set a custom schedule or Backup on Exit inside each game's Settings.",
                    ))
                    .small()
                    .color(TEXT_MUTED),
                );
            } else {
                ui.add_space(6.0);
                for (gid, gname, hours_opt, on_exit) in custom_scheduled {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&gname).strong().color(TEXT_PRIMARY));
                        if let Some(hours) = hours_opt {
                            let label = if hours == 0 {
                                t.pick("Đã tắt lịch", "Schedule off").to_string()
                            } else {
                                match self.settings.language {
                                    Language::Vi => format!("Mỗi {hours} giờ"),
                                    Language::En => format!("Every {hours}h"),
                                }
                            };
                            theme::chip(
                                ui,
                                &label,
                                if hours == 0 {
                                    BG_ELEVATED
                                } else {
                                    Color32::from_rgb(12, 74, 110)
                                },
                                if hours == 0 { TEXT_MUTED } else { INFO },
                            );
                        }
                        if on_exit {
                            theme::chip(
                                ui,
                                t.pick("Khi tắt game", "On Exit"),
                                Color32::from_rgb(6, 78, 59),
                                SUCCESS,
                            );
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button(t.pick("Chỉnh sửa", "Edit")).clicked() {
                                open_gid = Some(gid);
                            }
                        });
                    });
                    ui.add_space(4.0);
                }
            }
        });

        if let Some(gid) = open_gid {
            self.open_game_detail(&gid);
            if let Some(ref mut page) = self.detail_page {
                page.sub_tab = GameDetailSubTab::Settings;
            }
        }
    }
}
