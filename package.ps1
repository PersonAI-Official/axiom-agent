# ============ Axiom-Agent 打包脚本 ============
# 仅在打包时启用 sccache 缓存（不写进 .cargo/config.toml，避免影响 dev 增量编译）
$ErrorActionPreference = "Stop"

# 定位 sccache：优先 PATH，其次 winget 安装目录（兼容 PATH 未刷新的终端）
$env:RUSTC_WRAPPER = "sccache"
if (-not (Get-Command sccache -ErrorAction SilentlyContinue)) {
    $exe = Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages" -Recurse -Filter sccache.exe -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $exe) {
        Write-Error "未检测到 sccache，请先执行: winget install sccache"
        exit 1
    }
    $env:RUSTC_WRAPPER = $exe.FullName
}

Set-Location "$PSScriptRoot/src-tauri"
cargo tauri build
exit $LASTEXITCODE
