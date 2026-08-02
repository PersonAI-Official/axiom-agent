use std::sync::Arc;

use crab_chatagent::handler::*;
use crab_chatagent::AgentInfoVo;
use crab_chatagent::util::hybrid_rank::{RankCandidate, hybrid_rank};
use crab_storage::*;
use chrono::Utc;

use super::block_on_async;
use crate::commands::agent_init::ensure_embedder_identity;

// ==================== ScheduleHandler ====================

pub(super) struct TauriScheduleHandler {
    pub(super) agent_id: String,
    pub(super) schedule_task_mapper: Arc<dyn ScheduleTaskMapper>,
}

impl ScheduleHandler for TauriScheduleHandler {
    fn add(&self, request: ScheduleTaskSaveDto) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        let po = ScheduleTaskPo {
            id: id.clone(),
            agent_id: self.agent_id.clone(),
            name: request.name.unwrap_or_default(),
            description: None,
            cron_expression: request.cron_expression.unwrap_or_default(),
            task_content: request.task_content,
            workspace_id: None,
            quest_id: None,
            create_time: None,
            update_time: None,
        };
        let _ = block_on_async(self.schedule_task_mapper.insert(&po));
        id
    }

    fn get_by_id(&self, id: &str) -> Option<ScheduleTaskVo> {
        let po = block_on_async(self.schedule_task_mapper.get_by_id(id)).ok()??;
        Some(schedule_po_to_vo(&po))
    }

    fn list(&self) -> Vec<ScheduleTaskVo> {
        block_on_async(self.schedule_task_mapper.select_by_agent_id(&self.agent_id))
            .unwrap_or_default()
            .iter()
            .map(schedule_po_to_vo)
            .collect()
    }

    fn update(&self, id: &str, request: ScheduleTaskSaveDto) -> bool {
        let existing = match block_on_async(self.schedule_task_mapper.get_by_id(id)) {
            Ok(Some(po)) => po,
            _ => return false,
        };
        let po = ScheduleTaskPo {
            name: request.name.unwrap_or(existing.name),
            cron_expression: request.cron_expression.unwrap_or(existing.cron_expression),
            task_content: request.task_content.or(existing.task_content),
            ..existing
        };
        block_on_async(self.schedule_task_mapper.update(&po)).is_ok()
    }

    fn delete(&self, id: &str) -> bool {
        block_on_async(self.schedule_task_mapper.delete(id)).is_ok()
    }
}

// ==================== SubAgentHandler ====================

pub(super) struct TauriSubAgentHandler {
    pub(super) agent_id: String,
    pub(super) sub_agent_mapper: Arc<dyn SubAgentMapper>,
}

impl SubAgentHandler for TauriSubAgentHandler {
    fn list_sub_agents(&self) -> Vec<SubAgentInfo> {
        block_on_async(self.sub_agent_mapper.select_by_agent_id(&self.agent_id))
            .unwrap_or_default()
            .iter()
            .map(|po| sub_agent_po_to_info(po, None))
            .collect()
    }

    fn get_sub_agent(&self, id: &str) -> Option<SubAgentInfo> {
        let po = block_on_async(self.sub_agent_mapper.get_by_id(id)).ok()??;
        Some(sub_agent_po_to_info(&po, None))
    }

    fn list_configured_children(&self, _source_agent_id: &str) -> Vec<String> {
        // 纯运维模式无多智能体委派配置，始终为空（不注入 callSubAgent 委派工具）
        Vec::new()
    }

    fn add_virtual_sub_agent(&self, info: SubAgentInfo) -> String {
        let id = info.sub_agent_id.clone();
        let po = SubAgentPo {
            id: id.clone(),
            r#type: info.r#type,
            agent_id: self.agent_id.clone(),
            sub_agent_name: Some(info.sub_agent_name),
            sub_agent_role: Some(info.sub_agent_role),
            sub_agent_description: Some(info.sub_agent_description),
            tool_categories: Some(info.tool_categories),
            create_time: None,
            update_time: None,
        };
        let _ = block_on_async(self.sub_agent_mapper.insert(&po));
        id
    }

    fn delete_virtual_sub_agent(&self, id: &str) -> bool {
        block_on_async(self.sub_agent_mapper.delete(id)).is_ok()
    }

    /// 工具权限已写死（ai_agent_config 表已移除），与主智能体一致的默认 map
    fn tool_permission_map(
        &self,
        _sub_agent_id: &str,
    ) -> std::collections::HashMap<String, crab_reactmodel::ToolPermissionType> {
        crate::commands::chat::stream_chat::read_tool_permissions()
    }
}

