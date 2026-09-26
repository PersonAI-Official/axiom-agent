//! 记忆处理器模块
//!
//! 对应 Java: `handler/memory/` 包
//!
//! 包含记忆图谱、原始记忆、短期记忆处理器接口及记忆整理器，
//! 以及相关的数据传输对象（DTO）和视图对象（VO）。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crab_chatmodel::AgentUploadFile;

// ─── 记忆图谱处理器 ──────────────────────────────────────────

/// 记忆图谱处理器
///
/// 对应 Java: `MemoryGraphHandler`
///
/// 提供图谱节点与边的增删改查操作，用于知识图谱管理。
pub trait MemoryGraphHandler: Send + Sync {
    /// 添加节点到图谱
    ///
    /// 对应 Java: `addNode` / `addNodeById`
    ///
    /// # 参数
    /// - `node` - 节点保存 DTO
    ///
    /// # 返回
    /// 新节点的 ID
    fn add_node(&self, node: GraphNodeSaveDto) -> String;

    /// 更新图谱中的节点基础信息
    ///
    /// 对应 Java: `updateNode`
    ///
    /// # 参数
    /// - `id` - 要更新的节点 ID
    /// - `dto` - 节点更新 DTO
    ///
    /// # 返回
    /// 更新是否成功
    fn update_node(&self, id: &str, dto: GraphNodeUpdateDto) -> bool;

    /// 从图谱中物理删除节点（内部/管理用途）
    ///
    /// 对应 Java: `deleteNode`
    ///
    /// # 参数
    /// - `id` - 要删除的节点 ID
    ///
    /// # 返回
    /// 删除是否成功
    fn delete_node(&self, id: &str) -> bool;

    /// 逻辑删除图谱节点（置 deleted_at 标记，保留审计与恢复能力）
    ///
    /// 对应 Java: `logicDeleteNode`
    ///
    /// # 参数
    /// - `id` - 要删除的节点 ID
    ///
    /// # 返回
    /// 删除是否成功；默认实现退化为物理删除
    fn logic_delete_node(&self, id: &str) -> bool {
        self.delete_node(id)
    }

    /// 替代图谱节点：关闭旧节点有效期 + 以同父节点写入新节点 + 建立「替代」边
    ///
    /// # 参数
    /// - `old_id` - 被替代的旧节点 ID
    /// - `node` - 新节点内容
    ///
    /// # 返回
    /// 成功时返回新节点 ID；默认实现返回不支持错误
    fn supersede_node(&self, _old_id: &str, _node: GraphNodeSaveDto) -> Result<String, String> {
        Err("当前实现不支持节点替代操作".to_string())
    }

    /// 检测同父节点下与指定节点向量近重复的节点
    ///
    /// # 参数
    /// - `node_id` - 基准节点 ID
    /// - `max_distance` - 余弦距离阈值（小于该值判为近重复）
    ///
    /// # 返回
    /// 近重复节点列表；默认实现返回空
    fn near_duplicates(&self, _node_id: &str, _max_distance: f64) -> Vec<GraphNearDuplicateVo> {
        Vec::new()
    }

    /// 根据主键查询节点详情
    ///
    /// 对应 Java: `getNodeById`
    ///
    /// # 参数
    /// - `id` - 节点主键 ID
    ///
    /// # 返回
    /// 节点详情，未找到时返回 None
    fn get_node_by_id(&self, id: &str) -> Option<GraphNodeVo>;

    /// 混合检索图谱节点
    ///
    /// 对应 Java: `queryGraph`
    ///
    /// # 参数
    /// - `query` - 查询条件
    ///
    /// # 返回
    /// 匹配的节点列表
    fn query_nodes(&self, query: &GraphQueryDto) -> Vec<GraphNodeVo>;

    /// 添加两个节点之间的边（关系）
    ///
    /// 对应 Java: `addEdge`
    ///
    /// # 参数
    /// - `edge` - 边保存 DTO
    ///
    /// # 返回
    /// 新边的 ID
    fn add_edge(&self, edge: GraphEdgeSaveDto) -> String;

    /// 删除边
    ///
    /// 对应 Java: `deleteEdge`
    ///
    /// # 参数
    /// - `id` - 要删除的边 ID
    ///
    /// # 返回
    /// 删除是否成功
    fn delete_edge(&self, id: &str) -> bool;

