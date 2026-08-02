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
