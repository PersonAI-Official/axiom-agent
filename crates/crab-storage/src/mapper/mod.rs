//! 数据映射器模块
//!
//! 对应 Java MyBatis-Plus 的 Mapper 层，提供各表的 CRUD 操作。
//! 每个 Mapper 包含一个 `#[async_trait]` trait 和一个 `XxxMapperImpl` 实现。

pub mod app_metadata;
pub mod entities_vec;
pub mod event_record;
pub mod kg_entities;
pub mod kg_entity_content;
pub mod kg_relations;
pub mod ops_alert;
pub mod ops_audit_log;
pub mod ops_chat_session;
pub mod ops_dynamic_group_rule;
pub mod ops_file_version;
pub mod ops_metric_aggregation;
pub mod ops_notify_channel;
pub mod ops_notify_log;
pub mod ops_prediction_result;
pub mod ops_report;
pub mod ops_server;
pub mod ops_server_group;
pub mod ops_server_metric;
pub mod ops_server_status_log;
pub mod quest_info;
pub mod raw_memory;
pub mod schedule_task;
pub mod short_term_memory;
pub mod skill;
pub mod skill_resource;
pub mod skill_vec;
pub mod sub_agent;
pub mod system_config;

// 重新导出 Mapper trait
pub use app_metadata::AppMetadataMapper;
pub use entities_vec::EntitiesVecMapper;
pub use event_record::EventRecordMapper;
pub use kg_entities::{KgEntitiesMapper, KgEntityQueryFilter};
pub use kg_entity_content::KgEntityContentMapper;
pub use kg_relations::KgRelationsMapper;
pub use ops_alert::OpsAlertMapper;
pub use ops_audit_log::{OpsAuditLogMapper, OpsAuditLogPage, OpsAuditQueryFilter};
pub use ops_chat_session::OpsChatSessionMapper;
pub use ops_dynamic_group_rule::OpsDynamicGroupRuleMapper;
pub use ops_file_version::{OpsFileSnapshotMapper, OpsFileVersionMapper};
pub use ops_metric_aggregation::{MetricAggRow, OpsMetricDailyMapper, OpsMetricHourlyMapper};
pub use ops_notify_channel::OpsNotifyChannelMapper;
pub use ops_notify_log::OpsNotifyLogMapper;
pub use ops_prediction_result::OpsPredictionResultMapper;
pub use ops_report::OpsReportMapper;
pub use ops_server::OpsServerMapper;
pub use ops_server_group::OpsServerGroupMapper;
pub use ops_server_metric::OpsServerMetricMapper;
pub use ops_server_status_log::OpsServerStatusLogMapper;
pub use quest_info::QuestInfoMapper;
pub use raw_memory::RawMemoryMapper;
pub use schedule_task::ScheduleTaskMapper;
pub use short_term_memory::ShortTermMemoryMapper;
pub use skill::{SkillMapper, SkillMapperImpl};
pub use skill_resource::{SkillResourceMapper, SkillResourceMapperImpl};
pub use skill_vec::{SkillVecMapper, SkillVecMapperImpl};
pub use sub_agent::SubAgentMapper;
pub use system_config::SystemConfigMapper;

// 重新导出 Mapper 实现
pub use app_metadata::AppMetadataMapperImpl;
pub use entities_vec::EntitiesVecMapperImpl;
pub use event_record::EventRecordMapperImpl;
pub use kg_entities::KgEntitiesMapperImpl;
pub use kg_entity_content::KgEntityContentMapperImpl;
pub use kg_relations::KgRelationsMapperImpl;
pub use ops_alert::OpsAlertMapperImpl;
pub use ops_audit_log::OpsAuditLogMapperImpl;
pub use ops_chat_session::OpsChatSessionMapperImpl;
pub use ops_dynamic_group_rule::OpsDynamicGroupRuleMapperImpl;
pub use ops_file_version::{OpsFileSnapshotMapperImpl, OpsFileVersionMapperImpl};
pub use ops_metric_aggregation::{OpsMetricDailyMapperImpl, OpsMetricHourlyMapperImpl};
pub use ops_notify_channel::OpsNotifyChannelMapperImpl;
pub use ops_notify_log::OpsNotifyLogMapperImpl;
pub use ops_prediction_result::OpsPredictionResultMapperImpl;
pub use ops_report::OpsReportMapperImpl;
pub use ops_server::OpsServerMapperImpl;
pub use ops_server_group::OpsServerGroupMapperImpl;
pub use ops_server_metric::OpsServerMetricMapperImpl;
pub use ops_server_status_log::OpsServerStatusLogMapperImpl;
pub use quest_info::QuestInfoMapperImpl;
pub use raw_memory::RawMemoryMapperImpl;
pub use schedule_task::ScheduleTaskMapperImpl;
pub use short_term_memory::ShortTermMemoryMapperImpl;
pub use sub_agent::SubAgentMapperImpl;
pub use system_config::SystemConfigMapperImpl;
