//! 工具实现模块
//!
//! 对应 Java: `chatagent/agent/tools/` 包
//!
//! 包含所有具体函数工具的实现，按分类组织：
//! - 本地文件操作 ([`local`])
//! - 待办事项管理 ([`todo`])
//! - 定时任务管理 ([`schedule`])
//! - 技能管理 ([`skill`])
//! - 记忆图谱操作 ([`graph`])
//! - 子智能体管理 ([`sub_agent`])
//! - 用户交互与多通道消息 ([`interaction`])
//! - 网络访问 ([`http`])
//! - 浏览器操作 ([`browser`])
//! - 数学计算 ([`calculator`])
//! - 皮肤管理 ([`skin`])
//! - 代码知识图谱 ([`code_graph`])
//! - MCP 服务器配置管理 ([`mcp_server`])
//! - 服务器运维（[`ops_server`] / [`ops_monitor`] / [`ops_exec`] / [`ops_file`] / [`ops_backup`] / [`ops_service_cmd`]，仅运维模式挂载）

use std::collections::HashMap;
use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use crab_reactmodel::{ToolCategory, ToolDefinition, ToolPermissionType};
use serde_json::Value;

use crate::handler::{
    BrowserHandler, CodeGraphHandler, CommandSafetyJudge, ComputerUseHandler,
    EmbeddingProvider, FileBackupHandler, HttpExecHandler, McpHandler, McpServerConfigHandler,
    MemoryGraphHandler, MemoryOriHandler, MultiChannelHandler, MultimediaHandler,
    OpsBackupHandler, OpsExecHandler, OpsFileHandler, OpsMonitorHandler, OpsServerHandler,
    OpsServiceCmdHandler, ScheduleHandler, SearchClient, SkillHandler, SkinEventHandler,
    SubAgentChatHandler, SubAgentHandler, TodoHandler, ToolLocalExecHandler, WebFetchHandler,
};

pub mod backup;
pub mod browser;
pub mod calculator;
pub mod code_graph;
pub mod computer_use;
pub mod graph;
pub mod http;
pub mod interaction;
pub mod local;
pub mod mcp;
pub mod mcp_server;
pub mod multimedia;
pub mod ops_backup;
pub mod ops_exec;
pub mod ops_file;
pub mod ops_monitor;
pub mod ops_server;
pub mod ops_service_cmd;
pub mod schedule;
pub mod skill;
pub mod skin;
pub mod sub_agent;
pub mod time;
pub mod todo;

pub use backup::{GetFileBackupContentTool, ListFileBackupsTool, RestoreFileBackupTool};
pub use calculator::CalculateTool;
pub use code_graph::{
    CodeGetFileSymbolsTool, CodeGetSymbolTool, CodeRebuildGraphTool, CodeSearchSymbolsTool,
};
pub use computer_use::{
    ClickUIElementTool, FindElementsTool, GetAccessibilityTreeTool, GetDesktopTreeTool,
    KeyboardHotkeyTool, KeyboardKeyPressTool, ScrollElementTool, SetElementValueTool,
    TypeUITextTool,
};
pub use graph::{
    GraphAddEdgeTool, GraphAddNodeTool, GraphDeleteEdgeTool, GraphGetChildNodeListTool,
    GraphGetNodeByIdTool, GraphGetNodeContentByIdTool, GraphGetRawMemoryTool,
    GraphLogicDeleteNodeTool, GraphQueryTool, GraphUpdateNodeContentByIdTool, GraphUpdateNodeTool,
};
pub use http::{FetchWebPageTool, HttpRequestTool, SearchWebTool};
pub use interaction::{AskUserTool, MultiChannelChatTool, OfferFileDownloadTool};
pub use local::{
    DeleteDirectoryTool, DeleteFileTool, GetCurrentConsoleOutputTool, GetContentTreeTool,
    GetDirectoryTreeTool, GetSecretKeyListTool, GlobTool, GrepTool, ReadFileRangeTool,
    ReadPictureTool, ReplaceFileContentTool, RunCommandTool, SearchCodeTool, SetFileContentTool,
    StopCurrentCommandTool,
};
pub use mcp::{McpToolProxy, mcp_display_name};
pub use mcp_server::{
    AddMcpServerTool, DeleteMcpServerTool, GetMcpServerTool, ListMcpServersTool,
    UpdateMcpServerTool,
};
pub use schedule::{
    AddScheduleTaskTool, DeleteScheduleTaskTool, GetScheduleTaskTool, ListScheduleTaskTool,
    UpdateScheduleTaskCronTool, UpdateScheduleTaskTool,
};
pub use skill::{
    AddSkillTool, DeleteSkillTool, GetSkillResourceTool, GetSkillTool, InstallRemoteSkillTool,
    LoadSkillToFilesTool, QueryRemoteSkillsTool, SearchSkillTool, UpdateSkillContentTool,
    UpdateSkillInfoTool, UpdateSkillResourceTool,
};
pub use multimedia::GenerateImageTool;
pub use ops_backup::{GetRemoteBackupContentTool, ListRemoteBackupsTool, RestoreRemoteBackupTool};
pub use ops_exec::{ExecCommandTool, GetExecOutputTool, StopExecTool};
pub use ops_file::{
    DeleteRemoteFileTool, ListRemoteDirTool, QueryLogsTool, ReadRemoteFileTool,
    WriteRemoteFileTool,
};
pub use ops_monitor::{GetClusterOverviewTool, ListAlertsTool, QueryMetricsTool, ReportAlertTool};
pub use ops_server::{
    AddServerTool, GetServerTool, ListServersTool, RemoveServerTool, TestConnectionTool,
    UpdateServerTool,
};
pub use ops_service_cmd::GetServiceQueryCommandsTool;
pub use skin::{ApplySkinTool, GetSkinTool, ListSkinsTool};
pub use sub_agent::{CallSubAgentTool, SearchContextTool};
pub use time::GetCurrentTimeTool;
pub use todo::{
    AddTodoItemTool, CompleteTodoItemTool, DeleteTodoItemTool, GetTodoItemTool,
    ListTodoItemTool, UpdateTodoItemTool,
};

// ─── 工具分类类型 ────────────────────────────────────────────

/// 工具分类类型枚举
///
/// 对应 Java: `ToolCategoryType`
///
/// 定义所有工具分类的唯一标识、显示名称和描述。
#[derive(Debug, Clone)]
pub struct ToolCategoryType {
    /// 分类唯一标识
    pub category_id: &'static str,
    /// 分类显示名称
    pub display_name: &'static str,
    /// 分类描述
    pub description: &'static str,
}

impl ToolCategoryType {
    pub const SKILL_READ: Self = Self {
        category_id: "skillRead",
        display_name: "技能读取",
        description: "查询/检索/安装远程技能，查看技能详情与资源，同步技能资源到本地目录（searchSkill, queryRemoteSkills, getSkill, getSkillResource, installRemoteSkill, loadSkillToFiles 等）",
    };

    pub const SKILL_WRITE: Self = Self {
        category_id: "skillWrite",
        display_name: "技能写入",
        description: "新增/删除技能，更新技能基本信息、正文内容与资源文件（addSkill, updateSkillInfo, updateSkillContent, deleteSkill, updateSkillResource 等）",
    };

    pub const GRAPH_READ: Self = Self {
        category_id: "graphRead",
        display_name: "长期记忆读取",
        description: "检索记忆图谱节点，按 ID 查看节点详情、内容与子节点列表，回溯对话摘要对应的原文记录（graphQuery, graphGetNodeById, graphGetNodeContentById, graphGetChildNodeList, graphGetRawMemory 等）",
    };

