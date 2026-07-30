//! CLI 参数定义

use std::path::PathBuf;

use clap::{Parser, Subcommand};

// ==================== Agent 管理命令 ====================

#[derive(Parser)]
pub struct AgentCommand {
    #[command(subcommand)]
    pub action: AgentAction,
}

#[derive(Subcommand)]
pub enum AgentAction {
    /// 列出智能体
    List {
        #[arg(long, help = "搜索关键字")]
        keyword: Option<String>,
    },
    /// 查看智能体详情
    Get {
        #[arg(long, help = "智能体 ID")]
        id: String,
    },
    /// 创建智能体
    Create {
        #[arg(long, help = "名称（必填）")]
        name: String,
        #[arg(long, help = "角色名（必填）")]
        role_name: String,
        #[arg(long, help = "描述")]
        description: Option<String>,
        #[arg(long, help = "ID（不指定则自动生成）")]
        id: Option<String>,
    },
    /// 更新智能体
    Update {
        #[arg(long, help = "智能体 ID（必填）")]
        id: String,
        #[arg(long, help = "新名称")]
        name: Option<String>,
        #[arg(long, help = "新角色名")]
        role_name: Option<String>,
        #[arg(long, help = "新描述")]
        description: Option<String>,
    },
    /// 删除智能体（级联删除关联数据）
    Delete {
        #[arg(long, help = "智能体 ID（必填）")]
        id: String,
    },
    /// 列出智能体关系
    RelationList,
    /// 批量保存智能体关系（全量替换：先清空再插入）
    RelationSave {
        #[arg(long, help = "关系 JSON，格式: '{\"sourceAgentId\":\"a\",\"targetAgentId\":\"b\"}'，可多次指定")]
        relations: Vec<String>,
    },
}

// ==================== Workspace 管理命令 ====================

#[derive(Parser)]
pub struct WorkspaceCommand {
    #[command(subcommand)]
    pub action: WorkspaceAction,
}

#[derive(Subcommand)]
pub enum WorkspaceAction {
    /// 列出工作空间
    List {
        #[arg(long, help = "智能体 ID（必填）")]
        agent_id: String,
    },
    /// 查看工作空间详情
    Get {
        #[arg(long, help = "工作空间 ID")]
        id: String,
    },
    /// 创建工作空间
    Create {
        #[arg(long, help = "智能体 ID（必填）")]
        agent_id: String,
        #[arg(long, help = "名称（必填）")]
        name: String,
        #[arg(long, help = "绝对路径")]
        path: Option<String>,
        #[arg(long, help = "ID（不指定则自动生成）")]
        id: Option<String>,
    },
    /// 更新工作空间
    Update {
        #[arg(long, help = "工作空间 ID（必填）")]
        id: String,
        #[arg(long, help = "新名称")]
        name: Option<String>,
        #[arg(long, help = "新路径")]
        path: Option<String>,
    },
    /// 删除工作空间
    Delete {
        #[arg(long, help = "工作空间 ID（必填）")]
        id: String,
    },
}

// ==================== Quest 管理命令 ====================

#[derive(Parser)]
pub struct QuestCommand {
    #[command(subcommand)]
    pub action: QuestAction,
}

#[derive(Subcommand)]
pub enum QuestAction {
    /// 列出任务
    List {
        #[arg(long, help = "工作空间 ID（必填）")]
        workspace_id: String,
    },
    /// 查看任务详情
    Get {
        #[arg(long, help = "任务 ID")]
        id: String,
    },
    /// 创建任务
    Create {
        #[arg(long, help = "工作空间 ID（必填）")]
        workspace_id: String,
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

// ==================== CodeGraph 管理命令 ====================

#[derive(Parser)]
pub struct CodeGraphCommand {
    #[command(subcommand)]
    pub action: CodeGraphAction,
}

#[derive(Subcommand)]
pub enum CodeGraphAction {
    /// 重建工作空间代码图谱（全量）
    Reindex {
        #[arg(long, help = "工作空间 ID（必填）")]
        workspace_id: String,
    },
    /// 查看代码图谱索引状态
    Status {
        #[arg(long, help = "工作空间 ID（必填）")]
        workspace_id: String,
    },
    /// 搜索符号（FTS 全文检索）
    Search {
        #[arg(long, help = "工作空间 ID（必填）")]
        workspace_id: String,
        #[arg(long, help = "搜索关键字")]
        query: String,
        #[arg(long, help = "符号类型过滤（function/method/class/field/module/file）")]
        symbol_type: Option<String>,
        #[arg(long, help = "返回数量上限", default_value = "20")]
        limit: usize,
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
