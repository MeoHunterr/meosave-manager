# Save Manager

**Save Manager** là công cụ sao lưu (backup) và đồng bộ (cloud sync) file save game cho Linux viết 100% bằng **Rust** — đóng gói gọn thành **1 file AppImage duy nhất** (chứa cả giao diện GUI lẫn CLI), siêu nhẹ, khởi động tức thì, bảo vệ dữ liệu tuyệt đối và chạy mượt trên mọi bản phân phối Linux (Arch, Fedora, Debian/Ubuntu cũng như các Immutable OS như **Bazzite, Fedora Silverblue, Aurora, SteamOS**).

---

## 1. Giới thiệu & Tính năng nổi bật

- **1 file AppImage duy nhất — Chạy ngay không cần cài đặt:**
  - Chỉ cần cấp quyền thực thi (`chmod +x SaveManager-x86_64.AppImage`) và nhấp đúp để mở giao diện GUI — hoặc chạy lệnh terminal trực tiếp qua `./SaveManager-x86_64.AppImage cli <lệnh>`.
  - Có thể tích hợp gọn vào menu ứng dụng (KDE/GNOME/SteamOS) bằng **Gear Lever** (cài sẵn trên Bazzite) hoặc **AppImageLauncher** — không cần script cài đặt, không cần `sudo`.
- **Siêu nhẹ & 0MB RAM khi chạy ngầm:**
  - Giao diện desktop (`save-manager-gui`) viết bằng `egui/eframe` (`glow`), không dùng Electron hay WebView: mở tức thì, tiêu thụ **< 50MB RAM**, mượt 60+ FPS trên cả **Wayland** và **X11**.
  - Lịch backup tự động dùng cơ chế **Linux native `systemd --user` timer** (`OnBootSec=10min`, `Persistent=true`) — **tốn 0MB RAM** khi đóng app. Khi bật lịch ngay từ trong AppImage, ứng dụng tự nhận diện đường dẫn `$APPIMAGE` và ghi `ExecStart=<đường-dẫn>.AppImage cli backup --all --sync` để chạy ổn định ngay cả sau khi đóng AppImage.
- **Tương thích mọi Linux Distro — Zero OpenSSL & Zero GTK3:**
  - **Zero OpenSSL:** Toàn bộ kết nối mạng S3 / WebDAV / GitHub dùng **`rustls`** thuần Rust (không phụ thuộc `libssl.so` / `libcrypto.so`).
  - **Zero GTK3:** Hộp thoại chọn file/thư mục dùng **`rfd` (`xdg-portal`)** giao tiếp trực tiếp qua `xdg-desktop-portal` (không phụ thuộc `libgtk-3.so`), hiển thị chuẩn hộp thoại native trên KDE Plasma, GNOME, Hyprland, SteamOS Desktop.
  - **Chuẩn XDG Base Directory 100%:** Toàn bộ cấu hình và dữ liệu nằm gọn trong `$HOME` (`~/.config/save-manager/config.json` quyền `0600`, `~/.local/share/save-manager/`, `~/.config/systemd/user/`). Không bao giờ đụng `/usr`, `/opt`, `/etc`.
- **Backup Engine tốc độ cao & Chống hỏng save:**
  - **BLAKE3 Deduplication:** Tính hash streaming bằng `blake3` trước khi nén; nếu save không thay đổi (hoặc chỉ đổi file nằm trong `ignore_patterns` như `*.log`, `*.tmp`) → tự động bỏ qua.
  - **Nén `tar.zst` + Rolling Backup:** Nén bằng `tar + zstd`, tự động giữ tối đa `N` bản mới nhất (mặc định 5) và dọn các bản cũ hơn cả ở local lẫn trên cloud.
  - **Safe Restore chống hỏng save & chống lỗi `EXDEV`:** Trước khi ghi đè file save hiện tại, tự động tạo 1 bản snapshot an toàn riêng tại `~/.local/share/save-manager/safety-snapshots/<game_id>/`. Quá trình giải nén dùng thư mục staging nằm cùng thư mục cha với đường dẫn đích (kèm cơ chế fallback copy bảo toàn quyền Unix nếu khác phân vùng/ổ gắn ngoài như `/run/media/...`).
