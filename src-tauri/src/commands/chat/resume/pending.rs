//! 未决集合推导与委派恢复所需的持久化辅助
//!
//! 未决集合 = 该会话末条 assistant Tools 消息的 tool_calls − 已有 tool 结果记录。
//! CLI resume 流程用其定位等待用户回答的 askUser 调用；
//! 子智能体委派链路用其实现完成冒泡与跨重启恢复。

use std::collections::HashSet;
use std::sync::Arc;

use serde_json::Value;
use tauri::Emitter;

use crab_chatagent::handler::SubAgentRef;
use crab_chatagent::protocol::AguiEvent;
use crab_chatmodel::AiAnswer;
use crab_storage::ShortTermMemoryPo;

use crate::config::AgentRunData;

/// 未决工具调用（挂起会话待解决的 tool_call）
#[derive(Debug, Clone, PartialEq)]
pub struct PendingToolCall {
    pub tool_call_id: String,
    pub tool_name: String,
    /// 参数 JSON 字符串（assistant tool_call 的 arguments 原文）
    pub arguments: String,
}

/// 未决集合 = 该会话末条 assistant Tools 消息中的 tool_calls − 已有对应 tool 结果记录
///
/// 任意级别一致：未决项是 callSubAgent 委派调用（由下级完成解决）与
/// 同批次 ASK 工具（由用户确认解决）。
pub fn derive_pending_tool_calls(records: &[ShortTermMemoryPo]) -> Vec<PendingToolCall> {
    // 末条 assistant Tools 消息（记录按 sequence_no 升序，倒序取第一条可解析为 Tools 的）
    let last_tool_calls = records.iter().rev().find_map(|r| {
        if r.role != "assistant" {
            return None;
        }
        let content = r.content.as_deref()?;
        match serde_json::from_str::<AiAnswer>(content) {
            Ok(AiAnswer::Tools(tools_answer)) => Some(tools_answer.tool_calls),
            _ => None,
        }
    });
    let Some(tool_calls) = last_tool_calls else {
        return Vec::new();
    };

    // 已有 tool 结果记录的 toolCallId 集合
    let resolved: HashSet<String> = records
        .iter()
        .filter(|r| r.role == "tool")
        .filter_map(|r| {
            let content = r.content.as_deref()?;
            let value: Value = serde_json::from_str(content).ok()?;
            value
                .get("toolCallId")
                .and_then(|id| id.as_str())
                .map(String::from)
        })
        .collect();

    tool_calls
        .into_iter()
        .filter(|tc| !resolved.contains(&tc.id))
        .map(|tc| PendingToolCall {
            tool_call_id: tc.id,
            tool_name: tc.function.name,
            arguments: tc.function.arguments,
        })
        .collect()
}

/// 同批（末条 assistant Tools 消息）是否仍有待回答的 askUser 提问
///
/// 混合批次门控依据之一：askUser 未全部回答时不允许恢复 ReAct 循环，
/// 否则续跑请求会带着无工具结果的悬空 askUser tool_call
pub fn has_pending_ask_user(records: &[ShortTermMemoryPo]) -> bool {
    derive_pending_tool_calls(records)
        .iter()
        .any(|p| p.tool_name == "askUser")
}

/// 同批（末条 assistant Tools 消息）是否仍有非 askUser 的未决调用
///
/// 混合批次门控依据之一：权限工具未决策 / 委派未完成时不允许恢复 ReAct 循环
pub fn has_pending_non_ask_user(records: &[ShortTermMemoryPo]) -> bool {
    derive_pending_tool_calls(records)
        .iter()
        .any(|p| p.tool_name != "askUser")
}

/// 从 event_record 提取该会话的子智能体标识
///
/// 来源（取最近一条命中）：
/// - Custom 事件（RUN_SUSPENDED / TOOL_PERMISSION_REQUEST）payload 的 `value.subAgent`；
/// - 生命周期事件（RUN_STARTED 等）payload 顶层的 `subAgent` 字段。
pub async fn fetch_sub_agent_ref(
    event_mapper: &Arc<dyn crab_storage::EventRecordMapper>,
    conversation_id: &str,
) -> Option<SubAgentRef> {
    let events = event_mapper
        .select_by_conversation_id(conversation_id)
        .await
        .ok()?;
    events.iter().rev().find_map(|po| {
        let payload = po.payload.as_deref()?;
        let value: Value = serde_json::from_str(payload).ok()?;
        let sub_agent = value
            .get("value")
            .and_then(|v| v.get("subAgent"))
            .or_else(|| value.get("subAgent"))?;
        serde_json::from_value(sub_agent.clone()).ok()
    })
}