    /// 查询与指定节点关联的全部边（出边 + 入边）
    ///
    /// # 参数
    /// - `node_id` - 节点 ID
    ///
    /// # 返回
    /// 关联边列表；默认实现返回空
    fn get_node_edges(&self, _node_id: &str) -> Vec<GraphEdgeVo> {
        Vec::new()
    }

    /// 按关系标签检索边
    ///
    /// # 参数
    /// - `relation_label` - 关系标签（如"依赖于"）
    /// - `limit` - 检索条数限制
    ///
    /// # 返回
    /// 匹配的边列表；默认实现返回空
    fn query_edges(&self, _relation_label: &str, _limit: Option<usize>) -> Vec<GraphEdgeVo> {
        Vec::new()
    }
}

/// 图谱节点保存 DTO
///
/// 对应 Java: `MemoryGraphHandler.addNode` 的参数封装
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphNodeSaveDto {
    /// 节点名称/标签
    pub name: String,
    /// 节点内容（写入内容表）
    pub content: String,
    /// 节点描述（可选，独立于内容；未传时回退为内容）
    pub description: Option<String>,
    /// 节点扩展属性（可选，JSON 字符串）
    pub attributes: Option<String>,
    /// 父节点 ID（可选，用于构建层级关系）
    pub parent_id: Option<String>,
    /// 节点类型
    pub r#type: String,
    /// 原文回溯指针（可选，如对话摘要节点记录 raw_memory id 列表）
    pub source_ref: Option<String>,
    /// 来源主机资源 ID 列表（可选；空/None = 通用记忆。
    /// 未显式给出时写入层会尝试从 attributes JSON 的 serverIds 键解析）
    #[serde(default)]
    pub server_ids: Option<Vec<String>>,
    /// 来源会话（quest）ID 列表（可选，用于溯源与同会话加权）
    #[serde(default)]
    pub quest_ids: Option<Vec<String>>,
}

/// 图谱节点更新 DTO
///
/// 对应 Java: `MemoryGraphHandler.updateNode` 的参数封装
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GraphNodeUpdateDto {
    /// 新的节点名称（可选）
    pub name: Option<String>,
    /// 新的节点描述内容（可选）
    pub content: Option<String>,
    /// 新的父节点 ID（可选）
    pub parent_id: Option<String>,
    /// 新的节点类型（可选）
    pub r#type: Option<String>,
}

/// 图谱节点视图对象
///
/// 对应 Java: `MemoryGraphHandler.GraphNode`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphNodeVo {
    /// 节点唯一标识
    pub id: String,
    /// 节点名称/标签
    pub name: String,
    /// 节点描述内容
    pub content: String,
    /// 父节点 ID
    pub parent_id: Option<String>,
    /// 节点类型
    pub r#type: String,
    /// 原文回溯指针（可选）
    pub source_ref: Option<String>,
    /// 来源主机资源 ID 列表（空 = 通用记忆）
    #[serde(default)]
    pub server_ids: Vec<String>,
    /// 来源会话（quest）ID 列表
    #[serde(default)]
    pub quest_ids: Vec<String>,
    /// 事实生效时间（RFC3339，可选）
    pub valid_from: Option<String>,
    /// 事实失效时间（RFC3339，可选；非空表示已被替代/已失效）
    pub valid_to: Option<String>,
}

/// 图谱边视图对象
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphEdgeVo {
    /// 边唯一标识
    pub id: String,
    /// 源节点 ID
    pub source_id: String,
    /// 目标节点 ID
    pub target_id: String,
    /// 关系标签
    pub relation_label: String,
}

/// 图谱边保存 DTO
///
/// 对应 Java: `MemoryGraphHandler.addEdge` 的参数封装
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphEdgeSaveDto {
    /// 源节点 ID
    pub source_id: String,
    /// 目标节点 ID
    pub target_id: String,
    /// 关系标签
    pub relation_label: String,
}

/// 近重复节点视图对象
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphNearDuplicateVo {
    /// 节点 ID
    pub id: String,
    /// 节点名称
    pub name: String,
    /// 与基准节点的向量余弦距离
    pub distance: f64,
}

