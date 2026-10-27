//! 处理器上下文模型
//!
//! 对应 Java: `handler/` 包 + `HandlerContext` 接口
//!
//! 定义 [`HandlerContext`] trait，聚合所有处理器接口，为智能体提供统一的资源访问入口。
//! 由上层模块实现并注入到 ChatAgent 中。

use std::collections::HashMap;
use std::sync::atomic::AtomicI64;
use std::sync::Arc;

use crab_reactmodel::ToolPermissionType;

pub mod agent_config;
pub mod agent_site;
pub mod embedding;
pub mod http;
pub mod mcp;
pub mod mcp_server;
pub mod memory;
pub mod multimedia;
pub mod ops;
pub mod schedule;
pub mod skill;
pub mod skin;
pub mod sub_agent;
pub mod todo;
pub mod tool;
pub mod widget;

// ─── 重新导出所有处理器 trait 和数据模型 ──────────────────────────

pub use agent_config::{AgentConfigHandler, AgentInfoVo};
pub use agent_site::{
    AgentSiteHandler, PublishSiteResultVo, SiteFileDto, SiteProjectListVo, SiteProjectVo,
};
pub use embedding::EmbeddingProvider;
pub use http::{HttpExecHandler, HttpResponse, WebFetchHandler};
pub use mcp::{McpHandler, McpServerMeta, McpToolMeta};
pub use mcp_server::{McpServerConfigHandler, McpServerConfigSaveDto, McpServerConfigVo};
pub use memory::{
    EventRecordSaveDto, GraphEdgeSaveDto, GraphEdgeVo, GraphNearDuplicateVo, GraphNodeSaveDto,
    GraphNodeUpdateDto, GraphNodeVo, GraphQueryDto, MemoryGraphHandler, MemoryOrganization,
    MemoryOriHandler, MemoryShortHandler, OriChatRecordSaveDto, OriChatRecordVo,
    ShortChatRecordSaveDto, ShortChatRecordVo, UploadFileBo,
};
pub use multimedia::{ImageGenerationResult, MultimediaHandler};
pub use ops::{
    OpsAlertVo, OpsAuditBriefVo, OpsBackupHandler, OpsClusterOverviewVo, OpsColumnInfoVo,
    OpsDatasourceAddDto, OpsDatasourceDetailVo, OpsDatasourceHandler, OpsDatasourceMetricSampleVo,
    OpsDatasourceVo, OpsDbSessionVo, OpsDeadlockInfoVo, OpsExecAcceptedVo, OpsExecHandler,
    OpsExecOutputVo,
    OpsExecRequestDto, OpsFileHandler, OpsMetricSampleVo, OpsMonitorHandler,
    OpsObservabilityHandler, OpsTraceQueryReq,
    OpsResourceAddDto, OpsResourceDetailVo, OpsResourceHandler, OpsResourceMetricVo,
    OpsResourcePageVo, OpsResourceRelationVo, OpsResourceRuleVo, OpsResourceTestSampleVo,
    OpsResourceTestVo, OpsResourceTypeVo, OpsResourceVo, OpsTopologyEdgeVo,
    OpsTopologyGraphVo, OpsTopologyNodeVo,
    OpsRemoteBackupEntryVo, OpsRemoteDirEntryVo, OpsRiskAssessVo, OpsServerAddDto,
    OpsServerDetailVo, OpsServerHandler, OpsServerPageVo, OpsServerVo, OpsSlowSqlVo, OpsSqlRecordBriefVo,
    OpsSqlResultVo, OpsTableInfoVo, OpsTestConnectionItemVo, OpsTestConnectionsVo,
    OpsTestConnectionVo, OpsTopConsumerVo, MAX_BATCH_TEST_SERVERS, RemoteDownloadOutcome,
    RemoteReadOutcome, RemoteUploadOutcome,
};
pub use schedule::{ScheduleHandler, ScheduleTaskSaveDto, ScheduleTaskVo};
pub use skill::{RemoteSkillVo, SkillDetailVo, SkillHandler, SkillSaveDto, SkillVo};
pub use skin::SkinEventHandler;
pub use sub_agent::{
    DelegationContext, SubAgentChatHandler, SubAgentHandler, SubAgentInfo, SubAgentRef,
};
pub use todo::{TodoHandler, TodoItemSaveDto, TodoItemVo};
pub use widget::{WidgetBriefVo, WidgetEventHandler, WidgetHandler, WidgetSaveDto, WidgetVo};
pub use tool::{
    read_picture_as_data_url, CodeSearchResult, EditOutcome, FileStatInfo,
    GrepOptions, GrepResult, GREP_MAX_RESULTS, MultiChannelHandler, ReadRangeOutcome,
    RegexReplaceResult, SEARCH_CODE_MAX_FILES, ScriptExecRecordMeta, SecretKeyInfo,
    ToolLocalExecHandler, WriteOutcome,
};

// ─── 搜索客户端占位接口 ─────────────────────────────────────────────

/// 互联网搜索网关客户端
///
/// 对应 Java: `SearchClient`
///
/// 提供互联网搜索能力，由上层模块（如 `crab-serverapi`）提供具体实现并注入。
pub trait SearchClient: Send + Sync {
    /// 执行互联网搜索
    ///
    /// # 参数
    /// - `query` - 搜索关键词
    /// - `limit` - 返回结果数量上限
    ///
    /// # 返回
    /// 搜索结果列表
    fn search(&self, query: &str, limit: usize) -> Vec<SearchResult>;
}

/// 互联网搜索结果
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct SearchResult {
    /// 结果标题
    pub title: String,
    /// 结果链接
    pub link: String,
    /// 结果摘要
    pub snippet: String,
}

