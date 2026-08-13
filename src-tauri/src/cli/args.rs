//! CLI 参数定义

use std::path::PathBuf;

use clap::{Parser, Subcommand};

// ==================== Quest 管理命令 ====================

#[derive(Parser)]
pub struct QuestCommand {
    #[command(subcommand)]
    pub action: QuestAction,
}

#[derive(Subcommand)]
pub enum QuestAction {
    /// 列出任务
    List,
    /// 查看任务详情
    Get {
        #[arg(long, help = "任务 ID")]
        id: String,
    },
    /// 创建任务
    Create {
        #[arg(long, help = "名称（必填）")]
        name: String,
        #[arg(long, help = "ID（不指定则自动生成）")]
        id: Option<String>,
    },
    /// 更新任务
    Update {
        #[arg(long, help = "任务 ID（必填）")]
        id: String,
        #[arg(long, help = "新名称（必填）")]
        name: String,
    },
    /// 删除任务
    Delete {
        #[arg(long, help = "任务 ID（必填）")]
        id: String,
    },
}

#[derive(Parser, Clone)]
pub struct ChatArgs {
    /// 任务 ID
    #[arg(long)]
    pub quest_id: String,
    /// 问题内容
    #[arg(long)]
    pub question: String,
    /// 附件文件路径（可多次指定，支持文本和图片）
    #[arg(long = "file", value_name = "PATH")]
    pub files: Vec<PathBuf>,
}

#[derive(Parser, Clone)]
pub struct ResumeArgs {
    /// 任务 ID
    #[arg(long)]
    pub quest_id: String,
    /// 恢复 ID（即挂起的 askUser 工具调用 ID，挂起时会打印）
    #[arg(long)]
    pub resume_id: String,
    /// 回答内容
    #[arg(long)]
    pub answer: String,
    /// 附件文件路径（恢复 askUser 时不生效）
    #[arg(long = "file", value_name = "PATH")]
    pub files: Vec<PathBuf>,
}
