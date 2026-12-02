use eframe::egui::{self, Color32, RichText};
use save_manager_core::Language;

use crate::i18n::T;
use crate::theme::{self, INFO, SUCCESS, TEXT_MUTED, TEXT_PRIMARY};

/// Render the bilingual In-App Guides view so users don't need to leave the app to configure cloud or migration.
pub fn render_guides(ui: &mut egui::Ui, lang: Language, on_copied: &mut Option<String>) {
    let t = T(lang);

    egui::ScrollArea::vertical().show(ui, |ui| {
        theme::card_frame().show(ui, |ui| {
            egui::CollapsingHeader::new(
                RichText::new(t.pick(
                    "1. Bắt đầu nhanh (Quick Start & Đường dẫn Proton/Steam)",
                    "1. Quick Start & Linux / Proton Save Paths",
                ))
                .size(16.0)
                .strong()
                .color(TEXT_PRIMARY),
            )
            .default_open(true)
            .show(ui, |ui| {
                ui.add_space(4.0);
                ui.label(t.pick(
                    "• Bấm '+ Thêm Game' ở thanh trên cùng, gõ tên game để nhận gợi ý tự động từ Steam và tải sẵn ảnh bìa 16:9.",
                    "• Click '+ Add Game' in the top bar, type the game name for automatic Steam suggestions and 16:9 cover art.",
                ));
                ui.label(t.pick(
                    "• Chọn File lẻ hoặc cả Thư mục save. Mặc định bỏ qua các file rác (*.log, *.tmp) và giữ 5 bản gần nhất.",
                    "• Pick either a single save file or an entire folder. Junk files (*.log, *.tmp) are ignored by default.",
                ));
                ui.label(t.pick(
                    "• Trước khi nén, app tính hash BLAKE3: nếu save không thay đổi thì tự bỏ qua (cực nhanh, tiết kiệm băng thông).",
                    "• Before archiving, BLAKE3 deduplication skips unchanged saves automatically.",
                ));
                ui.label(t.pick(
                    "• Safe Restore: Mỗi lần khôi phục, bản save hiện tại luôn được chụp lại vào safety-snapshots/ phòng khôi phục nhầm.",
                    "• Safe Restore: Before overwriting, your current save is automatically snapshotted to safety-snapshots/.",
                ));

                ui.add_space(8.0);
                ui.label(
                    RichText::new(t.pick(
                        "Gợi ý vị trí file save game Steam/Proton trên Linux:",
                        "Common Steam / Proton save folder location on Linux:",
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
                    "2. Hướng dẫn cấu hình Cloud Miễn phí từng bước",
                    "2. Free Cloud Storage Setup (Step-by-Step)",
                ))
                .size(16.0)
                .strong()
                .color(TEXT_PRIMARY),
            )
            .default_open(true)
            .show(ui, |ui| {
                ui.add_space(6.0);

                egui::CollapsingHeader::new(
                    RichText::new("Cloudflare R2 (Free 10GB, Free Egress)")
                        .strong()
                        .color(SUCCESS),
                )
                .default_open(false)
                .show(ui, |ui| {
                    ui.label(t.pick(
                        "1. Vào Cloudflare Dashboard → R2 Object Storage → Create Bucket (VD: my-game-saves).",
                        "1. Open Cloudflare Dashboard → R2 Object Storage → Create Bucket (e.g. my-game-saves).",
                    ));
                    ui.label(t.pick(
                        "2. Vào Manage R2 API Tokens → Create API Token với quyền 'Object Read & Write' cho bucket vừa tạo.",
                        "2. Go to Manage R2 API Tokens → Create API Token with 'Object Read & Write' scoped to that bucket.",
                    ));
                    ui.label(t.pick(
                        "3. Lấy Account ID, điền Endpoint mẫu bên dưới và Region = auto trong tab Cloud Vault → Test Connection.",
                        "3. Copy your Account ID, enter the Endpoint below with Region = auto in Cloud Vault → Test Connection.",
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
                        "1. Đăng nhập Backblaze B2 → Buckets → Create a Bucket (chế độ Private).",
                        "1. Log in to Backblaze B2 → Buckets → Create a Bucket (Private).",
                    ));
                    ui.label(t.pick(
                        "2. Vào Application Keys → Add a New Application Key (Read and Write, giới hạn cho bucket đó).",
                        "2. Go to Application Keys → Add a New Application Key (Read and Write, restricted to that bucket).",
                    ));
                    ui.label(t.pick(
                        "3. Copy Endpoint của bucket (thêm https:// phía trước), keyID (Access Key) và applicationKey (Secret Key).",
                        "3. Copy the bucket's S3 Endpoint (prepend https://), keyID (Access Key), and applicationKey (Secret Key).",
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
                    RichText::new(t.pick(
                        "Koofr WebDAV (Free 10GB — Không cần thẻ tín dụng)",
                        "Koofr WebDAV (Free 10GB — No Credit Card Required)",
                    ))
                    .strong()
                    .color(SUCCESS),
                )
                .default_open(true)
                .show(ui, |ui| {
                    ui.label(t.pick(
                        "1. Đăng ký tài khoản miễn phí tại koofr.eu.",
                        "1. Create a free account at koofr.eu.",
                    ));
                    ui.label(t.pick(
                        "2. Vào Menu (góc phải) → Preferences → Password → App passwords → tạo mật khẩu ứng dụng mới.",
                        "2. Open Menu → Preferences → Password → App passwords → generate a dedicated App Password.",
                    ));
                    ui.label(t.pick(
                        "3. Trong tab Cloud Vault chọn 'Koofr / WebDAV', điền email đăng nhập, App Password và URL bên dưới:",
                        "3. In Cloud Vault choose 'Koofr / WebDAV', enter your email, App Password, and the WebDAV URL below:",
                    ));
                    copyable_code_row(
                        ui,
                        "https://app.koofr.net/dav/Koofr",
                        t.btn_copy(),
                        on_copied,
                    );
                });

                ui.add_space(4.0);

                egui::CollapsingHeader::new(
                    RichText::new(t.pick(
                        "GitHub Private Repo (Free — Không cần thẻ tín dụng)",
                        "GitHub Private Repo (Free — No Credit Card Required)",
                    ))
                    .strong()
                    .color(SUCCESS),
                )
                .default_open(false)
                .show(ui, |ui| {
                    ui.label(t.pick(
                        "1. Tạo 1 Private Repository mới (VD: game-saves), tick 'Add a README file' để có sẵn nhánh main.",
                        "1. Create a new Private Repository (e.g. game-saves) and check 'Add a README file' to initialize main.",
                    ));
                    ui.label(t.pick(
                        "2. Vào Settings → Developer settings → Fine-grained personal access tokens → Generate new token.",
                        "2. Go to Settings → Developer settings → Fine-grained personal access tokens → Generate new token.",
                    ));
                    ui.label(t.pick(
                        "3. Chỉ chọn repo vừa tạo và cấp quyền Repository permissions → Contents: Read and write.",
                        "3. Scope it only to that repository and grant Repository permissions → Contents: Read and write.",
                    ));
                    ui.label(
                        RichText::new(t.pick(
                            "Lưu ý: Hỗ trợ tải file save lớn tới 100MB nhờ header Accept: application/vnd.github.raw.",
                            "Note: Supports save archives up to 100MB via Accept: application/vnd.github.raw.",
                        ))
                        .small()
                        .color(TEXT_MUTED),
                    );
                });
            });
        });

        ui.add_space(10.0);

        theme::card_frame().show(ui, |ui| {
            egui::CollapsingHeader::new(
                RichText::new(t.pick(
                    "3. Hướng dẫn chuyển sang máy Linux mới (Migration)",
                    "3. Moving to a New Linux Machine (Migration)",
                ))
                .size(16.0)
                .strong()
                .color(TEXT_PRIMARY),
            )
            .default_open(false)
            .show(ui, |ui| {
                ui.add_space(4.0);
                ui.label(t.pick(
                    "Bước 1: Mở tab Cloud Vault, chọn đúng Provider và nhập API Key / Token (cùng mật khẩu mã hóa nếu có).",
                    "Step 1: Open Cloud Vault, select your provider and enter your API Key / Token (plus encryption passphrase if enabled).",
                ));
                ui.label(t.pick(
                    "Bước 2: Bấm 'Quét Vault trên Cloud' → chọn Vault cũ của bạn → bấm 'Pull Vault'.",
                    "Step 2: Click 'Discover Vaults' → select your existing vault → click 'Pull Vault'.",
                ));
                ui.label(t.pick(
                    "Bước 3: Quay lại Thư viện — toàn bộ game sẽ hiện ở trạng thái 'Chưa liên kết' (vàng) và tự tải lại ảnh bìa Steam.",
                    "Step 3: Return to Library — all games appear as 'Unlinked' (amber) and Steam covers auto-download.",
                ));
                ui.label(t.pick(
                    "Bước 4: Bấm vào từng game → chọn 'Gán đường dẫn' tới thư mục save mới → bấm 'Safe Restore'.",
                    "Step 4: Click each game → click 'Link Path' to bind the new local save path → click 'Safe Restore'.",
                ));
            });
        });

        ui.add_space(10.0);

        theme::card_frame().show(ui, |ui| {
            egui::CollapsingHeader::new(
                RichText::new(t.pick(
                    "4. Lịch tự động 0MB RAM hoạt động thế nào? (systemd --user)",
                    "4. How the 0MB RAM Schedule Works (systemd --user)",
                ))
                .size(16.0)
                .strong()
                .color(TEXT_PRIMARY),
            )
            .default_open(false)
            .show(ui, |ui| {
                ui.add_space(4.0);
                ui.label(t.pick(
                    "• Thay vì chạy ngầm chiếm RAM như Electron, Save Manager tạo 2 file unit tại ~/.config/systemd/user/:",
                    "• Instead of keeping a resident background daemon in RAM, Save Manager writes 2 user units in ~/.config/systemd/user/:",
                ));
                ui.label(
                    RichText::new("  save-manager.service  &  save-manager.timer")
                        .monospace()
                        .color(INFO),
                );
                ui.label(t.pick(
                    "• Timer có sẵn OnBootSec=10min và Persistent=true: nếu lúc hẹn máy đang tắt, lần bật máy tiếp theo sẽ tự chạy bù.",
                    "• Includes OnBootSec=10min and Persistent=true: missed runs while powered off catch up automatically on next boot.",
                ));
                ui.label(t.pick(
                    "• Khi bật lịch ngay từ file AppImage, ExecStart tự động trỏ tới đường dẫn thật của AppImage (<path>.AppImage cli backup --all --sync).",
                    "• When enabled from an AppImage, ExecStart automatically points to the persistent $APPIMAGE path (<path>.AppImage cli backup --all --sync).",
                ));
            });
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
