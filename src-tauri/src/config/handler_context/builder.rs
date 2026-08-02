use std::collections::HashMap;
use std::sync::atomic::AtomicI64;
use std::sync::Arc;

use crab_reactmodel::ToolPermissionType;
use crab_storage::*;

use super::data_handlers::{TauriAgentConfigHandler, TauriScheduleHandler, TauriSkillHandler, TauriSubAgentHandler};
use super::local_exec_handler::TauriToolLocalExecHandler;
use super::memory_handlers::{TauriMemoryGraphHandler, TauriMemoryOriHandler, TauriMemoryShortHandler};
use super::{NoOpMemoryOrganization, TauriHandlerContext};

/// TauriHandlerContext 构建器
pub struct TauriHandlerContextBuilder {
    agent_id: String,
    data_dir: String,
    workspace_id: String,
    quest_id: String,
    workspace: String,
    permission_map: HashMap<String, ToolPermissionType>,
    memory_graph_extras: Option<MemoryGraphExtras>,
    skill_extras: Option<SkillExtras>,
    mappers: Option<MapperRefs>,
}

pub struct MemoryGraphExtras {
    pub entities_vec_mapper: Arc<dyn EntitiesVecMapper>,
    pub app_metadata_mapper: Arc<dyn AppMetadataMapper>,
    pub embedding_model: Option<Arc<crab_embedding::EmbeddingModel>>,
}

pub struct SkillExtras {
    pub app_metadata_mapper: Arc<dyn AppMetadataMapper>,
    pub embedding_model: Option<Arc<crab_embedding::EmbeddingModel>>,
}

struct MapperRefs {
    kg_entities_mapper: Arc<dyn KgEntitiesMapper>,
    kg_entity_content_mapper: Arc<dyn KgEntityContentMapper>,
    kg_relations_mapper: Arc<dyn KgRelationsMapper>,
    raw_memory_mapper: Arc<dyn RawMemoryMapper>,
    event_record_mapper: Arc<dyn EventRecordMapper>,
    short_term_memory_mapper: Arc<dyn ShortTermMemoryMapper>,
    schedule_task_mapper: Arc<dyn ScheduleTaskMapper>,
    sub_agent_mapper: Arc<dyn SubAgentMapper>,
    system_config_mapper: Arc<dyn SystemConfigMapper>,
    skill_mapper: Arc<dyn SkillMapper>,
    skill_resource_mapper: Arc<dyn SkillResourceMapper>,
    skill_vec_mapper: Arc<dyn SkillVecMapper>,
}

impl TauriHandlerContextBuilder {
    pub fn new(agent_id: String, workspace_id: String, quest_id: String) -> Self {
        Self {
            agent_id,
            data_dir: String::new(),
            workspace_id,
            quest_id,
            workspace: String::new(),
            permission_map: HashMap::new(),
            memory_graph_extras: None,
            skill_extras: None,
            mappers: None,
        }
    }

    pub fn workspace(mut self, workspace: impl Into<String>) -> Self {
        self.workspace = workspace.into();
        self
    }

    pub fn data_dir(mut self, data_dir: impl Into<String>) -> Self {
        self.data_dir = data_dir.into();
        self
    }

    pub fn permission_map(mut self, map: HashMap<String, ToolPermissionType>) -> Self {
        self.permission_map = map;
        self
    }

    /// 注入记忆图谱的向量检索与 embedding 生成依赖
    pub fn memory_graph_extras(mut self, extras: MemoryGraphExtras) -> Self {
        self.memory_graph_extras = Some(extras);
        self
    }

    pub fn skill_extras(mut self, extras: SkillExtras) -> Self {
        self.skill_extras = Some(extras);
        self
    }

