//! CLI 命令行模式
//!
//! 支持 `chat` 和 `resume` 子命令，直接在终端与智能体对话。
//! 不启动 Tauri GUI，输出到 stdout。

mod args;
mod chat;
mod codegraph;
mod crud;
mod init;

pub use args::*;
pub use chat::{run_cli_chat, run_cli_resume};
pub use codegraph::run_codegraph_action;
pub use crud::{run_agent_action, run_quest_action, run_workspace_action};

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "person-ai-desktop", about = "Person-AI 命令行客户端")]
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
    /// 智能体管理
    Agent(AgentCommand),
    /// 工作空间管理
    Workspace(WorkspaceCommand),
    /// 任务管理
    Quest(QuestCommand),
    /// 代码图谱管理
    CodeGraph(CodeGraphCommand),
}