    pub const GRAPH_WRITE: Self = Self {
        category_id: "graphWrite",
        display_name: "长期记忆写入",
        description: "新增/更新/逻辑删除/替代图谱节点，添加/删除节点关系边，更新节点内容（graphAddNode, graphUpdateNode, graphLogicDeleteNode, graphSupersedeNode, graphAddEdge, graphDeleteEdge 等）",
    };

    pub const SCRIPT_EXECUTE: Self = Self {
        category_id: "scriptExecute",
        display_name: "脚本执行",
        description: "执行/停止本地终端命令，查看命令控制台输出（runCommand, getCurrentConsoleOutput, stopCurrentCommand 等）",
    };

    pub const LOCAL_FILE: Self = Self {
        category_id: "localFile",
        display_name: "本地文件",
        description: "搜索代码与文件，按行读取文件片段，读取图片到上下文，写入/替换/删除文件，查看目录树与文件内容树（searchCode, readFileRange, readPicture, glob, grep, setFileContent, deleteFile, getDirectoryTree 等）",
    };

    pub const OTHER: Self = Self {
        category_id: "other",
        display_name: "其他",
        description: "数学计算、密钥列表、当前时间等辅助工具（calculate, getSecretKeyList, getCurrentTime 等）",
    };

    pub const USER_COMMUNICATION: Self = Self {
        category_id: "userCommunication",
        display_name: "用户交互与消息",
        description: "向用户提问并等待回答，通过指定通道向用户发送消息，向用户提供文件下载（askUser, multiChannelChat, offerFileDownload 等）",
    };

    pub const SUB_AGENT_WORK: Self = Self {
        category_id: "subAgentWork",
        display_name: "子智能体",
        description: "调用子智能体处理特定任务，创建/删除临时子智能体，搜索任务相关背景信息（callSubAgent, addVirtualSubAgent, deleteVirtualSubAgent, searchContext 等）",
    };

    pub const TODO_ITEM_MANAGER: Self = Self {
        category_id: "todoItemManager",
        display_name: "待办事项管理",
        description: "新增/更新/删除/查询/完成待办（addTodoItem, updateTodoItem, deleteTodoItem, listTodoItem, completeTodoItem 等）",
    };

    pub const SCHEDULE_TASK_MANAGER: Self = Self {
        category_id: "scheduleTaskManager",
        display_name: "定时任务管理",
        description: "新增/更新/删除/查询定时任务，调整 cron 触发表达式（addScheduleTask, updateScheduleTask, updateScheduleTaskCron, listScheduleTask 等）",
    };

    pub const NETWORK: Self = Self {
        category_id: "network",
        display_name: "网络访问",
        description: "发送 HTTP 请求，抓取网页内容，搜索互联网信息；查询知识、新闻、文档等信息时优先使用本分类，比浏览器工具更轻量高效（httpRequest, fetchWebPage, searchWeb 等）",
    };

    pub const BROWSER: Self = Self {
        category_id: "browser",
        display_name: "浏览器操作",
        description: "需要与网页进行交互操作时使用，如点击按钮、填写表单、截图、执行 JS 等；仅查询网页信息时请优先使用『网络访问』分类（openTab, navigateTo, clickElement, typeText, takeScreenshot 等）",
    };

    pub const SKIN: Self = Self {
        category_id: "skin",
        display_name: "皮肤管理",
        description: "生成/修改界面皮肤，列出与查看已安装皮肤，应用皮肤后前端即时热更新生效（applySkin, listSkins, getSkin）",
    };

    pub const COMPUTER_USE: Self = Self {
        category_id: "computerUse",
        display_name: "桌面控制",
        description: "通过无障碍 API 读取桌面 UI 结构树，与窗口和元素交互（getDesktopTree, getAccessibilityTree, findElements, clickUIElement, typeUIText, keyboardHotkey 等）",
    };

    pub const FILE_BACKUP: Self = Self {
        category_id: "fileBackup",
        display_name: "文件备份恢复",
        description: "查询文件操作备份历史，查看备份版本内容，将备份版本恢复到原路径（listFileBackups, getFileBackupContent, restoreFileBackup）",
    };

    pub const CODE_GRAPH: Self = Self {
        category_id: "codeGraph",
        display_name: "代码图谱",
        description: "符号级代码检索与索引管理，搜索/查看代码符号，获取文件符号列表，重建代码知识图谱（codeSearchSymbols, codeGetSymbol, codeGetFileSymbols, codeRebuildGraph）",
    };

    pub const MULTIMEDIA: Self = Self {
        category_id: "multimedia",
        display_name: "多媒体生成",
        description: "根据提示词生成图片或视频，返回生成结果 URL（generateImage 等）",
    };

    pub const MCP_SERVER_CONFIG: Self = Self {
        category_id: "mcpServerConfig",
        display_name: "MCP 服务器管理",
        description: "查询/新增/修改/删除 MCP 服务器配置，管理服务器启停；新增或启用的服务器其远程工具在下一次会话中可用（listMcpServers, getMcpServer, addMcpServer, updateMcpServer, deleteMcpServer 等）",
    };

    pub const OPS_SERVER: Self = Self {
        category_id: "server",
        display_name: "服务器资产",
        description: "查询服务器资产列表与详情，新增/修改/删除服务器资产，SSH 连接测试（listServers, getServer, addServer, updateServer, removeServer, testConnection）",
    };

    pub const OPS_MONITOR: Self = Self {
        category_id: "monitor",
        display_name: "监控告警",
        description: "查询服务器指标采样序列、集群总览与告警列表，巡检发现异常时上报告警（queryMetrics, getClusterOverview, listAlerts, reportAlert）",
    };

    pub const OPS_EXEC: Self = Self {
        category_id: "exec",
        display_name: "远程执行",
        description: "在目标服务器执行/停止 shell 命令并获取输出；所有命令经五级风险分级与人工确认流，全部写入审计（execCommand, getExecOutput, stopExec）",
    };

    pub const OPS_FILE: Self = Self {
        category_id: "file",
        display_name: "远程文件",
        description: "读取远程文件与日志、列出远程目录、写入/删除远程文件；写删前自动备份原文件（readRemoteFile, queryLogs, listRemoteDir, writeRemoteFile, deleteRemoteFile）",
    };

    pub const OPS_BACKUP: Self = Self {
        category_id: "backup",
        display_name: "远程备份管理",
        description: "查询远程文件备份历史，查看备份版本内容，将备份版本恢复写回来源服务器（listRemoteBackups, getRemoteBackupContent, restoreRemoteBackup）",
    };

    pub const OPS_SERVICE_CMD: Self = Self {
        category_id: "serviceCmd",
        display_name: "服务查询命令",
        description: "获取常见服务（nginx/mysql/redis/docker/k8s 等）的只读查询命令清单，配合 execCommand 诊断服务（getServiceQueryCommands）",
    };

