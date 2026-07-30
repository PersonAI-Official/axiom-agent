//! 子智能体 Tauri 命令 — 对应 Java: `SubAgentController`

use serde::Serialize;
use tauri::State;
use crate::config::AppState;
use crate::error::{AppError, Res};

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SubAgentVo {
    pub id: String,
    pub r#type: String,
    pub agent_id: String,
    pub sub_agent_name: String,
    pub sub_agent_role: Option<String>,
    pub sub_agent_description: Option<String>,
    pub chat_url: Option<String>,
    pub agent_card_url: Option<String>,
    pub friend_impression: Option<String>,
}

#[tauri::command(rename_all = "camelCase")]
pub async fn list_sub_agents(state: State<'_, AppState>, agent_id: Option<String>) -> Result<Res<Vec<SubAgentVo>>, AppError> {
    let aid = agent_id.unwrap_or_else(|| "default".into());

    // local 子智能体：ai_agent_relation JOIN ai_agent 实时查询
    let mut list: Vec<SubAgentVo> = state
        .ai_agent_relation_mapper
        .select_children_agents(&aid)
        .await?
        .into_iter()
        .map(|agent| SubAgentVo {
            id: agent.id,
            r#type: "local".into(),
            agent_id: aid.clone(),
            sub_agent_name: agent.name,
            sub_agent_role: Some(agent.role_name),
            sub_agent_description: agent.description,
            chat_url: None,
            agent_card_url: None,
            friend_impression: None,
        })
        .collect();

    // remote/virtual：仍来自 sub_agent 表
    let subs = state.sub_agent_mapper.select_by_agent_id(&aid).await?;
    list.extend(subs.into_iter().filter(|po| po.r#type != "local").map(|po| SubAgentVo {
        id: po.id,
        r#type: po.r#type,
        agent_id: po.agent_id,
        sub_agent_name: po.sub_agent_name.unwrap_or_default(),
        sub_agent_role: po.sub_agent_role,
        sub_agent_description: po.sub_agent_description,
        chat_url: po.chat_url,
        agent_card_url: po.agent_card_url,
        friend_impression: po.friend_impression,
    }));

    list.extend(builtin_sub_agents(&aid));

    Ok(Res::ok(list))
}

fn builtin_sub_agents(agent_id: &str) -> Vec<SubAgentVo> {
    vec![
        SubAgentVo {
            id: "search_context".into(),
            r#type: "virtual".into(),
            agent_id: agent_id.into(),
            sub_agent_name: "背景知识检索".into(),
            sub_agent_role: Some("上下文检索助手".into()),
            sub_agent_description: Some("从长期记忆、技能、待办事项、定时任务和本地文件中搜索对当前任务有帮助的背景信息".into()),
            chat_url: None,
            agent_card_url: None,
            friend_impression: None,
        },
    ]
}
