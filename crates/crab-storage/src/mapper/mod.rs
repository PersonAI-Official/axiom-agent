//! 数据映射器模块
//!
//! 对应 Java MyBatis-Plus 的 Mapper 层，提供各表的 CRUD 操作。
//! 每个 Mapper 包含一个 `#[async_trait]` trait 和一个 `XxxMapperImpl` 实现。

pub mod app_metadata;
pub mod channel;
pub mod entities_vec;
pub mod event_record;
pub mod fts_query;
pub mod kg_entities;
pub mod kg_entity_content;
pub mod kg_relations;
pub mod mcp_server;
pub mod ops_alert;
pub mod ops_alert_report;
pub mod ops_audit_log;
pub mod ops_chat_session;
pub mod ops_datasource;
pub mod ops_datasource_metric;
pub mod ops_dynamic_group_rule;
pub mod ops_finding;
pub mod ops_metric_aggregation;
pub mod obs_source;
pub mod ops_notify_channel;
pub mod ops_notify_log;
pub mod ops_prediction_result;
pub mod ops_report;
pub mod ops_resource;
pub mod ops_resource_alert_rule;
pub mod ops_resource_collect_log;
pub mod ops_resource_metric;
pub mod ops_scan_task;
pub mod ops_server;
pub mod ops_server_group;
pub mod ops_server_metric;
pub mod ops_server_service;
pub mod ops_server_status_log;
pub mod ops_sql_exec_record;
pub mod ops_widget;
pub mod quest_info;
pub mod raw_memory;
pub mod schedule_task;
pub mod script_exec_record;
pub mod secret_key;
pub mod short_term_memory;
pub mod skill;
pub mod skill_resource;
pub mod skill_vec;
pub mod system_config;
pub mod todo_item;

// 重新导出 Mapper trait
pub use app_metadata::AppMetadataMapper;
pub use channel::ChannelMapper;
pub use entities_vec::EntitiesVecMapper;
pub use event_record::EventRecordMapper;
pub use kg_entities::{KgEntitiesMapper, KgEntityQueryFilter};
pub use kg_entity_content::KgEntityContentMapper;
pub use kg_relations::KgRelationsMapper;
pub use mcp_server::McpServerMapper;
pub use ops_alert::OpsAlertMapper;
pub use ops_alert_report::OpsAlertReportMapper;
pub use ops_audit_log::{OpsAuditLogMapper, OpsAuditLogPage, OpsAuditQueryFilter};
pub use ops_chat_session::OpsChatSessionMapper;
pub use ops_datasource::{OpsDatasourceFilter, OpsDatasourceMapper};
pub use ops_datasource_metric::{
    datasource_metric_value, OpsDatasourceMetricDailyMapper, OpsDatasourceMetricDailyPo,
    OpsDatasourceMetricHourlyMapper, OpsDatasourceMetricHourlyPo, OpsDatasourceMetricMapper,
    DATASOURCE_METRIC_COLUMNS,
};
pub use ops_dynamic_group_rule::OpsDynamicGroupRuleMapper;
pub use ops_finding::OpsFindingMapper;
pub use ops_metric_aggregation::{MetricAggRow, OpsMetricDailyMapper, OpsMetricHourlyMapper};
pub use obs_source::{ObsSourceMapper, ObsSourceMapperImpl};
pub use ops_notify_channel::OpsNotifyChannelMapper;
pub use ops_notify_log::OpsNotifyLogMapper;
pub use ops_prediction_result::OpsPredictionResultMapper;
pub use ops_report::OpsReportMapper;
pub use ops_resource::{OpsResourceFilter, OpsResourceMapper};
pub use ops_resource_alert_rule::OpsResourceAlertRuleMapper;
pub use ops_resource_collect_log::OpsResourceCollectLogMapper;
pub use ops_resource_metric::{OpsResourceMetricMapper, ResourceMetricPoint};
pub use ops_scan_task::OpsScanTaskMapper;
pub use ops_server::OpsServerMapper;
pub use ops_server_group::OpsServerGroupMapper;
pub use ops_server_metric::OpsServerMetricMapper;
pub use ops_server_service::OpsServerServiceMapper;
pub use ops_server_status_log::OpsServerStatusLogMapper;
pub use ops_sql_exec_record::{
    OpsSqlExecQueryFilter, OpsSqlExecRecordMapper, OpsSqlExecRecordPage,
};
pub use ops_widget::OpsWidgetMapper;
pub use quest_info::QuestInfoMapper;
pub use raw_memory::RawMemoryMapper;
pub use schedule_task::ScheduleTaskMapper;
pub use script_exec_record::ScriptExecRecordMapper;
pub use secret_key::SecretKeyMapper;
pub use short_term_memory::ShortTermMemoryMapper;
pub use skill::SkillMapper;
pub use skill_resource::SkillResourceMapper;
pub use skill_vec::SkillVecMapper;
pub use system_config::SystemConfigMapper;
pub use todo_item::TodoItemMapper;