    /// 所有分类类型（按提示词优先级排序，最常用的排在最前面）
    pub const ALL: &[Self] = &[
        Self::TODO_ITEM_MANAGER,
        Self::LOCAL_FILE,
        Self::USER_COMMUNICATION,
        Self::GRAPH_READ,
        Self::GRAPH_WRITE,
        Self::SKILL_READ,
        Self::SKILL_WRITE,
        Self::SUB_AGENT_WORK,
        Self::SCHEDULE_TASK_MANAGER,
        Self::NETWORK,
        Self::BROWSER,
        Self::SCRIPT_EXECUTE,
        Self::FILE_BACKUP,
        Self::CODE_GRAPH,
        Self::SKIN,
        Self::COMPUTER_USE,
        Self::MULTIMEDIA,
        Self::MCP_SERVER_CONFIG,
        Self::OPS_SERVER,
        Self::OPS_MONITOR,
        Self::OPS_EXEC,
        Self::OPS_FILE,
        Self::OPS_BACKUP,
        Self::OPS_SERVICE_CMD,
        Self::OTHER,
    ];

    /// 分类在提示词中的显示优先级（值越小越靠前）
    pub fn sort_order(category_id: &str) -> usize {
        match category_id {
            "todoItemManager" => 1,
            "localFile" => 2,
            "userCommunication" => 3,
            "graphRead" => 5,
            "graphWrite" => 6,
            "skillRead" => 7,
            "skillWrite" => 8,
            "subAgentWork" => 9,
            "scheduleTaskManager" => 10,
            "network" => 11,
            "browser" => 12,
            "scriptExecute" => 13,
            "fileBackup" => 14,
            "codeGraph" => 15,
            "skin" => 16,
            "computerUse" => 17,
            "multimedia" => 18,
            "mcpServerConfig" => 19,
            "server" => 20,
            "monitor" => 21,
            "exec" => 22,
            "file" => 23,
            "backup" => 24,
            "serviceCmd" => 25,
            _ => 99,
        }
    }

    /// 虚拟子智能体不可分配的工具集编码
    ///
    /// 这些分类涉及系统级操作或主智能体专属能力，不应暴露给虚拟子智能体。
    pub const SUB_AGENT_FORBIDDEN: &[&str] = &[
        "computerUse",
        "skin",
        "browser",
        "multimedia",
        "scheduleTaskManager",
        "todoItemManager",
        "subAgentWork",
        "userCommunication",
        "mcpServerConfig",
        "server",
        "monitor",
        "exec",
        "file",
        "backup",
        "serviceCmd",
    ];
}

// ─── 来源技能工具包装器 ──────────────────────────────────────

/// 带来源技能信息的工具包装器
///
/// 对应 Java: `AbstractFunctionTool.setSourceSkill()`
///
/// 为工具添加来源分类标识，用于渐进式加载时区分工具所属分类。
pub struct SourcedTool {
    inner: Arc<dyn FunctionTool>,
    source_type_id: String,
    source_type_name: String,
}

impl SourcedTool {
    /// 创建带来源信息的工具包装器
    pub fn new(tool: Arc<dyn FunctionTool>, category_id: &str, category_name: &str) -> Self {
        Self {
            inner: tool,
            source_type_id: category_id.to_string(),
            source_type_name: category_name.to_string(),
        }
    }
}

#[async_trait::async_trait]
impl FunctionTool for SourcedTool {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn description(&self) -> &str {
        self.inner.description()
    }

    fn source_type_id(&self) -> Option<&str> {
        Some(&self.source_type_id)
    }

    fn source_type_name(&self) -> Option<&str> {
        Some(&self.source_type_name)
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        self.inner.parameters()
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        self.inner.execute(arguments).await
    }
}

// ─── 工具构建上下文 ──────────────────────────────────────────

/// 工具构建上下文
///
/// 汇聚构建工具分类所需的全部依赖。
/// 每个处理器以 `Arc` 形式提供，工具创建时克隆所需处理器。
pub struct ToolBuildContext {
    /// 工作空间路径
    pub workspace: String,
    /// 工作空间 ID
    pub workspace_id: String,
    /// 本地工具执行处理器
    pub local_tool_exec_handler: Arc<dyn ToolLocalExecHandler>,
    /// 多通道消息处理器
    pub multi_channel_handler: Arc<dyn MultiChannelHandler>,
    /// 定时任务处理器
    pub schedule_handler: Arc<dyn ScheduleHandler>,
    /// 技能处理器
    pub skill_handler: Arc<dyn SkillHandler>,
    /// 子智能体处理器
    pub sub_agent_handler: Arc<dyn SubAgentHandler>,
    /// 记忆图谱处理器
    pub memory_graph_handler: Arc<dyn MemoryGraphHandler>,
    /// 原始记忆处理器（可选，提供摘要节点的原文回溯）
    pub memory_ori_handler: Option<Arc<dyn MemoryOriHandler>>,
    /// 待办事项处理器
    pub todo_handler: Arc<dyn TodoHandler>,
    /// 互联网检索客户端（可选）
    pub search_client: Option<Arc<dyn SearchClient>>,
    /// 浏览器操作处理器（可选）
    pub browser_handler: Option<Arc<dyn BrowserHandler>>,
    /// 浏览器内嵌 webview 的目标窗口 label（发起对话的窗口，缺省 "main"）
    pub browser_window_label: String,
    /// HTTP 请求处理器（可选）
    pub http_handler: Option<Arc<dyn HttpExecHandler>>,
    /// 网页抓取处理器（可选）
    pub web_fetch_handler: Option<Arc<dyn WebFetchHandler>>,
    /// 子智能体对话处理器（可选）
    pub sub_agent_chat_handler: Option<Arc<dyn SubAgentChatHandler>>,
    /// 向量嵌入处理器（可选）
    pub embedding_provider: Option<Arc<dyn EmbeddingProvider>>,
    /// 命令安全判定器（可选，用于 runCommand 文件操作拦截）
    pub command_safety_judge: Option<Arc<dyn CommandSafetyJudge>>,
    /// MCP 处理器（可选，提供 MCP Server 工具）
    pub mcp_handler: Option<Arc<dyn McpHandler>>,
    /// MCP 服务器配置处理器（可选，提供 MCP 服务器增删改查工具）
    pub mcp_server_config_handler: Option<Arc<dyn McpServerConfigHandler>>,
    /// 桌面控制处理器（可选，提供无障碍 API 工具）
    pub computer_use_handler: Option<Arc<dyn ComputerUseHandler>>,
    /// 皮肤管理器（可选，提供皮肤安装/激活工具）
    pub skin_manager: Option<Arc<crab_skin::SkinManager>>,
    /// 皮肤事件处理器（可选，皮肤变更后通知前端热更新）
    pub skin_event_handler: Option<Arc<dyn SkinEventHandler>>,
    /// 文件备份恢复处理器（可选，提供备份查询/恢复工具）
    pub file_backup_handler: Option<Arc<dyn FileBackupHandler>>,
    /// 代码知识图谱处理器（可选，提供代码符号检索与索引构建工具）
    pub code_graph_handler: Option<Arc<dyn CodeGraphHandler>>,
    /// 多媒体生成处理器（可选，提供图片生成工具）
    pub multimedia_handler: Option<Arc<dyn MultimediaHandler>>,
    /// 服务器资产处理器（可选，运维模式服务器资产工具）
    pub ops_server_handler: Option<Arc<dyn OpsServerHandler>>,
    /// 监控告警处理器（可选，运维模式监控告警工具）
    pub ops_monitor_handler: Option<Arc<dyn OpsMonitorHandler>>,
    /// 远程执行处理器（可选，运维模式远程执行工具）
    pub ops_exec_handler: Option<Arc<dyn OpsExecHandler>>,
    /// 远程文件处理器（可选，运维模式远程文件工具）
    pub ops_file_handler: Option<Arc<dyn OpsFileHandler>>,
    /// 远程备份处理器（可选，运维模式备份管理工具）
    pub ops_backup_handler: Option<Arc<dyn OpsBackupHandler>>,
    /// 服务查询命令处理器（可选，运维模式服务查询命令工具）
    pub ops_service_cmd_handler: Option<Arc<dyn OpsServiceCmdHandler>>,
    /// 工具权限配置 Map
    pub permission_map: HashMap<String, ToolPermissionType>,
}

