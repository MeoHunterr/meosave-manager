#!/usr/bin/env bash
set -euo pipefail

# Build a portable Save Manager AppImage (contains both GUI and CLI).
# Usage:
#   ./scripts/build-appimage.sh                  # Native release build
#   ./scripts/build-appimage.sh --zigbuild       # Cross-distro glibc 2.31 build (requires cargo-zigbuild + zig)
#   ./scripts/build-appimage.sh --zigbuild 2.31  # Custom glibc target version

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
ARCH="x86_64"

APPIMAGETOOL_TAG="1.9.1"
APPIMAGETOOL_SHA256="ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0"

USE_ZIGBUILD=false
GLIBC_VERSION="2.31"
SKIP_BUILD=false
MAX_GLIBC=""

while [[ $# -gt 0 ]]; do
    case "$1" in
        --zigbuild)
            USE_ZIGBUILD=true
            if [[ -n "${2:-}" && "${2}" != --* ]]; then
                GLIBC_VERSION="$2"
                shift
            fi
            shift
            ;;
        --max-glibc)
            MAX_GLIBC="${2:?--max-glibc requires a version like 2.35}"
            shift 2
            ;;
        --skip-build)
            SKIP_BUILD=true
            shift
            ;;
        *)
            echo "Unknown option: $1" >&2
            exit 1
            ;;
    esac
done

if [[ "${USE_ZIGBUILD}" == "true" && -z "${MAX_GLIBC}" ]]; then
    MAX_GLIBC="${GLIBC_VERSION}"
fi

cd "${ROOT_DIR}"

if [[ "${USE_ZIGBUILD}" == "true" ]]; then
    TARGET="x86_64-unknown-linux-gnu.${GLIBC_VERSION}"
    BIN_DIR="${ROOT_DIR}/target/x86_64-unknown-linux-gnu/release"
    if [[ "${SKIP_BUILD}" == "false" ]]; then
        echo "==> Building release binaries with cargo-zigbuild (${TARGET})..."
        cargo zigbuild --release --workspace --target "${TARGET}"
    fi
else
    BIN_DIR="${ROOT_DIR}/target/release"
    if [[ "${SKIP_BUILD}" == "false" ]]; then
        echo "==> Building release binaries (cargo build --release --workspace)..."
        cargo build --release --workspace
    fi
fi

CLI_BIN="${BIN_DIR}/meosave-manager-cli"
GUI_BIN="${BIN_DIR}/meosave-manager-gui"
ICON_PNG="${ROOT_DIR}/assets/meosave-manager.png"
ICON_SVG="${ROOT_DIR}/assets/meosave-manager.svg"

if [[ ! -x "${CLI_BIN}" || ! -x "${GUI_BIN}" ]]; then
    echo "Error: Release binaries not found in ${BIN_DIR}" >&2
    exit 1
fi

check_glibc_ceiling() {
    local bin="$1"
    local max_req
    max_req="$(readelf -V "${bin}" 2>/dev/null | grep -oE 'GLIBC_[0-9]+\.[0-9]+' | sed 's/^GLIBC_//' | sort -Vu | tail -n 1 || true)"
    echo "  $(basename "${bin}") max GLIBC symbol: ${max_req:-none}"
    if [[ -n "${MAX_GLIBC}" && -n "${max_req}" ]]; then
        local highest
        highest="$(printf '%s\n%s\n' "${MAX_GLIBC}" "${max_req}" | sort -V | tail -n 1)"
        if [[ "${highest}" != "${MAX_GLIBC}" ]]; then
            echo "Error: ${bin} requires GLIBC_${max_req} which exceeds --max-glibc ${MAX_GLIBC}" >&2
            exit 1
        fi
    fi
}

echo "==> Checking dynamic linkage and GLIBC compatibility..."
check_glibc_ceiling "${CLI_BIN}"
check_glibc_ceiling "${GUI_BIN}"
for bin in "${CLI_BIN}" "${GUI_BIN}"; do
    if ldd "${bin}" | grep -qiE 'libssl|libcrypto|libgtk-3'; then
        echo "Error: Unexpected OpenSSL or GTK3 linkage detected in ${bin}" >&2
        ldd "${bin}" >&2
        exit 1
    fi
done

APPDIR="${ROOT_DIR}/target/appimage/AppDir"
DIST_DIR="${ROOT_DIR}/dist"
TOOLS_DIR="${ROOT_DIR}/target/tools"
OUT_APPIMAGE="${DIST_DIR}/meosave-manager-${ARCH}.AppImage"

