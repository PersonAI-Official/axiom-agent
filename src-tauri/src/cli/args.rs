//! CLI 参数定义

use std::path::PathBuf;

use clap::Parser;

// ==================== Chat / Resume 参数 ====================

#[derive(Parser, Clone)]
pub struct ChatArgs {
    /// 任务 ID
    #[arg(long)]
    pub quest_id: String,
    /// 问题内容
    #[arg(long)]
    pub question: String,
    /// 智能体 ID（不指定则使用第一个智能体）
    #[arg(long)]
    pub agent_id: Option<String>,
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
    /// 智能体 ID（不指定则使用第一个智能体）
    #[arg(long)]
    pub agent_id: Option<String>,
    /// 附件文件路径（恢复 askUser 时不生效）
    #[arg(long = "file", value_name = "PATH")]
    pub files: Vec<PathBuf>,
}