- **Cloud Vault Sync & Mã hóa tùy chọn:**
  - Hỗ trợ 3 nhóm backend miễn phí: **S3-Compatible** (Cloudflare R2, Backblaze B2, MinIO), **WebDAV** (Koofr, Nextcloud, InfiniCLOUD) và **GitHub Private Repo** (hỗ trợ tải file tới 100MB nhờ header `Accept: application/vnd.github.raw`).
  - Luôn đọc và **merge `manifest.json`** trên cloud trước khi push để nhiều máy cùng đồng bộ mà không ghi đè mất game của nhau.
  - Hỗ trợ mã hóa client-side tùy chọn bằng **`AES-256-GCM` + `Argon2id`** trước khi upload lên cloud.

---

## 2. Cách sử dụng & Build AppImage cho mọi Linux Distro

### Sử dụng AppImage (Mọi Linux Distro)
Sau khi có file `dist/SaveManager-x86_64.AppImage`:

```bash
chmod +x SaveManager-x86_64.AppImage

# Mở giao diện GUI (hoặc nhấp đúp trong File Manager)
./SaveManager-x86_64.AppImage

# Dùng chế độ CLI ngay từ cùng 1 file AppImage
./SaveManager-x86_64.AppImage cli --help
./SaveManager-x86_64.AppImage cli list
./SaveManager-x86_64.AppImage cli backup --all --sync
```

> **Mẹo cho Bazzite / SteamOS / KDE / GNOME:**
> - Mở **Gear Lever** (đã cài sẵn trên Bazzite) và kéo thả `SaveManager-x86_64.AppImage` vào để tự động chuyển vào `~/Applications/` và tạo icon trong Application Launcher.
> - Nếu thường dùng CLI trên terminal, bạn có thể tạo 1 symlink nhẹ:
>   ```bash
>   ln -sf "$HOME/Applications/SaveManager-x86_64.AppImage" "$HOME/.local/bin/save-manager-cli"
>   ```
>   Khi gọi qua symlink tên `save-manager-cli`, `AppRun` sẽ tự động chạy thẳng CLI mà không cần gõ chữ `cli` ở giữa!
> - Trên hệ thống chưa có FUSE2 (một số bản Ubuntu mới), AppImage vẫn chạy ngay bằng cờ `--appimage-extract-and-run` hoặc cài gói `libfuse2`.

### Yêu cầu chung để tự Build từ mã nguồn
- Rust toolchain (`rustup` / `cargo` >= 1.95):
  ```bash
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
  ```

### Arch Linux (hoặc Distrobox Arch)
```bash
sudo pacman -S --needed base-devel pkg-config cmake curl wayland libx11 libxkbcommon mesa
git clone <repo-url> rust-savemn && cd rust-savemn
./scripts/build-appimage.sh
```

### Fedora
```bash
sudo dnf install -y gcc gcc-c++ pkg-config cmake curl wayland-devel libX11-devel libxkbcommon-devel mesa-libGL-devel
git clone <repo-url> rust-savemn && cd rust-savemn
./scripts/build-appimage.sh
```

### Debian / Ubuntu
```bash
sudo apt update
sudo apt install -y build-essential pkg-config cmake curl libwayland-dev libx11-dev libxkbcommon-dev libgl1-mesa-dev
git clone <repo-url> rust-savemn && cd rust-savemn
./scripts/build-appimage.sh
```

### Immutable OS (Bazzite, Fedora Silverblue, Aurora, SteamOS)
Trên Immutable OS, **không cần `rpm-ostree` hay `sudo` trên host**. Chỉ cần build AppImage bên trong Distrobox (hoặc Toolbx), rồi chạy trực tiếp file `dist/SaveManager-x86_64.AppImage` trên host:

