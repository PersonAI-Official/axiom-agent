//! A2A 协议 Tauri 命令 — 对应 Java: `A2aController` + `A2aAgentInfoController`

use serde::Serialize;
use tauri::State;
use crate::config::AppState;
use crate::error::{AppError, Res};

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct A2aAgentInfoListVo { pub id: String, pub name: String, pub url: String, pub description: Option<String> }

/// 查询 A2A 智能体信息列表
#[tauri::command(rename_all = "camelCase")]
pub async fn list_a2a_agent_infos(state: State<'_, AppState>, keyword: Option<String>) -> Result<Res<Vec<A2aAgentInfoListVo>>, AppError> {
    let infos = state.a2a_agent_info_mapper.select_all().await?;
    let infos = if let Some(kw) = keyword {
        if kw.is_empty() { infos } else { infos.into_iter().filter(|p| p.name.contains(&kw)).collect() }
    } else { infos };
    let list = infos.into_iter().map(|po| A2aAgentInfoListVo { id: po.id, name: po.name, url: po.agent_card_url.unwrap_or_default(), description: po.description }).collect();
    Ok(Res::ok(list))
}

/// 获取 A2A Agent Card 信息（Tauri 版无需 HTTP 请求）
#[tauri::command(rename_all = "camelCase")]
pub async fn get_a2a_card_info(state: State<'_, AppState>, agent_id: String) -> Result<Res<serde_json::Value>, AppError> {
    let agent = state.ai_agent_mapper.get_by_id(&agent_id).await?
        .ok_or_else(|| AppError::NotFound("智能体不存在".into()))?;

    let base_url = state.get_config_value("serverurl").await.unwrap_or_default();
    let a2a_base = format!("{}/api/a2a", base_url.trim_end_matches('/'));

    let card = serde_json::json!({
        "name": agent.name,
        "description": agent.description,
        "preferredTransport": "jsonrpc",
        "url": format!("{}/v1", a2a_base),
        "version": "1.0.0",
        "capabilities": {
            "streaming": true,
            "pushNotifications": false,
            "stateTransition": false
        },
        "defaultInputModes": ["text", "text/plain", "application/json"],
        "defaultOutputModes": ["text", "application/json", "text/plain"],
        "skills": [],
        "securitySchemes": {
            "person_ai_api_key": {
                "type": "apiKey",
                "headerName": "X-API-Key"
            }
        },
        "security": [{"person_ai_api_key": []}],
        "protocolVersion": "0.3.0",
        "additionalInterfaces": [
            {
                "transportType": "JSONRPC",
                "url": format!("{}/v1", a2a_base)
            },
            {
                "transportType": "HTTP_JSON",
                "url": format!("{}/v1", a2a_base)
            }
        ]
    });

    Ok(Res::ok(card))
}
