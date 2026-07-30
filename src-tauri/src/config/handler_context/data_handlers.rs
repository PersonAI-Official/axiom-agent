use std::sync::Arc;

use crab_chatagent::handler::*;
use crab_chatagent::AgentInfoVo;
use crab_storage::*;
use chrono::Utc;

use super::block_on_async;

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
            name: request.name,
            description: None,
            cron_expression: request.cron_expression,
            task_content: Some(request.task_content),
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
            name: request.name,
            cron_expression: request.cron_expression,
            task_content: Some(request.task_content),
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
    pub(super) ai_agent_config_mapper: Arc<dyn AiAgentConfigMapper>,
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

    fn tool_permission_map(
        &self,
        sub_agent_id: &str,
    ) -> std::collections::HashMap<String, crab_reactmodel::ToolPermissionType> {
        use crab_reactmodel::ToolPermissionType;
        let permissions_str = block_on_async(self.ai_agent_config_mapper.get_by_key(sub_agent_id, "toolPermissions"))
            .ok()
            .flatten()
            .and_then(|c| c.config_value)
            .unwrap_or_else(|| "{}".into());
        let map: std::collections::HashMap<String, ToolPermissionType> =
            serde_json::from_str::<serde_json::Value>(&permissions_str)
                .unwrap_or_default()
                .as_object()
                .cloned()
                .unwrap_or_default()
                .iter()
                .filter_map(|(k, v)| {
                    v.as_str().map(|s| {
                        let perm = match s.to_uppercase().as_str() {
                            "ALLOW" => ToolPermissionType::Run,
                            "ASK" => ToolPermissionType::Ask,
                            _ => ToolPermissionType::No,
                        };
                        (k.clone(), perm)
                    })
                })
                .collect();
        map
    }
}

// ==================== AgentConfigHandler ====================

pub(super) struct TauriAgentConfigHandler {
    pub(super) agent_id: String,
    pub(super) ai_agent_mapper: Arc<dyn AiAgentMapper>,
    pub(super) ai_agent_config_mapper: Arc<dyn AiAgentConfigMapper>,
}

impl AgentConfigHandler for TauriAgentConfigHandler {
    fn get_soul_content(&self) -> String {
        block_on_async(self.ai_agent_config_mapper.get_by_key(&self.agent_id, "soulContent"))
            .ok()
            .flatten()
            .and_then(|c| c.config_value)
            .unwrap_or_default()
    }

    fn update_soul_content(&self, content: &str) -> bool {
        let existing = block_on_async(self.ai_agent_config_mapper.get_by_key(&self.agent_id, "soulContent"))
            .ok()
            .flatten();
        match existing {
            Some(mut po) => {
                po.config_value = Some(content.to_string());
                block_on_async(self.ai_agent_config_mapper.update(&po)).is_ok()
            }
            None => {
                let po = AiAgentConfigPo {
                    id: uuid::Uuid::new_v4().to_string(),
                    agent_id: self.agent_id.clone(),
                    config_key: "soulContent".to_string(),
                    config_value: Some(content.to_string()),
                    config_desc: Some("灵魂内容".to_string()),
                    create_time: None,
                    update_time: None,
                };
                block_on_async(self.ai_agent_config_mapper.insert(&po)).is_ok()
            }
        }
    }

    fn get_agent_info(&self) -> AgentInfoVo {
        let agent = block_on_async(self.ai_agent_mapper.get_by_id(&self.agent_id))
            .ok()
            .flatten();
        let soul = self.get_soul_content();
        match agent {
            Some(a) => AgentInfoVo {
                agent_id: a.id,
                agent_name: a.name,
                role_name: a.role_name,
                description: a.description.unwrap_or_default(),
                system_prompt: if soul.is_empty() { None } else { Some(soul) },
            },
            None => AgentInfoVo::default(),
        }
    }

    fn update_agent_info(&self, name: Option<&str>, description: Option<&str>) -> bool {
        let existing = match block_on_async(self.ai_agent_mapper.get_by_id(&self.agent_id)) {
            Ok(Some(po)) => po,
            _ => return false,
        };
        let po = AiAgentPo {
            name: name.map(String::from).unwrap_or(existing.name),
            description: description.map(|s| Some(s.to_string())).unwrap_or(existing.description),
            ..existing
        };
        block_on_async(self.ai_agent_mapper.update(&po)).is_ok()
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
