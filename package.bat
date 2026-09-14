@echo off
setlocal
rem ==================================================
rem  Axiom-Agent packaging script (NSIS installer exe)
rem  NOTE: keep this file ASCII-only. Non-ASCII chars
rem  will be misparsed by cmd under GBK code page.
rem  Enables sccache ONLY for packaging, so the dev
rem  incremental build (profile.dev) is unaffected.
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
cargo tauri build
exit /b %errorlevel%