// ─── 工具分类构建 ────────────────────────────────────────────

/// 构建所有工具分类
///
/// 对应 Java: `ToolCategoryLoader.getToolCategories(...)`
///
/// 根据可用的处理器创建工具分类，并按权限配置过滤工具。
/// 权限为 [`ToolPermissionType::No`] 的工具不会出现在分类中。
pub fn build_tool_categories(ctx: &ToolBuildContext) -> Vec<ToolCategory> {
    let permission_map = &ctx.permission_map;
    let mut categories = Vec::new();

    // ── 高频工具（提示词优先展示） ──────────────────────────

    // 待办事项工具
    categories.push(build_category(
        &ToolCategoryType::TODO_ITEM_MANAGER,
        todo::build_tools(ctx),
        permission_map,
    ));

    // 本地文件工具
    categories.push(build_category(
        &ToolCategoryType::LOCAL_FILE,
        local::build_local_file_tools(ctx),
        permission_map,
    ));

    // 用户交互工具
    categories.push(build_category(
        &ToolCategoryType::USER_COMMUNICATION,
        interaction::build_tools(ctx),
        permission_map,
    ));

    // ── 记忆与技能 ────────────────────────────────────────────

    // 图谱读取工具
    categories.push(build_category(
        &ToolCategoryType::GRAPH_READ,
        graph::build_read_tools(ctx),
        permission_map,
    ));

    // 图谱写入工具
    categories.push(build_category(
        &ToolCategoryType::GRAPH_WRITE,
        graph::build_write_tools(ctx),
        permission_map,
    ));

    // 技能读取工具
    categories.push(build_category(
        &ToolCategoryType::SKILL_READ,
        skill::build_read_tools(ctx),
        permission_map,
    ));

    // 技能写入工具
    categories.push(build_category(
        &ToolCategoryType::SKILL_WRITE,
        skill::build_write_tools(ctx),
        permission_map,
    ));

    // ── 协同与调度 ────────────────────────────────────────────

    // 子智能体工具
    categories.push(build_category(
        &ToolCategoryType::SUB_AGENT_WORK,
        sub_agent::build_tools(ctx),
        permission_map,
    ));

    // 定时任务工具
    categories.push(build_category(
        &ToolCategoryType::SCHEDULE_TASK_MANAGER,
        schedule::build_tools(ctx),
        permission_map,
    ));

    // ── 网络与浏览器 ──────────────────────────────────────────

    // 网络访问工具
    categories.push(build_category(
        &ToolCategoryType::NETWORK,
        http::build_tools(ctx),
        permission_map,
    ));

    // 浏览器工具
    if ctx.browser_handler.is_some() {
        categories.push(build_category(
            &ToolCategoryType::BROWSER,
            browser::build_tools(ctx),
            permission_map,
        ));
    }

    // ── 脚本与文件 ────────────────────────────────────────────

    // 脚本执行工具
    categories.push(build_category(
        &ToolCategoryType::SCRIPT_EXECUTE,
        local::build_script_tools(ctx),
        permission_map,
    ));

    // 文件备份恢复工具（handler 缺失时 build fn 返回空，由末尾 retain 兜底隐藏分类）
    categories.push(build_category(
        &ToolCategoryType::FILE_BACKUP,
        backup::build_backup_tools(ctx),
        permission_map,
    ));

    // 代码图谱工具（handler 缺失时 build fn 返回空，由末尾 retain 兜底隐藏分类）
    categories.push(build_category(
        &ToolCategoryType::CODE_GRAPH,
        code_graph::build_code_graph_tools(ctx),
        permission_map,
    ));

    // ── 外观与设备 ────────────────────────────────────────────

    // 皮肤工具（SkinManager 可用时才构建）
    if ctx.skin_manager.is_some() {
        categories.push(build_category(
            &ToolCategoryType::SKIN,
            skin::build_tools(ctx),
            permission_map,
        ));
    }

    // 桌面控制工具（ComputerUseHandler 可用时才构建）
    if ctx.computer_use_handler.is_some() {
        categories.push(build_category(
            &ToolCategoryType::COMPUTER_USE,
            computer_use::build_tools(ctx),
            permission_map,
        ));
    }

    // 多媒体生成工具（handler 缺失时 build fn 返回空，由末尾 retain 兜底隐藏分类）
    categories.push(build_category(
        &ToolCategoryType::MULTIMEDIA,
        multimedia::build_tools(ctx),
        permission_map,
    ));

    // ── 服务器运维（运维模式，handler 可用时才构建） ─────────────

    // 服务器资产工具
    if ctx.ops_server_handler.is_some() {
        categories.push(build_category(
            &ToolCategoryType::OPS_SERVER,
            ops_server::build_ops_server_tools(ctx),
            permission_map,
        ));
    }

    // 监控告警工具
    if ctx.ops_monitor_handler.is_some() {
        categories.push(build_category(
            &ToolCategoryType::OPS_MONITOR,
            ops_monitor::build_ops_monitor_tools(ctx),
            permission_map,
        ));
    }

    // 远程执行工具
    if ctx.ops_exec_handler.is_some() {
        categories.push(build_category(
            &ToolCategoryType::OPS_EXEC,
            ops_exec::build_ops_exec_tools(ctx),
            permission_map,
        ));
    }

    // 远程文件工具
    if ctx.ops_file_handler.is_some() {
        categories.push(build_category(
            &ToolCategoryType::OPS_FILE,
            ops_file::build_ops_file_tools(ctx),
            permission_map,
        ));
    }

    // 远程备份管理工具
    if ctx.ops_backup_handler.is_some() {
        categories.push(build_category(
            &ToolCategoryType::OPS_BACKUP,
            ops_backup::build_ops_backup_tools(ctx),
            permission_map,
        ));
    }

    // 服务查询命令工具
    if ctx.ops_service_cmd_handler.is_some() {
        categories.push(build_category(
            &ToolCategoryType::OPS_SERVICE_CMD,
            ops_service_cmd::build_ops_service_cmd_tools(ctx),
            permission_map,
        ));
    }

    // ── 扩展与辅助 ────────────────────────────────────────────

    // MCP 服务器配置工具（handler 缺失时 build fn 返回空，由末尾 retain 兜底隐藏分类）
    categories.push(build_category(
        &ToolCategoryType::MCP_SERVER_CONFIG,
        mcp_server::build_tools(ctx),
        permission_map,
    ));

    // 其他工具（密钥列表 + 数学计算 + 当前时间）
    let mut other_tools = local::build_key_tools(ctx);
    other_tools.extend(calculator::build_tools(ctx));
    other_tools.extend(time::build_tools(ctx));
    categories.push(build_category(
        &ToolCategoryType::OTHER,
        other_tools,
        permission_map,
    ));

    // MCP 工具（每个已连接的 MCP Server 一个分类）
    categories.extend(mcp::build_categories(ctx));

    // 过滤掉没有工具的空分类
    categories.retain(|c| !c.tools.is_empty());
    categories
}