// ==================== AgentConfigHandler ====================

pub(super) struct TauriAgentConfigHandler {
    pub(super) agent_id: String,
    pub(super) system_config_mapper: Arc<dyn SystemConfigMapper>,
}

impl TauriAgentConfigHandler {
    /// 读 system_config 的 soulContent（单智能体灵魂内容存系统配置）
    fn read_soul_content(&self) -> Option<SystemConfigPo> {
        block_on_async(self.system_config_mapper.select_by_key("soulContent"))
            .ok()
            .flatten()
    }
}

impl AgentConfigHandler for TauriAgentConfigHandler {
    fn get_soul_content(&self) -> String {
        self.read_soul_content()
            .and_then(|c| c.config_value)
            .unwrap_or_default()
    }

    fn update_soul_content(&self, content: &str) -> bool {
        match self.read_soul_content() {
            Some(mut po) => {
                po.config_value = Some(content.to_string());
                block_on_async(self.system_config_mapper.update(&po)).is_ok()
            }
            None => {
                let po = SystemConfigPo {
                    id: uuid::Uuid::new_v4().to_string(),
                    config_key: "soulContent".to_string(),
                    config_value: Some(content.to_string()),
                    config_desc: Some("灵魂内容".to_string()),
                    create_time: None,
                    update_time: None,
                };
                block_on_async(self.system_config_mapper.insert(&po)).is_ok()
            }
        }
    }

    /// 单智能体：身份信息由常量表达（ai_agent 表已移除）
    fn get_agent_info(&self) -> AgentInfoVo {
        let soul = self.get_soul_content();
        AgentInfoVo {
            agent_id: self.agent_id.clone(),
            agent_name: crate::constants::OPS_AGENT_NAME.to_string(),
            role_name: crate::constants::OPS_AGENT_ID.to_string(),
            description: "服务器运维模式内置智能体".to_string(),
            system_prompt: if soul.is_empty() { None } else { Some(soul) },
        }
    }

    /// 内置智能体名称/描述固定，不支持修改
    fn update_agent_info(&self, _name: Option<&str>, _description: Option<&str>) -> bool {
        false
    }
}

// ==================== SkillHandler ====================

pub(super) struct TauriSkillHandler {
    pub(super) agent_id: String,
    pub(super) skill_mapper: Arc<dyn SkillMapper>,
    pub(super) skill_resource_mapper: Arc<dyn SkillResourceMapper>,
    pub(super) skill_vec_mapper: Option<Arc<dyn SkillVecMapper>>,
    pub(super) app_metadata_mapper: Option<Arc<dyn AppMetadataMapper>>,
    pub(super) embedding_model: Option<Arc<crab_embedding::EmbeddingModel>>,
}

