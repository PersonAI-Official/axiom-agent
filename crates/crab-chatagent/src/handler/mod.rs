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
pub mod embedding;
pub mod memory;
pub mod ops;
pub mod schedule;
pub mod skill;
pub mod sub_agent;
pub mod tool;

// ─── 重新导出所有处理器 trait 和数据模型 ──────────────────────────

pub use agent_config::{AgentConfigHandler, AgentInfoVo};
pub use embedding::EmbeddingProvider;
pub use memory::{
    EventRecordSaveDto, GraphEdgeSaveDto, GraphNearDuplicateVo, GraphNodeSaveDto,
    GraphNodeUpdateDto, GraphNodeVo, GraphQueryDto, MemoryGraphHandler, MemoryOriHandler,
    MemoryOrganization, MemoryShortHandler, OriChatRecordSaveDto, OriChatRecordVo,
    ShortChatRecordSaveDto, ShortChatRecordVo, UploadFileBo,
};
pub use ops::{
    LocalDirEntryVo, LocalExecAcceptedVo, LocalExecHandler, LocalExecOutputVo,
    LocalExecRequestDto, LocalFileHandler, LocalGrepMatchVo, OpsAlertVo, OpsAuditBriefVo,
    OpsBackupHandler, OpsClusterOverviewVo, OpsExecAcceptedVo, OpsExecHandler, OpsExecOutputVo,
    OpsExecRequestDto, OpsFileHandler, OpsMetricSampleVo, OpsMonitorHandler,
    OpsRemoteBackupEntryVo, OpsRemoteDirEntryVo, OpsServerAddDto, OpsServerDetailVo,
    OpsServerHandler, OpsServerVo, OpsTestConnectionVo, OpsTopConsumerVo,
};
pub use schedule::{ScheduleHandler, ScheduleTaskSaveDto, ScheduleTaskVo};
pub use skill::{RemoteSkillVo, SkillDetailVo, SkillHandler, SkillSaveDto, SkillVo};
pub use sub_agent::{DelegationContext, SubAgentChatHandler, SubAgentHandler, SubAgentInfo, SubAgentRef};
pub use tool::{CodeSearchResult, ToolLocalExecHandler};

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
/// - 工作空间语义搜索（背景知识前置检索）
/// - 定时任务
/// - 子智能体管理
/// - 智能体配置
/// - 工具权限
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


    /// 获取任务 ID
    fn quest_id(&self) -> &str;

    /// 获取记忆图谱处理器
    fn memory_graph_handler(&self) -> &dyn MemoryGraphHandler;

    /// 获取原始记忆处理器
    fn memory_ori_handler(&self) -> &dyn MemoryOriHandler;

    /// 获取短期记忆处理器
    fn memory_short_handler(&self) -> &dyn MemoryShortHandler;

    /// 获取本地工具执行处理器（仅保留工作空间语义搜索，供背景知识前置检索）
    fn local_tool_exec_handler(&self) -> &dyn ToolLocalExecHandler;

    /// 获取定时任务处理器
    fn schedule_handler(&self) -> &dyn ScheduleHandler;

    /// 获取子智能体处理器
    fn sub_agent_handler(&self) -> &dyn SubAgentHandler;

    /// 获取智能体配置处理器
    fn agent_config_handler(&self) -> &dyn AgentConfigHandler;

    /// 获取智能体配置处理器的 Arc 引用（用于构建 SystemPromptHandler）
    fn agent_config_handler_arc(&self) -> Arc<dyn AgentConfigHandler>;

    /// 获取子智能体处理器的 Arc 引用（用于构建 SystemPromptHandler）
    fn sub_agent_handler_arc(&self) -> Arc<dyn SubAgentHandler>;

    /// 获取工具权限配置 Map
    ///
    /// key = 工具编码（tool name），value = 权限类型。
    /// 未配置的工具不在 Map 中，调用方按默认 [`ToolPermissionType::Run`] 处理。
    fn tool_permission_map(&self) -> &HashMap<String, ToolPermissionType>;

    /// 获取记忆整理器
    fn memory_organization(&self) -> &dyn MemoryOrganization;

    /// 设置记忆整理器
    ///
    /// 记忆整理器在运行时可能需要动态替换（如切换模型配置后重建）。
    fn set_memory_organization(&self, org: Box<dyn MemoryOrganization>);

    /// 获取跨智能体共享的序列号生成器
    ///
    /// 主智能体和所有子智能体使用同一个 [`AtomicI64`] 实例，
    /// 保证所有记忆记录的 sequenceNo 在同一序列上单调递增。
    fn shared_sequence(&self) -> &AtomicI64;
}