/// 构建单个工具分类
///
/// 按 `No` 权限过滤工具，并将工具包装为带来源信息的 [`SourcedTool`]。
fn build_category(
    category_type: &ToolCategoryType,
    tools: Vec<Arc<dyn FunctionTool>>,
    permission_map: &HashMap<String, ToolPermissionType>,
) -> ToolCategory {
    build_dynamic_category(
        category_type.category_id,
        category_type.display_name,
        category_type.description,
        tools,
        permission_map,
    )
}

/// 构建动态工具分类（如 MCP Server 分类，分类信息来自运行时数据）
pub(crate) fn build_dynamic_category(
    category_id: &str,
    display_name: &str,
    description: &str,
    tools: Vec<Arc<dyn FunctionTool>>,
    permission_map: &HashMap<String, ToolPermissionType>,
) -> ToolCategory {
    let definitions: Vec<ToolDefinition> = tools
        .into_iter()
        .filter(|tool| {
            let permission = permission_map.get(tool.name());
            permission != Some(&ToolPermissionType::No)
        })
        .map(|tool| {
            let sourced =
                Arc::new(SourcedTool::new(tool, category_id, display_name)) as Arc<dyn FunctionTool>;
            ToolDefinition::new(sourced)
        })
        .collect();

    ToolCategory {
        category_id: category_id.to_string(),
        name: display_name.to_string(),
        desc: description.to_string(),
        tools: definitions,
    }
}

// ─── 参数校验助手 ────────────────────────────────────────────

/// 提取必填字符串参数，缺失或为空时返回失败结果
pub(crate) fn require_str<'a>(
    arguments: &'a Value,
    key: &str,
    executor_id: &str,
) -> Result<&'a str, FunctionToolResult> {
    match arguments
        .get(key)
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
    {
        Some(s) => Ok(s),
        None => Err(FunctionToolResult::failure(
            format!("Missing required parameter: {}", key),
            executor_id,
        )),
    }
}

// ─── 工具分类元数据（无需 handler 依赖） ─────────────────────

/// 工具元数据（仅名称和描述）
pub struct ToolMeta {
    pub name: &'static str,
    pub description: &'static str,
}

/// 工具分类元数据
pub struct ToolCategoryMeta {
    pub category_id: &'static str,
    pub category_name: &'static str,
    pub description: &'static str,
    pub tools: Vec<ToolMeta>,
}