// 重新导出 Mapper 实现
pub use app_metadata::AppMetadataMapperImpl;
pub use channel::ChannelMapperImpl;
pub use entities_vec::EntitiesVecMapperImpl;
pub use event_record::EventRecordMapperImpl;
pub use kg_entities::KgEntitiesMapperImpl;
pub use kg_entity_content::KgEntityContentMapperImpl;
pub use kg_relations::KgRelationsMapperImpl;
pub use mcp_server::McpServerMapperImpl;
pub use ops_alert::OpsAlertMapperImpl;
pub use ops_alert_report::OpsAlertReportMapperImpl;
pub use ops_audit_log::OpsAuditLogMapperImpl;
pub use ops_chat_session::OpsChatSessionMapperImpl;
pub use ops_datasource::OpsDatasourceMapperImpl;
pub use ops_datasource_metric::{
    OpsDatasourceMetricDailyMapperImpl, OpsDatasourceMetricHourlyMapperImpl,
    OpsDatasourceMetricMapperImpl,
};
pub use ops_dynamic_group_rule::OpsDynamicGroupRuleMapperImpl;
pub use ops_finding::OpsFindingMapperImpl;
pub use ops_metric_aggregation::{OpsMetricDailyMapperImpl, OpsMetricHourlyMapperImpl};
pub use ops_notify_channel::OpsNotifyChannelMapperImpl;
pub use ops_notify_log::OpsNotifyLogMapperImpl;
pub use ops_prediction_result::OpsPredictionResultMapperImpl;
pub use ops_report::OpsReportMapperImpl;
pub use ops_resource::OpsResourceMapperImpl;
pub use ops_resource_alert_rule::OpsResourceAlertRuleMapperImpl;
pub use ops_resource_collect_log::OpsResourceCollectLogMapperImpl;
pub use ops_resource_metric::OpsResourceMetricMapperImpl;
pub use ops_scan_task::OpsScanTaskMapperImpl;
pub use ops_server::OpsServerMapperImpl;
pub use ops_server_group::OpsServerGroupMapperImpl;
pub use ops_server_metric::OpsServerMetricMapperImpl;
pub use ops_server_service::OpsServerServiceMapperImpl;
pub use ops_server_status_log::OpsServerStatusLogMapperImpl;
pub use ops_sql_exec_record::OpsSqlExecRecordMapperImpl;
pub use ops_widget::OpsWidgetMapperImpl;
pub use quest_info::QuestInfoMapperImpl;
pub use raw_memory::RawMemoryMapperImpl;
pub use schedule_task::ScheduleTaskMapperImpl;
pub use script_exec_record::ScriptExecRecordMapperImpl;
pub use secret_key::SecretKeyMapperImpl;
pub use short_term_memory::ShortTermMemoryMapperImpl;
pub use skill::SkillMapperImpl;
pub use skill_resource::SkillResourceMapperImpl;
pub use skill_vec::SkillVecMapperImpl;
pub use system_config::SystemConfigMapperImpl;
pub use todo_item::TodoItemMapperImpl;