/// 图谱查询 DTO
///
/// 对应 Java: `MemoryGraphHandler.queryGraph` 的参数封装
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GraphQueryDto {
    /// 父节点 ID，传入则只查询该节点的子节点
    pub parent_id: Option<String>,
    /// 查询字符串
    pub query: Option<String>,
    /// 查询向量（可选，由调用方生成；缺省时退化为纯 FTS 检索）
    pub query_embedding: Option<Vec<f32>>,
    /// 检索条数限制
    pub limit: Option<usize>,
    /// 是否对命中节点做同父 ±1 兄弟节点扩展（默认 false）
    pub expand_neighbors: Option<bool>,
    /// 是否包含已失效节点（valid_to 已过期；默认 false）
    pub include_expired: Option<bool>,
    /// 时间点查询（RFC3339），传入则返回该时间点有效的节点
    pub as_of: Option<String>,
    /// 当前会话绑定的主机资源 ID 列表（可选）。
    /// 传入后命中节点按「同资源优先、通用居中、跨资源降权」加权排序，
    /// 且检索结果可据此标注出处（本机记忆/通用记忆/跨机记忆）
    pub server_ids: Option<Vec<String>>,
}

// ─── 原始记忆处理器 ──────────────────────────────────────────

/// 原始记忆处理器
///
/// 对应 Java: `MemoryOriHandler`
///
/// 提供对原始对话记录和事件记录的增删改查操作。
/// 原始记忆是未经整理的完整对话历史，用于后续记忆整理和回溯。
pub trait MemoryOriHandler: Send + Sync {
    /// 新增单条原始记忆记录
    ///
    /// 对应 Java: `add(ChatRecordSaveDto)`
    ///
    /// # 参数
    /// - `request` - 原始记忆保存 DTO
    ///
    /// # 返回
    /// 新增记录 ID
    fn add(&self, request: OriChatRecordSaveDto) -> String;

    /// 批量新增原始记忆记录
    ///
    /// 对应 Java: `add(List<ChatRecordSaveDto>)`
    ///
    /// # 参数
    /// - `requests` - 原始记忆保存 DTO 列表
    ///
    /// # 返回
    /// 是否新增成功
    fn add_batch(&self, requests: Vec<OriChatRecordSaveDto>) -> bool;

    /// 根据 ID 获取原始记忆记录
    ///
    /// 对应 Java: `getById`
    ///
    /// # 参数
    /// - `id` - 记录 ID
    ///
    /// # 返回
    /// 记录详情，未找到时返回 None
    fn get_by_id(&self, id: &str) -> Option<OriChatRecordVo>;

    /// 根据 ID 列表批量获取原始记忆记录（按序号升序）
    ///
    /// # 参数
    /// - `ids` - 记录 ID 列表
    ///
    /// # 返回
    /// 命中的记录列表，默认实现返回空
    fn get_by_ids(&self, _ids: &[String]) -> Vec<OriChatRecordVo> {
        Vec::new()
    }

    /// 根据会话 ID 获取对话记录列表
    ///
    /// 对应 Java: `getRecordListByConversationId`
    ///
    /// # 参数
    /// - `agent_type` - 智能体类型（如 main、search_context_agent）
    /// - `conversation_id` - 会话 ID
    ///
    /// # 返回
    /// 该会话下的所有对话记录
    fn get_by_conversation_id(
        &self,
        agent_type: &str,
        conversation_id: &str,
    ) -> Vec<OriChatRecordVo>;

    /// 查询未摘要的原始记录
    ///
    /// 对应 Java: `getNotSummaryRecordList`
    ///
    /// # 参数
    /// - `agent_type` - 智能体类型
    ///
    /// # 返回
    /// 未进行摘要的原始记录列表
    fn get_not_summary_records(&self, agent_type: &str) -> Vec<OriChatRecordVo>;

    /// 更新摘要状态为已摘要
    ///
    /// 对应 Java: `updateSummaryStatus`
    ///
    /// # 参数
    /// - `ids` - 需要标记为已摘要的记录 ID 列表
    fn update_summary_status(&self, ids: &[String]);

    /// 新增单条事件记录
    ///
    /// 对应 Java: `addEvent(EventRecordSaveDto)`
    ///
    /// # 参数
    /// - `request` - 事件记录保存 DTO
    ///
    /// # 返回
    /// 新增记录 ID
    fn add_event(&self, request: EventRecordSaveDto) -> String;

