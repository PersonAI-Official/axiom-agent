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
#[command(name = "axiom-agent-desktop", about = "axiom运维智能体 命令行客户端")]
pub struct Cli {
    /// 兼容旧版桌面快捷方式：旧版 .lnk 以 `--board <id>` 启动来直开看板窗口，
    /// 该功能已下线；仅声明以放行参数解析（否则旧快捷方式启动会因未知参数 exit(2)），
    /// 值被忽略，正常进入主界面。
    #[arg(long, hide = true)]
    pub board: Option<String>,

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

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser as _;

    #[test]
    fn legacy_board_arg_still_parses() {
        // 旧版桌面快捷方式以 `--board <id>` 启动：必须放行而不是 exit(2)，值忽略
        let cli = Cli::parse_from(["axiom-agent-desktop", "--board", "8b1c6076"]);
        assert_eq!(cli.board.as_deref(), Some("8b1c6076"));
        assert!(cli.command.is_none());
    }

    #[test]
    fn subcommands_still_parse() {
        let cli = Cli::parse_from(["axiom-agent-desktop", "quest", "list"]);
        assert!(matches!(cli.command, Some(Commands::Quest(_))));
    }
}