echo "==> Assembling AppDir at ${APPDIR}..."
rm -rf "${APPDIR}"
mkdir -p "${APPDIR}/usr/bin" \
    "${APPDIR}/usr/share/icons/hicolor/256x256/apps" \
    "${APPDIR}/usr/share/icons/hicolor/scalable/apps" \
    "${DIST_DIR}" \
    "${TOOLS_DIR}"

install -Dm755 "${GUI_BIN}" "${APPDIR}/usr/bin/meosave-manager-gui"
install -Dm755 "${CLI_BIN}" "${APPDIR}/usr/bin/meosave-manager-cli"
install -Dm644 "${ICON_PNG}" "${APPDIR}/meosave-manager.png"
install -Dm644 "${ICON_PNG}" "${APPDIR}/usr/share/icons/hicolor/256x256/apps/meosave-manager.png"
install -Dm644 "${ICON_SVG}" "${APPDIR}/usr/share/icons/hicolor/scalable/apps/meosave-manager.svg"
ln -sf "meosave-manager.png" "${APPDIR}/.DirIcon"

cat > "${APPDIR}/meosave-manager.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=meosave-manager
GenericName=Game Save Backup & Cloud Sync
Comment=Lightweight game save backup & cloud vault sync tool
Exec=AppRun
Icon=meosave-manager
Terminal=false
Categories=Utility;
Keywords=game;save;backup;sync;cloud;github;r2;b2;webdav;
StartupNotify=true
StartupWMClass=meosave-manager
EOF
chmod 644 "${APPDIR}/meosave-manager.desktop"

cat > "${APPDIR}/AppRun" <<'EOF'
#!/bin/sh
set -e
HERE="$(dirname "$(readlink -f "$0")")"
ARGV0_BASE="$(basename "${ARGV0:-$0}")"

# Dispatch to CLI if invoked via `meosave-manager-cli` symlink, or with `cli` / `--cli` prefix.
if [ "${ARGV0_BASE}" = "meosave-manager-cli" ]; then
    exec "${HERE}/usr/bin/meosave-manager-cli" "$@"
fi

if [ "${1:-}" = "cli" ] || [ "${1:-}" = "--cli" ]; then
    shift
    exec "${HERE}/usr/bin/meosave-manager-cli" "$@"
fi

exec "${HERE}/usr/bin/meosave-manager-gui" "$@"
EOF
chmod 755 "${APPDIR}/AppRun"

# Locate or download pinned official appimagetool and verify SHA-256 checksum.
if command -v appimagetool >/dev/null 2>&1; then
    APPIMAGETOOL="appimagetool"
    APPIMAGETOOL_ARGS=()
else
    APPIMAGETOOL="${TOOLS_DIR}/appimagetool-${APPIMAGETOOL_TAG}-${ARCH}.AppImage"
    if [[ ! -x "${APPIMAGETOOL}" ]]; then
        echo "==> Downloading official appimagetool ${APPIMAGETOOL_TAG} (${ARCH})..."
        curl -fsSL --retry 3 \
            "https://github.com/AppImage/appimagetool/releases/download/${APPIMAGETOOL_TAG}/appimagetool-${ARCH}.AppImage" \
            -o "${APPIMAGETOOL}.tmp"
        echo "${APPIMAGETOOL_SHA256}  ${APPIMAGETOOL}.tmp" | sha256sum -c -
        mv "${APPIMAGETOOL}.tmp" "${APPIMAGETOOL}"
        chmod +x "${APPIMAGETOOL}"
    else
        echo "${APPIMAGETOOL_SHA256}  ${APPIMAGETOOL}" | sha256sum -c -
    fi
    APPIMAGETOOL_ARGS=(--appimage-extract-and-run)
fi

echo "==> Packaging ${OUT_APPIMAGE}..."
rm -f "${OUT_APPIMAGE}"
ARCH="${ARCH}" "${APPIMAGETOOL}" "${APPIMAGETOOL_ARGS[@]}" "${APPDIR}" "${OUT_APPIMAGE}"
chmod +x "${OUT_APPIMAGE}"

echo ""
echo "AppImage created successfully:"
ls -lh "${OUT_APPIMAGE}"
echo ""
echo "Run GUI:  ${OUT_APPIMAGE}"
echo "Run CLI:  ${OUT_APPIMAGE} cli --help"
