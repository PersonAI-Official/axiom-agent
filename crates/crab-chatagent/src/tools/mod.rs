//! 工具实现模块
//!
//! 对应 Java: `chatagent/agent/tools/` 包
//!
//! 包含所有具体函数工具的实现，按分类组织：
//! - 本地文件操作 ([`local`])
//! - 待办事项管理 ([`todo`])
//! - 定时任务管理 ([`schedule`])
//! - 子智能体管理 ([`sub_agent`])
//! - 技能管理 ([`skill`])
//! - 记忆图谱操作 ([`graph`])
//! - 用户交互与多通道消息 ([`interaction`])
//! - 网络访问 ([`http`])
//! - 数学计算 ([`calculator`])
//! - 皮肤管理 ([`skin`])
//! - 看板组件 ([`widget`])
//! - MCP 服务器配置管理 ([`mcp_server`])
//! - 服务器运维 ([`ops_server`] / [`ops_monitor`] / [`ops_exec`] / [`ops_file`] / [`ops_backup`] / [`ops_datasource`])
//! - 可观测（指标 + 链路） ([`observability`])

use std::collections::HashMap;
use std::sync::Arc;

use crab_chatmodel::{ChatAiModelConfig, FunctionTool, FunctionToolParam, FunctionToolResult};
use crab_reactmodel::{ToolCategory, ToolDefinition, ToolPermissionType};
use serde_json::Value;

use crate::handler::{
    AgentSiteHandler, EmbeddingProvider, HttpExecHandler, McpHandler,
    McpServerConfigHandler, MemoryGraphHandler, MemoryOriHandler, MultiChannelHandler,
    MultimediaHandler, OpsBackupHandler, OpsDatasourceHandler, OpsExecHandler, OpsFileHandler,
    OpsMonitorHandler, OpsObservabilityHandler, OpsResourceHandler, OpsServerHandler,
    ScheduleHandler, SearchClient,
    SkillHandler, SkinEventHandler, SubAgentChatHandler, SubAgentHandler, TodoHandler,
    ToolLocalExecHandler, WebFetchHandler, WidgetEventHandler, WidgetHandler,
};
use crate::usage::UsageLevel;

pub mod calculator;
pub mod graph;
pub mod http;
pub mod interaction;
pub mod local;
pub mod mcp;
pub mod mcp_server;
pub mod multimedia;
pub mod observability;
pub mod ops_backup;
pub mod ops_datasource;
pub mod ops_exec;
pub mod ops_file;
pub mod ops_monitor;
pub mod ops_resource;
pub mod ops_server;
pub mod schedule;
pub mod skill;
pub mod skin;
pub mod sub_agent;
pub mod time;
pub mod todo;
pub mod widget;