```bash
# 1. Tạo container dev nếu chưa có (ví dụ Arch Linux)
distrobox create --name dev --image archlinux:latest

# 2. Cài công cụ build bên trong container dev
distrobox enter dev -- sudo pacman -Syu --needed base-devel rustup pkg-config cmake curl wayland libx11 libxkbcommon mesa
distrobox enter dev -- rustup default stable

# 3. Biên dịch & đóng gói AppImage bên trong container
cd ~/Documents/rust-savemn
distrobox enter dev -- ./scripts/build-appimage.sh

# 4. Chạy trực tiếp trên Bazzite / SteamOS host
./dist/SaveManager-x86_64.AppImage
```

### Lưu ý phân phối AppImage chéo distro (Cross-distro `glibc`)
Binary Rust trên Linux liên kết động tối giản với `libc.so.6` (`glibc`). Nếu bạn build AppImage trên distro mới (như **Arch Linux** với `glibc 2.44`) rồi mang sang máy cài distro cũ hơn (như **Ubuntu 22.04 / Debian 12** với `glibc 2.35/2.36`), máy cũ có thể báo lỗi `GLIBC_2.xx not found`.

Để build AppImage chạy được trên **mọi distro Linux từ năm 2020 trở lại đây** (từ Debian 11 / Ubuntu 20.04 tới Bazzite / Arch / SteamOS mới nhất), hãy cài `zig` + `cargo-zigbuild` và truyền cờ `--zigbuild`:

```bash
cargo install cargo-zigbuild
rustup target add x86_64-unknown-linux-gnu

# Build & đóng gói AppImage nhắm tới glibc 2.31
./scripts/build-appimage.sh --zigbuild 2.31
```

File thành phẩm vẫn nằm tại `dist/SaveManager-x86_64.AppImage`.

---

## 3. Hướng dẫn cấu hình Cloud Free từng bước (Step-by-step)

Bạn có thể nhập thông tin trực tiếp trong tab **Cloud Vault** trên GUI (chọn đúng Provider trong dropdown, nhấn **Test Connection** rồi **Save Configuration**) hoặc cấu hình bằng CLI (`./SaveManager-x86_64.AppImage cli ...`).

