//! 工具实现模块
//!
//! 对应 Java: `chatagent/agent/tools/` 包
//!
//! 纯服务器运维智能体挂载的工具分类：
//! - 记忆图谱只读检索（[`graph`]）
//! - 定时任务管理（[`schedule`]）
//! - 子智能体管理（[`sub_agent`]）
//! - 服务器运维（[`ops_server`] / [`ops_monitor`] / [`ops_exec`] / [`ops_file`] / [`ops_backup`]）

use std::collections::HashMap;
use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use crab_reactmodel::{ToolCategory, ToolDefinition, ToolPermissionType};
use serde_json::Value;

use crate::handler::{
    EmbeddingProvider, LocalExecHandler, LocalFileHandler, MemoryGraphHandler, MemoryOriHandler,
    OpsBackupHandler, OpsExecHandler, OpsFileHandler, OpsMonitorHandler, OpsServerHandler,
    ScheduleHandler, SubAgentChatHandler, SubAgentHandler,
};

pub mod graph;
pub mod local_exec;
pub mod local_file;
pub mod ops_backup;
pub mod ops_exec;
pub mod ops_file;
pub mod ops_monitor;
pub mod ops_server;
pub mod schedule;
pub mod skill;
pub mod sub_agent;

pub use graph::{
    GraphGetChildNodeListTool, GraphGetNodeByIdTool, GraphGetNodeContentByIdTool,
    GraphGetRawMemoryTool, GraphQueryTool,
};
pub use ops_backup::{GetRemoteBackupContentTool, ListRemoteBackupsTool, RestoreRemoteBackupTool};
pub use ops_exec::{ExecCommandTool, GetExecOutputTool, StopExecTool};
pub use ops_file::{
    DeleteRemoteFileTool, ListRemoteDirTool, QueryLogsTool, ReadRemoteFileTool,
    WriteRemoteFileTool,
};
pub use local_exec::{GetLocalExecOutputTool, LocalExecCommandTool, StopLocalExecTool};
pub use local_file::{
    DeleteLocalFileTool, ListLocalDirTool, LocalGrepTool, ReadLocalFileTool, UploadLocalFileTool,
    WriteLocalFileTool,
};
pub use ops_monitor::{GetClusterOverviewTool, ListAlertsTool, QueryMetricsTool, ReportAlertTool};
pub use ops_server::{
    AddServerTool, GetServerTool, ListServersTool, RemoveServerTool, TestConnectionTool,
    UpdateServerTool,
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
pub use sub_agent::{
    AddVirtualSubAgentTool, CallSubAgentTool, DeleteVirtualSubAgentTool, SearchContextTool,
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
    pub const GRAPH_READ: Self = Self {
        category_id: "graphRead",
        display_name: "长期记忆读取",
        description: "检索记忆图谱节点，按 ID 查看节点详情、内容与子节点列表，回溯对话摘要对应的原文记录（graphQuery, graphGetNodeById, graphGetNodeContentById, graphGetChildNodeList, graphGetRawMemory 等）",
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

    pub const LOCAL_EXEC: Self = Self {
        category_id: "localExec",
        display_name: "本地执行",
        description: "在本机执行/停止 shell 命令并获取输出；所有命令经五级风险分级与人工确认流，全部写入审计（localExecCommand, getLocalExecOutput, stopLocalExec）",
    };

    pub const LOCAL_FILE: Self = Self {
        category_id: "localFile",
        display_name: "本地文件",
        description: "读取本地文件、列出本地目录、写入/删除本地文件、搜索文件内容、上传本地文件到远程服务器；写删前自动备份原文件（readLocalFile, listLocalDir, writeLocalFile, deleteLocalFile, localGrep, uploadLocalFile）",
    };

    pub const SKILL_READ: Self = Self {
        category_id: "skillRead",
        display_name: "技能读取",
        description: "检索、获取技能详情与资源文件，同步技能到本地文件，查询/安装远程技能（searchSkill, getSkill, getSkillResource, loadSkillToFiles, queryRemoteSkills, installRemoteSkill）",
    };

    pub const SKILL_WRITE: Self = Self {
        category_id: "skillWrite",
        display_name: "技能管理",
        description: "创建、更新、删除技能及其资源文件（addSkill, updateSkillInfo, updateSkillContent, deleteSkill, updateSkillResource）",
    };

    /// 所有分类类型（按提示词优先级排序，最常用的排在最前面）
    pub const ALL: &[Self] = &[
        Self::OPS_SERVER,
        Self::OPS_MONITOR,
        Self::OPS_EXEC,
        Self::OPS_FILE,
        Self::OPS_BACKUP,
        Self::LOCAL_EXEC,
        Self::LOCAL_FILE,
        Self::GRAPH_READ,
        Self::SUB_AGENT_WORK,
        Self::SCHEDULE_TASK_MANAGER,
        Self::SKILL_READ,
        Self::SKILL_WRITE,
    ];

    /// 分类在提示词中的显示优先级（值越小越靠前）
    pub fn sort_order(category_id: &str) -> usize {
        match category_id {
            "server" => 1,
            "monitor" => 2,
            "exec" => 3,
            "file" => 4,
            "backup" => 5,
            "localExec" => 6,
            "localFile" => 6,
            "graphRead" => 7,
            "subAgentWork" => 8,
            "scheduleTaskManager" => 9,
            "skillRead" => 10,
            "skillWrite" => 11,
            _ => 99,
        }
    }

    /// 虚拟子智能体不可分配的工具集编码
    ///
    /// 这些分类涉及系统级操作或主智能体专属能力，不应暴露给虚拟子智能体。
    pub const SUB_AGENT_FORBIDDEN: &[&str] = &[
        "scheduleTaskManager",
        "subAgentWork",
        "server",
        "monitor",
        "exec",
        "file",
        "backup",
        "localExec",
        "localFile",
    ];
}

// ─── 来源技能工具包装器 ──────────────────────────────────────

/// 带来源分类信息的工具包装器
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
    /// 定时任务处理器
    pub schedule_handler: Arc<dyn ScheduleHandler>,
    /// 子智能体处理器
    pub sub_agent_handler: Arc<dyn SubAgentHandler>,
    /// 记忆图谱处理器
    pub memory_graph_handler: Arc<dyn MemoryGraphHandler>,
    /// 原始记忆处理器（可选，提供摘要节点的原文回溯）
    pub memory_ori_handler: Option<Arc<dyn MemoryOriHandler>>,
    /// 子智能体对话处理器（可选）
    pub sub_agent_chat_handler: Option<Arc<dyn SubAgentChatHandler>>,
    /// 向量嵌入处理器（可选）
    pub embedding_provider: Option<Arc<dyn EmbeddingProvider>>,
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
    /// 本地执行处理器（可选，本地脚本执行工具）
    pub local_exec_handler: Option<Arc<dyn LocalExecHandler>>,
    /// 本地文件处理器（可选，本地文件操作工具）
    pub local_file_handler: Option<Arc<dyn LocalFileHandler>>,
    /// 技能处理器（可选，技能管理工具）
    pub skill_handler: Option<Arc<dyn crate::handler::SkillHandler>>,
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

    // ── 服务器运维（handler 可用时才构建） ─────────────────────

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

    // 本地执行工具
    if ctx.local_exec_handler.is_some() {
        categories.push(build_category(
            &ToolCategoryType::LOCAL_EXEC,
            local_exec::build_local_exec_tools(ctx),
            permission_map,
        ));
    }

    // 本地文件工具
    if ctx.local_file_handler.is_some() {
        categories.push(build_category(
            &ToolCategoryType::LOCAL_FILE,
            local_file::build_local_file_tools(ctx),
            permission_map,
        ));
    }

    // ── 记忆与协同 ────────────────────────────────────────────

    // 图谱读取工具
    categories.push(build_category(
        &ToolCategoryType::GRAPH_READ,
        graph::build_read_tools(ctx),
        permission_map,
    ));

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

    // 技能读取/写入工具
    if ctx.skill_handler.is_some() {
        categories.push(build_category(
            &ToolCategoryType::SKILL_READ,
            skill::build_read_tools(ctx),
            permission_map,
        ));
        categories.push(build_category(
            &ToolCategoryType::SKILL_WRITE,
            skill::build_write_tools(ctx),
            permission_map,
        ));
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

/// 构建动态工具分类（分类信息来自运行时数据）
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
            category_id: "localExec",
            category_name: "本地执行",
            description: "在本机执行/停止 shell 命令并获取输出；所有命令经五级风险分级与人工确认流，全部写入审计（localExecCommand, getLocalExecOutput, stopLocalExec）",
            tools: vec![
                ToolMeta { name: "localExecCommand", description: "在本机执行 shell 命令（用于本地打包、构建、文件操作等）；每条命令执行前必经 low 档模型生成命令解释与五级危险等级并展示在命令审查卡：非常危险直接拦截；其余所有等级（含无风险）一律经用户人工确认后才执行。设置 asyncMode=true 时立即返回 executorId 不等待完成；同步执行时每 3s 推送进度输出到页面，执行超过约 2 分钟转入后台并返回 executorId" },
                ToolMeta { name: "getLocalExecOutput", description: "获取本地后台执行中/已完成命令的输出" },
                ToolMeta { name: "stopLocalExec", description: "停止指定本地后台执行中的命令" },
            ],
        },
        ToolCategoryMeta {
            category_id: "localFile",
            category_name: "本地文件",
            description: "读取本地文件、列出本地目录、写入/删除本地文件、搜索文件内容、上传本地文件到远程服务器；写删前自动备份原文件（readLocalFile, listLocalDir, writeLocalFile, deleteLocalFile, localGrep, uploadLocalFile）",
            tools: vec![
                ToolMeta { name: "readLocalFile", description: "读取本地文本文件内容（单次最大返回 64KB，超出截断）" },
                ToolMeta { name: "listLocalDir", description: "列出本地目录内容（名称/类型/大小/修改时间）" },
                ToolMeta { name: "writeLocalFile", description: "写入本地文本文件内容（全量覆盖，单次最大 64KB）；写入前自动备份原文件，备份失败中止写入；经人工确认流执行" },
                ToolMeta { name: "deleteLocalFile", description: "删除本地单个文件（目录删除走 localExecCommand）；删除前自动备份原文件，备份失败中止删除；经人工确认流执行" },
                ToolMeta { name: "localGrep", description: "在本地目录中递归搜索文件内容（大小写不敏感），返回包含关键字的文件路径、行号与行内容" },
                ToolMeta { name: "uploadLocalFile", description: "通过 SFTP 上传本地文件到远程服务器；经五级风险判定与人工确认流后执行，同步等待完成但每 3s 推送上传进度到页面" },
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
            category_id: "skillRead",
            category_name: "技能读取",
            description: "检索、获取技能详情与资源文件，同步技能到本地文件，查询/安装远程技能（searchSkill, getSkill, getSkillResource, loadSkillToFiles, queryRemoteSkills, installRemoteSkill）",
            tools: vec![
                ToolMeta { name: "searchSkill", description: "混合检索本地技能（分词检索 + 向量检索）；不确定技能 ID、按需求查找可用技能时使用" },
                ToolMeta { name: "getSkill", description: "根据技能 ID 获取技能概要（名称、描述、资源文件清单）；调用后技能正文会在下一步自动注入上下文" },
                ToolMeta { name: "getSkillResource", description: "获取指定技能资源文件的内容；读取技能正文之外的资源文件（脚本、模板等）时使用" },
                ToolMeta { name: "loadSkillToFiles", description: "将数据库中的技能资源同步到本地文件目录" },
                ToolMeta { name: "queryRemoteSkills", description: "按关键字模糊搜索远程技能仓库中的可用技能" },
                ToolMeta { name: "installRemoteSkill", description: "下载并安装远程技能到本地" },
            ],
        },
        ToolCategoryMeta {
            category_id: "skillWrite",
            category_name: "技能管理",
            description: "创建、更新、删除技能及其资源文件（addSkill, updateSkillInfo, updateSkillContent, deleteSkill, updateSkillResource）",
            tools: vec![
                ToolMeta { name: "addSkill", description: "创建新技能（名称、描述）；技能正文需再用 updateSkillContent 写入" },
                ToolMeta { name: "updateSkillInfo", description: "更新技能基本信息（名称和描述）" },
                ToolMeta { name: "updateSkillContent", description: "更新技能正文内容（SKILL.md）" },
                ToolMeta { name: "deleteSkill", description: "根据 ID 删除技能及其资源" },
                ToolMeta { name: "updateSkillResource", description: "更新技能资源文件内容" },
            ],
        },
    ]
}
