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
    /// 看板桌面快捷方式入口：`--board <id>`（或 `--board=<id>`）启动时直接打开对应看板窗口。
    /// 此处仅声明以放行参数解析（缺了它 clap 会因未知参数 exit(2)，单实例转发与
    /// GUI 冷启动都走不到）；id 的实际读取在 lib.rs：单实例回调与冷启动均从
    /// std::env::args 用 commands::widget::board_id_from_args 自行解析。
    #[arg(long)]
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
    fn board_shortcut_arg_parses() {
        // 看板桌面快捷方式以 `--board <id>` 启动 GUI：必须放行而不是 exit(2)
        let cli = Cli::parse_from(["axiom-agent-desktop", "--board", "8b1c6076"]);
        assert_eq!(cli.board.as_deref(), Some("8b1c6076"));
        assert!(cli.command.is_none());

        let cli = Cli::parse_from(["axiom-agent-desktop", "--board=xyz"]);
        assert_eq!(cli.board.as_deref(), Some("xyz"));
        assert!(cli.command.is_none());
    }

    #[test]
    fn subcommands_still_parse() {
        let cli = Cli::parse_from(["axiom-agent-desktop", "quest", "list"]);
        assert!(cli.board.is_none());
        assert!(matches!(cli.command, Some(Commands::Quest(_))));
    }
}
