@echo off
setlocal
rem ==================================================
rem  Axiom Agent packaging script (NSIS installer exe)
rem  NOTE: keep this file ASCII-only. Non-ASCII chars
rem  will be misparsed by cmd under GBK code page.
rem  Enables sccache ONLY for packaging, so the dev
rem  incremental build (profile.dev) is unaffected.
rem  Windows signing uses the Certum SimplySign
rem  certificate pinned in src-tauri/tauri.conf.json:
rem  SimplySign Desktop must be running and signed in
rem  or signtool cannot reach the private key. Set
rem  NO_SIGN=1 to produce an unsigned installer instead
rem  (local testing only).
rem ==================================================

set "RUSTC_WRAPPER="
where sccache >nul 2>nul && set "RUSTC_WRAPPER=sccache"

if not defined RUSTC_WRAPPER (
    for /f "delims=" %%i in ('dir /s /b "%LOCALAPPDATA%\Microsoft\WinGet\Packages\sccache.exe" 2^>nul') do if not defined RUSTC_WRAPPER set "RUSTC_WRAPPER=%%i"
)

if not defined RUSTC_WRAPPER (
    echo [ERROR] sccache not found. Install it first: winget install sccache
    exit /b 1
)

echo Using RUSTC_WRAPPER=%RUSTC_WRAPPER%
rem run tauri build from the project root (tauri resolves src-tauri/tauri.conf.json)
cd /d "%~dp0"
set "JDBC_ARCH=x64"
if /I "%PROCESSOR_ARCHITECTURE%"=="ARM64" set "JDBC_ARCH=aarch64"
python scripts\prepare_jdbc_runtime.py --target windows-%JDBC_ARCH%
if errorlevel 1 exit /b 1
set "TAURI_ARGS="
if defined NO_SIGN (
    echo [WARN] NO_SIGN=1: skipping code signing, the installer is unsigned
    set "TAURI_ARGS=--no-sign"
)
where cargo-tauri >nul 2>nul
if not errorlevel 1 (
    cargo tauri build %TAURI_ARGS%
) else (
    if not exist "front\node_modules\@tauri-apps\cli\tauri.js" (
        echo [ERROR] Tauri CLI not found. Install front dependencies first.
        exit /b 1
    )
    node front\node_modules\@tauri-apps\cli\tauri.js build %TAURI_ARGS%
)
exit /b %errorlevel%
