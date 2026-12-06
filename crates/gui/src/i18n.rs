use meosave_manager_core::Language;

/// Lightweight bilingual string lookup (Vietnamese & English).
/// Switching `Language` takes effect immediately on the next frame.
#[derive(Debug, Clone, Copy)]
pub struct T(pub Language);

impl T {
    #[inline]
    pub fn pick<'a>(self, vi: &'a str, en: &'a str) -> &'a str {
        match self.0 {
            Language::Vi => vi,
            Language::En => en,
        }
    }

    pub fn nav_library(self) -> &'static str {
        self.pick("Thư viện", "Library")
    }
    pub fn nav_cloud_vault(self) -> &'static str {
        self.pick("Cloud Vault", "Cloud Vault")
    }
    pub fn nav_schedule(self) -> &'static str {
        self.pick("Lịch trình", "Schedule")
    }
    pub fn nav_guides(self) -> &'static str {
        self.pick("Hướng dẫn", "Guides")
    }
    pub fn nav_settings(self) -> &'static str {
        self.pick("Cài đặt", "Settings")
    }
    pub fn sidebar_my_games(self) -> &'static str {
        self.pick("GAME CỦA TÔI", "MY GAMES")
    }
    pub fn sidebar_filter_hint(self) -> &'static str {
        self.pick("Lọc game...", "Filter games...")
    }

    pub fn search_games_hint(self) -> &'static str {
        self.pick("Tìm kiếm game...", "Search games...")
    }
    pub fn btn_add_game(self) -> &'static str {
        self.pick("+ Thêm Game", "+ Add Game")
    }
    pub fn btn_backup_sync_all(self) -> &'static str {
        self.pick("Backup & Sync Tất cả", "Backup & Sync All")
    }
    pub fn btn_refresh(self) -> &'static str {
        self.pick("Làm mới", "Refresh")
    }
    pub fn btn_backup_now(self) -> &'static str {
        self.pick("Backup ngay", "Backup Now")
    }
    pub fn btn_sync_cloud(self) -> &'static str {
        self.pick("Đồng bộ Cloud", "Sync Cloud")
    }
    pub fn btn_back_to_library(self) -> &'static str {
        self.pick("Quay lại Thư viện", "Back to Library")
    }
    pub fn btn_open_folder(self) -> &'static str {
        self.pick("Mở thư mục", "Open Folder")
    }
    pub fn btn_restore_short(self) -> &'static str {
        self.pick("Restore", "Restore")
    }
    pub fn btn_link_path(self) -> &'static str {
        self.pick("Gán đường dẫn", "Link Path")
    }
    pub fn btn_change_path(self) -> &'static str {
        self.pick("Đổi đường dẫn (Link Path)", "Change Path (Link Path)")
    }
    pub fn btn_cancel(self) -> &'static str {
        self.pick("Hủy", "Cancel")
    }
    pub fn btn_save(self) -> &'static str {
        self.pick("Lưu thay đổi", "Save Changes")
    }
    pub fn btn_copy(self) -> &'static str {
        self.pick("Sao chép", "Copy")
    }

    pub fn badge_synced(self) -> &'static str {
        self.pick("Đã đồng bộ", "Synced")
    }
    pub fn badge_local_only(self) -> &'static str {
        self.pick("Chỉ ở máy", "Local Only")
    }
    pub fn badge_unlinked(self) -> &'static str {
        self.pick("Chưa liên kết", "Unlinked")
    }
    pub fn type_folder(self) -> &'static str {
        self.pick("Thư mục", "Folder")
    }
    pub fn type_file(self) -> &'static str {
        self.pick("File lẻ", "File")
    }

    pub fn view_grid(self) -> &'static str {
        self.pick("Lưới", "Grid")
    }
    pub fn view_list(self) -> &'static str {
        self.pick("Danh sách", "List")
    }
    pub fn empty_library_title(self) -> &'static str {
        self.pick("Chưa có game nào trong thư viện", "Your library is empty")
    }
    pub fn empty_library_desc(self) -> &'static str {
        self.pick(
            "Thêm thư mục/file save game trên máy, hoặc mở Cloud Vault để kéo danh sách game từ máy cũ về.",
            "Add a local game save folder/file, or open Cloud Vault to pull your library onto a new machine.",
        )
    }
    pub fn open_cloud_vault(self) -> &'static str {
        self.pick("Mở Cloud Vault", "Open Cloud Vault")
    }
    pub fn never(self) -> &'static str {
        self.pick("Chưa backup", "Never")
    }
    pub fn unlinked_path_hint(self) -> &'static str {
        self.pick(
            "<Chưa liên kết — bấm Gán đường dẫn>",
            "<Unlinked — click Link Path>",
        )
    }

    pub fn modal_add_game_title(self) -> &'static str {
        self.pick("Thêm Game mới", "Add New Game")
    }
    pub fn label_game_name(self) -> &'static str {
        self.pick("Tên Game", "Game Name")
    }
    pub fn hint_steam_search(self) -> &'static str {
        self.pick(
            "Gõ tên game để gợi ý từ Steam...",
            "Type game name for Steam autocomplete...",
        )
    }
    pub fn steam_suggestions(self) -> &'static str {
        self.pick("Gợi ý từ Steam:", "Steam suggestions:")
    }
    pub fn label_save_path(self) -> &'static str {
        self.pick("Đường dẫn Save", "Save Path")
    }
    pub fn btn_pick_folder(self) -> &'static str {
        self.pick("Chọn Thư mục", "Pick Folder")
    }
    pub fn btn_pick_file(self) -> &'static str {
        self.pick("Chọn File", "Pick File")
    }
    pub fn label_max_backups(self) -> &'static str {
        self.pick("Số bản lưu tối đa", "Max Backups")
    }
    pub fn label_ignore_patterns(self) -> &'static str {
        self.pick("Bỏ qua (Ignore)", "Ignore Patterns")
    }
    pub fn label_cover_image(self) -> &'static str {
        self.pick("Ảnh bìa", "Cover Image")
    }
    pub fn btn_browse_image(self) -> &'static str {
        self.pick("Chọn ảnh từ máy", "Browse Image")
    }
    pub fn btn_refetch_steam_cover(self) -> &'static str {
        self.pick("Tải lại từ Steam", "Fetch from Steam")
    }

    pub fn subtab_backups(self) -> &'static str {
        self.pick("Lịch sử Backup", "Backups")
    }
    pub fn subtab_game_settings(self) -> &'static str {
        self.pick("Cài đặt Game", "Game Settings")
    }
    pub fn detail_local_path(self) -> &'static str {
        self.pick("Đường dẫn cục bộ", "Local Save Path")
    }
    pub fn detail_safe_restore_note(self) -> &'static str {
        self.pick(
            "An toàn: App tự động lưu lại bản hiện tại trước khi khôi phục.",
            "Safe Restore: Your current save is backed up automatically before restoring.",
        )
    }
    pub fn detail_no_backups(self) -> &'static str {
        self.pick(
            "Chưa có bản backup nào trên máy hoặc trên Cloud Vault.",
            "No backup versions available locally or in cloud vault yet.",
        )
    }
    pub fn detail_loading_versions(self) -> &'static str {
        self.pick(
            "Đang tải danh sách phiên bản...",
            "Loading backup versions...",
        )
    }
    pub fn detail_passphrase_override(self) -> &'static str {
        self.pick(
            "Mật khẩu giải mã (tùy chọn):",
            "Decryption passphrase (optional):",
        )
    }
    pub fn confirm_restore_title(self) -> &'static str {
        self.pick("Xác nhận Safe Restore", "Confirm Safe Restore")
    }
    pub fn btn_confirm_restore(self) -> &'static str {
        self.pick("Khôi phục ngay", "Restore Now")
    }
    pub fn danger_zone_title(self) -> &'static str {
        self.pick("Vùng nguy hiểm (Danger Zone)", "Danger Zone")
    }
    pub fn danger_zone_desc(self) -> &'static str {
        self.pick(
            "Xóa game này khỏi thư viện quản lý. Bạn có thể chọn giữ lại hoặc xóa sạch file backup trên ổ đĩa.",
            "Remove this game from your library. You can choose whether to keep or delete local backup archives.",
        )
    }
    pub fn btn_remove_game_from_list(self) -> &'static str {
        self.pick("Xóa Game khỏi danh sách", "Remove Game from Library")
    }

    pub fn modal_delete_title(self) -> &'static str {
        self.pick("Xóa Game khỏi thư viện", "Delete Tracked Game")
    }
    pub fn modal_delete_confirm_check(self) -> &'static str {
        self.pick(
            "Xóa luôn các file backup local trên ổ đĩa",
            "Also delete local backup archives on disk",
        )
    }
    pub fn btn_confirm_delete(self) -> &'static str {
        self.pick("Xác nhận Xóa", "Confirm Delete")
    }

    pub fn vault_config_title(self) -> &'static str {
        self.pick("Cấu hình Cloud Vault", "Cloud Vault Configuration")
    }
    pub fn vault_config_desc(self) -> &'static str {
        self.pick(
            "Thông tin đăng nhập được lưu tại ~/.config/meosave-manager/config.json với quyền 0600. Dùng thuần rustls (Zero OpenSSL).",
            "Credentials are stored in ~/.config/meosave-manager/config.json with strict 0600 permissions. Pure rustls (Zero OpenSSL).",
        )
    }
    pub fn vault_provider(self) -> &'static str {
        self.pick("Nhà cung cấp Cloud", "Cloud Provider")
    }
    pub fn vault_name(self) -> &'static str {
        self.pick("Tên Vault", "Vault Name")
    }
    pub fn vault_encryption_label(self) -> &'static str {
        self.pick("Mã hóa phía máy khách", "Client-Side Encryption")
    }
    pub fn vault_encryption_check(self) -> &'static str {
        self.pick(
            "Mã hóa trước khi upload bằng AES-256-GCM + Argon2id",
            "Encrypt uploads with AES-256-GCM + Argon2id",
        )
    }
    pub fn vault_passphrase(self) -> &'static str {
        self.pick("Mật khẩu mã hóa", "Encryption Passphrase")
    }
    pub fn vault_show_secrets(self) -> &'static str {
        self.pick("Hiện mật khẩu / API keys", "Show secrets / passwords")
    }
    pub fn btn_save_config(self) -> &'static str {
        self.pick("Lưu cấu hình", "Save Configuration")
    }
    pub fn btn_test_connection(self) -> &'static str {
        self.pick("Kiểm tra kết nối", "Test Connection")
    }
    pub fn btn_push_now(self) -> &'static str {
        self.pick("Đẩy backup lên Cloud", "Push Local Backups")
    }
    pub fn vault_migration_title(self) -> &'static str {
        self.pick(
            "Đổi máy mới — Quét & Kéo Vault từ Cloud",
            "New Machine Restore — Discover & Pull Vault",
        )
    }
    pub fn vault_migration_desc(self) -> &'static str {
        self.pick(
            "Khi sang máy Linux mới: nhập API Key/Token ở trên, bấm Quét Vault để tìm Vault cũ, rồi bấm Kéo Vault để nạp toàn bộ game về ở trạng thái Chưa liên kết.",
            "Moving to a new Linux machine? Enter credentials above, discover existing vaults, and pull a vault to import all games as Unlinked.",
        )
    }
    pub fn btn_discover_vault(self) -> &'static str {
        self.pick("Quét Vault trên Cloud", "Discover Vaults")
    }
    pub fn gh_simple_title(self) -> &'static str {
        self.pick(
            "Đồng bộ đám mây (GitHub Miễn phí)",
            "Cloud Sync (Free GitHub)",
        )
    }
    pub fn gh_simple_desc(self) -> &'static str {
        self.pick(
            "Đăng nhập tài khoản GitHub để lưu trữ save game miễn phí (~1 GB) và đồng bộ giữa nhiều máy.",
            "Sign in with GitHub for free private cloud storage (~1 GB) and multi-device sync.",
        )
    }
    pub fn btn_login_github(self) -> &'static str {
        self.pick("Đăng nhập bằng GitHub", "Sign in with GitHub")
    }
    pub fn gh_enter_code_hint(self) -> &'static str {
        self.pick(
            "Nhập mã bên dưới vào trang GitHub vừa mở rồi bấm Authorize:",
            "Enter the code below on the GitHub page and click Authorize:",
        )
    }
    pub fn btn_open_github_page(self) -> &'static str {
        self.pick("Mở trang xác nhận GitHub", "Open GitHub Verification")
    }
    pub fn btn_copy_code(self) -> &'static str {
        self.pick("Sao chép mã", "Copy Code")
    }
    pub fn btn_load_from_cloud(self) -> &'static str {
        self.pick("Tải game từ máy cũ", "Load Games from Cloud")
    }
    pub fn btn_disconnect_cloud(self) -> &'static str {
        self.pick("Ngắt kết nối", "Disconnect")
    }
    pub fn dev_mode_hint_cloud(self) -> &'static str {
        self.pick(
            "Muốn dùng Cloudflare R2, Backblaze B2, Koofr hoặc nhập API Key thủ công? Bật Chế độ Nâng cao trong Cài đặt.",
            "Need Cloudflare R2, Backblaze B2, Koofr, or manual tokens? Enable Developer Mode in Settings.",
        )
    }
    pub fn settings_dev_mode_label(self) -> &'static str {
        self.pick(
            "Chế độ Nâng cao (Developer Mode)",
            "Developer Mode (Advanced)",
        )
    }
    pub fn settings_dev_mode_desc(self) -> &'static str {
        self.pick(
            "Hiện cấu hình R2/B2/WebDAV, chi tiết kỹ thuật, RAM/Disk Metrics và Ignore patterns.",
            "Show R2/B2/WebDAV config, technical guides, RAM/Disk metrics, and ignore patterns.",
        )
    }
    pub fn settings_gh_client_id(self) -> &'static str {
        self.pick("GitHub OAuth Client ID", "GitHub OAuth Client ID")
    }
    pub fn schedule_simple_desc(self) -> &'static str {
        self.pick(
            "Tự động sao lưu định kỳ theo lịch đã chọn, không tốn RAM khi đóng ứng dụng.",
            "Automatically backs up on schedule with zero background RAM when closed.",
        )
    }

    pub fn token_section_title(self) -> &'static str {
        self.pick(
            "Portable Setup Token — Xuất / Nhập cấu hình nhanh",
            "Portable Setup Token — Quick Config Export / Import",
        )
    }
    pub fn token_section_desc(self) -> &'static str {
        self.pick(
            "Tạo 1 chuỗi token gọn (SMCFG1) chứa Cloud Vault, cài đặt và danh sách game (unlinked) để chuyển sang máy mới offline trong 5 giây.",
            "Generate a compact portable token (SMCFG1) containing Cloud Vault, settings, and optional game list (unlinked) for 5-second offline setup on a new machine.",
        )
    }
    pub fn token_export_title(self) -> &'static str {
        self.pick("Xuất Setup Token", "Export Setup Token")
    }
    pub fn token_import_title(self) -> &'static str {
        self.pick(
            "Nhập Setup Token (Máy mới)",
            "Import Setup Token (New Machine)",
        )
    }
    pub fn token_opt_vault(self) -> &'static str {
        self.pick("Cloud Vault & Credentials", "Cloud Vault & Credentials")
    }
    pub fn token_opt_vault_pass(self) -> &'static str {
        self.pick(
            "Mật khẩu giải mã Vault (Vault Passphrase)",
            "Vault Encryption Passphrase",
        )
    }
    pub fn token_opt_settings(self) -> &'static str {
        self.pick("Cài đặt ứng dụng (App Settings)", "App Settings")
    }
    pub fn token_opt_games(self) -> &'static str {
        self.pick(
            "Danh sách Game (metadata, trạng thái unlinked)",
            "Game List Metadata (unlinked)",
        )
    }
    pub fn token_encrypt_check(self) -> &'static str {
        self.pick(
            "Mã hóa Token bằng Master Passphrase (Khuyên dùng)",
            "Encrypt Token with Master Passphrase (Recommended)",
        )
    }
    pub fn token_unencrypted_warn(self) -> &'static str {
        self.pick(
            "Cảnh báo: Token không mã hóa có thể đọc ngược API Key/Token. Chỉ lưu vào Password Manager an toàn (Bitwarden/KeePassXC).",
            "Warning: Unencrypted tokens expose API keys to anyone who sees the string. Store only in a secure Password Manager.",
        )
    }
    pub fn token_master_pass(self) -> &'static str {
        self.pick("Master Passphrase", "Master Passphrase")
    }
    pub fn btn_generate_token(self) -> &'static str {
        self.pick("Tạo Token", "Generate Token")
    }
    pub fn btn_copy_token(self) -> &'static str {
        self.pick("Sao chép Token", "Copy Token")
    }
    pub fn btn_preview_token(self) -> &'static str {
        self.pick("Giải mã & Xem trước", "Decode & Preview")
    }
    pub fn btn_apply_token(self) -> &'static str {
        self.pick("Áp dụng cấu hình", "Apply Configuration")
    }
    pub fn token_mode_merge(self) -> &'static str {
        self.pick(
            "Gộp (Merge — giữ game hiện có)",
            "Merge (keep existing linked games)",
        )
    }
    pub fn token_mode_overwrite(self) -> &'static str {
        self.pick("Ghi đè (Overwrite)", "Overwrite")
    }

    pub fn schedule_title(self) -> &'static str {
        self.pick(
            "Lịch Backup tự động (0MB RAM — systemd --user)",
            "Automatic Scheduled Backups (0MB RAM — systemd --user)",
        )
    }
    pub fn schedule_desc(self) -> &'static str {
        self.pick(
            "Sử dụng systemd user timer gốc của Linux (~/.config/systemd/user/) nên không tốn RAM khi đóng app. Hoạt động tốt trên cả AppImage lẫn Bazzite/SteamOS/Arch/Fedora/Ubuntu.",
            "Uses native Linux systemd user timers (~/.config/systemd/user/) consuming zero RAM when closed. Works seamlessly with AppImage, Bazzite, SteamOS, Arch, Fedora, and Ubuntu.",
        )
    }
    pub fn schedule_status_label(self) -> &'static str {
        self.pick("Trạng thái Timer:", "Timer Status:")
    }
    pub fn schedule_interval_label(self) -> &'static str {
        self.pick("Chu kỳ tự động backup (giờ):", "Backup Interval (hours):")
    }
    pub fn schedule_custom(self) -> &'static str {
        self.pick("Tùy chỉnh:", "Custom:")
    }
    pub fn btn_disable_timer(self) -> &'static str {
        self.pick("Tắt lịch tự động", "Disable Timer")
    }

    pub fn settings_title(self) -> &'static str {
        self.pick("Cài đặt ứng dụng", "Application Settings")
    }
    pub fn settings_language(self) -> &'static str {
        self.pick("Ngôn ngữ giao diện", "Interface Language")
    }
    pub fn settings_view_mode(self) -> &'static str {
        self.pick("Chế độ hiển thị mặc định", "Default Library View")
    }
    pub fn settings_default_max_backups(self) -> &'static str {
        self.pick("Số bản lưu mặc định khi thêm game", "Default Max Backups")
    }
    pub fn settings_default_ignores(self) -> &'static str {
        self.pick("Ignore patterns mặc định", "Default Ignore Patterns")
    }
    pub fn settings_auto_sync(self) -> &'static str {
        self.pick(
            "Tự động đẩy lên Cloud khi bấm Backup thủ công",
            "Auto-sync to Cloud on manual backup",
        )
    }
    pub fn settings_auto_covers(self) -> &'static str {
        self.pick(
            "Tự động tải ảnh bìa từ Steam khi chọn gợi ý",
            "Auto-fetch Steam Header Capsule covers",
        )
    }
    pub fn metrics_title(self) -> &'static str {
        self.pick(
            "Giám sát Hệ thống & Dung lượng (Metrics)",
            "System & Storage Metrics",
        )
    }
    pub fn metrics_ram_label(self) -> &'static str {
        self.pick(
            "RAM thực tế (Private / PSS)",
            "Actual App RAM (Private / PSS)",
        )
    }
    pub fn metrics_rss_note(self) -> &'static str {
        self.pick(
            "VmRSS (gồm thư viện GPU dùng chung)",
            "VmRSS (incl. shared GPU libs)",
        )
    }
    pub fn metrics_backups_label(self) -> &'static str {
        self.pick("Tổng dung lượng Backup", "Total Backups Storage")
    }
    pub fn metrics_snapshots_label(self) -> &'static str {
        self.pick("Safe Restore Snapshots", "Safety Snapshots")
    }
    pub fn metrics_covers_label(self) -> &'static str {
        self.pick("Bộ nhớ đệm Ảnh bìa", "Cover Image Cache")
    }
    pub fn btn_open_data_folder(self) -> &'static str {
        self.pick("Mở thư mục dữ liệu", "Open Data Folder")
    }
    pub fn btn_clear_covers(self) -> &'static str {
        self.pick("Xóa Cover Cache", "Clear Cover Cache")
    }
    pub fn btn_clear_snapshots(self) -> &'static str {
        self.pick("Dọn Safety Snapshots cũ", "Clean Safety Snapshots")
    }

    pub fn status_ready(self) -> &'static str {
        self.pick(
            "Sẵn sàng — Lịch nền 0MB RAM (systemd --user)",
            "Ready — 0MB RAM background timer (systemd --user)",
        )
    }
    pub fn log_popup_title(self) -> &'static str {
        self.pick("Nhật ký hoạt động (Activity Log)", "Activity Log")
    }
    pub fn btn_clear_logs(self) -> &'static str {
        self.pick("Xóa nhật ký", "Clear Logs")
    }
    pub fn confirm_disconnect_title(self) -> &'static str {
        self.pick("Ngắt kết nối Cloud Vault?", "Disconnect Cloud Vault?")
    }
    pub fn confirm_disconnect_desc(self) -> &'static str {
        self.pick(
            "Thông tin đăng nhập Cloud Vault sẽ bị xóa khỏi config.json trên máy này (dữ liệu trên Cloud vẫn được giữ nguyên).",
            "Cloud Vault credentials will be removed from local config.json (your remote cloud backups remain untouched).",
        )
    }
    pub fn confirm_clear_snapshots_title(self) -> &'static str {
        self.pick(
            "Xóa toàn bộ Safety Snapshots?",
            "Delete all Safety Snapshots?",
        )
    }
    pub fn confirm_clear_snapshots_desc(self) -> &'static str {
        self.pick(
            "Các bản chụp an toàn trước khi Restore sẽ bị xóa vĩnh viễn khỏi ổ đĩa. Hành động này không thể hoàn tác.",
            "All pre-restore safety snapshots will be permanently deleted from disk. This cannot be undone.",
        )
    }
    pub fn btn_confirm(self) -> &'static str {
        self.pick("Xác nhận", "Confirm")
    }
}
