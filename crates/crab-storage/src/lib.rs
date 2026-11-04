//! # crab-storage
//!
//! axiom运维智能体 数据层，对应 Java 模块 `person-ai-springboot` 中的 MyBatis-Plus 数据访问层。
//!
//! 基于 SQLite + sqlite-vec + libsimple 实现，提供：
//!
//! - **数据库连接池** ([`db::DbPool`]): 封装 SQLite 连接，支持异步查询和扩展加载
//! - **实体对象** ([`entity`]): 各业务表（含 14 张 ops 运维表）的 PO (Persistent Object) 结构体
//! - **数据映射器** ([`mapper`]): 各表的 CRUD 操作 trait 及实现
//! - **FFI 扩展** ([`ffi`]): sqlite-vec (向量检索) 和 libsimple (中文分词) 扩展加载

pub mod db;
pub mod entity;
pub mod error;
pub mod ffi;
pub mod mapper;
pub mod space;

// 重新导出常用类型
pub use db::DbPool;
pub use error::{Result, StorageError};
pub use rusqlite::Connection;
pub use space::SpaceStats;

// 重新导出实体类型
pub use entity::{
    ChannelPo, EntitiesVecPo, EventRecordPo, KgEntityContentPo, KgEntityPo, KgRelationPo,
    McpServerPo, ObsSourcePo, OpsAlertPo, OpsAlertReportPo, OpsAuditLogPo, OpsChatSessionPo,
    OpsDatasourceMetricPo, OpsDatasourcePo, OpsDynamicGroupRulePo, OpsFindingPo, OpsMetricDailyPo,
    OpsMetricHourlyPo, OpsNotifyChannelPo, OpsNotifyLogPo, OpsPredictionResultPo, OpsReportPo,
    OpsResourceAlertRulePo, OpsResourceCollectLogPo, OpsResourceMetricDailyPo,
    OpsResourceMetricHourlyPo, OpsResourceMetricPo, OpsResourcePo,
    OpsScanTaskPo, OpsServerGroupPo, OpsServerMetricPo, OpsServerPo, OpsServerServicePo,
    OpsServerStatusLogPo, OpsSqlExecRecordPo, OpsWidgetPo, QuestInfoPo, RawMemoryPo,
    ScheduleTaskPo, ScriptExecRecordPo, SecretKeyPo, ShortTermMemoryPo, SkillPo, SkillResourcePo,
    SkillVecPo, SystemConfigPo, TodoItemPo, VectorSearchResult,
};

// 重新导出 Mapper trait
pub use mapper::{
    AppMetadataMapper, ChannelMapper, EntitiesVecMapper, EventRecordMapper, KgEntitiesMapper,
    KgEntityContentMapper, KgEntityQueryFilter, KgRelationsMapper, McpServerMapper, MetricAggRow,
    OpsAlertMapper, OpsAlertReportMapper, OpsAuditLogMapper, OpsAuditLogPage, OpsAuditQueryFilter,
    OpsChatSessionMapper, OpsDatasourceFilter, OpsDatasourceMapper, OpsDatasourceMetricDailyMapper,
    OpsDatasourceMetricDailyPo, OpsDatasourceMetricHourlyMapper, OpsDatasourceMetricHourlyPo,
    OpsDatasourceMetricMapper, OpsDynamicGroupRuleMapper, OpsFindingMapper, OpsMetricDailyMapper,
    ObsSourceMapper, OpsMetricHourlyMapper, OpsNotifyChannelMapper, OpsNotifyLogMapper, OpsPredictionResultMapper,
    OpsReportMapper, OpsResourceAlertRuleMapper, OpsResourceCollectLogMapper, OpsResourceFilter,
    OpsResourceMapper, OpsResourceMetricMapper, OpsScanTaskMapper, OpsServerGroupMapper, OpsServerMapper,
    OpsServerMetricMapper, OpsServerServiceMapper, OpsServerStatusLogMapper, OpsSqlExecQueryFilter,
    OpsSqlExecRecordMapper, OpsSqlExecRecordPage, OpsWidgetMapper, QuestInfoMapper,
    RawMemoryMapper, ScheduleTaskMapper, ScriptExecRecordMapper, SecretKeyMapper,
    ShortTermMemoryMapper, SkillMapper, SkillResourceMapper, SkillVecMapper, SystemConfigMapper,
    TodoItemMapper,
};

// 重新导出 Mapper 实现
pub use mapper::{
    AppMetadataMapperImpl, ChannelMapperImpl, EntitiesVecMapperImpl, EventRecordMapperImpl,
    KgEntitiesMapperImpl, KgEntityContentMapperImpl, KgRelationsMapperImpl, McpServerMapperImpl,
    OpsAlertMapperImpl, OpsAlertReportMapperImpl, OpsAuditLogMapperImpl, OpsChatSessionMapperImpl,
    OpsDatasourceMapperImpl, OpsDatasourceMetricDailyMapperImpl,
    OpsDatasourceMetricHourlyMapperImpl, OpsDatasourceMetricMapperImpl,
    OpsDynamicGroupRuleMapperImpl, OpsFindingMapperImpl, OpsMetricDailyMapperImpl,
    ObsSourceMapperImpl, OpsMetricHourlyMapperImpl, OpsNotifyChannelMapperImpl, OpsNotifyLogMapperImpl,
    OpsPredictionResultMapperImpl, OpsReportMapperImpl, OpsResourceAlertRuleMapperImpl,
    OpsResourceCollectLogMapperImpl, OpsResourceMapperImpl, OpsResourceMetricMapperImpl,
    OpsScanTaskMapperImpl,
    OpsServerGroupMapperImpl, OpsServerMapperImpl, OpsServerMetricMapperImpl,
    OpsServerServiceMapperImpl, OpsServerStatusLogMapperImpl, OpsSqlExecRecordMapperImpl,
    OpsWidgetMapperImpl, QuestInfoMapperImpl, RawMemoryMapperImpl, ScheduleTaskMapperImpl,
    ScriptExecRecordMapperImpl, SecretKeyMapperImpl, ShortTermMemoryMapperImpl, SkillMapperImpl,
    SkillResourceMapperImpl, SkillVecMapperImpl, SystemConfigMapperImpl, TodoItemMapperImpl,
};