    /// 批量新增事件记录
    ///
    /// 对应 Java: `addEvent(List<EventRecordSaveDto>)`
    ///
    /// # 参数
    /// - `requests` - 事件记录保存 DTO 列表
    ///
    /// # 返回
    /// 是否新增成功
    fn add_events(&self, requests: Vec<EventRecordSaveDto>) -> bool;
}

/// 原始记忆保存 DTO
///
/// 对应 Java: `MemoryOriHandler.ChatRecordSaveDto`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OriChatRecordSaveDto {
    /// 消息角色（user / assistant / tool）
    pub role: String,
    /// 消息内容
    pub content: String,
    /// 智能体类型（main / search / skill / memory）
    pub agent_type: String,
    /// 会话 ID
    pub conversation_id: String,
    /// 上传文件列表
    pub upload_file_list: Vec<AgentUploadFile>,
    /// 输入 token 数
    pub input_token: Option<i64>,
    /// 输出 token 数
    pub output_token: Option<i64>,
    /// 缓存命中输入 token 数
    pub cached_input_token: Option<i64>,
    /// 创建时间
    pub create_time: DateTime<Utc>,
    /// 序列号（跨智能体共享、单调递增）
    pub sequence_no: i64,
    /// 工作空间 ID
    pub workspace_id: Option<String>,
    /// 任务 ID
    pub quest_id: Option<String>,
}

/// 原始记忆视图对象
///
/// 对应 Java: `MemoryOriHandler.ChatRecordVo`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OriChatRecordVo {
    /// 记录唯一标识
    pub id: String,
    /// 消息角色
    pub role: String,
    /// 消息内容
    pub content: String,
    /// 智能体类型
    pub agent_type: String,
    /// 会话 ID
    pub conversation_id: String,
    /// 是否已经进行摘要
    pub is_summary: bool,
    /// 上传文件列表
    pub upload_file_list: Vec<AgentUploadFile>,
    /// 输入 token 数
    pub input_token: Option<i64>,
    /// 输出 token 数
    pub output_token: Option<i64>,
    /// 缓存命中输入 token 数
    pub cached_input_token: Option<i64>,
    /// 创建时间
    pub create_time: DateTime<Utc>,
    /// 序列号
    pub sequence_no: i64,
    /// 工作空间 ID
    pub workspace_id: Option<String>,
    /// 任务 ID
    pub quest_id: Option<String>,
}

/// 事件记录保存 DTO
///
/// 对应 Java: `MemoryOriHandler.EventRecordSaveDto`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventRecordSaveDto {
    /// 事件类型，如 RUN_STARTED / TEXT_MESSAGE_CONTENT / TOOL_CALL_START
    pub event_type: String,
    /// 智能体类型（main / search / skill / memory）
    pub agent_type: String,
    /// 会话 ID
    pub conversation_id: String,
    /// Agent 执行阶段（INPUT / THINKING / TOOL_EXECUTION / OUTPUT）
    pub agent_phase: Option<String>,
    /// 事件可见性（SHOW / COLLAPSED / HIDDEN / NA）
    pub visibility: Option<String>,
    /// 事件载荷（JSON 字符串），存放事件特有的业务数据
    pub payload: String,
    /// 创建时间
    pub create_time: DateTime<Utc>,
    /// 序列号
    pub sequence_no: i64,
    /// 工作空间 ID
    pub workspace_id: Option<String>,
    /// 任务 ID
    pub quest_id: Option<String>,
}

// ─── 短期记忆处理器 ──────────────────────────────────────────

/// 短期记忆处理器
///
/// 对应 Java: `MemoryShortHandler`
///
/// 提供对短期记忆数据的增删改查操作。
/// 短期记忆是经过整理压缩后的对话上下文，用于维持智能体的工作记忆。
pub trait MemoryShortHandler: Send + Sync {
    /// 查询指定智能体类型的短期记忆
    ///
    /// 对应 Java: `getShortTermMemoryList`
    ///
    /// # 参数
    /// - `agent_type` - 智能体类型（如 main、search_context_agent），为 None 时查询全部
    ///
    /// # 返回
    /// 短期记忆列表
    fn get_short_term_memory_list(&self, agent_type: Option<&str>) -> Vec<ShortChatRecordVo>;

