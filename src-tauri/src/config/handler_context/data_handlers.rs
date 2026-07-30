use std::sync::Arc;

use crab_chatagent::handler::*;
use crab_chatagent::AgentInfoVo;
use crab_storage::*;
use chrono::Utc;

use super::block_on_async;

// ==================== MultiChannelHandler ====================

pub(super) struct TauriMultiChannelHandler {
    #[allow(dead_code)]
    pub(super) channel_runtime: Arc<crab_channels::ChannelRuntime>,
}

impl MultiChannelHandler for TauriMultiChannelHandler {
    fn send_message(&self, channel_name: &str, message: &str) -> bool {
        tracing::info!("[MultiChannelHandler] send_message: channel={}, len={}", channel_name, message.len());
        false
    }
}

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

// ==================== SkillHandler ====================

pub(super) struct TauriSkillHandler {
    pub(super) agent_id: String,
    pub(super) skill_mapper: Arc<dyn SkillMapper>,
    pub(super) skill_resource_mapper: Arc<dyn SkillResourceMapper>,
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

    fn search(&self, query: &str, _embedding: Option<&[f32]>) -> Vec<SkillVo> {
        block_on_async(self.skill_mapper.search_by_keyword(&self.agent_id, query, 10))
            .unwrap_or_default()
            .into_iter()
            .map(|po| SkillVo {
                id: po.id,
                name: po.name,
                description: po.description.unwrap_or_default(),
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
        block_on_async(self.skill_mapper.update(&po)).is_ok()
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

// ==================== SubAgentHandler ====================

pub(super) struct TauriSubAgentHandler {
    pub(super) agent_id: String,
    pub(super) sub_agent_mapper: Arc<dyn SubAgentMapper>,
    pub(super) ai_agent_mapper: Arc<dyn AiAgentMapper>,
    pub(super) ai_agent_config_mapper: Arc<dyn AiAgentConfigMapper>,
    pub(super) ai_agent_relation_mapper: Arc<dyn AiAgentRelationMapper>,
}

impl TauriSubAgentHandler {
    /// local 子智能体的系统提示词来自 ai_agent_config（agent_id = 子智能体 ID，key = soulContent，创建时写入默认灵魂）
    fn load_system_prompt(&self, agent_id: &str) -> Option<String> {
        block_on_async(self.ai_agent_config_mapper.get_by_key(agent_id, "soulContent"))
            .ok()
            .flatten()
            .and_then(|c| c.config_value)
            .filter(|v| !v.trim().is_empty())
    }

    /// local 子智能体的工具分类来自 ai_agent_config（key = toolCategories，JSON 数组）；
    /// 未配置时返回空串（语义：全量工具分类，与主智能体一致）
    fn load_tool_categories(&self, agent_id: &str) -> String {
        block_on_async(self.ai_agent_config_mapper.get_by_key(agent_id, "toolCategories"))
            .ok()
            .flatten()
            .and_then(|c| c.config_value)
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_default()
    }

    /// 由 ai_agent 行组装 local 类型子智能体信息
    fn local_agent_to_info(&self, po: &AiAgentPo) -> SubAgentInfo {
        SubAgentInfo {
            sub_agent_id: po.id.clone(),
            sub_agent_name: po.name.clone(),
            sub_agent_role: po.role_name.clone(),
            sub_agent_description: po.description.clone().unwrap_or_default(),
            r#type: "local".to_string(),
            tool_categories: self.load_tool_categories(&po.id),
            system_prompt: self.load_system_prompt(&po.id),
        }
    }
}

impl SubAgentHandler for TauriSubAgentHandler {
    fn list_sub_agents(&self) -> Vec<SubAgentInfo> {
        // local 子智能体：ai_agent_relation JOIN ai_agent 实时查询
        let mut list: Vec<SubAgentInfo> =
            block_on_async(self.ai_agent_relation_mapper.select_children_agents(&self.agent_id))
                .unwrap_or_default()
                .iter()
                .map(|po| self.local_agent_to_info(po))
                .collect();
        // remote/virtual：仍来自 sub_agent 表（过滤掉存量 local 镜像行）
        list.extend(
            block_on_async(self.sub_agent_mapper.select_by_agent_id(&self.agent_id))
                .unwrap_or_default()
                .into_iter()
                .filter(|po| po.r#type != "local")
                .map(|po| sub_agent_po_to_info(&po, None)),
        );
        list
    }

    fn get_sub_agent(&self, id: &str) -> Option<SubAgentInfo> {
        // local 子智能体即 ai_agent，命中则直接组装
        if let Ok(Some(po)) = block_on_async(self.ai_agent_mapper.get_by_id(id)) {
            return Some(self.local_agent_to_info(&po));
        }
        let po = block_on_async(self.sub_agent_mapper.get_by_id(id)).ok()??;
        if po.r#type == "local" {
            return None;
        }
        Some(sub_agent_po_to_info(&po, None))
    }

    fn list_configured_children(&self, source_agent_id: &str) -> Vec<String> {
        block_on_async(self.ai_agent_relation_mapper.select_children(source_agent_id))
            .unwrap_or_default()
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
            chat_url: None,
            agent_card_url: None,
            friend_impression: None,
            skills_content: None,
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

    fn get_sub_agent_skill(&self, id: &str) -> Option<String> {
        let po = block_on_async(self.sub_agent_mapper.get_by_id(id)).ok()??;
        po.skills_content
    }

    fn get_sub_agent_impression(&self, id: &str) -> Option<String> {
        let po = block_on_async(self.sub_agent_mapper.get_by_id(id)).ok()??;
        po.friend_impression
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
        let mut map: std::collections::HashMap<String, ToolPermissionType> =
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
        // 恢复备份默认自动执行（与主智能体 read_tool_permissions 一致）
        map.entry("restoreFileBackup".to_string())
            .or_insert(ToolPermissionType::Run);
        map
    }
}

// ==================== TodoHandler ====================

pub(super) struct TauriTodoHandler {
    pub(super) agent_id: String,
    pub(super) todo_item_mapper: Arc<dyn TodoItemMapper>,
}

impl TodoHandler for TauriTodoHandler {
    fn add(&self, request: TodoItemSaveDto) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        let po = TodoItemPo {
            id: id.clone(),
            agent_id: self.agent_id.clone(),
            title: request.title,
            description: Some(request.content),
            status: "pending".to_string(),
            sort_order: 0,
            workspace_id: None,
            quest_id: None,
            create_time: None,
            update_time: None,
        };
        let _ = block_on_async(self.todo_item_mapper.insert(&po));
        id
    }

    fn get_by_id(&self, id: &str) -> Option<TodoItemVo> {
        let po = block_on_async(self.todo_item_mapper.get_by_id(id)).ok()??;
        Some(todo_po_to_vo(&po))
    }

    fn list(&self) -> Vec<TodoItemVo> {
        block_on_async(self.todo_item_mapper.select_by_agent_id(&self.agent_id))
            .unwrap_or_default()
            .iter()
            .map(todo_po_to_vo)
            .collect()
    }

    fn update(&self, id: &str, request: TodoItemSaveDto) -> bool {
        let existing = match block_on_async(self.todo_item_mapper.get_by_id(id)) {
            Ok(Some(po)) => po,
            _ => return false,
        };
        let po = TodoItemPo {
            title: request.title,
            description: Some(request.content),
            ..existing
        };
        block_on_async(self.todo_item_mapper.update(&po)).is_ok()
    }

    fn delete(&self, id: &str) -> bool {
        block_on_async(self.todo_item_mapper.delete(id)).is_ok()
    }

    fn complete(&self, id: &str) -> bool {
        block_on_async(self.todo_item_mapper.update_status(id, "completed")).is_ok()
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

fn todo_po_to_vo(po: &TodoItemPo) -> TodoItemVo {
    TodoItemVo {
        id: po.id.clone(),
        title: po.title.clone(),
        content: po.description.clone().unwrap_or_default(),
        priority: "normal".to_string(),
        completed: po.status == "completed",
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
