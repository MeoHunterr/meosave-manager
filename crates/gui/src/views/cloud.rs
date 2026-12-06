use eframe::egui::{self, Color32, CornerRadius, Frame, Margin, RichText, Stroke};
use egui_phosphor::regular as icons;
use meosave_manager_core::{CloudBackendConfig, Language, TokenApplyMode, metrics, setup_token};

use crate::app::SaveManagerApp;
use crate::state::{ActiveTab, CloudProviderPreset, DestructiveAction, ToastLevel, format_bytes};
use crate::theme::{
    self, ACCENT, BG_ELEVATED, BORDER_HOVER, DANGER, INFO, SUCCESS, TEXT_MUTED, TEXT_PRIMARY, WARN,
};
use crate::worker::WorkerRequest;

impl SaveManagerApp {
    pub(crate) fn render_cloud_vault(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        let dev_mode = self.settings.developer_mode;

        egui::ScrollArea::vertical().show(ui, |ui| {
            self.render_github_quick_card(ui);

            if !dev_mode {
                ui.add_space(12.0);
                theme::card_frame().show(ui, |ui| {
                    egui::CollapsingHeader::new(
                        RichText::new(format!("{}  {}", icons::KEY, t.token_section_title()))
                            .size(15.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    )
                    .default_open(self.device_flow.show_token_drawer)
                    .show(ui, |ui| {
                        self.device_flow.show_token_drawer = true;
                        ui.add_space(6.0);
                        self.render_setup_token_inner(ui);
                    });
                });

                ui.add_space(12.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(t.dev_mode_hint_cloud())
                            .small()
                            .color(TEXT_MUTED),
                    );
                    if ui
                        .small_button(t.pick("Mở Cài đặt", "Open Settings"))
                        .clicked()
                    {
                        self.active_tab = ActiveTab::Settings;
                        self.mem_metrics = metrics::read_process_memory_metrics();
                        self.worker.send(WorkerRequest::RefreshMetrics);
                    }
                });
                return;
            }

            ui.add_space(12.0);
            self.render_developer_vault_form(ui);
            ui.add_space(12.0);
            self.render_vault_migration_card(ui);
            ui.add_space(12.0);
            self.render_setup_token_card(ui);
        });
    }

    fn render_developer_vault_form(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        theme::card_frame().show(ui, |ui| {
            ui.label(
                RichText::new(t.vault_config_title())
                    .size(17.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.label(
                RichText::new(t.vault_config_desc())
                    .small()
                    .color(TEXT_MUTED),
            );
            ui.add_space(12.0);

            egui::Grid::new("vault_form_grid")
                .num_columns(2)
                .spacing([14.0, 8.0])
                .show(ui, |ui| {
                    ui.label(t.vault_provider());
                    let mut selected_preset = self.vault_form.preset;
                    egui::ComboBox::from_id_salt("cloud_provider_combo")
                        .width(340.0)
                        .selected_text(selected_preset.label())
                        .show_ui(ui, |ui| {
                            for preset in CloudProviderPreset::ALL {
                                ui.selectable_value(&mut selected_preset, preset, preset.label());
                            }
                        });
                    if selected_preset != self.vault_form.preset {
                        self.vault_form.apply_preset_defaults(selected_preset);
                    }
                    ui.end_row();

                    ui.label(t.vault_name());
                    ui.add(
                        egui::TextEdit::singleline(&mut self.vault_form.vault_name)
                            .desired_width(340.0)
                            .hint_text("main-pc"),
                    );
                    ui.end_row();

                    match self.vault_form.preset {
                        CloudProviderPreset::CloudflareR2
                        | CloudProviderPreset::BackblazeB2
                        | CloudProviderPreset::CustomS3 => {
                            ui.label("S3 Endpoint URL");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.vault_form.s3_endpoint)
                                    .desired_width(340.0),
                            );
                            ui.end_row();

                            ui.label("Region");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.vault_form.s3_region)
                                    .desired_width(340.0),
                            );
                            ui.end_row();

                            ui.label("Bucket Name");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.vault_form.s3_bucket)
                                    .desired_width(340.0),
                            );
                            ui.end_row();

                            ui.label("Access Key ID");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.vault_form.s3_access_key)
                                    .desired_width(340.0),
                            );
                            ui.end_row();

                            ui.label("Secret Access Key");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.vault_form.s3_secret_key)
                                    .password(!self.vault_form.show_secrets)
                                    .desired_width(340.0),
                            );
                            ui.end_row();

                            ui.label("Root Prefix");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.vault_form.s3_root_path)
                                    .desired_width(340.0),
                            );
                            ui.end_row();
                        }

                        CloudProviderPreset::KoofrWebDav => {
                            ui.label("WebDAV Endpoint URL");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.vault_form.webdav_endpoint)
                                    .desired_width(340.0),
                            );
                            ui.end_row();

                            ui.label("Username / Email");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.vault_form.webdav_username)
                                    .desired_width(340.0),
                            );
                            ui.end_row();

                            ui.label("App Password");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.vault_form.webdav_password)
                                    .password(!self.vault_form.show_secrets)
                                    .desired_width(340.0),
                            );
                            ui.end_row();

                            ui.label("Root Path");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.vault_form.webdav_root_path)
                                    .desired_width(340.0),
                            );
                            ui.end_row();
                        }

                        CloudProviderPreset::GitHubRepo => {
                            ui.label("Fine-Grained PAT");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.vault_form.github_token)
                                    .password(!self.vault_form.show_secrets)
                                    .desired_width(340.0),
                            );
                            ui.end_row();

                            ui.label("Owner");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.vault_form.github_owner)
                                    .desired_width(340.0),
                            );
                            ui.end_row();

                            ui.label("Private Repo");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.vault_form.github_repo)
                                    .desired_width(340.0),
                            );
                            ui.end_row();

                            ui.label("Branch");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.vault_form.github_branch)
                                    .desired_width(340.0),
                            );
                            ui.end_row();
                        }
                    }

                    ui.label(t.vault_encryption_label());
                    ui.checkbox(
                        &mut self.vault_form.encryption_enabled,
                        t.vault_encryption_check(),
                    );
                    ui.end_row();

                    if self.vault_form.encryption_enabled {
                        ui.label(t.vault_passphrase());
                        ui.add(
                            egui::TextEdit::singleline(&mut self.vault_form.encryption_passphrase)
                                .password(!self.vault_form.show_secrets)
                                .desired_width(340.0),
                        );
                        ui.end_row();
                    }

                    ui.label("");
                    ui.checkbox(&mut self.vault_form.show_secrets, t.vault_show_secrets());
                    ui.end_row();
                });

            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let save_btn = egui::Button::new(
                    RichText::new(t.btn_save_config())
                        .strong()
                        .color(Color32::WHITE),
                )
                .fill(ACCENT);
                if ui.add_enabled(!self.is_busy(), save_btn).clicked() {
                    match self.vault_form.to_vault_config() {
                        Ok(cfg) => self
                            .worker
                            .send(WorkerRequest::SaveVaultConfig { config: cfg }),
                        Err(msg) => self.push_toast(ToastLevel::Error, msg),
                    }
                }

                if ui
                    .add_enabled(!self.is_busy(), egui::Button::new(t.btn_test_connection()))
                    .clicked()
                {
                    match self.vault_form.to_vault_config() {
                        Ok(cfg) => self
                            .worker
                            .send(WorkerRequest::TestVaultConnection { config: cfg }),
                        Err(msg) => self.push_toast(ToastLevel::Error, msg),
                    }
                }

                if ui
                    .add_enabled(!self.is_busy(), egui::Button::new(t.btn_push_now()))
                    .clicked()
                {
                    self.worker.send(WorkerRequest::PushVault);
                }
            });
        });
    }

    fn render_vault_migration_card(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        theme::card_frame().show(ui, |ui| {
            ui.label(
                RichText::new(t.vault_migration_title())
                    .size(16.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.label(
                RichText::new(t.vault_migration_desc())
                    .small()
                    .color(TEXT_MUTED),
            );
            ui.add_space(10.0);

            ui.horizontal(|ui| {
                let discover_btn = egui::Button::new(
                    RichText::new(t.btn_discover_vault())
                        .strong()
                        .color(Color32::WHITE),
                )
                .fill(SUCCESS);
                if ui.add_enabled(!self.is_busy(), discover_btn).clicked() {
                    match self.vault_form.to_vault_config() {
                        Ok(cfg) => self
                            .worker
                            .send(WorkerRequest::DiscoverVaults { config: cfg }),
                        Err(msg) => self.push_toast(ToastLevel::Error, msg),
                    }
                }

                if !self.vault_form.discovered_vaults.is_empty()
                    && let Some(selected) = self.vault_form.selected_discovered_vault.clone()
                {
                    let pull_btn = egui::Button::new(
                        RichText::new(format!("Pull Vault '{selected}'"))
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(ACCENT);
                    if ui.add_enabled(!self.is_busy(), pull_btn).clicked() {
                        match self.vault_form.to_vault_config() {
                            Ok(cfg) => self.worker.send(WorkerRequest::PullVault {
                                config: cfg,
                                vault_name: selected,
                            }),
                            Err(msg) => self.push_toast(ToastLevel::Error, msg),
                        }
                    }
                }
            });

            if !self.vault_form.discovered_vaults.is_empty() {
                ui.add_space(8.0);
                for v in &self.vault_form.discovered_vaults {
                    let is_selected =
                        self.vault_form.selected_discovered_vault.as_deref() == Some(v.as_str());
                    if ui.radio(is_selected, format!("vault/{v}")).clicked() {
                        self.vault_form.selected_discovered_vault = Some(v.clone());
                        self.vault_form.vault_name = v.clone();
                    }
                }
            }
        });
    }

    fn render_github_quick_card(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        let is_busy = self.is_busy();
        let mut copied_code: Option<String> = None;

        let connected_summary = self.connected_vault.as_ref().map(|v| match &v.backend {
            CloudBackendConfig::GitHub { owner, repo, .. } => (true, format!("{owner}/{repo}")),
            CloudBackendConfig::S3 { bucket, .. } => (false, format!("S3: {bucket}")),
            CloudBackendConfig::WebDav { endpoint, .. } => (false, format!("WebDAV: {endpoint}")),
        });

        theme::card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "{}  {}",
                        icons::CLOUD_ARROW_UP,
                        t.gh_simple_title()
                    ))
                    .size(17.0)
                    .strong()
                    .color(TEXT_PRIMARY),
                );
                if let Some((_, ref label)) = connected_summary {
                    theme::chip(
                        ui,
                        &format!("{} {label}", icons::CHECK),
                        Color32::from_rgb(6, 78, 59),
                        SUCCESS,
                    );
                }
            });
            ui.add_space(4.0);
            ui.label(RichText::new(t.gh_simple_desc()).small().color(TEXT_MUTED));
            ui.add_space(12.0);

            if let Some(ref quota) = self.github_quota {
                let ratio = quota.usage_ratio();
                let bar_color = if ratio >= 0.9 {
                    DANGER
                } else if ratio >= 0.7 {
                    WARN
                } else {
                    SUCCESS
                };
                let used_display = if quota.used_bytes > 0 && quota.used_mb() < 0.1 {
                    format_bytes(quota.used_bytes)
                } else {
                    format!("{:.1} MB", quota.used_mb())
                };
                let quota_text = match self.settings.language {
                    Language::Vi => format!(
                        "Dung lượng GitHub ({}): Đã dùng {} / {:.0} MB — Còn lại ~{:.1} MB",
                        quota.repo_full_name,
                        used_display,
                        quota.limit_mb(),
                        quota.remaining_mb()
                    ),
                    Language::En => format!(
                        "GitHub Storage ({}): {} used / {:.0} MB — ~{:.1} MB remaining",
                        quota.repo_full_name,
                        used_display,
                        quota.limit_mb(),
                        quota.remaining_mb()
                    ),
                };
                ui.label(
                    RichText::new(quota_text)
                        .small()
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(4.0);
                ui.add(
                    egui::ProgressBar::new(ratio)
                        .desired_height(10.0)
                        .fill(bar_color)
                        .corner_radius(CornerRadius::same(5)),
                );
                ui.add_space(12.0);
            }

            if self.device_flow.active
                && let Some(challenge) = self.device_flow.challenge.clone()
            {
                Frame::new()
                    .fill(BG_ELEVATED)
                    .stroke(Stroke::new(1.5, ACCENT))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(t.gh_enter_code_hint())
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            Frame::new()
                                .fill(Color32::from_rgb(14, 14, 18))
                                .stroke(Stroke::new(1.0, BORDER_HOVER))
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::symmetric(16, 8))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(&challenge.user_code)
                                            .monospace()
                                            .size(22.0)
                                            .strong()
                                            .color(INFO),
                                    );
                                });
                            ui.add_space(8.0);
                            if ui.button(t.btn_copy_code()).clicked() {
                                ui.ctx().copy_text(challenge.user_code.clone());
                                copied_code = Some(challenge.user_code.clone());
                            }
                            let open_btn = egui::Button::new(
                                RichText::new(t.btn_open_github_page())
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(ACCENT);
                            if ui.add(open_btn).clicked() {
                                self.worker.send(WorkerRequest::OpenUrl {
                                    url: challenge.verification_uri.clone(),
                                });
                            }
                            if ui.button(t.btn_cancel()).clicked() {
                                self.worker.send(WorkerRequest::CancelGitHubDeviceFlow);
                            }
                        });
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(
                                RichText::new(t.pick(
                                    "Đang chờ bạn bấm Authorize trên trình duyệt...",
                                    "Waiting for browser authorization...",
                                ))
                                .small()
                                .color(TEXT_MUTED),
                            );
                        });
                    });
            } else {
                ui.horizontal_wrapped(|ui| {
                    if connected_summary.is_none() {
                        let login_btn = egui::Button::new(
                            RichText::new(format!("{}  {}", icons::SIGN_IN, t.btn_login_github()))
                                .size(14.5)
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(SUCCESS)
                        .corner_radius(CornerRadius::same(7));
                        if ui.add_enabled(!is_busy, login_btn).clicked() {
                            self.device_flow.active = true;
                            self.worker.send(WorkerRequest::StartGitHubDeviceFlow {
                                client_id_override: self.settings.github_oauth_client_id.clone(),
                                vault_name: self.vault_form.vault_name.clone(),
                            });
                        }
                    } else {
                        let push_btn = egui::Button::new(
                            RichText::new(format!(
                                "{}  {}",
                                icons::CLOUD_ARROW_UP,
                                t.btn_sync_cloud()
                            ))
                            .strong()
                            .color(Color32::WHITE),
                        )
                        .fill(ACCENT);
                        if ui.add_enabled(!is_busy, push_btn).clicked() {
                            self.worker.send(WorkerRequest::PushVault);
                        }

                        let pull_btn = egui::Button::new(
                            RichText::new(format!(
                                "{}  {}",
                                icons::CLOUD_ARROW_DOWN,
                                t.btn_load_from_cloud()
                            ))
                            .strong()
                            .color(Color32::WHITE),
                        )
                        .fill(SUCCESS);
                        if ui.add_enabled(!is_busy, pull_btn).clicked() {
                            self.worker.send(WorkerRequest::QuickPullFromCloud);
                        }

                        if ui
                            .add_enabled(!is_busy, egui::Button::new(t.btn_login_github()))
                            .clicked()
                        {
                            self.device_flow.active = true;
                            self.worker.send(WorkerRequest::StartGitHubDeviceFlow {
                                client_id_override: self.settings.github_oauth_client_id.clone(),
                                vault_name: self.vault_form.vault_name.clone(),
                            });
                        }

                        if ui
                            .add_enabled(
                                !is_busy,
                                egui::Button::new(
                                    RichText::new(t.btn_disconnect_cloud()).color(DANGER),
                                ),
                            )
                            .clicked()
                        {
                            self.confirm_action.action = Some(DestructiveAction::DisconnectVault);
                        }
                    }
                });
            }
        });

        if let Some(code) = copied_code {
            self.push_toast(
                ToastLevel::Info,
                match self.settings.language {
                    Language::Vi => format!("Đã sao chép mã: {code}"),
                    Language::En => format!("Copied code: {code}"),
                },
            );
        }
    }

    fn render_setup_token_card(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        theme::card_frame().show(ui, |ui| {
            ui.label(
                RichText::new(format!("{}  {}", icons::KEY, t.token_section_title()))
                    .size(16.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.label(
                RichText::new(t.token_section_desc())
                    .small()
                    .color(TEXT_MUTED),
            );
            ui.add_space(12.0);
            self.render_setup_token_inner(ui);
        });
    }

    fn render_setup_token_inner(&mut self, ui: &mut egui::Ui) {
        let t = self.t();
        let is_busy = self.is_busy();
        let mut toast_msg: Option<(ToastLevel, String)> = None;

        ui.columns(2, |cols| {
            cols[0].vertical(|ui| {
                ui.label(
                    RichText::new(t.token_export_title())
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(6.0);

                ui.checkbox(
                    &mut self.token_ui.export_options.include_vault,
                    t.token_opt_vault(),
                );
                ui.add_enabled(
                    self.token_ui.export_options.include_vault,
                    egui::Checkbox::new(
                        &mut self.token_ui.export_options.include_vault_passphrase,
                        t.token_opt_vault_pass(),
                    ),
                );
                ui.checkbox(
                    &mut self.token_ui.export_options.include_settings,
                    t.token_opt_settings(),
                );
                ui.checkbox(
                    &mut self.token_ui.export_options.include_games,
                    t.token_opt_games(),
                );

                ui.add_space(6.0);
                ui.checkbox(&mut self.token_ui.encrypt_token, t.token_encrypt_check());

                if self.token_ui.encrypt_token {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.token_ui.export_master_passphrase)
                            .password(!self.vault_form.show_secrets)
                            .desired_width(f32::INFINITY)
                            .hint_text(t.token_master_pass()),
                    );
                } else {
                    ui.label(
                        RichText::new(t.token_unencrypted_warn())
                            .small()
                            .color(WARN),
                    );
                }

                ui.add_space(8.0);
                let gen_btn = egui::Button::new(
                    RichText::new(t.btn_generate_token())
                        .strong()
                        .color(Color32::WHITE),
                )
                .fill(ACCENT);
                if ui.add_enabled(!is_busy, gen_btn).clicked() {
                    let pass = if self.token_ui.encrypt_token {
                        let p = self.token_ui.export_master_passphrase.trim().to_string();
                        if p.is_empty() {
                            toast_msg = Some((
                                ToastLevel::Error,
                                t.pick(
                                    "Vui lòng nhập Master Passphrase để mã hóa token",
                                    "Please enter a Master Passphrase to encrypt the token",
                                )
                                .to_string(),
                            ));
                            None
                        } else {
                            Some(Some(p))
                        }
                    } else {
                        Some(None)
                    };

                    if let Some(master_passphrase) = pass {
                        self.worker.send(WorkerRequest::ExportSetupToken {
                            options: self.token_ui.export_options.clone(),
                            master_passphrase,
                        });
                    }
                }

                if !self.token_ui.generated_token.is_empty() {
                    ui.add_space(8.0);
                    let mut display_str = self.token_ui.generated_token.as_str();
                    ui.add(
                        egui::TextEdit::multiline(&mut display_str)
                            .font(egui::TextStyle::Monospace)
                            .desired_rows(3)
                            .desired_width(f32::INFINITY)
                            .interactive(false),
                    );
                    ui.horizontal(|ui| {
                        if ui.small_button(t.btn_copy_token()).clicked() {
                            ui.ctx().copy_text(self.token_ui.generated_token.clone());
                            toast_msg = Some((
                                ToastLevel::Info,
                                t.pick(
                                    "Đã sao chép Setup Token vào clipboard",
                                    "Copied Setup Token to clipboard",
                                )
                                .to_string(),
                            ));
                        }
                        ui.label(
                            RichText::new(format!("{} chars", self.token_ui.generated_token.len()))
                                .small()
                                .color(TEXT_MUTED),
                        );
                    });
                }
            });

            cols[1].vertical(|ui| {
                ui.label(
                    RichText::new(t.token_import_title())
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(6.0);

                let token_resp = ui.add(
                    egui::TextEdit::multiline(&mut self.token_ui.import_token_input)
                        .font(egui::TextStyle::Monospace)
                        .desired_rows(3)
                        .desired_width(f32::INFINITY)
                        .hint_text("SMCFG1E...."),
                );
                if token_resp.changed() {
                    self.token_ui.decoded_payload = None;
                    self.token_ui.decoded_preview = None;
                }

                let needs_pass = setup_token::is_token_encrypted(&self.token_ui.import_token_input)
                    .unwrap_or(true);
                if needs_pass {
                    ui.add_space(4.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.token_ui.import_master_passphrase)
                            .password(!self.vault_form.show_secrets)
                            .desired_width(f32::INFINITY)
                            .hint_text(t.token_master_pass()),
                    );
                }

                ui.add_space(8.0);
                let preview_btn = egui::Button::new(
                    RichText::new(t.btn_preview_token())
                        .strong()
                        .color(Color32::WHITE),
                )
                .fill(BG_ELEVATED);
                if ui
                    .add_enabled(
                        !is_busy && !self.token_ui.import_token_input.trim().is_empty(),
                        preview_btn,
                    )
                    .clicked()
                {
                    let pass = self.token_ui.import_master_passphrase.trim();
                    self.worker.send(WorkerRequest::DecodeSetupToken {
                        token: self.token_ui.import_token_input.clone(),
                        master_passphrase: if pass.is_empty() {
                            None
                        } else {
                            Some(pass.to_string())
                        },
                    });
                }

                if let Some(ref preview) = self.token_ui.decoded_preview {
                    ui.add_space(8.0);
                    Frame::new()
                        .fill(BG_ELEVATED)
                        .stroke(Stroke::new(1.0, SUCCESS))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(format!(
                                    "Token v{} ({})",
                                    preview.version,
                                    if preview.encrypted {
                                        "Encrypted"
                                    } else {
                                        "Plain"
                                    }
                                ))
                                .strong()
                                .color(SUCCESS),
                            );
                            if let Some(ref vs) = preview.vault_summary {
                                ui.label(
                                    RichText::new(format!(
                                        "• Cloud: {vs}{}",
                                        if preview.has_vault_passphrase {
                                            " + Passphrase"
                                        } else {
                                            ""
                                        }
                                    ))
                                    .small(),
                                );
                            }
                            if preview.has_settings {
                                ui.label(RichText::new("• App Settings").small());
                            }
                            if preview.game_count > 0 {
                                ui.label(
                                    RichText::new(format!(
                                        "• {} game(s): {}",
                                        preview.game_count,
                                        preview.game_names.join(", ")
                                    ))
                                    .small(),
                                );
                            }

                            ui.add_space(6.0);
                            ui.radio_value(
                                &mut self.token_ui.apply_mode,
                                TokenApplyMode::Merge,
                                t.token_mode_merge(),
                            );
                            ui.radio_value(
                                &mut self.token_ui.apply_mode,
                                TokenApplyMode::Overwrite,
                                t.token_mode_overwrite(),
                            );
                        });

                    ui.add_space(8.0);
                    let apply_btn = egui::Button::new(
                        RichText::new(t.btn_apply_token())
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(SUCCESS);
                    if ui.add_enabled(!is_busy, apply_btn).clicked()
                        && let Some(payload) = self.token_ui.decoded_payload.clone()
                    {
                        self.worker.send(WorkerRequest::ApplySetupToken {
                            payload: Box::new(payload),
                            mode: self.token_ui.apply_mode,
                        });
                    }
                }
            });
        });

        if let Some((lvl, msg)) = toast_msg {
            self.push_toast(lvl, msg);
        }
    }
}