    #[allow(clippy::too_many_arguments)]
    pub fn with_mappers(
        mut self,
        kg_entities_mapper: Arc<dyn KgEntitiesMapper>,
        kg_entity_content_mapper: Arc<dyn KgEntityContentMapper>,
        kg_relations_mapper: Arc<dyn KgRelationsMapper>,
        raw_memory_mapper: Arc<dyn RawMemoryMapper>,
        event_record_mapper: Arc<dyn EventRecordMapper>,
        short_term_memory_mapper: Arc<dyn ShortTermMemoryMapper>,
        schedule_task_mapper: Arc<dyn ScheduleTaskMapper>,
        sub_agent_mapper: Arc<dyn SubAgentMapper>,
        system_config_mapper: Arc<dyn SystemConfigMapper>,
        skill_mapper: Arc<dyn SkillMapper>,
        skill_resource_mapper: Arc<dyn SkillResourceMapper>,
        skill_vec_mapper: Arc<dyn SkillVecMapper>,
    ) -> Self {
        self.mappers = Some(MapperRefs {
            kg_entities_mapper,
            kg_entity_content_mapper,
            kg_relations_mapper,
            raw_memory_mapper,
            event_record_mapper,
            short_term_memory_mapper,
            schedule_task_mapper,
            sub_agent_mapper,
            system_config_mapper,
            skill_mapper,
            skill_resource_mapper,
            skill_vec_mapper,
        });
        self
    }

    pub fn build(self) -> Arc<TauriHandlerContext> {
        let m = self.mappers.expect("with_mappers 必须先调用");
        let agent_id = self.agent_id.clone();
        let workspace_id = self.workspace_id.clone();
        let quest_id = self.quest_id.clone();
        let workspace = self.workspace.clone();

        let extras = self.memory_graph_extras;
        let skill_extras = self.skill_extras;
        Arc::new(TauriHandlerContext {
            agent_id: self.agent_id,
            data_dir: self.data_dir,
            workspace_id: self.workspace_id,
            quest_id: self.quest_id,
            workspace: self.workspace,
            system_config_mapper: m.system_config_mapper.clone(),
            memory_graph: Arc::new(TauriMemoryGraphHandler {
                agent_id: agent_id.clone(),
                kg_entities_mapper: m.kg_entities_mapper,
                kg_entity_content_mapper: m.kg_entity_content_mapper,
                kg_relations_mapper: m.kg_relations_mapper,
                entities_vec_mapper: extras.as_ref().map(|e| e.entities_vec_mapper.clone()),
                app_metadata_mapper: extras.as_ref().map(|e| e.app_metadata_mapper.clone()),
                embedding_model: extras.and_then(|e| e.embedding_model),
            }),
            memory_ori: Arc::new(TauriMemoryOriHandler {
                agent_id: agent_id.clone(),
                workspace_id: workspace_id.clone(),
                quest_id: quest_id.clone(),
                raw_memory_mapper: m.raw_memory_mapper,
                event_record_mapper: m.event_record_mapper,
            }),
            memory_short: Arc::new(TauriMemoryShortHandler {
                agent_id: agent_id.clone(),
                quest_id: quest_id.clone(),
                short_term_memory_mapper: m.short_term_memory_mapper,
            }),
            tool_local_exec: Arc::new(TauriToolLocalExecHandler {
                workspace,
            }),
            schedule: Arc::new(TauriScheduleHandler {
                agent_id: agent_id.clone(),
                schedule_task_mapper: m.schedule_task_mapper,
            }),
            sub_agent: Arc::new(TauriSubAgentHandler {
                agent_id: agent_id.clone(),
                sub_agent_mapper: m.sub_agent_mapper,
            }),
            agent_config: Arc::new(TauriAgentConfigHandler {
                agent_id: agent_id.clone(),
                system_config_mapper: m.system_config_mapper,
            }),
            skill: Arc::new(TauriSkillHandler {
                agent_id: agent_id.clone(),
                skill_mapper: m.skill_mapper,
                skill_resource_mapper: m.skill_resource_mapper,
                skill_vec_mapper: Some(m.skill_vec_mapper),
                app_metadata_mapper: skill_extras.as_ref().map(|e| e.app_metadata_mapper.clone()),
                embedding_model: skill_extras.and_then(|e| e.embedding_model),
            }),
            permission_map: self.permission_map,
            memory_org: Arc::new(NoOpMemoryOrganization),
            shared_seq: AtomicI64::new(0),
        })
    }
}