pub use calculator::CalculateTool;
pub use graph::{
    GraphAddEdgeTool, GraphAddNodeTool, GraphDeleteEdgeTool, GraphGetChildNodeListTool,
    GraphGetNodeByIdTool, GraphGetNodeContentByIdTool, GraphGetRawMemoryTool,
    GraphLogicDeleteNodeTool, GraphQueryTool, GraphUpdateNodeContentByIdTool, GraphUpdateNodeTool,
};
pub use http::{FetchWebPageTool, HttpRequestTool, SearchWebTool};
pub use interaction::{AskUserTool, MultiChannelChatTool, OfferFileDownloadTool};
pub use local::{
    CopyFileTool, CreateFileTool, DeleteDirectoryTool, DeleteFileTool, EditFileByReplaceTool,
    GetContentTreeTool, GetCurrentConsoleOutputTool, GetDirectoryTreeTool, GetFileStatTool,
    GetSecretKeyListTool, GlobTool, GrepTool, MoveFileTool, ReadFileRangeTool, ReadPictureTool,
    RecognizeImageTool, RunCommandTool, SearchCodeTool, SetFileContentTool, StopCurrentCommandTool,
    WaitCurrentCommandTool,
};
pub use mcp::{dedup_display_name, mcp_display_name, McpToolProxy};
pub use mcp_server::{
    AddMcpServerTool, DeleteMcpServerTool, GetMcpServerTool, ListMcpServersTool,
    UpdateMcpServerTool,
};
pub use multimedia::GenerateImageTool;
pub use observability::{
    CreateMetricSourceTool, CreateTraceSourceTool, ListMetricSourcesTool, ListMetricTagsTool,
    ListTraceSourcesTool, QueryPromqlTool, QueryTraceByIdTool, SearchTracesTool,
    UpdateMetricSourceTool, UpdateTraceSourceTool,
};
pub use ops_backup::{GetRemoteBackupContentTool, ListRemoteBackupsTool, RestoreRemoteBackupTool};
pub use ops_datasource::{
    AddDatasourceTool, DescribeTableTool, ExecSqlTool, GetDatasourceTool, KillSessionTool,
    ListDatasourcesTool, ListSessionsTool, ListTablesTool, QueryDatasourceMetricsTool,
    QueryDeadlocksTool, QuerySlowSqlTool, SetMaxConnectionsTool, TestDatasourceTool,
    UpdateDatasourceTool,
};
pub use ops_exec::{ExecCommandTool, GetExecOutputTool, StopExecTool};
pub use ops_file::{
    DeleteRemoteFileTool, FindRemoteFilesTool, GrepRemoteFileTool, ListRemoteDirTool,
    QueryLogsTool, ReadRemoteFileTool, RegexReplaceRemoteFileTool, WriteRemoteFileTool,
};
pub use ops_monitor::{GetClusterOverviewTool, ListAlertsTool, QueryMetricsTool, ReportAlertTool};
pub use ops_server::{
    AddServerTool, GetServerTool, PageServersTool, RemoveServerTool, SearchServersTool,
    TestServersConnectionTool, UpdateServerTool,
};
pub use ops_resource::{
    AddDependencyTool, AddResourceTool, GetResourceRelationsTool, GetResourceTool,
    ListResourceTypesTool, QueryTopologyTool, RemoveDependencyTool, RemoveResourceTool,
    SearchResourcesTool, TestResourceConnectionTool, UpdateResourceTool,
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
pub use skin::{
    ApplySkinTool, CreateSkinTool, DeleteSkinTool, GetSkinTool, ListSkinsTool, UpdateSkinTool,
};
pub use sub_agent::{
    AddVirtualSubAgentTool, CallSubAgentTool, DeleteVirtualSubAgentTool, SearchContextTool,
};
pub use time::GetCurrentTimeTool;
pub use todo::{
    AddTodoItemTool, CompleteTodoItemTool, GetTodoItemTool, ListTodoItemTool, UpdateTodoItemTool,
};
pub use widget::{
    CreateWidgetTool, DeleteWidgetTool, GetWidgetTool, ListWidgetsTool, UpdateWidgetTool,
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
    pub const OPS_SERVER: Self = Self {
        category_id: "server",
        display_name: "服务器资产",
        description: "分页浏览/检索服务器资产与详情，新增/修改/删除服务器资产，批量 SSH 连接测试（pageServer, searchServer, getServer, addServer, updateServer, removeServer, testServersConnection）",
    };

    pub const OPS_RESOURCE: Self = Self {
        category_id: "resource",
        display_name: "中间件与应用",
        description: "查询/新增/修改/删除中间件与业务应用资产，查看最新指标、告警规则与连接测试（listResourceTypes, searchResources, getResource, addResource, updateResource, removeResource, testResourceConnection）",
    };

    pub const OPS_TOPOLOGY: Self = Self {
        category_id: "topology",
        display_name: "依赖拓扑",
        description: "查询依赖拓扑节点与边（业务依赖 / 部署关系），按服务器或节点类型过滤，查看单资源上下游与同机资源（queryTopology, getResourceRelations, addDependency, removeDependency）",
    };

    pub const OPS_MONITOR: Self = Self {
        category_id: "monitor",
        display_name: "监控告警",
        description: "查询服务器指标采样序列、集群总览与告警列表（含数据库数据源告警，可按资源类型过滤），巡检发现异常时上报告警（queryMetrics, getClusterOverview, listAlerts, reportAlert）",
    };

    pub const OPS_OBSERVABILITY: Self = Self {
        category_id: "observability",
        display_name: "可观测",
        description: "查询外部指标源的 PromQL 时序数据（即时/范围），以及链路（Trace）数据：先列出指标源/链路源清单拿到源编码，再按编码查询（指标与链路查询工具必填 sourceCode）；也可用自然语言创建/修改指标源与链路源（写配置经人工确认后落库，密钥加密且不回显）（listMetricSources, listTraceSources, queryPromql, queryTraceById, searchTraces, listMetricTags, createMetricSource, updateMetricSource, createTraceSource, updateTraceSource）",
    };

    pub const OPS_EXEC: Self = Self {
        category_id: "exec",
        display_name: "远程执行",
        description:
            "在目标服务器执行/停止 shell 命令并获取输出（remoteRunCommand, remoteGetExecOutput, remoteStopExec）",
    };

    pub const OPS_FILE: Self = Self {
        category_id: "file",
        display_name: "远程文件",
        description: "作用于远程服务器的文件工具集（经 SSH 在目标服务器上执行，每个工具必须传 serverId；本机文件请用 local* 工具（localReadFileRange/localCreateFile/localDeleteFile 等），勿混用）：读取远程文件与日志、列出远程目录、按正则查找文件名/搜索内容、下载远程文件到本地、上传本地文件到远程、写入/创建/精确匹配编辑/删除/正则替换远程文件；写删替换前自动备份原文件（remoteReadFile, remoteQueryLogs, remoteListDir, remoteFindFiles, remoteGrepFile, remoteDownloadFile, remoteUploadFile, remoteWriteFile, remoteCreateFile, remoteEditFileByReplace, remoteDeleteFile, remoteRegexReplaceFile）",
    };

    pub const OPS_BACKUP: Self = Self {
        category_id: "backup",
        display_name: "远程备份管理",
        description: "查询远程文件备份历史，查看备份版本内容，将备份版本恢复写回来源服务器（remoteListBackups, remoteGetBackupContent, remoteRestoreBackup）",
    };

    pub const OPS_DATASOURCE: Self = Self {
        category_id: "database",
        display_name: "数据库数据源",
        description: "查询数据源列表与详情、新增/修改数据源（凭证加密入库、自动连接测试）、连接测试、执行 SQL（写/DDL 经风险分级与人工确认，全量审计）、查看表结构与指标序列、会话/死锁/慢 SQL 排查、终止执行线程、设置最大连接数（listDatasources, getDatasource, addDatasource, updateDatasource, testDatasource, execSql, listTables, describeTable, listSessions, queryDeadlocks, querySlowSql, killSession, setMaxConnections, queryDatasourceMetrics）",
    };

    pub const SKILL_READ: Self = Self {
        category_id: "skillRead",
        display_name: "技能读取",
        description: "查询/检索/安装远程技能，查看技能详情与资源，同步技能资源到本地目录（searchSkill, queryRemoteSkills, getSkill, getSkillResource, installRemoteSkill, loadSkillToFiles 等）",
    };

    pub const SKILL_WRITE: Self = Self {
        category_id: "skillWrite",
        display_name: "技能写入",
        description: "新增/删除技能，更新技能基本信息、正文内容与资源文件（addSkill, updateSkillInfo, updateSkillContent, deleteSkill, updateSkillResource, deleteSkillResource 等）",
    };

    pub const GRAPH_READ: Self = Self {
        category_id: "graphRead",
        display_name: "长期记忆读取",
        description: "检索记忆图谱节点，按 ID 查看节点详情、内容与子节点列表，查看/检索节点关系边，回溯对话摘要对应的原文记录（graphQuery, graphGetNodeById, graphGetNodeContentById, graphGetChildNodeList, graphGetRawMemory, graphGetNodeEdges, graphQueryEdges 等）",
    };

    pub const GRAPH_WRITE: Self = Self {
        category_id: "graphWrite",
        display_name: "长期记忆写入",
        description: "新增/更新/逻辑删除/替代图谱节点，添加/删除节点关系边，更新节点内容（graphAddNode, graphUpdateNode, graphLogicDeleteNode, graphSupersedeNode, graphAddEdge, graphDeleteEdge 等）",
    };

    pub const SCRIPT_EXECUTE: Self = Self {
        category_id: "scriptExecute",
        display_name: "本地执行",
        description: "在本机执行/停止终端命令，阻塞等待后台命令完成，查看命令控制台输出（localRunCommand, localWaitCommand, localGetConsoleOutput, localStopCommand 等）；与『远程执行』(exec) 互斥，本机操作不要用 remote* 工具",
    };

    pub const LOCAL_FILE_READ: Self = Self {
        category_id: "localFileRead",
        display_name: "本地文件读取",
        description: "搜索代码与文件，按行读取文件片段，读取/识别图片到上下文，查看目录树与文件内容树，查询文件大小/行数/修改时间（localGetContentTree, localReadFileRange, localSearchCode, localReadPicture, localRecognizeImage, localGlob, localGrep, localGetDirectoryTree, localGetFileStat 等）；读大文件先用 localGetContentTree 看结构定位行号，再用 localReadFileRange 按行读取",
    };

    pub const LOCAL_FILE_WRITE: Self = Self {
        category_id: "localFileWrite",
        display_name: "本地文件写入",
        description: "创建/覆盖/精确匹配编辑/正则替换/移动/复制/删除文件与目录，涉及修改与删除操作，执行前请确认影响范围（localCreateFile, localSetFileContent, localEditFileByReplace, localRegexReplace, localMoveFile, localCopyFile, localDeleteFile, localDeleteDirectory 等）；编辑已存在文件必须先 localReadFileRange 拿到 hash，再用 localEditFileByReplace 携带 expectedHash 编辑",
    };

    pub const OTHER: Self = Self {
        category_id: "other",
        display_name: "其他",
        description: "数学计算、密钥列表、当前时间、图片生成等辅助工具（calculate, getSecretKeyList, getCurrentTime, generateImage 等）",
    };

    pub const USER_COMMUNICATION: Self = Self {
        category_id: "userCommunication",
        display_name: "用户交互与消息",
        description: "通过指定通道向用户发送消息，向用户提供文件下载，将本地静态资源发布为在线网页服务，查询/删除已发布的静态服务（multiChannelChat, offerFileDownload, publishStaticSite, listPublishedSites, deletePublishedSite 等）；publishStaticSite 传入含 index.html 入口的静态资源目录绝对路径，发布到 用户名.personai.chat 二级域名下并返回公网访问 URL，仅发布 html/css/js 等文本资源，图片等二进制资源会被跳过、请使用外链图片",
    };

    pub const TODO_ITEM_MANAGER: Self = Self {
        category_id: "todoItemManager",
        display_name: "待办事项管理",
        description: "新增/更新/查询/完成待办（addTodoItem, updateTodoItem, listTodoItem, completeTodoItem 等）",
    };

    pub const SUB_AGENT_WORK: Self = Self {
        category_id: "subAgentWork",
        display_name: "子智能体",
        description: "调用子智能体处理特定任务，创建/删除临时子智能体，搜索任务相关背景信息（callSubAgent, addVirtualSubAgent, deleteVirtualSubAgent, searchContext 等）",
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

    pub const SKIN: Self = Self {
        category_id: "skin",
        display_name: "皮肤管理",
        description: "新增/修改/删除/激活界面皮肤，列出与查看已安装皮肤，操作后前端即时热更新生效（createSkin, updateSkin, deleteSkin, applySkin, listSkins, getSkin）",
    };

    pub const WIDGET: Self = Self {
        category_id: "widgetBoard",
        display_name: "看板管理",
        description: "创建/修改/删除看板，列出与查看已有看板；看板为整页自包含 HTML（可含多个卡片区块），保存后可从看板管理页打开独立窗口（createBoard, updateBoard, deleteBoard, listBoards, getBoard）",
    };

    pub const MCP_SERVER_CONFIG: Self = Self {
        category_id: "mcpServerConfig",
        display_name: "MCP 服务器管理",
        description: "查询/新增/修改/删除 MCP 服务器配置，管理服务器启停；新增或启用的服务器其远程工具在下一次会话中可用（listMcpServers, getMcpServer, addMcpServer, updateMcpServer, deleteMcpServer 等）",
    };

    /// 所有分类类型（按提示词优先级排序，最常用的排在最前面）
    pub const ALL: &[Self] = &[
        Self::OPS_SERVER,
        Self::OPS_RESOURCE,
        Self::OPS_TOPOLOGY,
        Self::OPS_MONITOR,
        Self::OPS_OBSERVABILITY,
        Self::OPS_EXEC,
        Self::OPS_FILE,
        Self::OPS_BACKUP,
        Self::OPS_DATASOURCE,
        Self::TODO_ITEM_MANAGER,
        Self::LOCAL_FILE_READ,
        Self::LOCAL_FILE_WRITE,
        Self::USER_COMMUNICATION,
        Self::GRAPH_READ,
        Self::GRAPH_WRITE,
        Self::SUB_AGENT_WORK,
        Self::SKILL_READ,
        Self::SKILL_WRITE,
        Self::SCHEDULE_TASK_MANAGER,
        Self::NETWORK,
        Self::SCRIPT_EXECUTE,
        Self::SKIN,
        Self::WIDGET,
        Self::MCP_SERVER_CONFIG,
        Self::OTHER,
    ];

    /// 分类在提示词中的显示优先级（值越小越靠前）
    pub fn sort_order(category_id: &str) -> usize {
        match category_id {
            "server" => 1,
            "monitor" => 2,
            "observability" => 3,
            "exec" => 3,
            "file" => 4,
            "backup" => 5,
            "database" => 6,
            "todoItemManager" => 6,
            "localFileRead" => 7,
            "localFileWrite" => 8,
            "userCommunication" => 9,
            "graphRead" => 10,
            "graphWrite" => 11,
            "subAgentWork" => 11,
            "skillRead" => 12,
            "skillWrite" => 13,
            "scheduleTaskManager" => 14,
            "network" => 15,
            "scriptExecute" => 17,
            "skin" => 19,
            "widgetBoard" => 20,
            "mcpServerConfig" => 21,
            _ => 99,
        }
    }

    /// 虚拟子智能体不可分配的工具集编码
    ///
    /// 这些分类涉及系统级操作或主智能体专属能力，不应暴露给虚拟子智能体。
    pub const SUB_AGENT_FORBIDDEN: &[&str] = &["scheduleTaskManager", "subAgentWork"];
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

    async fn enrich_start_args(&self, arguments: &Value) -> Option<Value> {
        self.inner.enrich_start_args(arguments).await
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
    /// 子智能体处理器
    pub sub_agent_handler: Arc<dyn SubAgentHandler>,
    /// 子智能体对话处理器（可选；注入后注册 callSubAgent/searchContext 工具）
    pub sub_agent_chat_handler: Option<Arc<dyn SubAgentChatHandler>>,
    /// 技能处理器
    pub skill_handler: Arc<dyn SkillHandler>,
    /// 记忆图谱处理器
    pub memory_graph_handler: Arc<dyn MemoryGraphHandler>,
    /// 原始记忆处理器（可选，提供摘要节点的原文回溯）
    pub memory_ori_handler: Option<Arc<dyn MemoryOriHandler>>,
    /// 待办事项处理器
    pub todo_handler: Arc<dyn TodoHandler>,
    /// 互联网检索客户端（可选）
    pub search_client: Option<Arc<dyn SearchClient>>,
    /// HTTP 请求处理器（可选）
    pub http_handler: Option<Arc<dyn HttpExecHandler>>,
    /// 网页抓取处理器（可选）
    pub web_fetch_handler: Option<Arc<dyn WebFetchHandler>>,
    /// 向量嵌入处理器（可选）
    pub embedding_provider: Option<Arc<dyn EmbeddingProvider>>,
    /// MCP 处理器（可选，提供 MCP Server 工具）
    pub mcp_handler: Option<Arc<dyn McpHandler>>,
    /// MCP 服务器配置处理器（可选，提供 MCP 服务器增删改查工具）
    pub mcp_server_config_handler: Option<Arc<dyn McpServerConfigHandler>>,
    /// 皮肤管理器（可选，提供皮肤安装/激活工具）
    pub skin_manager: Option<Arc<crab_skin::SkinManager>>,
    /// 皮肤事件处理器（可选，皮肤变更后通知前端热更新）
    pub skin_event_handler: Option<Arc<dyn SkinEventHandler>>,
    /// 看板组件处理器（可选，提供看板组件创建/修改工具）
    pub widget_handler: Option<Arc<dyn WidgetHandler>>,
    /// 看板组件事件处理器（可选，组件变更后通知前端看板刷新）
    pub widget_event_handler: Option<Arc<dyn WidgetEventHandler>>,
    /// 多媒体生成处理器（可选，提供图片生成工具）
    pub multimedia_handler: Option<Arc<dyn MultimediaHandler>>,
    /// 智能体页面发布处理器（可选，提供静态资源在线发布工具）
    pub agent_site_handler: Option<Arc<dyn AgentSiteHandler>>,
    /// AI 对话模型配置（可选，供图片识别等工具用 low 档模型独立调用）
    pub chat_ai_model_config: Option<ChatAiModelConfig>,
    /// 服务器资产处理器（可选，运维模式服务器资产工具）
    pub ops_server_handler: Option<Arc<dyn OpsServerHandler>>,
    /// 中间件 / 应用与依赖拓扑处理器（可选）
    pub ops_resource_handler: Option<Arc<dyn OpsResourceHandler>>,
    /// 监控告警处理器（可选，运维模式监控告警工具）
    pub ops_monitor_handler: Option<Arc<dyn OpsMonitorHandler>>,
    /// 远程执行处理器（可选，运维模式远程执行工具）
    pub ops_exec_handler: Option<Arc<dyn OpsExecHandler>>,
    /// 远程文件处理器（可选，运维模式远程文件工具）
    pub ops_file_handler: Option<Arc<dyn OpsFileHandler>>,
    /// 远程备份处理器（可选，运维模式备份管理工具）
    pub ops_backup_handler: Option<Arc<dyn OpsBackupHandler>>,
    /// 数据库数据源处理器（可选，运维模式数据源工具）
    pub ops_datasource_handler: Option<Arc<dyn OpsDatasourceHandler>>,
    /// 可观测处理器（可选，高级模式提供 PromQL 指标查询与链路查询工具）
    pub ops_observability_handler: Option<Arc<dyn OpsObservabilityHandler>>,
    /// 工具权限配置 Map
    pub permission_map: HashMap<String, ToolPermissionType>,
    /// 工具权限原始配置值（toolName → "ALLOW"/"ASK"/"DENY"）
    pub tool_permissions: HashMap<String, String>,
    /// 定时巡检会话（operator='agent-cron'）：只做远程服务端监控分析与指标采集，
    /// 剔除本机工具分类（脚本执行/本地文件读写），不监控本机服务
    pub cron_inspection: bool,
    /// 无人值守自动化流程（如告警自动排查/告警分析处理）：
    /// 禁用 askUser 交互工具，避免智能体暂停等待永不到来的用户回答
    pub ask_user_disabled: bool,
    /// 使用等级（system_config 的 usageLevel）：basic/intermediate 裁剪监控告警、
    /// 定时任务、技能与 MCP 分类（advanced=全量，缺省回退）。服务器/数据库指标采集
    /// 全等级运行，queryDatasourceMetrics 亦全等级注册
    pub usage_level: UsageLevel,
    /// 会话记忆范围（可选）：当前会话 ID 与绑定的主机资源。
    /// 供长期记忆检索做「本机优先/跨机降权」与出处标注，修复跨机记忆串台
    pub session_scope: Option<Arc<SessionMemoryScope>>,
}

/// 会话记忆范围：记忆检索/写入时用于判定记忆归属的当前会话基准
#[derive(Debug, Clone, Default)]
pub struct SessionMemoryScope {
    /// 当前会话（quest）ID
    pub quest_id: String,
    /// 当前会话绑定的主机资源 ID 列表（ops_chat_session.server_ids）
    pub server_ids: Vec<String>,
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

    // ── 服务器运维（handler 可用时才构建） ─────────────────────

    // 服务器资产工具
    if ctx.ops_server_handler.is_some() {
        categories.push(build_category(
            &ToolCategoryType::OPS_SERVER,
            ops_server::build_ops_server_tools(ctx),
            permission_map,
        ));
    }

    // 中间件 / 应用资产与依赖拓扑工具（使用等级：仅高级开放，与页面入口一致）
    if ctx.ops_resource_handler.is_some() && ctx.usage_level.at_least(UsageLevel::Advanced) {
        categories.push(build_category(
            &ToolCategoryType::OPS_RESOURCE,
            ops_resource::build_ops_resource_tools(ctx),
            permission_map,
        ));
        categories.push(build_category(
            &ToolCategoryType::OPS_TOPOLOGY,
            ops_resource::build_ops_topology_tools(ctx),
            permission_map,
        ));
    }

    // 监控告警工具（使用等级：仅高级开放）
    if ctx.ops_monitor_handler.is_some() && ctx.usage_level.at_least(UsageLevel::Advanced) {
        categories.push(build_category(
            &ToolCategoryType::OPS_MONITOR,
            ops_monitor::build_ops_monitor_tools(ctx),
            permission_map,
        ));
    }

    // 可观测工具（PromQL 指标 + 链路查询；使用等级：仅高级开放，且需注入可观测处理器）
    if ctx.ops_observability_handler.is_some() && ctx.usage_level.at_least(UsageLevel::Advanced) {
        categories.push(build_category(
            &ToolCategoryType::OPS_OBSERVABILITY,
            observability::build_ops_observability_tools(ctx),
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

    // 数据库数据源工具（queryDatasourceMetrics 依赖周期采集产生的指标序列；
    // 指标采集全等级运行，工具全等级注册）
    if ctx.ops_datasource_handler.is_some() {
        categories.push(build_category(
            &ToolCategoryType::OPS_DATASOURCE,
            ops_datasource::build_ops_datasource_tools(ctx),
            permission_map,
        ));
    }

    // 定时巡检会话（agent-cron）只做远程服务端监控分析与指标采集：
    // 剔除本机工具分类（本地文件读写/脚本执行），不监控本机服务
    let cron = ctx.cron_inspection;

    // ── 高频工具（提示词优先展示） ──────────────────────────

    // 待办事项工具
    categories.push(build_category(
        &ToolCategoryType::TODO_ITEM_MANAGER,
        todo::build_tools(ctx),
        permission_map,
    ));

    // 本地文件读取工具
    if !cron {
        let mut local_file_read = build_category(
            &ToolCategoryType::LOCAL_FILE_READ,
            local::build_local_file_read_tools(ctx),
            permission_map,
        );
        local_file_read.load_notice = Some(format!(
            "提示：本地文件读取/搜索不限于当前工作空间（{}）；path/filePath 参数缺省为工作空间，也可传入任意绝对路径读取工作空间外的文件",
            ctx.workspace
        ));
        categories.push(local_file_read);
    }

    // 本地文件写入工具
    if !cron {
        let mut local_file_write = build_category(
            &ToolCategoryType::LOCAL_FILE_WRITE,
            local::build_local_file_write_tools(ctx),
            permission_map,
        );
        local_file_write.load_notice = Some(format!(
            "提示：本地文件写入/替换/删除仅限当前工作空间（{}）内的路径，工作空间外的写入或删除会被拒绝；相对路径按工作空间解析",
            ctx.workspace
        ));
        categories.push(local_file_write);
    }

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

    // 子智能体工具
    categories.push(build_category(
        &ToolCategoryType::SUB_AGENT_WORK,
        sub_agent::build_tools(ctx),
        permission_map,
    ));

    // 技能读取工具（使用等级：中级起开放）
    if ctx.usage_level.at_least(UsageLevel::Intermediate) {
        categories.push(build_category(
            &ToolCategoryType::SKILL_READ,
            skill::build_read_tools(ctx),
            permission_map,
        ));
    }

    // 技能写入工具（使用等级：中级起开放）
    if ctx.usage_level.at_least(UsageLevel::Intermediate) {
        categories.push(build_category(
            &ToolCategoryType::SKILL_WRITE,
            skill::build_write_tools(ctx),
            permission_map,
        ));
    }

    // ── 协同与调度 ────────────────────────────────────────────

    // 定时任务工具（使用等级：中级起开放；初级引擎暂停触发且无页面入口）
    if ctx.usage_level.at_least(UsageLevel::Intermediate) {
        categories.push(build_category(
            &ToolCategoryType::SCHEDULE_TASK_MANAGER,
            schedule::build_tools(ctx),
            permission_map,
        ));
    }

    // ── 网络与浏览器 ──────────────────────────────────────────

    // 网络访问工具
    categories.push(build_category(
        &ToolCategoryType::NETWORK,
        http::build_tools(ctx),
        permission_map,
    ));

    // ── 脚本与文件 ────────────────────────────────────────────

    // 脚本执行工具
    if !cron {
        categories.push(build_category(
            &ToolCategoryType::SCRIPT_EXECUTE,
            local::build_script_tools(ctx),
            permission_map,
        ));
    }

    // ── 外观与设备 ────────────────────────────────────────────

    // 皮肤工具（SkinManager 可用时才构建）
    if ctx.skin_manager.is_some() {
        let mut skin_category = build_category(
            &ToolCategoryType::SKIN,
            skin::build_tools(ctx),
            permission_map,
        );
        skin_category.load_notice = Some(
            "提示：如需新增或修改 axiom运维智能体 桌面程序样式（颜色、布局等 CSS 变量），请先加载 skin-designer 技能（用 getSkill 工具，技能名 skin-designer）获取公共 CSS 类与变量说明".to_string(),
        );
        categories.push(skin_category);
    }

    // 看板组件工具（WidgetHandler 可用时才构建；使用等级：高级起开放，与看板管理页同一门控）
    if ctx.widget_handler.is_some() && ctx.usage_level.at_least(UsageLevel::Advanced) {
        let mut widget_category = build_category(
            &ToolCategoryType::WIDGET,
            widget::build_tools(ctx),
            permission_map,
        );
        widget_category.load_notice = Some(
            "提示：创建或修改看板前，请先加载 widget-designer 技能（用 getSkill 工具，技能名 widget-designer）获取看板页面规范与数据源契约（window.axiom.getData 用法）".to_string(),
        );
        categories.push(widget_category);
    }

    // ── 扩展与辅助 ────────────────────────────────────────────

    // MCP 服务器配置工具（使用等级：中级起开放；handler 缺失时 build fn 返回空，由末尾 retain 兜底隐藏分类）
    if ctx.usage_level.at_least(UsageLevel::Intermediate) {
        categories.push(build_category(
            &ToolCategoryType::MCP_SERVER_CONFIG,
            mcp_server::build_tools(ctx),
            permission_map,
        ));
    }

    // 其他工具（密钥列表 + 数学计算 + 当前时间 + 图片生成）
    let mut other_tools = local::build_key_tools(ctx);
    other_tools.extend(calculator::build_tools(ctx));
    other_tools.extend(time::build_tools(ctx));
    other_tools.extend(multimedia::build_tools(ctx));
    categories.push(build_category(
        &ToolCategoryType::OTHER,
        other_tools,
        permission_map,
    ));

    // MCP 工具（每个已连接的 MCP Server 一个分类；使用等级：中级起开放）
    if ctx.usage_level.at_least(UsageLevel::Intermediate) {
        categories.extend(mcp::build_categories(ctx));
    }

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

/// 不受权限过滤的工具（核心交互工具，始终可用）
pub(crate) const PERMISSION_EXEMPT_TOOLS: &[&str] = &["askUser"];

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
            if PERMISSION_EXEMPT_TOOLS.contains(&tool.name()) {
                return true;
            }
            let permission = permission_map.get(tool.name());
            permission != Some(&ToolPermissionType::No)
        })
        .map(|tool| {
            let sourced = Arc::new(SourcedTool::new(tool, category_id, display_name))
                as Arc<dyn FunctionTool>;
            ToolDefinition::new(sourced)
        })
        .collect();

    ToolCategory {
        category_id: category_id.to_string(),
        name: display_name.to_string(),
        desc: description.to_string(),
        load_notice: None,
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
            category_id: "server",
            category_name: "服务器资产",
            description: "分页浏览/检索服务器资产与详情，新增/修改/删除服务器资产，批量 SSH 连接测试（pageServer, searchServer, getServer, addServer, updateServer, removeServer, testServersConnection）",
            tools: vec![
                ToolMeta { name: "pageServer", description: "分页浏览全部服务器资产摘要；每页最多 100 条" },
                ToolMeta { name: "searchServer", description: "按名称/IP 关键词、标签或 CIDR 网段检索服务器并分页" },
                ToolMeta { name: "getServer", description: "查询单台服务器详情（连接信息、最新指标、最近操作）。分析服务器状况时先建立基线，再结合查询指标、承载资源、依赖拓扑与告警工具取证" },
                ToolMeta { name: "addServer", description: "新增服务器资产（密码/私钥/客户端插件授权码，写入后自动做连接测试与系统识别）" },
                ToolMeta { name: "updateServer", description: "修改服务器资产信息（标签、位置、连接参数）；不影响主机本身" },
                ToolMeta { name: "removeServer", description: "删除服务器资产（同时清理其指标与告警数据，审计保留）；不可逆" },
                ToolMeta { name: "testServersConnection", description: "批量测试服务器 SSH 连接（单台亦可），逐台独立返回连通性、延迟与系统发行版；不传 serverIds 时测试全部服务器，单次最多 50 台（超出需分批）" },
            ],
        },
        ToolCategoryMeta {
            category_id: "resource",
            category_name: "中间件与应用",
            description: "查询/新增/修改/删除中间件与业务应用资产，查看最新指标、告警规则与连接测试（listResourceTypes, searchResources, getResource, addResource, updateResource, removeResource, testResourceConnection）",
            tools: vec![
                ToolMeta { name: "listResourceTypes", description: "列出内置的中间件 / 应用类型（typeCode、中文名、归属 kind、默认端口、地址填写示例、参数提示、核心指标）；新增资源前先确认 typeCode 与地址格式" },
                ToolMeta { name: "searchResources", description: "检索中间件与应用资产（名称/地址/标签关键词，可按 kind、typeCode、状态、承载服务器过滤）并分页返回摘要与最新指标；结果含资源 id，后续修改/删除用该 id" },
                ToolMeta { name: "getResource", description: "查询单个中间件 / 应用详情：基础信息、最新指标、告警规则、上下游依赖、同机资源、最近采集错误；可用资源 id 或名称" },
                ToolMeta { name: "addResource", description: "新增中间件 / 应用资源：按 typeCode 落库并种默认告警规则，写入依赖图；凭证加密入库、不回显" },
                ToolMeta { name: "updateResource", description: "修改中间件 / 应用资源；fields 只需传要改的字段，credential 传新值会覆盖并加密，clearCredential=true 清空凭证" },
                ToolMeta { name: "removeResource", description: "删除中间件 / 应用资源（连带规则、指标、采集日志、告警与图节点），不可逆" },
                ToolMeta { name: "testResourceConnection", description: "用已保存配置对中间件 / 应用真实采集一次（不落库、不改状态），验证地址与凭证是否可用" },
            ],
        },
        ToolCategoryMeta {
            category_id: "topology",
            category_name: "依赖拓扑",
            description: "查询依赖拓扑节点与边（业务依赖 / 部署关系），按服务器或节点类型过滤，查看单资源上下游与同机资源（queryTopology, getResourceRelations, addDependency, removeDependency）",
            tools: vec![
                ToolMeta { name: "queryTopology", description: "查询依赖拓扑节点与边（业务依赖 depends / 部署 runs_on）；可按承载服务器（ID/名称/IP）、节点类型、名称关键词过滤，默认包含 K8s 负载" },
                ToolMeta { name: "getResourceRelations", description: "查询单个中间件 / 应用的上下游依赖与同机资源（含同机部署的其它中间件/应用），用于影响面分析" },
                ToolMeta { name: "addDependency", description: "新增资源依赖边：from 依赖 to（如业务应用依赖 Redis/Kafka）；两端须为已纳管资源，自动补建图节点" },
                ToolMeta { name: "removeDependency", description: "删除资源依赖边（from 依赖 to），人工登记与自动推断的边都可删；只改依赖关系，不删除资源" },
            ],
        },
        ToolCategoryMeta {
            category_id: "monitor",
            category_name: "监控告警",
            description: "查询服务器指标采样序列、集群总览与告警列表（含数据库数据源告警，可按资源类型过滤），巡检发现异常时上报告警（queryMetrics, getClusterOverview, listAlerts, reportAlert）",
            tools: vec![
                ToolMeta { name: "queryMetrics", description: "查询指定服务器的指标采样序列（CPU/内存/磁盘/网络/负载）。分析服务器状况时与承载资源、依赖拓扑、告警及可观测查询组合使用" },
                ToolMeta { name: "getClusterOverview", description: "获取集群总览（服务器总数、在线/告警/离线分布、平均资源水位、TOP 占用主机）；回答整体状况类问题时优先使用" },
                ToolMeta { name: "listAlerts", description: "查询告警列表（服务器与数据库数据源，可按 source=server/datasource 过滤资源类型，不传查全部），默认仅未恢复告警" },
                ToolMeta { name: "reportAlert", description: "巡检发现服务/主机异常时上报告警，自动触发原因排查；仅落库一行告警" },
            ],
        },
        ToolCategoryMeta {
            category_id: "observability",
            category_name: "可观测",
            description: "查询外部指标源的 PromQL 时序数据（即时/范围），以及链路（Trace）数据：先列出指标源/链路源清单拿到源编码，再按编码查询（指标与链路查询工具必填 sourceCode）；也可用自然语言创建/修改指标源与链路源（写配置经人工确认后落库，密钥加密且不回显）（listMetricSources, listTraceSources, queryPromql, queryTraceById, searchTraces, listMetricTags, createMetricSource, updateMetricSource, createTraceSource, updateTraceSource）",
            tools: vec![
                ToolMeta { name: "listMetricSources", description: "列出已配置的外部指标源清单（code/kind/name/tags/apiType/baseUrl/remark，不含 token 等凭据）；查询指标前必须先调用本工具拿到源编码，再把 code 作为 sourceCode 传给 queryPromql / listMetricTags；分析服务器/服务异常时先确认是否存在可用指标源" },
                ToolMeta { name: "listTraceSources", description: "列出已配置的链路源清单（code/kind/name/tags/apiType/baseUrl/remark，不含 token 等凭据）；查询链路前必须先调用本工具拿到源编码，再把 code 作为 sourceCode 传给 queryTraceById / searchTraces；分析服务异常时先确认是否存在可用链路源" },
                ToolMeta { name: "queryPromql", description: "使用 PromQL 查询指定外部指标源（sourceCode 必填）的时序数据；rangeMinutes 缺省为即时查询（返回当前值与标签），指定后按回看时长做范围查询；结果含序列标签与数据点（时间/值）" },
                ToolMeta { name: "queryTraceById", description: "按 TraceID 从指定链路源（sourceCode 必填）精确查询链路，返回该链路的 span 结构（服务、操作、耗时、状态与父子调用关系）" },
                ToolMeta { name: "searchTraces", description: "从指定链路源（sourceCode 必填）按条件与时间范围过滤检索链路（Trace）：可按服务/操作/状态/最小耗时过滤；startMs/endMs 指定 Unix 毫秒时间窗口，两者均缺省时按 lookbackMinutes 回看（默认 30 分钟）；limit 默认 15、上限 100" },
                ToolMeta { name: "listMetricTags", description: "列出指定外部指标源（sourceCode 必填）已有的标签（tag）名与采样取值，用于选择 PromQL 的过滤维度；构造 PromQL 前不确定标签名时先调用" },
                ToolMeta { name: "createMetricSource", description: "自然语言新建外部指标源（Prometheus 协议）：code 唯一、重复即拒绝（不覆盖）；baseUrl 为 Prometheus HTTP API 基地址；apiType 仅接受标准协议 prometheus；token 加密入库且永不回显；写配置属改状态操作，需人工确认后落库；返回创建后的回读结果" },
                ToolMeta { name: "updateMetricSource", description: "自然语言修改已保存的外部指标源：按 code 定位（不存在则报错并列出可用编码），只覆盖传入字段、其余保持原值；token 不传 = 保持原 token；apiType 仅接受 prometheus；写配置需人工确认；返回更新后的回读结果" },
                ToolMeta { name: "createTraceSource", description: "自然语言新建链路源（标准 Jaeger HTTP API）：code 唯一、重复即拒绝（不覆盖）；baseUrl 为 Jaeger 查询地址；apiType 仅接受标准协议 jaeger；token 加密入库且永不回显；写配置属改状态操作，需人工确认后落库；返回创建后的回读结果" },
                ToolMeta { name: "updateTraceSource", description: "自然语言修改已保存的链路源：按 code 定位（不存在则报错并列出可用编码），只覆盖传入字段、其余保持原值；token 不传 = 保持原 token；apiType 仅接受 jaeger；写配置需人工确认；返回更新后的回读结果" },
            ],
        },
        ToolCategoryMeta {
            category_id: "exec",
            category_name: "远程执行",
            description: "在目标服务器执行/停止 shell 命令并获取输出（remoteRunCommand, remoteGetExecOutput, remoteStopExec）",
            tools: vec![
                ToolMeta { name: "remoteRunCommand", description: "在目标服务器执行 shell 命令；多台服务器时逐台执行并汇总结果。前台等待约 2 分钟后自动转入后台继续执行并返回 executorId；预知耗时很长的任务设 background=true 立即转后台" },
                ToolMeta { name: "remoteGetExecOutput", description: "获取后台执行中/已完成命令的输出（对标本地 localGetConsoleOutput）" },
                ToolMeta { name: "remoteStopExec", description: "停止指定后台执行中的命令（远程发送 SIGTERM）" },
            ],
        },
        ToolCategoryMeta {
            category_id: "file",
            category_name: "远程文件",
            description: "作用于远程服务器的文件工具集（经 SSH 在目标服务器上执行，必须传 serverId；区别于本机 local* 工具（localReadFileRange/localCreateFile/localDeleteFile 等））：读取远程文件与日志、列出远程目录、按正则查找文件名/搜索内容、下载远程文件到本地、上传本地文件到远程、写入/创建/精确匹配编辑/删除/正则替换远程文件；写删替换前自动备份原文件（remoteReadFile, remoteQueryLogs, remoteListDir, remoteFindFiles, remoteGrepFile, remoteDownloadFile, remoteUploadFile, remoteWriteFile, remoteCreateFile, remoteEditFileByReplace, remoteDeleteFile, remoteRegexReplaceFile）",
            tools: vec![
                ToolMeta { name: "remoteReadFile", description: "读取远程服务器文本文件内容（单次最大返回 64KB，超出截断），输出头部含总行数/字节数/hash" },
                ToolMeta { name: "remoteQueryLogs", description: "读取远程服务器上日志文件的末尾 N 行（tail 语义），排查服务器日志时使用" },
                ToolMeta { name: "remoteListDir", description: "列出远程服务器上的目录内容（名称/类型/大小/修改时间）" },
                ToolMeta { name: "remoteFindFiles", description: "在远程服务器的目录下递归查找文件：按正则匹配文件名（也匹配完整路径），返回匹配的完整路径列表" },
                ToolMeta { name: "remoteGrepFile", description: "在远程服务器的文件或目录内容中按正则搜索（grep -rn -E），返回 path:line:content 格式" },
                ToolMeta { name: "remoteDownloadFile", description: "将远程服务器上的单个文件下载到本地应用数据区（downloads/<serverId>/ 目录，保留原文件名，同名自动重命名不覆盖），返回本地保存路径，单文件上限 100MB" },
                ToolMeta { name: "remoteUploadFile", description: "将本地单个文件上传到远程服务器指定路径（SFTP，支持二进制，单文件上限 100MB）；覆盖已存在文件前先备份原文件（超过 1MB 备份上限拒绝覆盖），返回本地路径/远程路径/字节数" },
                ToolMeta { name: "remoteWriteFile", description: "写入远程服务器上的文本文件内容（全量覆盖，单次最大 64KB）；写入前自动备份原文件到本地备份区，备份失败中止写入" },
                ToolMeta { name: "remoteCreateFile", description: "在远程服务器创建新文件并一次性写入完整内容（仅创建，已存在时报错不覆盖，不超过 64KB），返回路径/行数/字节数/hash" },
                ToolMeta { name: "remoteEditFileByReplace", description: "精确匹配编辑远程服务器上已存在文件：edits[] 顺序执行、原子写回，expectedHash 必填（不匹配即拒绝并返回当前 hash），文件与编辑结果不得超过 64KB" },
                ToolMeta { name: "remoteDeleteFile", description: "删除远程服务器上的单个文件（目录删除走 remoteRunCommand）；删除前自动备份原文件到本地备份区，备份失败中止删除" },
                ToolMeta { name: "remoteRegexReplaceFile", description: "按正则表达式替换远程服务器上单文件的内容（替换全部匹配，^/$ 为行首/行尾锚、按行匹配；replacement 支持 $1/${name} 捕获组）；替换前自动备份原文件到本地备份区" },
            ],
        },
        ToolCategoryMeta {
            category_id: "backup",
            category_name: "远程备份管理",
            description: "查询远程文件备份历史，查看备份版本内容，将备份版本恢复写回来源服务器（remoteListBackups, remoteGetBackupContent, remoteRestoreBackup）",
            tools: vec![
                ToolMeta { name: "remoteListBackups", description: "查询远程文件备份历史（变更类型/时间/累计修改次数）；回答「这个文件之前改过吗、改过几次」类问题时使用" },
                ToolMeta { name: "remoteGetBackupContent", description: "读取指定备份版本的内容（old = 变更前，new = 变更后；超过 200 行截断）" },
                ToolMeta { name: "remoteRestoreBackup", description: "将备份版本恢复写回来源服务器的原路径；恢复前先把远程当前内容再备份一次（保证可逆）" },
            ],
        },
        ToolCategoryMeta {
            category_id: "database",
            category_name: "数据库数据源",
            description: "查询数据源列表与详情、新增/修改数据源（凭证加密入库、自动连接测试）、连接测试、执行 SQL（写/DDL 经风险分级与人工确认，全量审计）、查看表结构与指标序列、会话/死锁/慢 SQL 排查、终止执行线程、设置最大连接数（listDatasources, getDatasource, addDatasource, updateDatasource, testDatasource, execSql, listTables, describeTable, listSessions, queryDeadlocks, querySlowSql, killSession, setMaxConnections, queryDatasourceMetrics）",
            tools: vec![
                ToolMeta { name: "listDatasources", description: "查询数据库数据源列表与实时状态（名称/类型/地址/库名/标签/连接状态）；了解数据源规模或按标签定位目标数据源时使用" },
                ToolMeta { name: "getDatasource", description: "查询单个数据源详情（连接信息、最新指标、最近 SQL 执行记录）" },
                ToolMeta { name: "addDatasource", description: "新增数据库数据源资产（凭证加密入库、不回显；写入后自动做连接测试并回写状态）" },
                ToolMeta { name: "updateDatasource", description: "修改数据源资产信息（标签、位置、连接参数、凭证等）；不影响数据库本身；credential 留空表示保留原凭证" },
                ToolMeta { name: "testDatasource", description: "对指定数据源发起连接测试，返回连通性与延迟" },
                ToolMeta { name: "execSql", description: "在指定数据源执行 SQL（Redis 数据源为命令执行）；只读查询直接执行，写操作/DDL 按风险分级进入人工确认，全量审计" },
                ToolMeta { name: "listTables", description: "列出数据源的表/视图清单（名称/类型/估算行数/大小）；Redis 数据源为键空间概览" },
                ToolMeta { name: "describeTable", description: "查看指定表的列结构（列名/类型/可空/主键/默认值/注释）；Redis 数据源为键类型" },
                ToolMeta { name: "listSessions", description: "查询数据源当前会话/连接列表（线程 ID、用户、客户端、状态、执行中的 SQL）；排查连接占用或长查询时使用" },
                ToolMeta { name: "queryDeadlocks", description: "查询数据源当前死锁与锁等待（等待方/阻塞方会话、等待时长、执行中的 SQL）；Redis 数据源不支持" },
                ToolMeta { name: "querySlowSql", description: "查询数据源慢 SQL 排行（按累计耗时降序，含执行次数/平均耗时/扫描行数）；Redis 数据源取 SLOWLOG" },
                ToolMeta { name: "killSession", description: "终止指定数据库会话/执行线程（MySQL KILL / PG pg_terminate_backend / Redis CLIENT KILL）；高危操作，需人工确认；Redis 以外可仅终止当前查询" },
                ToolMeta { name: "setMaxConnections", description: "运行期调整数据源最大连接数（MySQL SET GLOBAL / PG ALTER SYSTEM，重启后是否生效以后端返回为准）；高危操作，需人工确认；Redis 数据源不支持" },
                ToolMeta { name: "queryDatasourceMetrics", description: "查询指定数据源的指标采样序列（连接与会话/QPS/TPS/慢查询/锁与死锁/缓存命中率/复制延迟/容量/错误率七大类）" },
            ],
        },
        ToolCategoryMeta {
            category_id: "skillRead",
            category_name: "技能读取",
            description: "查询/检索/安装远程技能，查看技能详情与资源，同步技能资源到本地目录（searchSkill, queryRemoteSkills, getSkill, getSkillResource, installRemoteSkill, loadSkillToFiles 等）",
            tools: vec![
                ToolMeta { name: "loadSkillToFiles", description: "将数据库中的技能资源同步到工作空间 `.skills/<技能名>/` 目录；需要直接在文件系统访问技能文件时使用" },
                ToolMeta { name: "queryRemoteSkills", description: "按关键字模糊搜索远程技能仓库中的可用技能；需要引入新能力时先搜索是否已有现成技能" },
                ToolMeta { name: "getSkill", description: "根据技能名称获取技能详情，返回技能正文（SKILL.md）与资源文件清单；获取后按正文指导行动" },
                ToolMeta { name: "getSkillResource", description: "获取指定技能资源文件的内容；读取技能正文（SKILL.md）之外的资源文件（脚本、模板等）时使用" },
                ToolMeta { name: "installRemoteSkill", description: "下载并安装远程技能到本地；确认要使用某个远程技能后调用" },
                ToolMeta { name: "searchSkill", description: "混合检索本地技能（分词检索 + 向量检索）；不确定技能 ID、按需求查找可用技能时使用" },
            ],
        },
        ToolCategoryMeta {
            category_id: "skillWrite",
            category_name: "技能写入",
            description: "新增/删除技能，更新技能基本信息、正文内容与资源文件（addSkill, updateSkillInfo, updateSkillContent, deleteSkill, updateSkillResource, deleteSkillResource 等）",
            tools: vec![
                ToolMeta { name: "addSkill", description: "创建新技能（名称、描述）；技能正文需再用 updateSkillContent 写入" },
                ToolMeta { name: "updateSkillInfo", description: "更新技能基本信息（名称和描述）" },
                ToolMeta { name: "updateSkillContent", description: "更新技能正文内容（SKILL.md）" },
                ToolMeta { name: "deleteSkill", description: "根据 ID 删除技能及其资源" },
                ToolMeta { name: "updateSkillResource", description: "更新技能资源文件内容；修改技能内具体资源文件时使用" },
                ToolMeta { name: "deleteSkillResource", description: "删除指定技能的资源文件；移除技能内不再需要的脚本、模板等资源时使用" },
            ],
        },
        ToolCategoryMeta {
            category_id: "graphRead",
            category_name: "长期记忆读取",
            description: "检索记忆图谱节点，按 ID 查看节点详情、内容与子节点列表，查看/检索节点关系边，回溯对话摘要对应的原文记录（graphQuery, graphGetNodeById, graphGetNodeContentById, graphGetChildNodeList, graphGetRawMemory, graphGetNodeEdges, graphQueryEdges 等）",
            tools: vec![
                ToolMeta { name: "graphGetChildNodeList", description: "获取长期记忆中某节点的直接子节点列表，浏览分类下的子记忆" },
                ToolMeta { name: "graphGetNodeById", description: "根据 ID 获取长期记忆中的节点详情，查看某条历史记忆的完整信息" },
                ToolMeta { name: "graphGetNodeContentById", description: "根据 ID 获取长期记忆节点的内容字段，快速查看某条记忆的具体内容" },
                ToolMeta { name: "graphQuery", description: "混合检索（分词+向量）长期记忆知识图谱中的节点，回忆与当前任务相关的历史信息；命中内容可能不完整时可开启 expandNeighbors 扩展相邻节点；结果超长自动截断" },
                ToolMeta { name: "graphGetRawMemory", description: "根据节点 ID 分页拉取对话摘要节点对应的原始对话记录；摘要不够详细、需要核对原文细节时使用" },
                ToolMeta { name: "graphGetNodeEdges", description: "查看一个节点的全部出入关系边，梳理该记忆与其他记忆的关联" },
                ToolMeta { name: "graphQueryEdges", description: "按关系名称检索图谱中的边，如查找所有「依赖于」「替代」关系" },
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
            description: "新增/更新/查询/完成待办（addTodoItem, updateTodoItem, listTodoItem, completeTodoItem 等）",
            tools: vec![
                ToolMeta { name: "addTodoItem", description: "新增一条待办事项；开始执行多步骤任务前，用它拆分并记录待办步骤" },
                ToolMeta { name: "updateTodoItem", description: "根据 ID 更新待办事项的标题和内容" },
                ToolMeta { name: "getTodoItem", description: "根据 ID 获取待办事项详情" },
                ToolMeta { name: "listTodoItem", description: "列出全部待办事项；安排工作或核对进度时先调用它了解当前待办" },
                ToolMeta { name: "completeTodoItem", description: "将指定待办标记为完成（同时移除该待办数据）；任务收尾前先用 listTodoItem 核对是否全部完成" },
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
                ToolMeta { name: "searchContext", description: "从长期记忆和定时任务中搜索对当前任务有帮助的背景信息" },
            ],
        },
        ToolCategoryMeta {
            category_id: "scheduleTaskManager",
            category_name: "定时任务管理",
            description: "新增/更新/删除/查询定时任务，调整 cron 触发表达式（addScheduleTask, updateScheduleTask, updateScheduleTaskCron, listScheduleTask 等）",
            tools: vec![
                ToolMeta { name: "addScheduleTask", description: "新增定时任务，按 cron 表达式周期触发执行；触发时 AI 会自动创建新对话(quest)并将任务内容作为指令发送给智能体执行；用户要求定时或周期性执行任务时使用" },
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
                ToolMeta { name: "httpRequest", description: "发送 HTTP 请求并返回响应结果；响应体最长返回 8000 字符，超出自动截断" },
                ToolMeta { name: "fetchWebPage", description: "抓取指定 URL 网页并转换为可读文本；已知网址、需要获取页面正文内容时优先使用，比浏览器工具更轻量高效；正文最长返回 30000 字符，超出自动截断" },
                ToolMeta { name: "searchWeb", description: "在互联网上搜索信息；查询知识、新闻、技术文档等首选，无需打开浏览器，直接返回搜索结果摘要与链接" },
            ],
        },
        ToolCategoryMeta {
            category_id: "localFileRead",
            category_name: "本地文件读取",
            description: "搜索代码与文件，按行读取文件片段，读取/识别图片到上下文，查看目录树与文件内容树，查询文件大小/行数/修改时间（localGetContentTree, localReadFileRange, localSearchCode, localReadPicture, localRecognizeImage, localGlob, localGrep, localGetDirectoryTree, localGetFileStat 等）；读大文件先用 localGetContentTree 看结构定位行号，再用 localReadFileRange 按行读取",
            tools: vec![
                ToolMeta { name: "localSearchCode", description: "按关键字搜索代码（大小写不敏感子串匹配），每文件返回首条命中的代码片段，最多返回 10 个文件；不确定确切关键字、需要查找代码位置时使用" },
                ToolMeta { name: "localReadFileRange", description: "读取文件内容：不传 startLine/endLine 时读取整个文件；指定行号时读取对应片段（默认 50 行，单次最多 200 行）；读取内容最长 30000 字符，超出自动截断；输出头部含总行数、字节数与内容 hash（编辑文件时把该 hash 作为 localEditFileByReplace 的 expectedHash）；位置可先用 localGetContentTree 看结构、或用 localGrep/localSearchCode 按关键字定位" },
                ToolMeta { name: "localReadPicture", description: "读取本地图片文件并加载到上下文，加载后即可直接看到并分析图片内容" },
                ToolMeta { name: "localRecognizeImage", description: "识别图片内容：调用低档多模态模型，提取图片中的全部文字内容（OCR）并给出客观图像描述；需要从图片中读取文字或概括图片内容时使用" },
                ToolMeta { name: "localGlob", description: "按 Glob 模式搜索文件（如 **/*.rs）；按文件名或扩展名定位文件时使用，最多返回 200 条" },
                ToolMeta { name: "localGrep", description: "递归搜索文件内容，返回 path:line:content 格式，支持正则表达式，最多返回 50 条；按关键字或模式定位代码位置时使用" },
                ToolMeta { name: "localGetDirectoryTree", description: "获取指定绝对路径的目录树结构；了解项目或目录布局时使用；输出最长 30000 字符，超出截断" },
                ToolMeta { name: "localGetContentTree", description: "提取文件内容树结构（标题/类/函数/方法及所在行号），支持 md、html、rs、ts、js、vue、java、py 等；无需读取全文即可快速了解文件结构，处理大文件时优先使用，可配合 localReadFileRange 按行号读取；输出最长 30000 字符，超出截断" },
                ToolMeta { name: "localGetFileStat", description: "获取文件元信息（大小/文本行数/最后修改时间）；用 localReadFileRange 按行读取前可用它确认总行数，避免行号越界" },
            ],
        },
        ToolCategoryMeta {
            category_id: "localFileWrite",
            category_name: "本地文件写入",
            description: "创建/覆盖/精确匹配编辑/正则替换/移动/复制/删除文件与目录，涉及修改与删除操作，执行前请确认影响范围（localCreateFile, localSetFileContent, localEditFileByReplace, localRegexReplace, localMoveFile, localCopyFile, localDeleteFile, localDeleteDirectory 等）；编辑已存在文件必须先 localReadFileRange 拿到 hash，再用 localEditFileByReplace 携带 expectedHash 编辑",
            tools: vec![
                ToolMeta { name: "localCreateFile", description: "创建新文件并一次性写入完整内容（仅创建，已存在报错不覆盖；自动创建父目录；内容不超过 64KB），返回路径/行数/字节数/hash；超长内容用占位符骨架（<<<<SECTION_N>>>>）分段，再用 localEditFileByReplace 按序填充" },
                ToolMeta { name: "localSetFileContent", description: "整文件覆盖写入（文件不存在时自动创建，内容不超过 64KB）；新建文件优先用 localCreateFile，局部修改用 localEditFileByReplace" },
                ToolMeta { name: "localEditFileByReplace", description: "精确匹配编辑已存在文件：edits[] 顺序执行、原子落盘；oldString 默认要求唯一匹配（多处报错给行号，全替换设 replaceAll=true）；expectedHash 必填，不匹配即拒绝并返回当前 hash；文件或编辑结果不超过 64KB" },
                ToolMeta { name: "localMoveFile", description: "移动或重命名文件（仅文件，不支持目录）；目标已存在时报错不覆盖" },
                ToolMeta { name: "localCopyFile", description: "复制文件（仅文件，不支持目录）；目标已存在时报错不覆盖" },
                ToolMeta { name: "localDeleteFile", description: "删除指定文件（仅文件，不能删除目录），相对路径按工作空间解析；仅限工作空间内的文件" },
                ToolMeta { name: "localDeleteDirectory", description: "删除指定目录，默认仅删除空目录，recursive 为 true 时递归删除全部内容；仅限工作空间内的目录" },
            ],
        },
        ToolCategoryMeta {
            category_id: "scriptExecute",
            category_name: "本地执行",
            description: "执行/停止本地终端命令，阻塞等待后台命令完成，查看命令控制台输出（localRunCommand, localWaitCommand, localGetConsoleOutput, localStopCommand 等）",
            tools: vec![
                ToolMeta { name: "localRunCommand", description: "在本地执行终端命令；需要构建、运行脚本或执行系统命令时使用，输出超长时仅返回尾部 6000 字符。禁止用于文件创建/修改/删除/移动（会被拦截），文件操作请用专用文件工具" },
                ToolMeta { name: "localWaitCommand", description: "阻塞等待后台命令执行完成并返回最终状态与输出；等待后台命令结束时必须使用，不要反复调用 localGetConsoleOutput 轮询" },
                ToolMeta { name: "localGetConsoleOutput", description: "获取指定执行器的控制台输出快照；仅需查看一次当前状态与输出时使用" },
                ToolMeta { name: "localStopCommand", description: "停止正在运行的命令；命令卡死或不再需要时调用" },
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
            description: "数学计算、密钥列表、当前时间、图片生成等辅助工具（calculate, getSecretKeyList, getCurrentTime, generateImage 等）",
            tools: vec![
                ToolMeta { name: "getSecretKeyList", description: "获取密钥列表（仅 ID、名称、描述），不包含密钥值" },
                ToolMeta { name: "calculate", description: "计算数学表达式，支持 +、-、*、/、^（幂）和括号，如 \"(100+200)*3/4\"；需要精确数值计算时使用" },
                ToolMeta { name: "getCurrentTime", description: "获取当前本地时间，返回年月日时分秒（格式：YYYY-MM-DD HH:MM:SS）" },
                ToolMeta { name: "generateImage", description: "根据提示词生成图片，支持指定尺寸、数量和画质，返回生成的图片 URL" },
            ],
        },
        ToolCategoryMeta {
            category_id: "userCommunication",
            category_name: "用户交互与消息",
            description: "通过指定通道向用户发送消息，向用户提供文件下载，将本地静态资源发布为在线网页服务，查询/删除已发布的静态服务（multiChannelChat, offerFileDownload, publishStaticSite, listPublishedSites, deletePublishedSite 等）",
            tools: vec![
                ToolMeta { name: "multiChannelChat", description: "通过指定通道向用户发送消息；通道编码：weixin（微信）、wecom（企业微信）、feishu（飞书）；需要主动跨通道触达用户时使用，如定时提醒、任务完成通知" },
                ToolMeta { name: "offerFileDownload", description: "当需要向用户提供一个可下载的文件时调用此工具。传入文件的绝对路径，系统会验证文件存在性并将文件信息展示给用户供其下载。" },
                ToolMeta { name: "publishStaticSite", description: "将本地目录中的静态资源（HTML/CSS/JS 等文本文件）发布为在线可访问的网页服务，返回公网访问 URL；适用于把生成的网页、报告、演示页发布给用户在线访问/分享" },
                ToolMeta { name: "listPublishedSites", description: "查询当前用户已发布的全部在线静态服务（网页）列表，返回每个项目的名称、访问地址和发布时间" },
                ToolMeta { name: "deletePublishedSite", description: "按项目名删除当前用户已发布的在线静态服务（网页），删除后访问地址立即失效且不可恢复，删除前应先向用户确认" },
            ],
        },
        ToolCategoryMeta {
            category_id: "skin",
            category_name: "皮肤管理",
            description: "新增/修改/删除/激活界面皮肤，列出与查看已安装皮肤，操作后前端即时热更新生效（createSkin, updateSkin, deleteSkin, applySkin, listSkins, getSkin）",
            tools: vec![
                ToolMeta { name: "createSkin", description: "新增皮肤：传入名称创建新皮肤（id 自动生成），可选传入初始 skin.json 内容定义样式" },
                ToolMeta { name: "updateSkin", description: "修改皮肤：传入皮肤 id 与新的 skin.json 内容，覆盖该皮肤的样式配置（id 保持不变）" },
                ToolMeta { name: "deleteSkin", description: "删除皮肤：传入皮肤 id 删除该皮肤（内置皮肤不可删除）" },
                ToolMeta { name: "applySkin", description: "激活皮肤：传入皮肤 id 设为当前皮肤，前端即时热更新生效" },
                ToolMeta { name: "listSkins", description: "列出已安装的全部皮肤（id/name/version/是否为当前皮肤），用于查找目标皮肤" },
                ToolMeta { name: "getSkin", description: "获取指定皮肤的完整 skin.json 内容，用于在现有皮肤基础上修改" },
            ],
        },
        ToolCategoryMeta {
            category_id: "widgetBoard",
            category_name: "看板管理",
            description: "创建/修改/删除看板，列出与查看已有看板；看板为整页自包含 HTML（可含多个卡片区块），保存后可从看板管理页打开独立窗口（createBoard, updateBoard, deleteBoard, listBoards, getBoard）",
            tools: vec![
                ToolMeta { name: "createBoard", description: "创建新看板：传入名称、描述与完整自包含 HTML 页面（内联 CSS/JS，禁止外部资源引用，可网格布局多个卡片区块）" },
                ToolMeta { name: "updateBoard", description: "修改看板：先用 getBoard 获取现有整页 HTML，局部修改后整体写回（名称与描述不变）" },
                ToolMeta { name: "deleteBoard", description: "删除看板：传入看板 id 删除（固定窗口一并失效）" },
                ToolMeta { name: "listBoards", description: "列出全部看板（id/name/描述/是否固定，不含 HTML 正文），查找目标看板时使用" },
                ToolMeta { name: "getBoard", description: "获取指定看板完整信息（含整页 HTML 源码），在现有看板基础上修改时使用" },
            ],
        },
    ]
}
