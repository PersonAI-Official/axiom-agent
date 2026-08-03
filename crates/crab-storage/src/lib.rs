//! # crab-storage
//!
//! Person-Ai 数据层，对应 Java 模块 `person-ai-springboot` 中的 MyBatis-Plus 数据访问层。
//!
//! 基于 SQLite + sqlite-vec + libsimple 实现，提供：
//!
//! - **数据库连接池** ([`db::DbPool`]): 封装 SQLite 连接，支持异步查询和扩展加载
//! - **实体对象** ([`entity`]): 各业务表的 PO (Persistent Object) 结构体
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
    EntitiesVecPo, EventRecordPo, KgEntityContentPo, KgEntityPo, KgRelationPo, OpsAlertPo,
    OpsAuditLogPo, OpsChatSessionPo, OpsDynamicGroupRulePo, OpsFileSnapshotPo, OpsFileVersionPo,
    OpsMetricDailyPo, OpsMetricHourlyPo, OpsNotifyChannelPo, OpsNotifyLogPo, OpsPredictionResultPo,
    OpsReportPo, OpsServerGroupPo, OpsServerMetricPo, OpsServerPo, OpsServerStatusLogPo,
    QuestInfoPo, RawMemoryPo, ScheduleTaskPo, ShortTermMemoryPo, SkillPo, SkillResourcePo,
    SubAgentPo, SystemConfigPo, VectorSearchResult,
};

// 重新导出 Mapper trait
pub use mapper::{
    AppMetadataMapper, EntitiesVecMapper, EventRecordMapper, KgEntitiesMapper,
    KgEntityContentMapper, KgEntityQueryFilter, KgRelationsMapper, MetricAggRow, OpsAlertMapper,
    OpsAuditLogMapper, OpsAuditLogPage, OpsAuditQueryFilter, OpsChatSessionMapper,
    OpsDynamicGroupRuleMapper, OpsFileSnapshotMapper, OpsFileVersionMapper, OpsMetricDailyMapper,
    OpsMetricHourlyMapper, OpsNotifyChannelMapper, OpsNotifyLogMapper, OpsPredictionResultMapper,
    OpsReportMapper, OpsServerGroupMapper, OpsServerMapper, OpsServerMetricMapper,
    OpsServerStatusLogMapper, QuestInfoMapper, RawMemoryMapper, ScheduleTaskMapper,
    ShortTermMemoryMapper, SkillMapper, SkillResourceMapper, SkillVecMapper, SubAgentMapper,
    SystemConfigMapper,
};

// 重新导出 Mapper 实现
pub use mapper::{
    AppMetadataMapperImpl, EntitiesVecMapperImpl, EventRecordMapperImpl, KgEntitiesMapperImpl,
    KgEntityContentMapperImpl, KgRelationsMapperImpl, OpsAlertMapperImpl, OpsAuditLogMapperImpl,
    OpsChatSessionMapperImpl, OpsDynamicGroupRuleMapperImpl, OpsFileSnapshotMapperImpl,
    OpsFileVersionMapperImpl, OpsMetricDailyMapperImpl, OpsMetricHourlyMapperImpl,
    OpsNotifyChannelMapperImpl, OpsNotifyLogMapperImpl, OpsPredictionResultMapperImpl,
    OpsReportMapperImpl, OpsServerGroupMapperImpl, OpsServerMapperImpl, OpsServerMetricMapperImpl,
    OpsServerStatusLogMapperImpl, QuestInfoMapperImpl, RawMemoryMapperImpl, ScheduleTaskMapperImpl,
    ShortTermMemoryMapperImpl, SkillMapperImpl, SkillResourceMapperImpl, SkillVecMapperImpl,
    SubAgentMapperImpl, SystemConfigMapperImpl,
};