impl TauriSkillHandler {
    fn embed_text(name: &str, description: &str) -> String {
        [name, description]
            .into_iter()
            .filter(|s| !s.trim().is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn generate_embedding(&self, text: &str) -> Option<Vec<f32>> {
        let model = self.embedding_model.as_ref()?;
        let metadata_mapper = self.app_metadata_mapper.as_ref()?;
        if text.trim().is_empty() {
            return None;
        }
        if let Err(e) = block_on_async(ensure_embedder_identity(metadata_mapper, model)) {
            tracing::error!("embedder 身份校验失败，跳过技能向量写入: {}", e);
            return None;
        }
        block_on_async(model.embed(text))
    }

    fn sync_skill_vec(&self, id: &str, name: &str, description: &str) {
        let Some(vec_mapper) = &self.skill_vec_mapper else { return; };
        let Some(embedding) = self.generate_embedding(&Self::embed_text(name, description)) else { return; };
        let _ = block_on_async(vec_mapper.delete(id));
        if let Err(e) = block_on_async(vec_mapper.insert(id, &embedding)) {
            tracing::warn!("技能向量写入失败: {}", e);
        }
    }

    fn spawn_vec_backfill(&self) {
        let (Some(vec_mapper), Some(model), Some(metadata_mapper)) = (
            self.skill_vec_mapper.clone(),
            self.embedding_model.clone(),
            self.app_metadata_mapper.clone(),
        ) else { return; };
        let skill_mapper = self.skill_mapper.clone();
        let agent_id = self.agent_id.clone();
        tokio::spawn(async move {
            let skills = match skill_mapper.select_by_agent_id(&agent_id).await {
                Ok(s) => s,
                Err(e) => {
                    tracing::warn!("技能向量回填：读取技能列表失败: {}", e);
                    return;
                }
            };
            if let Err(e) = ensure_embedder_identity(&metadata_mapper, &model).await {
                tracing::error!("技能向量回填：embedder 身份校验失败: {}", e);
                return;
            }
            for po in skills {
                let text = Self::embed_text(&po.name, po.description.as_deref().unwrap_or_default());
                if let Some(embedding) = model.embed(&text).await {
                    let _ = vec_mapper.delete(&po.id).await;
                    if let Err(e) = vec_mapper.insert(&po.id, &embedding).await {
                        tracing::warn!("技能向量回填写入失败: id={}, {}", po.id, e);
                    }
                }
            }
            tracing::info!("技能向量回填完成");
        });
    }
}

impl SkillHandler for TauriSkillHandler {
    fn add(&self, request: SkillSaveDto) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        let po = SkillPo {
            id: id.clone(),
            agent_id: self.agent_id.clone(),
            name: request.name,
            description: Some(request.description),
            content: None,
            create_time: None,
            update_time: None,
        };
        let _ = block_on_async(self.skill_mapper.insert(&po));
        self.sync_skill_vec(&id, &po.name, po.description.as_deref().unwrap_or_default());
        id
    }

    fn get_by_id(&self, id: &str) -> Option<SkillDetailVo> {
        let po = block_on_async(self.skill_mapper.get_by_id(id)).ok()??;
        let resources = block_on_async(self.skill_resource_mapper.select_by_skill_id(id))
            .unwrap_or_default()
            .into_iter()
            .map(|r| r.name)
            .collect();
        Some(SkillDetailVo {
            id: po.id,
            name: po.name,
            description: po.description.unwrap_or_default(),
            content: po.content.unwrap_or_default(),
            resources,
        })
    }

    fn search(&self, query: &str, embedding: Option<&[f32]>) -> Vec<SkillVo> {
        const LIMIT: i64 = 10;
        let fetch = LIMIT.saturating_mul(3);
        let fts_skills =
            block_on_async(self.skill_mapper.search_by_keyword(&self.agent_id, query, fetch))
                .unwrap_or_default();
        let vec_results = match (embedding, &self.skill_vec_mapper) {
            (Some(v), Some(m)) => block_on_async(m.knn_search(v, fetch)).unwrap_or_default(),
            _ => Vec::new(),
        };
        if embedding.is_some() && vec_results.is_empty() {
            self.spawn_vec_backfill();
        }

        let mut skills_by_id: std::collections::HashMap<String, SkillPo> =
            std::collections::HashMap::new();
        let mut distances: std::collections::HashMap<String, f64> =
            std::collections::HashMap::new();
        for po in fts_skills {
            skills_by_id.insert(po.id.clone(), po);
        }
        for r in vec_results {
            distances.insert(r.id.clone(), r.distance);
            if !skills_by_id.contains_key(&r.id) {
                if let Ok(Some(po)) = block_on_async(self.skill_mapper.get_by_id(&r.id)) {
                    skills_by_id.insert(r.id.clone(), po);
                }
            }
        }

        let candidates: Vec<RankCandidate> = skills_by_id
            .values()
            .map(|po| RankCandidate {
                text: Self::embed_text(&po.name, po.description.as_deref().unwrap_or_default()),
                vector_distance: distances.get(&po.id).copied(),
                timestamp: super::memory_handlers::parse_timestamp_millis(po.create_time.as_deref()),
                strength: None,
                id: po.id.clone(),
            })
            .collect();
        hybrid_rank(query, candidates, LIMIT as usize)
            .into_iter()
            .filter_map(|id| skills_by_id.get(&id))
            .map(|po| SkillVo {
                id: po.id.clone(),
                name: po.name.clone(),
                description: po.description.clone().unwrap_or_default(),
                score: 1.0,
            })
            .collect()
    }

    fn count(&self) -> usize {
        block_on_async(self.skill_mapper.count_by_condition(&self.agent_id, ""))
            .unwrap_or(0) as usize
    }

    fn update_basic_info(&self, id: &str, request: SkillSaveDto) -> bool {
        let existing = match block_on_async(self.skill_mapper.get_by_id(id)) {
            Ok(Some(po)) => po,
            _ => return false,
        };
        let po = SkillPo {
            name: request.name,
            description: Some(request.description),
            ..existing
        };
        let ok = block_on_async(self.skill_mapper.update(&po)).is_ok();
        if ok {
            self.sync_skill_vec(id, &po.name, po.description.as_deref().unwrap_or_default());
        }
        ok
    }

    fn update_content(&self, id: &str, content: &str) -> bool {
        let existing = match block_on_async(self.skill_mapper.get_by_id(id)) {
            Ok(Some(po)) => po,
            _ => return false,
        };
        let po = SkillPo {
            content: Some(content.to_string()),
            ..existing
        };
        block_on_async(self.skill_mapper.update(&po)).is_ok()
    }

    fn update_resource(&self, skill_id: &str, resource_id: &str, content: &str) -> bool {
        let resources = block_on_async(self.skill_resource_mapper.select_by_skill_id(skill_id))
            .unwrap_or_default();
        if let Some(mut res) = resources.into_iter().find(|r| r.name == resource_id) {
            res.content = Some(content.to_string());
            block_on_async(self.skill_resource_mapper.insert(&res)).is_ok()
        } else {
            let po = SkillResourcePo {
                id: uuid::Uuid::new_v4().to_string(),
                skill_id: skill_id.to_string(),
                name: resource_id.to_string(),
                r#type: 1,
                content: Some(content.to_string()),
                create_time: None,
                update_time: None,
            };
            block_on_async(self.skill_resource_mapper.insert(&po)).is_ok()
        }
    }

    fn delete(&self, id: &str) -> bool {
        let _ = block_on_async(self.skill_resource_mapper.delete_by_skill_id(id));
        if let Some(vec_mapper) = &self.skill_vec_mapper {
            let _ = block_on_async(vec_mapper.delete(id));
        }
        block_on_async(self.skill_mapper.delete(id)).is_ok()
    }

    fn get_resource(&self, skill_id: &str, resource_id: &str) -> Option<String> {
        let resources = block_on_async(self.skill_resource_mapper.select_by_skill_id(skill_id))
            .unwrap_or_default();
        resources.into_iter()
            .find(|r| r.name == resource_id)
            .and_then(|r| r.content)
    }

    fn load_skill_to_files(&self, skill_id: &str, target_dir: &str) -> bool {
        let detail = match self.get_by_id(skill_id) {
            Some(d) => d,
            None => return false,
        };
        let dir = std::path::PathBuf::from(target_dir);
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("SKILL.md"), &detail.content);
        for res_name in &detail.resources {
            if let Some(content) = self.get_resource(skill_id, res_name) {
                let _ = std::fs::write(dir.join(res_name), content);
            }
        }
        true
    }

