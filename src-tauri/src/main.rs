// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// Linux 构建使用 mimalloc 替代 glibc ptmalloc2；仅本二进制生效，
// Windows/macOS 构建不包含该依赖，保持系统分配器不变。
#[cfg(target_os = "linux")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use clap::Parser;
use axiom_agent_desktop_lib::cli::{Cli, Commands};

fn main() {
    // 自更新安装助手模式：由 updater::apply 以同一可执行文件 + 附加参数拉起，
    // 在主进程退出后负责运行安装包并重启新版本。
    let mut raw_args = std::env::args().skip(1);
    let updater_mode = raw_args.next();
    if updater_mode.as_deref() == Some("--_apply-update") {
        let rest: Vec<String> = raw_args.collect();
        let code = axiom_agent_desktop_lib::updater::run_apply_update(rest);
        std::process::exit(code);
    }
    if updater_mode.as_deref() == Some("--_apply-update-helper") {
        let rest: Vec<String> = raw_args.collect();
        let code = axiom_agent_desktop_lib::updater::run_apply_update_helper(rest);
        std::process::exit(code);
    }

    let cli = Cli::parse();
    #[cfg(target_os = "windows")]
    if cli.command.is_some() {
        attach_parent_console();
    }
    match cli.command {
        Some(Commands::Chat(args)) => block_on(axiom_agent_desktop_lib::cli::run_cli_chat(args)),
        Some(Commands::Resume(args)) => block_on(axiom_agent_desktop_lib::cli::run_cli_resume(args)),
        Some(Commands::Quest(cmd)) => block_on(axiom_agent_desktop_lib::cli::run_quest_action(cmd.action)),
        None => axiom_agent_desktop_lib::run(),
    }
}

/// 在同步入口里驱动 CLI 子命令的顶层 future。
///
/// 复用 tauri 全局运行时（多线程），**不再自建 `tokio::runtime::Runtime`**：
/// 自建运行时会让 `AppState::new` 内部的同步桥（`block_on_sync`）处于"运行时内再
/// block_on"的处境，历史缺陷是 CLI 全子命令 panic：
/// 「Cannot start a runtime from within a runtime」(EXIT=101)。
/// 现在 CLI 与桌面共用同一个多线程运行时，`block_on_sync` 走 `Handle::try_current()`
/// + `block_in_place` 分支（见 `config/app_state.rs::block_on_sync`）。
fn block_on<F: std::future::Future>(fut: F) -> F::Output {
    tauri::async_runtime::block_on(fut)
}

/// Windows release 为 GUI 子系统、无控制台；CLI 子命令附着到父控制台以获得
/// stdout/stderr。Rust std 输出时动态获取 GetStdHandle，附着成功后即可直接输出；
/// 失败（如无父控制台）则忽略，输出静默丢弃。
#[cfg(target_os = "windows")]
fn attach_parent_console() {
    use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}
