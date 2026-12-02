# Save Manager

Công cụ sao lưu và đồng bộ file save game cho Linux viết bằng **Rust** — đóng gói thành **1 file AppImage duy nhất** (gồm cả GUI và CLI), nhẹ, không phụ thuộc OpenSSL/GTK3, và chạy tương thích trên mọi distro Linux (Arch, Fedora, Debian/Ubuntu, Bazzite, Silverblue, SteamOS).

[![Platform](https://img.shields.io/badge/platform-Linux%20x86__64-blue)](#)
[![Format](https://img.shields.io/badge/package-AppImage-success)](https://github.com/MeoHunterr/universal-savemanager/releases/latest)
[![TLS](https://img.shields.io/badge/TLS-rustls%20(Zero%20OpenSSL)-informational)](#)
[![Background](https://img.shields.io/badge/background-0MB%20RAM%20(systemd)-brightgreen)](#)

---

## Tính năng chính

- **1 file AppImage duy nhất:** Mở trực tiếp giao diện đồ họa (`egui`) hoặc gọi CLI từ cùng 1 file (`./SaveManager-x86_64.AppImage cli ...`), không cần cài đặt hay quyền `sudo`.
- **Siêu nhẹ & 0MB RAM khi chạy ngầm:**
  - Giao diện `egui` (`glow`) tiêu thụ ~42 MB Private RAM, hỗ trợ **Wayland** và **X11**, song ngữ **Tiếng Việt / English**.
  - Tự động hóa backup định kỳ bằng **`systemd --user` timer** (`OnBootSec=10min`, `Persistent=true`) — không chạy daemon nền.
- **Nhanh & An toàn cho dữ liệu save:**
  - **BLAKE3 Deduplication:** Bỏ qua nén/upload khi file save không đổi (hoặc chỉ đổi file khớp `ignore_patterns` như `*.log`, `*.tmp`).
  - **Nén `tar.zst` + Rolling Backup:** Tự động giữ tối đa `N` bản mới nhất (mặc định 5) và dọn bản cũ trên cả local lẫn cloud.
  - **Safe Restore:** Tự động chụp snapshot save hiện tại vào `safety-snapshots/` trước khi ghi đè; hỗ trợ chuyển đổi an toàn qua ổ đĩa/mount point khác (`EXDEV` fallback).
- **Cloud Vault Sync & Mã hóa tùy chọn:**
  - Hỗ trợ **Cloudflare R2**, **Backblaze B2**, **Custom S3/MinIO**, **Koofr / WebDAV**, và **GitHub Private Repo** (hỗ trợ file tới 100 MB).
  - Tự động **merge `manifest.json`** trên cloud để đồng bộ đa thiết bị không ghi đè lẫn nhau.
  - Tùy chọn mã hóa đầu-cuối phía máy khách bằng **`AES-256-GCM` + `Argon2id`**.
- **Tích hợp Steam Cover:** Tự động gợi ý tên game và tải ảnh bìa `header.jpg` từ Steam (không cần API key).

---

## Cài đặt & Sử dụng nhanh

### 1. Tải bản dựng sẵn (Khuyên dùng)
1. Tải `SaveManager-x86_64.AppImage` tại trang [**GitHub Releases**](https://github.com/MeoHunterr/universal-savemanager/releases/latest).
2. Cấp quyền thực thi và chạy:
   ```bash
   chmod +x SaveManager-x86_64.AppImage

   # Mở giao diện GUI (hoặc nhấp đúp trong File Manager)
   ./SaveManager-x86_64.AppImage

   # Hoặc chạy chế độ CLI
   ./SaveManager-x86_64.AppImage cli --help
   ```

> **Mẹo tích hợp hệ thống:**
> - **Bazzite / Fedora Silverblue / KDE / GNOME:** Kéo thả file vào **Gear Lever** để tự động đưa vào menu ứng dụng.
> - **Dùng nhanh lệnh `save-manager-cli` trên terminal:**
>   ```bash
>   ln -sf "$PWD/SaveManager-x86_64.AppImage" "$HOME/.local/bin/save-manager-cli"
>   ```

---

## Hướng dẫn cấu hình Cloud Miễn phí

Trong tab **Cloud Vault** trên giao diện, chọn nhà cung cấp tương ứng, nhấn **Test Connection** rồi **Save Configuration**.

| Dịch vụ | Dung lượng Free | Thông số cần điền |
|---|---:|---|
| **Cloudflare R2** | 10 GB *(free egress)* | Endpoint: `https://<ACCOUNT_ID>.r2.cloudflarestorage.com` • Region: `auto` • Bucket • R2 API Token (`Access Key` + `Secret Key`) |
| **Backblaze B2** | 10 GB | Endpoint: `https://s3.<region>.backblazeb2.com` • Region • Bucket • Application Key (`keyID` + `applicationKey`) |
| **Koofr (WebDAV)** | 10 GB *(không cần thẻ)* | Endpoint: `https://app.koofr.net/dav/Koofr` • Email đăng nhập • **App Password** *(tạo trong Preferences → Password)* |
| **GitHub Private Repo** | Free *(không cần thẻ)* | Fine-grained PAT *(quyền `Contents: Read and write` cho repo)* • Owner • Repo name • Branch (`main`) |

> **Lưu ý bảo mật:** Mọi credentials được lưu tại `~/.config/save-manager/config.json` với quyền POSIX `0600`. Nếu bật mã hóa **`AES-256-GCM + Argon2id`**, hãy ghi nhớ mật khẩu để giải mã khi chuyển sang máy mới.

---

## Chuyển sang máy mới (Migration)

1. Mở tab **Cloud Vault** trên máy mới → nhập lại thông tin Cloud (+ mật khẩu mã hóa nếu có).
2. Nhấn **Discover Vaults** → chọn Vault của bạn → nhấn **Pull Vault**.
3. Quay lại tab **Library** (các game sẽ ở trạng thái `Unlinked`) → chọn từng game → nhấn **Change Path** để trỏ tới thư mục save trên máy mới → nhấn **Restore**.

---

## Tham khảo CLI nhanh

*(Thay `save-manager-cli` bằng `./SaveManager-x86_64.AppImage cli` nếu không tạo symlink).*

```bash
# Quản lý game
save-manager-cli add "Hollow Knight" ~/saves/hk --ignore '*.log' --ignore '*.tmp' --max-backups 5
save-manager-cli list
save-manager-cli link hollow-knight /new/save/path
save-manager-cli remove hollow-knight [--delete-backups]

# Backup & Khôi phục
save-manager-cli backup hollow-knight [--sync]
save-manager-cli backup --all [--sync]
save-manager-cli restore hollow-knight [--version <timestamp>]

# Cloud Vault
save-manager-cli vault config <s3|webdav|github> ...
save-manager-cli vault test
save-manager-cli vault list
save-manager-cli vault pull [--vault <name>]
save-manager-cli vault push [<game>]

# Lịch tự động 0MB RAM (systemd --user)
save-manager-cli schedule set 2
save-manager-cli schedule status
save-manager-cli schedule disable
```

### Đường dẫn dữ liệu chuẩn XDG
- Cấu hình: `~/.config/save-manager/config.json` (`0600`)
- Bản backup local: `~/.local/share/save-manager/backups/<game_id>/`
- Snapshot an toàn: `~/.local/share/save-manager/safety-snapshots/<game_id>/`
- Ảnh bìa Steam cache: `~/.local/share/save-manager/covers/`
- Systemd user units: `~/.config/systemd/user/save-manager.{service,timer}`

---

## Tự Build từ mã nguồn

Yêu cầu **Rust >= 1.95** (`rustup`), `cmake`, `pkg-config`, `curl`, và các header Wayland/X11/OpenGL:

<details>
<summary>Cài dependencies theo từng Linux Distro</summary>

- **Arch Linux / Distrobox Arch:**
  ```bash
  sudo pacman -S --needed base-devel pkg-config cmake curl wayland libx11 libxkbcommon mesa
  ```
- **Fedora:**
  ```bash
  sudo dnf install -y gcc gcc-c++ pkg-config cmake curl wayland-devel libX11-devel libxkbcommon-devel mesa-libGL-devel
  ```
- **Debian / Ubuntu:**
  ```bash
  sudo apt update && sudo apt install -y build-essential pkg-config cmake curl libwayland-dev libx11-dev libxkbcommon-dev libgl1-mesa-dev
  ```

</details>

```bash
git clone https://github.com/MeoHunterr/universal-savemanager.git
cd universal-savemanager

# Build release & đóng gói thành dist/SaveManager-x86_64.AppImage
./scripts/build-appimage.sh

# Hoặc build tương thích ngược cho distro glibc cũ (từ Ubuntu 20.04 / Debian 11+)
./scripts/build-appimage.sh --zigbuild 2.31
```

Trên **Immutable OS** (Bazzite, Silverblue, SteamOS), chạy lệnh `./scripts/build-appimage.sh` bên trong Distrobox/Toolbx container, sau đó chạy trực tiếp file `dist/SaveManager-x86_64.AppImage` trên host.