/// 获取所有工具分类的元数据（不依赖 handler）
///
/// 对应 Java: `ToolCategoryLoader.getToolCategories()` 无参版本
///
/// 返回静态的工具分类和工具名称/描述列表，供前端渲染权限配置树。
pub fn get_tool_categories_metadata() -> Vec<ToolCategoryMeta> {
    vec![
        ToolCategoryMeta {
            category_id: "skillRead",
            category_name: "技能读取",
            description: "查询/检索/安装远程技能，查看技能详情与资源，同步技能资源到本地目录（searchSkill, queryRemoteSkills, getSkill, getSkillResource, installRemoteSkill, loadSkillToFiles 等）",
            tools: vec![
                ToolMeta { name: "loadSkillToFiles", description: "将数据库中的技能资源同步到本地文件目录；需要直接在文件系统访问技能文件时使用" },
                ToolMeta { name: "queryRemoteSkills", description: "按关键字模糊搜索远程技能仓库中的可用技能；需要引入新能力时先搜索是否已有现成技能" },
                ToolMeta { name: "getSkill", description: "根据技能 ID 获取技能概要（名称、描述、资源文件清单）；调用后技能正文（SKILL.md）会在下一步自动注入上下文，届时按正文指导行动" },
                ToolMeta { name: "getSkillResource", description: "获取指定技能资源文件的内容；读取技能正文（SKILL.md）之外的资源文件（脚本、模板等）时使用" },
                ToolMeta { name: "installRemoteSkill", description: "下载并安装远程技能到本地；确认要使用某个远程技能后调用" },
                ToolMeta { name: "searchSkill", description: "混合检索本地技能（分词检索 + 向量检索）；不确定技能 ID、按需求查找可用技能时使用" },
            ],
        },
        ToolCategoryMeta {
            category_id: "skillWrite",
            category_name: "技能写入",
            description: "新增/删除技能，更新技能基本信息、正文内容与资源文件（addSkill, updateSkillInfo, updateSkillContent, deleteSkill, updateSkillResource 等）",
            tools: vec![
                ToolMeta { name: "addSkill", description: "创建新技能（名称、描述）；技能正文需再用 updateSkillContent 写入" },
                ToolMeta { name: "updateSkillInfo", description: "更新技能基本信息（名称和描述）" },
                ToolMeta { name: "updateSkillContent", description: "更新技能正文内容（SKILL.md）" },
                ToolMeta { name: "deleteSkill", description: "根据 ID 删除技能及其资源" },
                ToolMeta { name: "updateSkillResource", description: "更新技能资源文件内容；修改技能内具体资源文件时使用" },
            ],
        },
        ToolCategoryMeta {
            category_id: "graphRead",
            category_name: "长期记忆读取",
            description: "检索记忆图谱节点，按 ID 查看节点详情、内容与子节点列表，回溯对话摘要对应的原文记录（graphQuery, graphGetNodeById, graphGetNodeContentById, graphGetChildNodeList, graphGetRawMemory 等）",
            tools: vec![
                ToolMeta { name: "graphGetChildNodeList", description: "获取长期记忆中某节点的直接子节点列表，浏览分类下的子记忆" },
                ToolMeta { name: "graphGetNodeById", description: "根据 ID 获取长期记忆中的节点详情，查看某条历史记忆的完整信息" },
                ToolMeta { name: "graphGetNodeContentById", description: "根据 ID 获取长期记忆节点的内容字段，快速查看某条记忆的具体内容" },
                ToolMeta { name: "graphQuery", description: "混合检索（分词+向量）长期记忆知识图谱中的节点，回忆与当前任务相关的历史信息；命中内容可能不完整时可开启 expandNeighbors 扩展相邻节点" },
                ToolMeta { name: "graphGetRawMemory", description: "根据节点 ID 拉取对话摘要节点对应的原始对话记录；摘要不够详细、需要核对原文细节时使用" },
            ],
        },
        ToolCategoryMeta {
            category_id: "graphWrite",
            category_name: "长期记忆写入",
            description: "新增/更新/逻辑删除/替代图谱节点，添加/删除节点关系边，更新节点内容（graphAddNode, graphUpdateNode, graphLogicDeleteNode, graphSupersedeNode, graphAddEdge, graphDeleteEdge 等）",
            tools: vec![
                ToolMeta { name: "graphAddNode", description: "在长期记忆知识图谱中新增节点，用于记住用户偏好、重要事实、经验教训等需要跨会话保留的信息" },
                ToolMeta { name: "graphUpdateNode", description: "更新长期记忆中节点的基础信息（名称或描述），修改某条历史记忆的摘要" },
                ToolMeta { name: "graphLogicDeleteNode", description: "逻辑删除长期记忆中的节点，移除不再需要的历史记忆" },
                ToolMeta { name: "graphSupersedeNode", description: "用新内容替代既有节点：旧节点标记失效并保留历史，新节点挂在同一父节点下并建立「替代」关系；修正或更新事实时使用" },
                ToolMeta { name: "graphAddEdge", description: "在长期记忆知识图谱中为两个节点添加边（关系），建立记忆之间的关联" },
                ToolMeta { name: "graphDeleteEdge", description: "删除长期记忆中两个节点之间的边（关系），解除记忆关联" },
                ToolMeta { name: "graphUpdateNodeContentById", description: "根据 ID 更新长期记忆节点的内容字段，修改某条记忆的具体内容" },
            ],
        },
        ToolCategoryMeta {
            category_id: "todoItemManager",
            category_name: "待办事项管理",
            description: "新增/更新/删除/查询/完成待办（addTodoItem, updateTodoItem, deleteTodoItem, listTodoItem, completeTodoItem 等）",
            tools: vec![
                ToolMeta { name: "addTodoItem", description: "新增一条待办事项；开始执行多步骤任务前，用它拆分并记录待办步骤" },
                ToolMeta { name: "updateTodoItem", description: "根据 ID 更新待办事项的标题和内容" },
                ToolMeta { name: "deleteTodoItem", description: "根据 ID 删除待办事项" },
                ToolMeta { name: "getTodoItem", description: "根据 ID 获取待办事项详情" },
                ToolMeta { name: "listTodoItem", description: "列出全部待办事项；安排工作或核对进度时先调用它了解当前待办" },
                ToolMeta { name: "completeTodoItem", description: "将指定待办标记为完成；任务收尾前先用 listTodoItem 核对是否全部完成" },
            ],
        },
        ToolCategoryMeta {
            category_id: "scheduleTaskManager",
            category_name: "定时任务管理",
            description: "新增/更新/删除/查询定时任务，调整 cron 触发表达式（addScheduleTask, updateScheduleTask, updateScheduleTaskCron, listScheduleTask 等）",
            tools: vec![
                ToolMeta { name: "addScheduleTask", description: "新增定时任务，按 cron 表达式周期触发执行；用户要求定时或周期性执行任务时使用" },
                ToolMeta { name: "updateScheduleTask", description: "更新定时任务的基本信息（名称、任务内容），不涉及触发时间" },
                ToolMeta { name: "updateScheduleTaskCron", description: "仅更新定时任务的 cron 触发表达式，其余信息不变；只需调整触发时间时使用" },
                ToolMeta { name: "deleteScheduleTask", description: "根据 ID 删除定时任务" },
                ToolMeta { name: "getScheduleTask", description: "根据 ID 获取定时任务详情" },
                ToolMeta { name: "listScheduleTask", description: "列出全部定时任务；新增或调整定时任务前先调用它核对已有任务，避免重复" },
            ],
        },
        ToolCategoryMeta {
            category_id: "network",
            category_name: "网络访问",
            description: "发送 HTTP 请求，抓取网页内容，搜索互联网信息；查询知识、新闻、文档等信息时优先使用本分类，比浏览器工具更轻量高效（httpRequest, fetchWebPage, searchWeb 等）",
            tools: vec![
                ToolMeta { name: "httpRequest", description: "发送 HTTP 请求并返回响应结果" },
                ToolMeta { name: "fetchWebPage", description: "抓取指定 URL 网页并转换为可读文本；已知网址、需要获取页面正文内容时优先使用，比浏览器工具更轻量高效" },
                ToolMeta { name: "searchWeb", description: "在互联网上搜索信息；查询知识、新闻、技术文档等首选，无需打开浏览器，直接返回搜索结果摘要与链接" },
            ],
        },
        ToolCategoryMeta {
            category_id: "localFile",
            category_name: "本地文件",
            description: "搜索代码与文件，按行读取文件片段，读取图片到上下文，写入/替换/删除文件，查看目录树与文件内容树（searchCode, readFileRange, readPicture, glob, grep, setFileContent, deleteFile, getDirectoryTree 等）",
            tools: vec![
                ToolMeta { name: "searchCode", description: "按关键字搜索代码（大小写不敏感子串匹配），每文件返回首条命中的代码片段；不确定确切关键字、需要查找代码位置时使用" },
                ToolMeta { name: "readFileRange", description: "按精确行号读取文件片段，默认 50 行，单次最多 200 行；已知大致位置后读取具体内容时使用" },
                ToolMeta { name: "readPicture", description: "读取本地图片文件并加载到上下文，加载后即可直接看到并分析图片内容" },
                ToolMeta { name: "glob", description: "按 Glob 模式搜索文件（如 **/*.rs）；按文件名或扩展名定位文件时使用" },
                ToolMeta { name: "grep", description: "递归搜索文件内容，返回 path:line:content 格式，支持正则表达式；按关键字或模式定位代码位置时使用" },
                ToolMeta { name: "setFileContent", description: "设置文件内容：不指定行号时整文件写入或覆盖（文件不存在时自动创建）；指定 startLine/endLine 时仅替换对应行范围，其余内容保持不变" },
                ToolMeta { name: "replaceFileContent", description: "按文本匹配替换文件内容；局部修改已有文件时使用，oldText 需在文件中精确匹配" },
                ToolMeta { name: "deleteFile", description: "删除指定文件（仅文件，不能删除目录），相对路径按工作空间解析；删除前会自动备份，仅限工作空间内的文件" },
                ToolMeta { name: "deleteDirectory", description: "删除指定目录，默认仅删除空目录，recursive 为 true 时递归删除全部内容（删除前会自动备份）；仅限工作空间内的目录" },
                ToolMeta { name: "getDirectoryTree", description: "获取指定绝对路径的目录树结构；了解项目或目录布局时使用" },
                ToolMeta { name: "getContentTree", description: "提取文件内容树结构（类/方法/标题）；无需读取全文即可快速了解文件结构，处理大文件时优先使用" },
            ],
        },
        ToolCategoryMeta {
            category_id: "scriptExecute",
            category_name: "脚本执行",
            description: "执行/停止本地终端命令，查看命令控制台输出（runCommand, getCurrentConsoleOutput, stopCurrentCommand 等）",
            tools: vec![
                ToolMeta { name: "runCommand", description: "在本地执行终端命令；需要构建、运行脚本或执行系统命令时使用。禁止用于文件创建/修改/删除/移动（会被拦截），文件操作请用专用文件工具" },
                ToolMeta { name: "getCurrentConsoleOutput", description: "获取指定执行器的控制台输出；命令执行后查看其输出时使用" },
                ToolMeta { name: "stopCurrentCommand", description: "停止正在运行的命令；命令卡死或不再需要时调用" },
            ],
        },
        ToolCategoryMeta {
            category_id: "fileBackup",
            category_name: "文件备份恢复",
            description: "查询文件操作备份历史，查看备份版本内容，将备份版本恢复到原路径（listFileBackups, getFileBackupContent, restoreFileBackup）",
            tools: vec![
                ToolMeta { name: "listFileBackups", description: "列出文件操作备份历史；省略 conversationId 时返回当前任务下所有会话的备份条目，可用 filePath 子串过滤定位某文件" },
                ToolMeta { name: "getFileBackupContent", description: "读取指定备份版本内容（old=变更前，new=变更后）；新增文件无 old、删除文件无 new" },
                ToolMeta { name: "restoreFileBackup", description: "将指定备份版本恢复到原文件路径；恢复前会再备份一次当前内容，可二次撤销；恢复会覆盖现有文件，谨慎使用" },
            ],
        },
        ToolCategoryMeta {
            category_id: "codeGraph",
            category_name: "代码图谱",
            description: "符号级代码检索与索引管理，搜索/查看代码符号，获取文件符号列表，重建代码知识图谱（codeSearchSymbols, codeGetSymbol, codeGetFileSymbols, codeRebuildGraph）",
            tools: vec![
                ToolMeta { name: "codeSearchSymbols", description: "符号级代码检索：按关键词搜索代码知识图谱中的函数/类/方法等符号；已知符号大致名称、需要定位定义位置与签名时使用" },
                ToolMeta { name: "codeGetSymbol", description: "根据符号 ID 获取符号详情（含签名、文档、源位置）" },
                ToolMeta { name: "codeGetFileSymbols", description: "获取指定文件内的全部代码符号（按行号有序）；快速了解文件结构时使用" },
                ToolMeta { name: "codeRebuildGraph", description: "重新生成代码知识图谱：清空并全量重建当前工作区的代码索引，用户要求重建/重新生成 codegraph 时使用；耗时操作" },
            ],
        },
        ToolCategoryMeta {
            category_id: "mcpServerConfig",
            category_name: "MCP 服务器管理",
            description: "查询/新增/修改/删除 MCP 服务器配置，管理服务器启停；新增或启用的服务器其远程工具在下一次会话中可用（listMcpServers, getMcpServer, addMcpServer, updateMcpServer, deleteMcpServer 等）",
            tools: vec![
                ToolMeta { name: "listMcpServers", description: "列出全部 MCP 服务器配置（含启用状态、连接状态、工具数量）；新增或修改前先调用它核对已有服务器" },
                ToolMeta { name: "getMcpServer", description: "根据 ID 获取 MCP 服务器配置详情" },
                ToolMeta { name: "addMcpServer", description: "新增 MCP 服务器配置（stdio 本地命令或 http 远程服务）；enabled 为 true 时会自动触发连接，其远程工具在下一次会话中可用" },
                ToolMeta { name: "updateMcpServer", description: "根据 ID 更新 MCP 服务器配置（含启停切换，更新会整体覆盖配置，先调用 getMcpServer 获取当前值）；启用时按新配置重连，禁用时断开连接，远程工具变更在下一次会话中生效" },
                ToolMeta { name: "deleteMcpServer", description: "根据 ID 删除 MCP 服务器配置；会先断开连接再删除，属于破坏性操作，执行前请确认" },
            ],
        },
        ToolCategoryMeta {
            category_id: "other",
            category_name: "其他",
            description: "数学计算、密钥列表、当前时间等辅助工具（calculate, getSecretKeyList, getCurrentTime 等）",
            tools: vec![
                ToolMeta { name: "getSecretKeyList", description: "获取密钥列表（仅 ID、名称、描述），不包含密钥值" },
                ToolMeta { name: "calculate", description: "计算数学表达式，支持 +、-、*、/、^（幂）和括号，如 \"(100+200)*3/4\"；需要精确数值计算时使用" },
                ToolMeta { name: "getCurrentTime", description: "获取当前本地时间，返回年月日时分秒（格式：YYYY-MM-DD HH:MM:SS）" },
            ],
        },
        ToolCategoryMeta {
            category_id: "userCommunication",
            category_name: "用户交互与消息",
            description: "向用户提问并等待回答，通过指定通道向用户发送消息，向用户提供文件下载（askUser, multiChannelChat, offerFileDownload 等）",
            tools: vec![
                ToolMeta { name: "askUser", description: "当任务处理需要向用户提问以获取必要信息时，向用户提出一个问题并等待回答。调用后你会暂停并等待用户回复，用户回复后继续处理任务。尽可能让用户做选择题而不是输入答案：只要答案可以预判或枚举，必须通过 options 提供选项；仅当答案完全开放、无法预判时才不提供 options。一次调用只提一个问题；多个选项用 options 参数承载，多个问题在获得回答后再继续提。" },
                ToolMeta { name: "multiChannelChat", description: "通过指定通道向用户发送消息；通道编码：weixin（微信）、wecom（企业微信）、feishu（飞书）；需要主动跨通道触达用户时使用，如定时提醒、任务完成通知" },
                ToolMeta { name: "offerFileDownload", description: "当需要向用户提供一个可下载的文件时调用此工具。传入文件的绝对路径，系统会验证文件存在性并将文件信息展示给用户供其下载。" },
            ],
        },
        ToolCategoryMeta {
            category_id: "subAgentWork",
            category_name: "子智能体",
            description: "调用子智能体处理特定任务，创建/删除临时子智能体，搜索任务相关背景信息（callSubAgent, addVirtualSubAgent, deleteVirtualSubAgent, searchContext 等）",
            tools: vec![
                ToolMeta { name: "callSubAgent", description: "调用子智能体来处理特定任务。子智能体是拥有特定技能和角色的专用智能体。" },
                ToolMeta { name: "addVirtualSubAgent", description: "创建一个临时（虚拟）子智能体，指定名称、角色、描述和可用的工具分类；创建后可通过 callSubAgent 委派任务给它，任务完成后用 deleteVirtualSubAgent 删除" },
                ToolMeta { name: "deleteVirtualSubAgent", description: "根据 ID 删除临时（虚拟）子智能体；任务完成后用于清理不再需要的子智能体" },
                ToolMeta { name: "searchContext", description: "从长期记忆、技能、待办事项、定时任务和本地文件中搜索对当前任务有帮助的背景信息" },
            ],
        },
        ToolCategoryMeta {
            category_id: "browser",
            category_name: "浏览器操作",
            description: "需要与网页进行交互操作时使用，如点击按钮、填写表单、截图、执行 JS 等；仅查询网页信息时请优先使用『网络访问』分类（openTab, navigateTo, clickElement, typeText, takeScreenshot 等）",
            tools: vec![
                ToolMeta { name: "openTab", description: "打开指定 URL 的网页标签页" },
                ToolMeta { name: "closeTab", description: "关闭指定标签页" },
                ToolMeta { name: "listTabs", description: "列出当前所有打开的标签页" },
                ToolMeta { name: "navigateTo", description: "导航标签页到指定 URL" },
                ToolMeta { name: "scrollTo", description: "滚动页面到指定坐标" },
                ToolMeta { name: "clickElement", description: "点击页面上的元素" },
                ToolMeta { name: "typeText", description: "在输入框中输入文字" },
                ToolMeta { name: "getPageText", description: "获取页面文本内容" },
                ToolMeta { name: "takeScreenshot", description: "对页面进行截图" },
                ToolMeta { name: "executeScript", description: "在页面中执行 JavaScript 并返回结果" },
                ToolMeta { name: "getElementInfo", description: "获取页面元素的详细信息（标签名、文本、属性、位置等）" },
            ],
        },
        ToolCategoryMeta {
            category_id: "skin",
            category_name: "皮肤管理",
            description: "生成/修改界面皮肤，列出与查看已安装皮肤，应用皮肤后前端即时热更新生效（applySkin, listSkins, getSkin）",
            tools: vec![
                ToolMeta { name: "applySkin", description: "生成或修改界面皮肤：传入完整 skin.json 内容，安装到皮肤目录并可选设为当前皮肤，前端即时热更新生效" },
                ToolMeta { name: "listSkins", description: "列出已安装的全部皮肤（id/name/version/是否为当前皮肤），生成皮肤前用于避免 id 冲突" },
                ToolMeta { name: "getSkin", description: "获取指定皮肤的完整 skin.json 内容，用于在现有皮肤基础上修改" },
            ],
        },
        ToolCategoryMeta {
            category_id: "multimedia",
            category_name: "多媒体生成",
            description: "根据提示词生成图片或视频，返回生成结果 URL（generateImage 等）",
            tools: vec![
                ToolMeta { name: "generateImage", description: "根据提示词生成图片，支持指定尺寸、数量和画质，返回生成的图片 URL" },
            ],
        },
        ToolCategoryMeta {
            category_id: "server",
            category_name: "服务器资产",
            description: "查询服务器资产列表与详情，新增/修改/删除服务器资产，SSH 连接测试（listServers, getServer, addServer, updateServer, removeServer, testConnection）",
            tools: vec![
                ToolMeta { name: "listServers", description: "查询服务器资产列表与实时状态（名称/地址/系统/标签/资源水位）；了解集群规模或按标签定位目标服务器时使用" },
                ToolMeta { name: "getServer", description: "查询单台服务器详情（连接信息、最新指标、最近操作）" },
                ToolMeta { name: "addServer", description: "新增服务器资产（写入后自动做 SSH 连接测试与系统识别）；确认执行类操作，需经用户人工确认" },
                ToolMeta { name: "updateServer", description: "修改服务器资产信息（标签、位置、连接参数）；不影响主机本身；确认执行类操作，需经用户人工确认" },
                ToolMeta { name: "removeServer", description: "删除服务器资产（同时清理其指标与告警数据，审计保留）；不可逆，执行前需向用户说明并经人工确认" },
                ToolMeta { name: "testConnection", description: "对指定服务器发起 SSH 连接测试，返回连通性、延迟与系统发行版" },
            ],
        },
        ToolCategoryMeta {
            category_id: "monitor",
            category_name: "监控告警",
            description: "查询服务器指标采样序列、集群总览与告警列表，巡检发现异常时上报告警（queryMetrics, getClusterOverview, listAlerts, reportAlert）",
            tools: vec![
                ToolMeta { name: "queryMetrics", description: "查询指定服务器的指标采样序列（CPU/内存/磁盘/网络/负载）" },
                ToolMeta { name: "getClusterOverview", description: "获取集群总览（服务器总数、在线/告警/离线分布、平均资源水位、TOP 占用主机）；回答整体状况类问题时优先使用" },
                ToolMeta { name: "listAlerts", description: "查询告警列表，默认仅未恢复告警" },
                ToolMeta { name: "reportAlert", description: "巡检发现服务/主机异常时上报告警，自动触发原因排查；仅落库一行告警，直接执行无需人工确认" },
            ],
        },
        ToolCategoryMeta {
            category_id: "exec",
            category_name: "远程执行",
            description: "在目标服务器执行/停止 shell 命令并获取输出；所有命令经五级风险分级与人工确认流，全部写入审计（execCommand, getExecOutput, stopExec）",
            tools: vec![
                ToolMeta { name: "execCommand", description: "在目标服务器执行 shell 命令；多台服务器时逐台执行并汇总结果。每条命令执行前必经 low 档模型生成命令解释与五级危险等级并展示在命令审查卡：非常危险直接拦截；其余所有等级（含无风险）一律经用户人工确认后才执行，等级与解释仅供确认决策参考。执行超过约 2 分钟转入后台并返回 executorId" },
                ToolMeta { name: "getExecOutput", description: "获取后台执行中/已完成命令的输出（对标本地 getCurrentConsoleOutput）" },
                ToolMeta { name: "stopExec", description: "停止指定后台执行中的命令（远程发送 SIGTERM）" },
            ],
        },
        ToolCategoryMeta {
            category_id: "file",
            category_name: "远程文件",
            description: "读取远程文件与日志、列出远程目录、写入/删除远程文件；写删前自动备份原文件（readRemoteFile, queryLogs, listRemoteDir, writeRemoteFile, deleteRemoteFile）",
            tools: vec![
                ToolMeta { name: "readRemoteFile", description: "读取远程服务器文本文件内容（单次最大返回 64KB，超出截断）" },
                ToolMeta { name: "queryLogs", description: "读取远程日志文件末尾 N 行（tail 语义），排查看日志时使用" },
                ToolMeta { name: "listRemoteDir", description: "列出远程目录内容（名称/类型/大小/修改时间）" },
                ToolMeta { name: "writeRemoteFile", description: "写入远程文本文件内容（全量覆盖，单次最大 64KB）；写入前自动备份原文件到本地备份区（4.6），备份失败中止写入；经 4.5 人工确认流执行" },
                ToolMeta { name: "deleteRemoteFile", description: "删除远程服务器上的单个文件（目录删除走 execCommand）；删除前自动备份原文件到本地备份区（4.6），备份失败中止删除；经 4.5 人工确认流执行" },
            ],
        },
        ToolCategoryMeta {
            category_id: "backup",
            category_name: "远程备份管理",
            description: "查询远程文件备份历史，查看备份版本内容，将备份版本恢复写回来源服务器（listRemoteBackups, getRemoteBackupContent, restoreRemoteBackup）",
            tools: vec![
                ToolMeta { name: "listRemoteBackups", description: "查询远程文件备份历史（变更类型/时间/累计修改次数）；回答「这个文件之前改过吗、改过几次」类问题时使用" },
                ToolMeta { name: "getRemoteBackupContent", description: "读取指定备份版本的内容（old = 变更前，new = 变更后；超过 200 行截断）" },
                ToolMeta { name: "restoreRemoteBackup", description: "将备份版本恢复写回来源服务器的原路径；恢复前先把远程当前内容再备份一次（保证可逆），经 4.5 人工确认流执行" },
            ],
        },
        ToolCategoryMeta {
            category_id: "serviceCmd",
            category_name: "服务查询命令",
            description: "获取常见服务（nginx/mysql/redis/docker/k8s 等）的只读查询命令清单，配合 execCommand 诊断服务（getServiceQueryCommands）",
            tools: vec![
                ToolMeta { name: "getServiceQueryCommands", description: "获取指定服务类型的常用只读查询命令清单（状态/进程/端口/日志/配置校验），按用途分组返回；诊断某服务前先取命令备选，再经 execCommand 逐条执行" },
            ],
        },
        ToolCategoryMeta {
            category_id: "computerUse",
            category_name: "桌面控制",
            description: "通过无障碍 API 读取桌面 UI 结构树，与窗口和元素交互（getDesktopTree, getAccessibilityTree, findElements, clickUIElement, typeUIText, keyboardHotkey 等）",
            tools: vec![
                ToolMeta { name: "getDesktopTree", description: "获取桌面顶层窗口列表，返回所有可见窗口的信息" },
                ToolMeta { name: "getAccessibilityTree", description: "获取指定窗口的无障碍结构树，返回 UI 元素的角色、名称、值、位置等结构化信息" },
                ToolMeta { name: "findElements", description: "按角色、名称或文本模糊搜索 UI 元素，返回匹配的元素列表" },
                ToolMeta { name: "clickUIElement", description: "点击指定的无障碍元素（按钮、链接等）" },
                ToolMeta { name: "typeUIText", description: "向当前焦点元素输入文字" },
                ToolMeta { name: "keyboardHotkey", description: "按下组合键，如 Ctrl+C 复制、Ctrl+V 粘贴" },
                ToolMeta { name: "keyboardKeyPress", description: "按下单个键，如 enter、tab、escape" },
                ToolMeta { name: "scrollElement", description: "滚动指定的无障碍元素（列表、文本区域等）" },
                ToolMeta { name: "setElementValue", description: "设置元素的值（如文本框内容、滑块位置等）" },
            ],
        },

    ]
}
