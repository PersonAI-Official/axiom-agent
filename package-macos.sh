#!/usr/bin/env bash
# ==================================================
#  axiom运维智能体 macOS 打包脚本
#  在 macOS 上产出 Apple Silicon（M 系列）与 Intel
#  双架构的 .app / .dmg 安装包。
#
#  用法（在仓库根目录执行）：
#    ./package-macos.sh            # 双架构（arm64 + x64）
#    ./package-macos.sh arm64      # 仅 Apple Silicon
#    ./package-macos.sh x64        # 仅 Intel
#
#  前置条件（脚本会检查，rustup 目标缺失时自动安装）：
#    - Xcode Command Line Tools（clang / codesign / hdiutil）
#    - cargo-tauri CLI、rustup
#    - sccache（brew install sccache；NO_SCCACHE=1 可跳过）
#
#  分发签名（可选）：
#    默认不签名：产物本机可直接运行，但拷贝到其他 Mac 时首次打开
#    会被 Gatekeeper 拦截，需在「系统设置 → 隐私与安全性」放行。
#    正式分发时注入签名身份（同时设置 APPLE_ID / APPLE_PASSWORD /
#    APPLE_TEAM_ID 可触发自动公证 notarize）：
#      SIGNING_IDENTITY="Developer ID Application: NAME (TEAMID)" ./package-macos.sh
#
#  产物路径（version 取自 src-tauri/tauri.conf.json；实际目录以
#  cargo metadata 报告的 target_directory 为准，仓库 .cargo/config.toml
#  将产物池重定向到了仓库外的 ../../.cargo/target/axiom-agent/target）：
#    <target_dir>/aarch64-apple-darwin/release/bundle/dmg/axiom-agent_<v>_aarch64.dmg
#    <target_dir>/x86_64-apple-darwin/release/bundle/dmg/axiom-agent_<v>_x64.dmg
#    （各自 bundle/macos/ 下还有同内容的 .app，可直接拷贝使用）
# ==================================================
set -euo pipefail

if [[ "$(uname -s)" != "Darwin" ]]; then
    echo "[ERROR] 本脚本只能在 macOS 上运行（Windows 打包请用 package.bat）。"
    exit 1
fi

# 在仓库根目录执行（tauri 自动解析 src-tauri/tauri.conf.json）
cd "$(dirname "$0")"

# ---------- 目标架构 ----------
# aarch64-apple-darwin = Apple Silicon；x86_64-apple-darwin = Intel。
# 任一架构的 Mac 都可交叉构建这两个目标（Apple clang 原生双架构支持）。
TARGETS=()
if [[ $# -eq 0 ]]; then
    TARGETS=(aarch64-apple-darwin x86_64-apple-darwin)
else
    for arg in "$@"; do
        case "$arg" in
            arm64|aarch64|apple|aarch64-apple-darwin)
                TARGETS+=(aarch64-apple-darwin) ;;
            x64|x86_64|intel|x86_64-apple-darwin)
                TARGETS+=(x86_64-apple-darwin) ;;
            *)
                echo "[ERROR] 未知目标架构: $arg（可用: arm64 | x64）"
                exit 1 ;;
        esac
    done
fi

# ---------- 环境检查 ----------
if ! xcode-select -p >/dev/null 2>&1; then
    echo "[ERROR] 未检测到 Xcode Command Line Tools，请先执行: xcode-select --install"
    exit 1
fi

if cargo tauri --version >/dev/null 2>&1; then
    TAURI_CLI=(cargo tauri)
elif [[ -f "front/node_modules/@tauri-apps/cli/tauri.js" ]]; then
    TAURI_CLI=(node front/node_modules/@tauri-apps/cli/tauri.js)
else
    echo "[ERROR] 未找到 tauri-cli，请安装 front 依赖或 cargo-tauri"
    exit 1
fi

if ! command -v rustup >/dev/null 2>&1; then
    echo "[ERROR] 未找到 rustup（交叉构建需要它安装目标架构的标准库）。"
    exit 1
