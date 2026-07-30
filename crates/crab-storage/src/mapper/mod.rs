//! 数据映射器模块
//!
//! 对应 Java MyBatis-Plus 的 Mapper 层，提供各表的 CRUD 操作。
//! 每个 Mapper 包含一个 `#[async_trait]` trait 和一个 `XxxMapperImpl` 实现。

pub mod ai_agent;
pub mod ai_agent_config;
pub mod ai_agent_relation;
pub mod app_metadata;
pub mod entities_vec;
pub mod event_record;
pub mod kg_entities;
pub mod kg_entity_content;
pub mod kg_relations;
pub mod ops_alert;
pub mod ops_audit_log;
pub mod ops_chat_session;
pub mod ops_server;
pub mod ops_server_metric;
pub mod quest_info;
pub mod raw_memory;
pub mod schedule_task;
pub mod secret_key;
pub mod short_term_memory;
pub mod skill;
pub mod skill_resource;
pub mod skill_vec;
pub mod sub_agent;
pub mod system_config;
pub mod todo_item;
pub mod workspace_info;

// 重新导出 Mapper trait
pub use ai_agent::AiAgentMapper;
pub use ai_agent_config::AiAgentConfigMapper;
pub use ai_agent_relation::AiAgentRelationMapper;
pub use app_metadata::AppMetadataMapper;
pub use entities_vec::EntitiesVecMapper;
pub use event_record::EventRecordMapper;
pub use kg_entities::{KgEntitiesMapper, KgEntityQueryFilter};
pub use kg_entity_content::KgEntityContentMapper;
pub use kg_relations::KgRelationsMapper;
pub use ops_alert::OpsAlertMapper;
pub use ops_audit_log::{OpsAuditLogMapper, OpsAuditLogPage, OpsAuditQueryFilter};
pub use ops_chat_session::OpsChatSessionMapper;
pub use ops_server::OpsServerMapper;
pub use ops_server_metric::OpsServerMetricMapper;
pub use quest_info::QuestInfoMapper;
pub use raw_memory::RawMemoryMapper;
pub use schedule_task::ScheduleTaskMapper;
pub use secret_key::SecretKeyMapper;
pub use short_term_memory::ShortTermMemoryMapper;
pub use skill::SkillMapper;
pub use skill_resource::SkillResourceMapper;
pub use skill_vec::SkillVecMapper;
pub use sub_agent::SubAgentMapper;
pub use system_config::SystemConfigMapper;
pub use todo_item::TodoItemMapper;
pub use workspace_info::WorkspaceInfoMapper;

// 重新导出 Mapper 实现
pub use ai_agent::AiAgentMapperImpl;
pub use ai_agent_config::AiAgentConfigMapperImpl;
pub use ai_agent_relation::AiAgentRelationMapperImpl;
pub use app_metadata::AppMetadataMapperImpl;
pub use entities_vec::EntitiesVecMapperImpl;
pub use event_record::EventRecordMapperImpl;
pub use kg_entities::KgEntitiesMapperImpl;
pub use kg_entity_content::KgEntityContentMapperImpl;
pub use kg_relations::KgRelationsMapperImpl;
pub use ops_alert::OpsAlertMapperImpl;
pub use ops_audit_log::OpsAuditLogMapperImpl;
pub use ops_chat_session::OpsChatSessionMapperImpl;
pub use ops_server::OpsServerMapperImpl;
pub use ops_server_metric::OpsServerMetricMapperImpl;
pub use quest_info::QuestInfoMapperImpl;
pub use raw_memory::RawMemoryMapperImpl;
pub use schedule_task::ScheduleTaskMapperImpl;
pub use secret_key::SecretKeyMapperImpl;
pub use short_term_memory::ShortTermMemoryMapperImpl;
pub use skill::SkillMapperImpl;
pub use skill_resource::SkillResourceMapperImpl;
pub use skill_vec::SkillVecMapperImpl;
pub use sub_agent::SubAgentMapperImpl;
pub use system_config::SystemConfigMapperImpl;
pub use todo_item::TodoItemMapperImpl;
pub use workspace_info::WorkspaceInfoMapperImpl;
