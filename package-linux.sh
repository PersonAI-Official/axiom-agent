#!/usr/bin/env bash
# ==================================================
#  Axiom Agent Linux packaging script (Tauri .deb)
#
#  Usage (from any directory):
#    ./package-linux.sh
#
#  Requirements:
#    - Rust toolchain (cargo / rustc)
#    - Node.js (prefers ~/.local/node22/bin when available)
#    - Tauri CLI, via `cargo tauri` or the project's front/node_modules
#    - GTK 3, WebKitGTK 4.1, Ayatana AppIndicator, librsvg, OpenSSL
#    - dpkg-deb
#
#  Output:
#    <Cargo target-dir>/release/bundle/deb/axiom-agent_<version>_<arch>.deb
# ==================================================
set -euo pipefail

ROOT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT_DIR"

if [[ "$(uname -s)" != "Linux" ]]; then
    echo "[ERROR] This script must run on Linux."
    exit 1
fi

if [[ -x "${HOME}/.local/node22/bin/node" ]]; then
    export PATH="${HOME}/.local/node22/bin:${PATH}"
fi

for tool in cargo rustc python3 pkg-config dpkg-deb; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "[ERROR] Required tool not found: $tool"
        exit 1
    fi
done

for package in gtk+-3.0 webkit2gtk-4.1 ayatana-appindicator3-0.1 librsvg-2.0 openssl; do
    if ! pkg-config --exists "$package"; then
        echo "[ERROR] Missing Linux build dependency: $package"
        echo "        On Ubuntu, install the Tauri prerequisites, for example:"
        echo "        sudo apt install build-essential curl wget file libssl-dev libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev patchelf"
        exit 1
    fi
done

if cargo tauri --version >/dev/null 2>&1; then
    TAURI_CLI=(cargo tauri)
elif command -v node >/dev/null 2>&1 && [[ -f "front/node_modules/@tauri-apps/cli/tauri.js" ]]; then
    TAURI_CLI=(node front/node_modules/@tauri-apps/cli/tauri.js)
else
    echo "[ERROR] Tauri CLI not found. Install cargo-tauri or run yarn install in front/."
    exit 1
fi

APP_VERSION="$(sed -n 's/^version = "\([^"]*\)"/\1/p' src-tauri/Cargo.toml | head -n 1)"
if [[ -z "$APP_VERSION" ]]; then
    echo "[ERROR] Could not read the app version from src-tauri/Cargo.toml."
    exit 1
fi

TARGET_DIR="$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json, pathlib, sys; print(pathlib.Path(json.load(sys.stdin)["target_directory"]).resolve())')"
BUNDLE_DIR="${TARGET_DIR}/release/bundle/deb"

if [[ "${NO_SCCACHE:-0}" == "1" ]]; then
    unset RUSTC_WRAPPER
    echo "==> NO_SCCACHE=1; building without sccache."
elif command -v sccache >/dev/null 2>&1; then
    export RUSTC_WRAPPER="$(command -v sccache)"
    echo "==> Using RUSTC_WRAPPER=${RUSTC_WRAPPER}"
else
    unset RUSTC_WRAPPER
    echo "==> sccache not found; building without compiler cache."
fi

echo "==> Building Axiom Agent ${APP_VERSION} for Linux ($(uname -m)); Tauri .deb only."
case "$(uname -m)" in
    x86_64) JDBC_ARCH=x64 ;;
    aarch64) JDBC_ARCH=aarch64 ;;
    *) echo "[ERROR] Unsupported JDBC runtime architecture: $(uname -m)"; exit 1 ;;
esac
python3 scripts/prepare_jdbc_runtime.py --target "linux-${JDBC_ARCH}"
"${TAURI_CLI[@]}" build --ci --bundles deb

shopt -s nullglob
ARTIFACTS=("${BUNDLE_DIR}/axiom-agent_${APP_VERSION}_"*.deb)
if [[ ${#ARTIFACTS[@]} -eq 0 ]]; then
    echo "[ERROR] Build completed but no matching .deb was found in: ${BUNDLE_DIR}"
    exit 1
fi

echo "==> Packaging complete:"
for artifact in "${ARTIFACTS[@]}"; do
    printf '    %s  (%s)\n' "$artifact" "$(du -sh "$artifact" | cut -f1)"
    dpkg-deb --field "$artifact" Package Version Architecture | sed 's/^/      /'
done