fi
for t in "${TARGETS[@]}"; do
    if ! rustup target list --installed | grep -qx "$t"; then
        echo "==> 安装 Rust 目标: $t"
        rustup target add "$t"
    fi
done

# ---------- sccache（与 package.bat 同策略：仅打包时启用，不污染 dev 增量构建） ----------
unset RUSTC_WRAPPER
SCCACHE_BIN="$(command -v sccache || true)"
if [[ -z "$SCCACHE_BIN" && -x /opt/homebrew/bin/sccache ]]; then
    SCCACHE_BIN=/opt/homebrew/bin/sccache
fi
if [[ -z "$SCCACHE_BIN" && -x /usr/local/bin/sccache ]]; then
    SCCACHE_BIN=/usr/local/bin/sccache
fi
if [[ -n "$SCCACHE_BIN" ]]; then
    export RUSTC_WRAPPER="$SCCACHE_BIN"
    echo "==> 使用 RUSTC_WRAPPER=$SCCACHE_BIN"
elif [[ "${NO_SCCACHE:-0}" == "1" ]]; then
    echo "==> NO_SCCACHE=1，跳过 sccache（全量编译，速度慢）"
else
    echo "[ERROR] 未找到 sccache，请先安装: brew install sccache"
    echo "        如确要跳过缓存，可执行: NO_SCCACHE=1 ./package-macos.sh"
    exit 1
fi

# ---------- 可选签名身份 ----------
# 经 --config 注入 bundle.macOS.signingIdentity（tauri-bundler 读取该配置签名 .app/.dmg）；
# 不设置时 tauri 跳过签名。
EXTRA_CONFIG=()
if [[ -n "${SIGNING_IDENTITY:-}" ]]; then
    EXTRA_CONFIG=(--config "{\"bundle\":{\"macOS\":{\"signingIdentity\":\"${SIGNING_IDENTITY}\"}}}")
    echo "==> 使用签名身份: ${SIGNING_IDENTITY}"
fi

# ---------- 构建 ----------
# --bundles app,dmg 同时产出 .app 与 .dmg（仅 dmg 时 tauri 会清理 .app）；
# 该参数会整体覆盖 tauri.conf.json 的 bundle.targets（其中为 Windows 的 nsis），
# 使脚本不依赖配置文件即可在 macOS 正确打包。
# .cargo/config.toml 的 target-dir 会把产物重定向到仓库外（macOS/Linux 上
# src-tauri/target 并不存在），必须以 cargo metadata 报告的位置为准
TARGET_DIR="$(cargo metadata --format-version 1 --no-deps \
    | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"

ARTIFACTS=()
for t in "${TARGETS[@]}"; do
    echo ""
    echo "==> 构建目标: $t"
    case "$t" in
        aarch64-apple-darwin) JDBC_ARCH=aarch64 ;;
        x86_64-apple-darwin) JDBC_ARCH=x64 ;;
    esac
    python3 scripts/prepare_jdbc_runtime.py --target "mac-${JDBC_ARCH}"
    CMD=("${TAURI_CLI[@]}" build --target "$t" --bundles app,dmg)
    if [[ ${#EXTRA_CONFIG[@]} -gt 0 ]]; then
        CMD+=("${EXTRA_CONFIG[@]}")
    fi
    "${CMD[@]}"

    bundle_root="${TARGET_DIR}/${t}/release/bundle"
    for f in "$bundle_root/macos/"*.app "$bundle_root/dmg/"*.dmg; do
        if [[ -e "$f" ]]; then
            ARTIFACTS+=("$f")
        fi
    done
done

# ---------- 汇总 ----------
echo ""
echo "==> 打包完成，产物："
if [[ ${#ARTIFACTS[@]} -eq 0 ]]; then
    echo "    （未发现产物，请检查上方构建日志）"
    exit 1
fi
for f in "${ARTIFACTS[@]}"; do
    printf '    %s  (%s)\n' "$f" "$(du -sh "$f" | cut -f1)"
done