    fn query_remote_skills(&self, _keyword: &str) -> Vec<RemoteSkillVo> {
        Vec::new()
    }

    fn list_all(&self) -> Vec<SkillVo> {
        block_on_async(self.skill_mapper.select_by_agent_id(&self.agent_id))
            .unwrap_or_default()
            .into_iter()
            .map(|po| SkillVo {
                id: po.id,
                name: po.name,
                description: po.description.unwrap_or_default(),
                score: 0.0,
            })
            .collect()
    }

    fn install_remote_skill(&self, _skill_id: &str) -> String {
        "远程技能安装功能未实现".to_string()
    }
}

// ==================== PO -> VO 转换函数 ====================

fn schedule_po_to_vo(po: &ScheduleTaskPo) -> ScheduleTaskVo {
    ScheduleTaskVo {
        id: po.id.clone(),
        name: po.name.clone(),
        cron_expression: po.cron_expression.clone(),
        task_content: po.task_content.clone().unwrap_or_default(),
        create_time: po.create_time.as_deref()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.with_timezone(&Utc))
            .unwrap_or_else(Utc::now),
        update_time: po.update_time.as_deref()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.with_timezone(&Utc))
            .unwrap_or_else(Utc::now),
    }
}

fn sub_agent_po_to_info(po: &SubAgentPo, system_prompt: Option<String>) -> SubAgentInfo {
    SubAgentInfo {
        sub_agent_id: po.id.clone(),
        sub_agent_name: po.sub_agent_name.clone().unwrap_or_default(),
        sub_agent_role: po.sub_agent_role.clone().unwrap_or_default(),
        sub_agent_description: po.sub_agent_description.clone().unwrap_or_default(),
        r#type: po.r#type.clone(),
        tool_categories: po.tool_categories.clone().unwrap_or_default(),
        system_prompt,
    }
}
