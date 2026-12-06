use eframe::egui::{self, Color32, RichText};
use meosave_manager_core::Language;

use crate::i18n::T;
use crate::theme::{self, ACCENT, INFO, SUCCESS, TEXT_MUTED, TEXT_PRIMARY};

pub fn render_guides(
    ui: &mut egui::Ui,
    lang: Language,
    developer_mode: bool,
    on_copied: &mut Option<String>,
    on_enable_dev_mode: &mut bool,
) {
    let t = T(lang);

    egui::ScrollArea::vertical().show(ui, |ui| {
        if !developer_mode {
            render_simple_guides(ui, t, on_enable_dev_mode);
            return;
        }
        render_developer_guides(ui, t, on_copied);
    });
}

fn render_simple_guides(ui: &mut egui::Ui, t: T, on_enable_dev_mode: &mut bool) {
    simple_step_card(
        ui,
        "1",
        t.pick("Thêm game muốn bảo vệ", "Add your game"),
        t.pick(
            "Bấm '+ Thêm Game' ở góc trên, chọn thư mục (hoặc file) chứa save game rồi bấm Backup.",
            "Click '+ Add Game' at the top, pick your save folder (or file), and click Backup.",
        ),
    );
    ui.add_space(10.0);

    simple_step_card(
        ui,
        "2",
        t.pick("Lưu lên mây miễn phí với GitHub", "Back up to the cloud with GitHub"),
        t.pick(
            "Vào mục Cloud Vault > bấm 'Đăng nhập bằng GitHub' > nhập mã 8 ký tự trên web là xong. App sẽ tự tạo kho lưu riêng cho bạn.",
            "Open Cloud Vault > click 'Sign in with GitHub' > enter the 8-character code on the web. Your private vault is created automatically.",
        ),
    );
    ui.add_space(10.0);

    simple_step_card(
        ui,
        "3",
        t.pick("Chuyển sang máy mới hoặc khôi phục", "Restore on a new PC"),
        t.pick(
            "Đăng nhập lại GitHub > bấm 'Tải game từ máy cũ' > chọn từng game để gán đường dẫn mới rồi bấm Khôi phục.",
            "Sign in to GitHub > click 'Load Games from Cloud' > link each game's save path and click Restore.",
        ),
    );
    ui.add_space(10.0);

    simple_step_card(
        ui,
        "4",
        t.pick("Bật sao lưu tự động", "Turn on automatic backups"),
        t.pick(
            "Vào mục Lịch trình > chọn chu kỳ (2h, 6h...) > bấm Bật. Sau đó bạn có thể đóng app thoải mái.",
            "Open Schedule > pick an interval (2h, 6h...) > click Enable. You can safely close the app afterward.",
        ),
    );

    ui.add_space(14.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(t.pick(
                "Cần hướng dẫn kỹ thuật (Cloudflare R2, Backblaze B2, Koofr, đường dẫn Proton)?",
                "Need technical setup guides (R2, B2, Koofr, Proton paths)?",
            ))
            .small()
            .color(TEXT_MUTED),
        );
        if ui
            .small_button(t.pick("Bật Chế độ Nâng cao", "Enable Developer Mode"))
            .clicked()
        {
            *on_enable_dev_mode = true;
        }
    });
}

fn simple_step_card(ui: &mut egui::Ui, number: &str, title: &str, desc: &str) {
    theme::card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            egui::Frame::new()
                .fill(ACCENT)
                .corner_radius(egui::CornerRadius::same(14))
                .inner_margin(egui::Margin::symmetric(10, 4))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(number)
                            .size(14.0)
                            .strong()
                            .color(Color32::WHITE),
                    );
                });
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(title).size(15.5).strong().color(TEXT_PRIMARY));
                ui.add_space(2.0);
                ui.label(RichText::new(desc).color(TEXT_MUTED));
            });
        });
    });
}