/// 工具结果落库：short_term_memory 行 + ToolCompleted 事件（event_record + 前端推送）
///
/// `app` 为 None 时跳过前端推送（启动恢复等无前端监听场景）。
#[allow(clippy::too_many_arguments)]
pub async fn persist_tool_result(
    app: Option<&tauri::AppHandle>,
    stm_mapper: &Arc<dyn crab_storage::ShortTermMemoryMapper>,
    event_mapper: &Arc<dyn crab_storage::EventRecordMapper>,
    conversation_id: &str,
    agent_type: &str,
    parent_conversation_id: Option<String>,
    base_seq: i32,
    tool_call_id: &str,
    tool_name: &str,
    result: &str,
    success: bool,
    quest_id: Option<String>,
    sub_agent: Option<SubAgentRef>,
) {
    let now = chrono::Utc::now();
    let content_json = serde_json::json!({
        "toolCallId": tool_call_id,
        "toolName": tool_name,
        "result": result,
    })
    .to_string();

    let po = ShortTermMemoryPo {
        id: uuid::Uuid::new_v4().to_string(),
        upload_file_content: None,
        role: "tool".into(),
        content: Some(content_json),
        agent_type: agent_type.to_string(),
        conversation_id: Some(conversation_id.to_string()),
        parent_conversation_id,
        input_token: 0,
        cached_input_token: 0,
        output_token: 0,
        answer_score: None,
        sequence_no: base_seq,
        quest_id: quest_id.clone(),
        create_time: Some(now.to_rfc3339()),
    };
    if let Err(e) = stm_mapper.insert(&po).await {
        tracing::warn!("[resume] 持久化 tool 结果失败: {}", e);
    }

    // ToolCompleted 事件：子智能体会话携带 subAgent ref，前端按嵌套卡片路由
    let event = AguiEvent::ToolCallEnd {
        conversation_id: conversation_id.to_string(),
        agent_id: sub_agent
            .as_ref()
            .map(|sa| sa.sub_agent_id.clone())
            .unwrap_or_else(|| "main".to_string()),
        timestamp: now,
        phase: crab_chatagent::protocol::AgentPhase::ToolExecution,
        visibility: crab_chatagent::protocol::EventVisibility::Collapsed,
        sub_agent,
        tool_call_id: tool_call_id.to_string(),
        result: result.to_string(),
        success,
    };
    let event_po = crab_storage::EventRecordPo {
        id: uuid::Uuid::new_v4().to_string(),
        event_type: event.event_type().to_string(),
        agent_type: agent_type.to_string(),
        conversation_id: Some(conversation_id.to_string()),
        agent_phase: event.phase().map(|p| p.code().to_string()),
        visibility: event.visibility().map(|v| v.code().to_string()),
        payload: serde_json::to_string(&event).ok(),
        sequence_no: base_seq as i64,
        quest_id,
        create_time: Some(now.to_rfc3339()),
    };
    if let Err(e) = event_mapper.insert(&event_po).await {
        tracing::warn!("[resume] 持久化 ToolCompleted 事件失败: {}", e);
    }
    if let Some(app) = app {
        if let Err(e) = app.emit("agui-event", &event) {
            tracing::warn!("[resume] 推送 ToolCompleted 事件失败: {}", e);
        }
    }
}

/// 在父级会话未决集合中查找指向指定子智能体的 callSubAgent 调用
pub async fn find_pending_delegate_call(
    run_data: &AgentRunData,
    parent_cid: &str,
    sub_agent_id: &str,
) -> Option<String> {
    let records = run_data
        .short_term_memory_mapper
        .select_by_conversation_id(parent_cid)
        .await
        .ok()?;
    derive_pending_tool_calls(&records)
        .into_iter()
        .find(|p| {
            if p.tool_name != "callSubAgent" {
                return false;
            }
            serde_json::from_str::<Value>(&p.arguments)
                .ok()
                .and_then(|v| {
                    v.get("subAgentId")
                        .or_else(|| v.get("sub_agent_id"))
                        .and_then(|s| s.as_str())
                        .map(String::from)
                })
                .map(|id| id == sub_agent_id)
                .unwrap_or(false)
        })
        .map(|p| p.tool_call_id)
}
