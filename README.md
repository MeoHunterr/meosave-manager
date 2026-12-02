# meosave-manager

A lightweight, cross-distro Linux game save backup and cloud sync tool written in **Rust** — packaged as a **single portable AppImage** (GUI + CLI included) with zero OpenSSL and zero GTK3 dependencies. Works out of the box on Arch, Fedora, Debian/Ubuntu, Bazzite, Fedora Silverblue, and SteamOS.

[![Platform](https://img.shields.io/badge/platform-Linux%20x86__64-blue)](#)
[![Format](https://img.shields.io/badge/package-AppImage-success)](https://github.com/MeoHunterr/universal-savemanager/releases/latest)
[![TLS](https://img.shields.io/badge/TLS-rustls%20(Zero%20OpenSSL)-informational)](#)
[![Background](https://img.shields.io/badge/background-0MB%20RAM%20(systemd)-brightgreen)](#)

---

## Features

- **Single Portable AppImage:** Launch the desktop GUI (`egui`) or run the CLI from the same executable (`./meosave-manager-x86_64.AppImage cli ...`) with no installation or `sudo` required.
- **Simple Default UI + Developer Mode:**
  - Clean, jargon-free interface by default (**English / Vietnamese**), native **Wayland** and **X11** support.
  - Toggle **Developer Mode** in Settings whenever you need Cloudflare R2 / Backblaze B2 / Koofr / Custom S3 configuration, real-time RAM/Disk metrics, or custom ignore patterns.
- **1-Click Free Cloud Sync (GitHub OAuth Device Flow):**
  - Click **Sign in with GitHub**, enter the 8-character code in your browser, and `meosave-manager` automatically creates a private repository (`meosave-manager-vault`) with ~1 GB of free storage.
  - Real-time **GitHub storage meter (used / remaining MB)** updated immediately after every push.
  - Optional client-side **`AES-256-GCM` + `Argon2id`** end-to-end encryption.
- **Fast & Safe Save Management:**
  - **BLAKE3 Deduplication:** Automatically skips unchanged saves.
  - **Rolling Retention (Local & Cloud):** Keeps the newest `N` backups per game (default `5`) and automatically prunes older backups on both local disk and cloud storage when pushing new ones.
  - **Safe Restore:** Captures an automatic pre-restore snapshot in `safety-snapshots/` before overwriting, with cross-device (`EXDEV`) fallback support.
- **Flexible Per-Game Automation:**
  - **0MB RAM Scheduled Backups (`systemd --user`):** Global schedule plus **per-game backup intervals** (`1h / 2h / 6h / 12h / 24h` or disabled).
  - **Per-Game Auto-Push:** Choose individually whether each game auto-syncs to cloud after backup.
  - **Backup on Game Exit:** Automatically backs up when a game closes (via built-in `/proc` watcher for Steam/Proton and native executables, or zero-RAM Steam Launch Options: `meosave-manager-cli run <game> -- %command%`).
- **Portable Setup Token (`SMCFG1E.*`):** Export and import your cloud vault, settings, and game list to a new Linux machine offline in 5 seconds.
- **Steam Cover Art:** Built-in Steam search autocomplete and automatic `header.jpg` cover downloads (no API key needed).

---

## Installation & Quick Start

### 1. Download the AppImage
1. Download `meosave-manager-x86_64.AppImage` from [**GitHub Releases**](https://github.com/MeoHunterr/universal-savemanager/releases/latest).
2. Make it executable and run:
   ```bash
   chmod +x meosave-manager-x86_64.AppImage

   # Launch the desktop GUI (or double-click in your file manager)
   ./meosave-manager-x86_64.AppImage

   # Or invoke the bundled CLI
   ./meosave-manager-x86_64.AppImage cli --help
   ```

### 2. Desktop Integration with Gear Lever (Recommended)
On **Bazzite, Fedora Silverblue, SteamOS, Ubuntu, Arch, KDE, and GNOME**, use **Gear Lever** to integrate the AppImage cleanly into your application menu:

1. Install Gear Lever via Flatpak:
   ```bash
   flatpak install flathub it.mijorus.gearlever
   ```
2. Open **Gear Lever**, drag and drop `meosave-manager-x86_64.AppImage` into the window, and click **Move to the app menu**.
3. *(Optional)* Create a symlink for quick terminal access to the CLI:
   ```bash
   ln -sf "$HOME/AppImages/meosave-manager-x86_64.AppImage" "$HOME/.local/bin/meosave-manager-cli"
   ```

---

## Cloud Sync & Moving to a New PC

### Fastest Setup (Default — 1-Click GitHub)
1. Open **Cloud Vault** and click **Sign in with GitHub**.
2. Enter the 8-character code on the GitHub verification page and click **Authorize**.
3. On a new Linux machine: sign in with GitHub again, click **Load Games from Cloud**, link each game's local save path, and click **Restore**.

### Advanced Cloud Providers (Enable Developer Mode in Settings)
| Provider | Free Tier | Required Configuration |
|---|---:|---|
| **GitHub OAuth (Default)** | ~1 GB *(free)* | 1-click sign-in, auto-creates private repo `meosave-manager-vault` |
| **Cloudflare R2** | 10 GB *(free egress)* | Endpoint: `https://<ACCOUNT_ID>.r2.cloudflarestorage.com` • Region: `auto` • Bucket • R2 API Token |
| **Backblaze B2** | 10 GB | Endpoint: `https://s3.<region>.backblazeb2.com` • Region • Bucket • Application Key |
| **Koofr (WebDAV)** | 10 GB *(no card required)* | Endpoint: `https://app.koofr.net/dav/Koofr` • Email • **App Password** |

> **Security:** All credentials are stored in `~/.config/meosave-manager/config.json` with strict POSIX `0600` permissions.

---

## CLI Quick Reference

*(Replace `meosave-manager-cli` with `./meosave-manager-x86_64.AppImage cli` if you did not create a symlink.)*

```bash
# Manage games
meosave-manager-cli add "Hollow Knight" ~/saves/hk --ignore '*.log' --ignore '*.tmp' --max-backups 5
meosave-manager-cli list
meosave-manager-cli link hollow-knight /new/save/path
meosave-manager-cli remove hollow-knight [--delete-backups]

# Backup & Restore
meosave-manager-cli backup hollow-knight [--sync]
meosave-manager-cli backup --all [--sync]
meosave-manager-cli backup --scheduled
meosave-manager-cli restore hollow-knight [--version <timestamp>]

# Backup on Game Exit (Steam Launch Options or headless watcher)
meosave-manager-cli run hollow-knight -- %command%
meosave-manager-cli watch

# Cloud Vault
meosave-manager-cli vault login-github
meosave-manager-cli vault config <s3|webdav|github> ...
meosave-manager-cli vault test
meosave-manager-cli vault list
meosave-manager-cli vault pull [--vault <name>]
meosave-manager-cli vault push [<game>]

# Portable Setup Token
meosave-manager-cli token export [--include-games]
meosave-manager-cli token import <SMCFG1E...>

# 0MB RAM Schedule (systemd --user)
meosave-manager-cli schedule set 2
meosave-manager-cli schedule status
meosave-manager-cli schedule disable
```

### XDG Data Paths
- Config: `~/.config/meosave-manager/config.json` (`0600`)
- Local backups: `~/.local/share/meosave-manager/backups/<game_id>/`
- Safety snapshots: `~/.local/share/meosave-manager/safety-snapshots/<game_id>/`
- Steam cover cache: `~/.local/share/meosave-manager/covers/`
- Systemd user units: `~/.config/systemd/user/meosave-manager.{service,timer}`

---

## Building from Source

Requires **Rust >= 1.95** (`rustup`), `cmake`, `pkg-config`, `curl`, and Wayland/X11/OpenGL development headers:

<details>
<summary>Install dependencies by Linux distribution</summary>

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

# Build release binaries and package dist/meosave-manager-x86_64.AppImage
./scripts/build-appimage.sh

# Or build for older glibc distros (Ubuntu 20.04 / Debian 11+)
./scripts/build-appimage.sh --zigbuild 2.31
```

On **Immutable OS** (Bazzite, Silverblue, SteamOS), run `./scripts/build-appimage.sh` inside a Distrobox/Toolbx container, then run `dist/meosave-manager-x86_64.AppImage` directly on the host.