### Lựa chọn 1: Cloudflare R2 (Free 10GB, miễn phí băng thông egress)
1. Đăng nhập [Cloudflare Dashboard](https://dash.cloudflare.com/) → vào mục **R2 Object Storage**.
2. Nhấn **Create bucket** → đặt tên (ví dụ `my-game-saves`) → tạo bucket.
3. Quay lại trang R2 → chọn **Manage R2 API Tokens** → **Create API Token**:
   - Permissions: **Object Read & Write**
   - Specify bucket(s): chọn riêng bucket `my-game-saves`
   - Nhấn **Create API Token**, lưu lại **Access Key ID** và **Secret Access Key**.
4. Lấy **Account ID** (ngay trên URL hoặc thanh bên phải trang R2). Endpoint URL có dạng:
   `https://<ACCOUNT_ID>.r2.cloudflarestorage.com`, Region điền `auto`.
5. Nhập vào GUI (**Cloudflare R2**) hoặc chạy CLI:
   ```bash
   ./SaveManager-x86_64.AppImage cli vault config s3 \
     --vault-name main-pc \
     --endpoint "https://<ACCOUNT_ID>.r2.cloudflarestorage.com" \
     --region auto \
     --bucket my-game-saves \
     --access-key "<ACCESS_KEY_ID>" \
     --secret-key "<SECRET_ACCESS_KEY>"
   ./SaveManager-x86_64.AppImage cli vault test
   ```

### Lựa chọn 2: Backblaze B2 (Free 10GB)
1. Đăng nhập [Backblaze B2](https://www.backblaze.com/cloud-storage) → vào **Buckets** → **Create a Bucket** (chế độ **Private**, ví dụ `my-game-saves`).
2. Ghi lại dòng **Endpoint** hiển thị ở thông tin bucket (ví dụ `s3.us-west-004.backblazeb2.com` → thêm `https://` phía trước, Region là `us-west-004`).
3. Vào mục **Application Keys** → **Add a New Application Key**:
   - Allow access to Bucket(s): chọn riêng bucket vừa tạo.
   - Type of Access: **Read and Write**.
   - Lưu lại `keyID` (Access Key) và `applicationKey` (Secret Key).
4. Nhập vào GUI (**Backblaze B2**) hoặc chạy CLI:
   ```bash
   ./SaveManager-x86_64.AppImage cli vault config s3 \
     --vault-name main-pc \
     --endpoint "https://s3.us-west-004.backblazeb2.com" \
     --region us-west-004 \
     --bucket my-game-saves \
     --access-key "<KEY_ID>" \
     --secret-key "<APPLICATION_KEY>"
   ./SaveManager-x86_64.AppImage cli vault test
   ```

### Lựa chọn 3: Koofr (Free 10GB, không cần thẻ tín dụng — WebDAV)
1. Tạo tài khoản miễn phí tại [Koofr](https://koofr.eu/).
2. Vào **Menu (góc phải) → Preferences → Password → App passwords**.
3. Đặt tên ứng dụng (ví dụ `save-manager`) → nhấn **Generate** → sao chép mật khẩu ứng dụng vừa tạo (**không dùng mật khẩu đăng nhập chính**).
4. Điền vào GUI (**Koofr / WebDAV**) với:
   - **WebDAV Endpoint URL:** `https://app.koofr.net/dav/Koofr`
   - **Username:** Email đăng nhập Koofr của bạn
   - **App Password:** Mật khẩu ứng dụng vừa tạo ở bước 3
   - **Root Path:** `save-manager` (tùy chọn)
5. Hoặc cấu hình qua CLI:
   ```bash
   ./SaveManager-x86_64.AppImage cli vault config webdav \
     --vault-name main-pc \
     --endpoint "https://app.koofr.net/dav/Koofr" \
     --username "you@example.com" \
     --password "<APP_PASSWORD>" \
     --root-path "save-manager"
   ./SaveManager-x86_64.AppImage cli vault test
   ```

### Lựa chọn 4: GitHub Private Repo (Free, không cần thẻ tín dụng)
1. Tạo một **Private Repository** mới trên GitHub (ví dụ `game-saves`), nhớ tick **"Add a README file"** để repo có sẵn nhánh `main`.
2. Vào **GitHub Settings → Developer settings → Personal access tokens → Fine-grained tokens → Generate new token**:
   - **Repository access:** chọn **Only select repositories** → chọn đúng repo `game-saves`.
   - **Repository permissions:** tìm mục **Contents** → chọn **Read and write**.
   - Nhấn **Generate token** và sao chép token (`github_pat_...`).
3. Nhập vào GUI (**GitHub Private Repo**) hoặc chạy CLI:
   ```bash
   ./SaveManager-x86_64.AppImage cli vault config github \
     --vault-name main-pc \
     --token "github_pat_..." \
     --owner "<GITHUB_USERNAME>" \
     --repo "game-saves" \
     --branch main
   ./SaveManager-x86_64.AppImage cli vault test
   ```
   *(Lưu ý: Save Manager dùng header `Accept: application/vnd.github.raw` nên hỗ trợ tải file save lên tới 100MB qua GitHub API).*

> **Mẹo bảo mật (Mã hóa tùy chọn):** Bạn có thể tick **"Encrypt uploads with AES-256-GCM + Argon2id"** trên GUI hoặc thêm cờ `--encrypt --passphrase "<mật-khẩu>"` trên CLI. Toàn bộ file backup sẽ được mã hóa trên máy trước khi upload lên cloud dưới dạng `.tar.zst.enc`.

---

## 4. Hướng dẫn chuyển sang máy mới (Migration Guide)

Khi cài lại OS hoặc chuyển sang máy Linux mới (ví dụ từ PC sang Steam Deck / Bazzite):

### Cách 1: Trên giao diện GUI (`./SaveManager-x86_64.AppImage`)
1. Mở **Save Manager** → chuyển sang tab **Cloud Vault**.
2. Chọn đúng nhà cung cấp Cloud đã dùng ở máy cũ và nhập API Key / Token (kèm mật khẩu mã hóa nếu trước đó có bật encryption).
3. Nhấn **"Discover & Pull Vault"** → chọn Vault vừa tìm thấy (ví dụ `vault/main-pc`) → nhấn **"Pull Vault"**.
4. Quay lại tab **Dashboard**: toàn bộ game từ máy cũ đã được nạp về ở trạng thái **`Unlinked`** (màu vàng).
5. Với từng game, nhấn **"Link Path"** để chọn đường dẫn save mới trên máy này → nhấn **"Restore"** → chọn bản backup muốn khôi phục → nhấn **"Safe Restore Selected"**.

### Cách 2: Trên dòng lệnh CLI
```bash
APP="./SaveManager-x86_64.AppImage cli"

# 1. Cấu hình lại credentials cloud trên máy mới (xem mục 3)
$APP vault config s3 --vault-name main-pc ...

# 2. Quét danh sách Vault hiện có trên cloud và kéo manifest về
$APP vault list
$APP vault pull --vault main-pc

# 3. Xem danh sách game (tất cả đang ở trạng thái unlinked)
$APP list

# 4. Gán đường dẫn save mới trên máy mới và khôi phục
$APP link hollow-knight "$HOME/.config/unity3d/Team Cherry/Hollow Knight"
$APP restore hollow-knight
```

---

## 5. CLI Quick Reference

*(Thay `save-manager-cli` bằng `./SaveManager-x86_64.AppImage cli` nếu bạn không tạo symlink).*

| Nhóm lệnh | Lệnh mẫu | Mô tả |
|---|---|---|
| **Quản lý Game** | `save-manager-cli add "Hollow Knight" ~/saves/hk --ignore '*.log' --ignore '*.tmp' --max-backups 5` | Thêm game (file lẻ hoặc thư mục) kèm danh sách ignore & giới hạn rolling |
| | `save-manager-cli list` | Liệt kê tất cả game, trạng thái (`linked`/`unlinked`), số bản backup |
| | `save-manager-cli link <game> <new_path>` | Gán hoặc đổi đường dẫn save local cho game |
| | `save-manager-cli remove <game> [--delete-backups]` | Xóa game khỏi danh sách (tùy chọn xóa luôn bản backup local) |
| **Backup & Restore** | `save-manager-cli backup <game> [--sync]` | Backup 1 game (tự bỏ qua nếu hash `blake3` không đổi), tùy chọn sync lên cloud |
| | `save-manager-cli backup --all [--sync]` | Backup toàn bộ game đã link và đồng bộ lên cloud |
| | `save-manager-cli restore <game> [--version <timestamp>]` | Safe Restore bản mới nhất (hoặc theo timestamp), tự tải từ cloud nếu chưa có ở local |
| **Cloud Vault** | `save-manager-cli vault config <s3\|webdav\|github> ...` | Cấu hình Cloud backend & mã hóa tùy chọn |
| | `save-manager-cli vault test` | Kiểm tra kết nối và quyền đọc/ghi với cloud |
| | `save-manager-cli vault list` | Quét các Vault hiện có trên cloud |
| | `save-manager-cli vault pull [--vault <name>]` | Tải `manifest.json` từ cloud về máy mới |
| | `save-manager-cli vault push [<game>]` | Đẩy bản backup local lên cloud (merge manifest & cắt tỉa rolling) |
| **Lịch 0MB RAM** | `save-manager-cli schedule set <hours>` | Cài và bật `systemd --user` timer tự động backup mỗi `<hours>` giờ |
| | `save-manager-cli schedule status` | Xem trạng thái timer (`active`/`inactive`, chu kỳ, đường dẫn unit) |
| | `save-manager-cli schedule disable` | Tắt lịch backup tự động |

### Vị trí dữ liệu chuẩn XDG
- **Cấu hình:** `~/.config/save-manager/config.json` (quyền `0600`)
- **Bản backup local:** `~/.local/share/save-manager/backups/<game_id>/`
- **Safe Restore snapshot:** `~/.local/share/save-manager/safety-snapshots/<game_id>/`
- **Systemd user units:** `~/.config/systemd/user/save-manager.{service,timer}`
