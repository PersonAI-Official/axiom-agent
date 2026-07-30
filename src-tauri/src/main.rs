// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use clap::Parser;
use person_ai_desktop_lib::cli::{Cli, Commands};

fn main() {
    let cli = Cli::parse();
    #[cfg(target_os = "windows")]
    if cli.command.is_some() {
        attach_parent_console();
    }
    match cli.command {
        Some(Commands::Chat(args)) => block_on(person_ai_desktop_lib::cli::run_cli_chat(args)),
        Some(Commands::Resume(args)) => block_on(person_ai_desktop_lib::cli::run_cli_resume(args)),
        Some(Commands::Agent(cmd)) => block_on(person_ai_desktop_lib::cli::run_agent_action(cmd.action)),
        Some(Commands::Workspace(cmd)) => block_on(person_ai_desktop_lib::cli::run_workspace_action(cmd.action)),
        Some(Commands::Quest(cmd)) => block_on(person_ai_desktop_lib::cli::run_quest_action(cmd.action)),
        Some(Commands::CodeGraph(cmd)) => block_on(person_ai_desktop_lib::cli::run_codegraph_action(cmd.action)),
        None => person_ai_desktop_lib::run(),
    }
}

fn block_on<F: std::future::Future>(fut: F) -> F::Output {
    tokio::runtime::Runtime::new().unwrap().block_on(fut)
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