// ─── 工作空间信息 ────────────────────────────────────────────────────

/// 工作空间信息 VO
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceInfoVo {
    /// 工作空间 ID
    pub id: String,
    /// 工作空间名称
    pub name: String,
    /// 工作空间绝对路径
    pub absolute_path: Option<String>,
}

// ─── 处理器上下文 ─────────────────────────────────────────────────────

/// 处理器上下文
///
/// 对应 Java: `HandlerContext` 接口
///
/// 聚合所有处理器接口，为智能体提供统一的资源访问入口。
/// 由上层模块实现并注入到 ChatAgent 中。
///
/// 通过此接口，智能体可以访问：
/// - 记忆系统（图谱、原始、短期）
/// - 本地工具执行
/// - 多通道消息
/// - 定时任务
/// - 技能管理
/// - 待办事项
/// - 智能体配置
/// - 工具权限
/// - 互联网检索
/// - 记忆整理
/// - 共享序列号
pub trait HandlerContext: Send + Sync {
    /// 获取智能体唯一标识
    fn agent_id(&self) -> &str;

    /// 获取数据根目录
    fn data_dir(&self) -> &str;

    /// 获取工作空间 ID
    fn workspace_id(&self) -> &str;
    fn workspace(&self) -> &str;

    /// 获取指定工作空间的信息（ID、名称、绝对路径）
    ///
    /// 默认实现返回 None，由具备工作空间数据访问能力的实现方覆盖。
    fn get_workspace_info(&self, _workspace_id: &str) -> Option<WorkspaceInfoVo> {
        None
    }

    /// 解析运维会话（quest）绑定的主机资源 ID 列表
    ///
    /// 默认实现返回空，由具备会话绑定数据访问能力的实现方覆盖
    /// （对应 ops_chat_session.server_ids）。
    fn get_session_server_ids(&self, _session_id: &str) -> Vec<String> {
        Vec::new()
    }

    /// 获取任务 ID
    fn quest_id(&self) -> &str;

    /// 获取记忆图谱处理器
    fn memory_graph_handler(&self) -> &dyn MemoryGraphHandler;

    /// 获取原始记忆处理器
    fn memory_ori_handler(&self) -> &dyn MemoryOriHandler;

    /// 获取短期记忆处理器
    fn memory_short_handler(&self) -> &dyn MemoryShortHandler;

    /// 获取本地工具执行处理器
    fn local_tool_exec_handler(&self) -> &dyn ToolLocalExecHandler;

    /// 获取多通道消息处理器
    fn multi_channel_handler(&self) -> &dyn MultiChannelHandler;

    /// 获取定时任务处理器
    fn schedule_handler(&self) -> &dyn ScheduleHandler;

    /// 获取子智能体处理器
    fn sub_agent_handler(&self) -> &dyn SubAgentHandler;

    /// 获取技能处理器
    fn skill_handler(&self) -> &dyn SkillHandler;

    /// 获取待办事项处理器
    fn todo_handler(&self) -> &dyn TodoHandler;

    /// 获取智能体配置处理器
    fn agent_config_handler(&self) -> &dyn AgentConfigHandler;

    /// 获取智能体配置处理器的 Arc 引用（用于构建 SystemPromptHandler）
    fn agent_config_handler_arc(&self) -> Arc<dyn AgentConfigHandler>;

    /// 获取子智能体处理器的 Arc 引用（用于构建 SystemPromptHandler 与委派链路）
    fn sub_agent_handler_arc(&self) -> Arc<dyn SubAgentHandler>;

    /// 获取技能处理器的 Arc 引用（用于构建 SystemPromptHandler）
    fn skill_handler_arc(&self) -> Arc<dyn SkillHandler>;

    /// 获取工具权限配置 Map
    ///
    /// key = 工具编码（tool name），value = 权限类型。
    /// 未配置的工具不在 Map 中，调用方按默认 [`ToolPermissionType::Run`] 处理。
    fn tool_permission_map(&self) -> &HashMap<String, ToolPermissionType>;

    /// 获取 ops 内部确认工具的 confirmLevel 门槛 Map
    ///
    /// key = 工具编码，value = 已在构建期展开回退后的最终门槛级别
    /// （safe/low/medium/high/critical/auto）。
    /// 默认 None 表示无门槛配置，权限检查器保守维持 Ask。
    fn tool_confirm_levels(&self) -> Option<&HashMap<String, String>> {
        None
    }

    /// 获取互联网搜索网关客户端
    ///
    /// 返回 None 表示未配置远程检索服务。
    fn search_client(&self) -> Option<&dyn SearchClient>;

    /// 获取 MCP 处理器
    ///
    /// 返回 None 表示未启用 MCP 功能。
    fn mcp_handler(&self) -> Option<Arc<dyn McpHandler>> {
        None
    }

    /// 获取 MCP 服务器配置处理器
    ///
    /// 返回 None 表示未启用 MCP 服务器配置管理功能。
    fn mcp_server_config_handler(&self) -> Option<Arc<dyn McpServerConfigHandler>> {
        None
    }

    /// 获取记忆整理器
    fn memory_organization(&self) -> &dyn MemoryOrganization;

    /// 设置记忆整理器
    ///
    /// 记忆整理器在运行时可能需要动态替换（如切换模型配置后重建）。
    fn set_memory_organization(&self, org: Box<dyn MemoryOrganization>);

    /// 获取共享的序列号生成器
    ///
    /// 所有会话使用同一个 [`AtomicI64`] 实例，
    /// 保证所有记忆记录的 sequenceNo 在同一序列上单调递增。
    fn shared_sequence(&self) -> &AtomicI64;
}
