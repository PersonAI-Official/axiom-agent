//! # crab-storage
//!
//! Person-Ai 数据层，对应 Java 模块 `person-ai-springboot` 中的 MyBatis-Plus 数据访问层。
//!
//! 基于 SQLite + sqlite-vec + libsimple 实现，提供：
//!
//! - **数据库连接池** ([`db::DbPool`]): 封装 SQLite 连接，支持异步查询和扩展加载
//! - **实体对象** ([`entity`]): 26 张表的 PO (Persistent Object) 结构体
//! - **数据映射器** ([`mapper`]): 各表的 CRUD 操作 trait 及实现
//! - **FFI 扩展** ([`ffi`]): sqlite-vec (向量检索) 和 libsimple (中文分词) 扩展加载

pub mod db;
pub mod entity;
pub mod error;
pub mod ffi;
pub mod mapper;

// 重新导出常用类型
pub use db::DbPool;
pub use error::{Result, StorageError};
pub use rusqlite::Connection;

// 重新导出实体类型
pub use entity::{
    AiAgentConfigPo, AiAgentPo, AiAgentRelationPo, EntitiesVecPo, EventRecordPo,
    KgEntityContentPo, KgEntityPo, KgRelationPo, OpsAlertPo, OpsAuditLogPo, OpsChatSessionPo,
    OpsServerMetricPo, OpsServerPo, QuestInfoPo, RawMemoryPo, ScheduleTaskPo, SecretKeyPo,
    ShortTermMemoryPo, SkillPo, SkillResourcePo, SkillVecPo, SubAgentPo, SystemConfigPo,
    TodoItemPo, VectorSearchResult, WorkspaceInfoPo,
};

// 重新导出 Mapper trait
pub use mapper::{
    AiAgentConfigMapper, AiAgentMapper, AiAgentRelationMapper,
    AppMetadataMapper, EntitiesVecMapper, EventRecordMapper, KgEntitiesMapper,
    KgEntityContentMapper, KgEntityQueryFilter, KgRelationsMapper,
    OpsAlertMapper, OpsAuditLogMapper, OpsAuditLogPage, OpsAuditQueryFilter, OpsChatSessionMapper,
    OpsServerMapper, OpsServerMetricMapper, QuestInfoMapper, RawMemoryMapper, ScheduleTaskMapper,
    SecretKeyMapper, ShortTermMemoryMapper, SkillMapper, SkillResourceMapper, SkillVecMapper,
    SubAgentMapper, SystemConfigMapper, TodoItemMapper, WorkspaceInfoMapper,
};

// 重新导出 Mapper 实现
pub use mapper::{
    AiAgentConfigMapperImpl, AiAgentMapperImpl, AiAgentRelationMapperImpl,
    AppMetadataMapperImpl, EntitiesVecMapperImpl, EventRecordMapperImpl,
    KgEntitiesMapperImpl, KgEntityContentMapperImpl, KgRelationsMapperImpl,
    OpsAlertMapperImpl, OpsAuditLogMapperImpl, OpsChatSessionMapperImpl, OpsServerMapperImpl,
    OpsServerMetricMapperImpl, QuestInfoMapperImpl, RawMemoryMapperImpl, ScheduleTaskMapperImpl,
    SecretKeyMapperImpl, ShortTermMemoryMapperImpl, SkillMapperImpl, SkillResourceMapperImpl,
    SkillVecMapperImpl, SubAgentMapperImpl, SystemConfigMapperImpl, TodoItemMapperImpl,
    WorkspaceInfoMapperImpl,
};
