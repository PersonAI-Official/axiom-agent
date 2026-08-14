//! CLI 命令行模式
//!
//! 支持 `chat` 和 `resume` 子命令，直接在终端与智能体对话。
//! 不启动 Tauri GUI，输出到 stdout。

mod args;
mod chat;
mod crud;
mod init;

pub use args::*;
pub use chat::{run_cli_chat, run_cli_resume};
pub use crud::run_quest_action;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "axiom-agent-desktop", about = "Axiom-Agent 命令行客户端")]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Subcommand)]
pub enum Commands {
    /// 与智能体对话
    Chat(ChatArgs),
    /// 恢复对话（回答 askUser）
    Resume(ResumeArgs),
    /// 任务管理
    Quest(QuestCommand),
}