    /// 保存短期记忆内容（追加模式）
    ///
    /// 对应 Java: `saveInstanceMemory`
    ///
    /// # 参数
    /// - `dtos` - 短期记忆保存 DTO 列表
    fn save_instance_memory(&self, dtos: &[ShortChatRecordSaveDto]);

    /// 删除所有子智能体（非 main）的短期记忆
    ///
    /// 对应 Java: `deleteSubAgentMemory`
    fn delete_sub_agent_memory(&self);

    /// 删除指定智能体类型的全部短期记忆
    ///
    /// 用于压缩后批量替换短期记忆表数据。
    ///
    /// # 参数
    /// - `agent_type` - 智能体类型（如 main）
    fn delete_by_agent_type(&self, agent_type: &str);

    /// 按会话 ID 集合删除短期记忆（D7：压缩回写前的作用域删除）
    ///
    /// 只删除本次压缩读到的会话，压缩期间由并发对话写入的新会话记录不受影响。
    ///
    /// 默认实现回退到整型删除（保持既有行为）；存储层支持按会话删除时应覆盖本方法。
    ///
    /// # 参数
    /// - `agent_type` - 智能体类型（如 main），供回退实现使用
    /// - `conversation_ids` - 本次压缩读到的会话 ID 集合
    fn delete_by_conversation_ids(&self, agent_type: &str, conversation_ids: &[String]) {
        let _ = conversation_ids;
        self.delete_by_agent_type(agent_type);
    }
}

/// 短期记忆视图对象
///
/// 对应 Java: `MemoryShortHandler.ChatRecordVo`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShortChatRecordVo {
    /// 记录唯一标识
    pub id: String,
    /// 消息角色
    pub role: String,
    /// 消息内容
    pub content: String,
    /// 智能体类型
    pub agent_type: String,
    /// 会话 ID
    pub conversation_id: String,
    /// 输入 token 数
    pub input_token: Option<i64>,
    /// 输出 token 数
    pub output_token: Option<i64>,
    /// 缓存命中输入 token 数
    pub cached_input_token: Option<i64>,
    /// 上传文件业务对象列表
    pub upload_file_bo_list: Vec<UploadFileBo>,
    /// 创建时间
    pub create_time: DateTime<Utc>,
    /// 序列号
    pub sequence_no: i64,
    /// 工作空间 ID
    pub workspace_id: Option<String>,
    /// 任务 ID
    pub quest_id: Option<String>,
}

/// 短期记忆保存 DTO
///
/// 对应 Java: `MemoryShortHandler.ChatRecordSaveDto`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShortChatRecordSaveDto {
    /// 消息角色
    pub role: String,
    /// 消息内容
    pub content: String,
    /// 智能体类型
    pub agent_type: String,
    /// 会话 ID
    pub conversation_id: String,
    /// 父级会话 ID（交互式子智能体的行填父级 conversation_id，主智能体行为 None）
    #[serde(default)]
    pub parent_conversation_id: Option<String>,
    /// 输入 token 数
    pub input_token: Option<i64>,
    /// 输出 token 数
    pub output_token: Option<i64>,
    /// 缓存命中输入 token 数
    pub cached_input_token: Option<i64>,
    /// 上传文件业务对象列表
    pub upload_file_list: Vec<UploadFileBo>,
    /// 创建时间
    pub create_time: DateTime<Utc>,
    /// 序列号
    pub sequence_no: i64,
    /// 工作空间 ID
    pub workspace_id: Option<String>,
    /// 任务 ID
    pub quest_id: Option<String>,
}

/// 上传文件业务对象
///
/// 对应 Java: `MemoryShortHandler.UploadFileBo`
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UploadFileBo {
    /// 文件名称
    pub name: String,
    /// 文件内容
    pub content: Option<String>,
    /// 文件 URL
    pub url: Option<String>,
}

// ─── 记忆整理器 ──────────────────────────────────────────────

/// 记忆整理器
///
/// 对应 Java: `MemoryOrganization`
///
/// 负责将原始记忆整理为短期记忆，实现记忆的压缩和提炼。
/// 由上层模块提供具体实现（如 `MemoryOrganizationDefault`）并注入到 HandlerContext。
pub trait MemoryOrganization: Send + Sync {
    /// 整理短期记忆
    ///
    /// 对应 Java: `organizationShort`
    ///
    /// # 参数
    /// - `conversation_id` - 会话 ID
    fn organization_short(&self, conversation_id: &str);
}