fn render_developer_guides(ui: &mut egui::Ui, t: T, on_copied: &mut Option<String>) {
    theme::card_frame().show(ui, |ui| {
        egui::CollapsingHeader::new(
            RichText::new(t.pick(
                "1. Đường dẫn Save Steam / Proton & Quick Start",
                "1. Steam / Proton Save Paths & Quick Start",
            ))
            .size(16.0)
            .strong()
            .color(TEXT_PRIMARY),
        )
        .default_open(true)
        .show(ui, |ui| {
            ui.add_space(4.0);
            ui.label(t.pick(
                "• BLAKE3 deduplication tự bỏ qua khi file save không đổi; Safe Restore tự chụp bản cũ vào safety-snapshots/.",
                "• BLAKE3 deduplication skips unchanged saves; Safe Restore snapshots existing saves to safety-snapshots/.",
            ));
            ui.add_space(6.0);
            ui.label(
                RichText::new(t.pick(
                    "Vị trí save game Steam/Proton phổ biến trên Linux:",
                    "Common Steam / Proton save folder on Linux:",
                ))
                .strong()
                .color(INFO),
            );
            let proton_path = "~/.local/share/Steam/steamapps/compatdata/<STEAM_APPID>/pfx/drive_c/users/steamuser/";
            copyable_code_row(ui, proton_path, t.btn_copy(), on_copied);
        });
    });

    ui.add_space(10.0);

    theme::card_frame().show(ui, |ui| {
        egui::CollapsingHeader::new(
            RichText::new(t.pick(
                "2. Cấu hình các dịch vụ Cloud nâng cao (R2 / B2 / Koofr / GitHub PAT)",
                "2. Advanced Cloud Providers (R2 / B2 / Koofr / GitHub PAT)",
            ))
            .size(16.0)
            .strong()
            .color(TEXT_PRIMARY),
        )
        .default_open(true)
        .show(ui, |ui| {
            ui.add_space(6.0);

            egui::CollapsingHeader::new(
                RichText::new("GitHub OAuth Device Flow (OAuth Client ID)")
                    .strong()
                    .color(SUCCESS),
            )
            .default_open(true)
            .show(ui, |ui| {
                ui.label(t.pick(
                    "1. Vào GitHub Settings > Developer settings > OAuth Apps > New OAuth App.",
                    "1. Open GitHub Settings > Developer settings > OAuth Apps > New OAuth App.",
                ));
                ui.label(t.pick(
                    "2. Tick bật 'Enable Device Flow' > copy Client ID dán vào Cài đặt (Developer Mode) hoặc biến MEOSAVE_GITHUB_CLIENT_ID.",
                    "2. Enable 'Device Flow' > paste the Client ID into Settings (Developer Mode) or MEOSAVE_GITHUB_CLIENT_ID.",
                ));
            });

            ui.add_space(4.0);

            egui::CollapsingHeader::new(
                RichText::new("Cloudflare R2 (Free 10GB, Free Egress)")
                    .strong()
                    .color(SUCCESS),
            )
            .default_open(false)
            .show(ui, |ui| {
                ui.label(t.pick(
                    "Tạo R2 Bucket > Manage R2 API Tokens (Object Read & Write) > Region = auto:",
                    "Create an R2 Bucket > Manage R2 API Tokens (Object Read & Write) > Region = auto:",
                ));
                copyable_code_row(
                    ui,
                    "https://<ACCOUNT_ID>.r2.cloudflarestorage.com",
                    t.btn_copy(),
                    on_copied,
                );
            });

            ui.add_space(4.0);

            egui::CollapsingHeader::new(
                RichText::new("Backblaze B2 (Free 10GB)")
                    .strong()
                    .color(SUCCESS),
            )
            .default_open(false)
            .show(ui, |ui| {
                ui.label(t.pick(
                    "Tạo Private Bucket > tạo Application Key (Read & Write) > dùng S3 Endpoint của bucket:",
                    "Create a Private Bucket > create an Application Key (Read & Write) > use the bucket S3 Endpoint:",
                ));
                copyable_code_row(
                    ui,
                    "https://s3.us-west-004.backblazeb2.com",
                    t.btn_copy(),
                    on_copied,
                );
            });

            ui.add_space(4.0);

            egui::CollapsingHeader::new(
                RichText::new("Koofr WebDAV (Free 10GB)")
                    .strong()
                    .color(SUCCESS),
            )
            .default_open(false)
            .show(ui, |ui| {
                ui.label(t.pick(
                    "Vào Koofr > Preferences > Password > tạo App Password rồi dùng URL:",
                    "In Koofr > Preferences > Password > generate an App Password and use URL:",
                ));
                copyable_code_row(
                    ui,
                    "https://app.koofr.net/dav/Koofr",
                    t.btn_copy(),
                    on_copied,
                );
            });
        });
    });

    ui.add_space(10.0);

    theme::card_frame().show(ui, |ui| {
        egui::CollapsingHeader::new(
            RichText::new(t.pick(
                "3. Lịch tự động 0MB RAM (systemd --user)",
                "3. 0MB RAM Schedule (systemd --user)",
            ))
            .size(16.0)
            .strong()
            .color(TEXT_PRIMARY),
        )
        .default_open(false)
        .show(ui, |ui| {
            ui.label(t.pick(
                "Tạo meosave-manager.service & meosave-manager.timer trong ~/.config/systemd/user/ (OnBootSec=10min, Persistent=true). Khi chạy từ AppImage sẽ tự ghi ExecStart trỏ tới $APPIMAGE.",
                "Creates meosave-manager.service & meosave-manager.timer in ~/.config/systemd/user/ (OnBootSec=10min, Persistent=true), automatically targeting $APPIMAGE when launched as an AppImage.",
            ));
        });
    });
}

fn copyable_code_row(
    ui: &mut egui::Ui,
    text: &str,
    copy_label: &str,
    on_copied: &mut Option<String>,
) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        egui::Frame::new()
            .fill(Color32::from_rgb(16, 16, 20))
            .stroke(egui::Stroke::new(1.0, theme::BORDER_SUBTLE))
            .corner_radius(egui::CornerRadius::same(6))
            .inner_margin(egui::Margin::symmetric(10, 5))
            .show(ui, |ui| {
                ui.label(RichText::new(text).monospace().small().color(INFO));
            });
        if ui.small_button(copy_label).clicked() {
            ui.ctx().copy_text(text.to_string());
            *on_copied = Some(text.to_string());
        }
    });
}
