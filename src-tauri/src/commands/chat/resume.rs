//! 无状态恢复引擎（销毁-重建模型）
//!
//! 设计文档：docs/2026-07-22-子智能体工具确认-销毁重建设计.md §5.1/§5.5/§5.6
//!
//! - 未决集合推导：末条 assistant Tools 消息的 tool_calls − 已有 tool 结果记录
//! - 确认后无状态重建（`confirm_tool_execution` 无状态分支入口）
//! - 完成冒泡：委派任务结果落父级会话 + 未决重算 + 父级重建续跑（多级递归）
//! - 按会话互斥的重建触发（防并行下级同时完成导致父级被重建两次）

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};

use serde_json::Value;
use tauri::Emitter;
use tokio::sync::Mutex;

use crab_chatagent::handler::{DelegationContext, SubAgentRef};
use crab_chatagent::protocol::AguiEvent;
use crab_chatagent::SUB_AGENT_SUSPENDED_MARKER;
use crab_chatmodel::AiAnswer;
use crab_storage::ShortTermMemoryPo;

use super::{message_convert, stream_chat, ChatRequest, ConfirmToolExecutionRequest};
use crate::config::chat_agent_registry::ChatAgentHolder;
use crate::config::{AgentRunData, AppState};
use crate::error::AppError;

// ─── 未决集合推导（设计 §5.1） ────────────────────────────────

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
    let resolved: std::collections::HashSet<String> = records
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

/// 从 event_record 提取该会话的子智能体标识
///
/// 来源（取最近一条命中）：
/// - Custom 事件（RUN_SUSPENDED / TOOL_PERMISSION_REQUEST）payload 的 `value.subAgent`；
/// - 生命周期事件（RUN_STARTED 等）payload 顶层的 `subAgent` 字段。
pub async fn fetch_sub_agent_ref(
    event_mapper: &Arc<dyn crab_storage::EventRecordMapper>,
    agent_id: &str,
    conversation_id: &str,
) -> Option<SubAgentRef> {
    let events = event_mapper
        .select_by_conversation_id(agent_id, conversation_id)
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

// ─── 重建互斥（设计 §5.7 并发重建互斥） ───────────────────────

static RESUME_LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();

fn resume_locks() -> &'static Mutex<HashMap<String, Arc<Mutex<()>>>> {
    RESUME_LOCKS.get_or_init(|| Mutex::new(HashMap::new()))
}

async fn resume_lock_for(conversation_id: &str) -> Arc<Mutex<()>> {
    let mut table = resume_locks().lock().await;
    table
        .entry(conversation_id.to_string())
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

// ─── 工具结果落库 ────────────────────────────────────────────

/// 工具结果落库：short_term_memory 行 + ToolCompleted 事件（event_record + 前端推送）
///
/// `app` 为 None 时跳过前端推送（启动恢复等无前端监听场景）。
#[allow(clippy::too_many_arguments)]
async fn persist_tool_result(
    app: Option<&tauri::AppHandle>,
    stm_mapper: &Arc<dyn crab_storage::ShortTermMemoryMapper>,
    event_mapper: &Arc<dyn crab_storage::EventRecordMapper>,
    agent_id: &str,
    conversation_id: &str,
    agent_type: &str,
    parent_conversation_id: Option<String>,
    base_seq: i32,
    tool_call_id: &str,
    tool_name: &str,
    result: &str,
    success: bool,
    quest_id: Option<String>,
    workspace_id: Option<String>,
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
        agent_id: agent_id.to_string(),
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
        workspace_id: workspace_id.clone(),
        quest_id: quest_id.clone(),
        create_time: Some(now.to_rfc3339()),
    };
    if let Err(e) = stm_mapper.insert(&po).await {
        tracing::warn!("[resume] 持久化 tool 结果失败: {}", e);
    }

    // ToolCompleted 事件：子智能体会话携带 subAgent ref，前端按嵌套卡片路由
    let event = AguiEvent::ToolCallEnd {
        conversation_id: conversation_id.to_string(),
        agent_id: agent_id.to_string(),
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
        agent_id: agent_id.to_string(),
        event_type: event.event_type().to_string(),
        agent_type: agent_type.to_string(),
        conversation_id: Some(conversation_id.to_string()),
        agent_phase: event.phase().map(|p| p.code().to_string()),
        visibility: event.visibility().map(|v| v.code().to_string()),
        payload: serde_json::to_string(&event).ok(),
        sequence_no: base_seq as i64,
        workspace_id,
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

// ─── 完成冒泡（设计 §5.6） ───────────────────────────────────

/// 委派任务完成回调入口（绑定到各级引擎的 DelegateCompletionHandler）
///
/// 立即派生异步任务执行冒泡，不阻塞派生任务所在的引擎线程。
pub fn handle_delegate_completion(
    app: tauri::AppHandle,
    run_data: AgentRunData,
    agent_id: String,
    quest_id: String,
    workspace_id: Option<String>,
    completion: crab_reactmodel::DelegateCompletion,
) {
    tokio::spawn(async move {
        if let Err(e) = bubble_completion(&app, &run_data, &agent_id, &quest_id, workspace_id, &completion).await {
            tracing::warn!("[resume] 完成冒泡失败 toolCallId={}: {}", completion.tool_call_id, e);
        }
    });
}

/// 冒泡实现：结果落父级会话 → 互斥重算未决集合 → 空则重建父级续跑（递归上升）
fn bubble_completion<'a>(
    app: &'a tauri::AppHandle,
    run_data: &'a AgentRunData,
    agent_id: &'a str,
    quest_id: &'a str,
    workspace_id: Option<String>,
    completion: &'a crab_reactmodel::DelegateCompletion,
) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
    let app = app.clone();
    let agent_id_owned = agent_id.to_string();
    let quest_id_owned = quest_id.to_string();
    let completion = completion.clone();
    Box::pin(async move {
        // 下级挂起（等待确认/更下级完成）：未决保持，不做冒泡
        if completion.result == SUB_AGENT_SUSPENDED_MARKER {
            tracing::info!(
                "[resume] 下级挂起，未决保持: parent={}, toolCallId={}",
                completion.parent_conversation_id,
                completion.tool_call_id
            );
            return Ok(());
        }

        let parent_cid = &completion.parent_conversation_id;
        let records = run_data
            .short_term_memory_mapper
            .select_by_conversation_id(&agent_id_owned, parent_cid)
            .await
            .map_err(|e| e.to_string())?;
        if records.is_empty() {
            return Err(format!("父级会话 {} 无记录，无法冒泡", parent_cid));
        }

        let agent_type = records
            .first()
            .map(|r| r.agent_type.clone())
            .unwrap_or_else(|| "main".to_string());
        let parent_parent = records
            .first()
            .and_then(|r| r.parent_conversation_id.clone());
        let max_seq = records.iter().map(|r| r.sequence_no).max().unwrap_or(0);
        let sub_ref = fetch_sub_agent_ref(&run_data.event_record_mapper, &agent_id_owned, parent_cid).await;

        // 失败/超时同样落 tool 结果（失败原因文本），让父级重建后自行降级处理
        let result_text = if completion.success {
            completion.result.clone()
        } else {
            format!("委派任务执行失败: {}", completion.result)
        };
        persist_tool_result(
            Some(&app),
            &run_data.short_term_memory_mapper,
            &run_data.event_record_mapper,
            &agent_id_owned,
            parent_cid,
            &agent_type,
            parent_parent,
            max_seq + 1,
            &completion.tool_call_id,
            &completion.tool_name,
            &result_text,
            completion.success,
            Some(quest_id_owned.clone()),
            workspace_id.clone(),
            sub_ref,
        )
        .await;

        // 完成后的子智能体上下文清理（§5.8 第 1 条）：删除已完成下级的 short_term_memory 行；
        // raw_memory 与 event_record 保留。挂起（marker）分支已在上方返回，不会走到这里。
        cleanup_completed_child_memory(
            &run_data.short_term_memory_mapper,
            &run_data.event_record_mapper,
            &agent_id_owned,
            parent_cid,
            completion.sub_agent_id.as_deref(),
        )
        .await;

        try_resume_if_pending_empty(&app, run_data, &agent_id_owned, parent_cid, &quest_id_owned, workspace_id).await
    })
}

/// 删除已完成下级的 short_term_memory 行
///
/// 候选为父级会话的全部下级会话（select_by_parent_conversation_id）：
/// - 携带 sub_agent_id 时按会话事件中的 subAgent ref 精确匹配，匹配不到宁可保留不误删；
/// - 未携带时仅在唯一候选时删除。
async fn cleanup_completed_child_memory(
    stm_mapper: &Arc<dyn crab_storage::ShortTermMemoryMapper>,
    event_mapper: &Arc<dyn crab_storage::EventRecordMapper>,
    agent_id: &str,
    parent_cid: &str,
    sub_agent_id: Option<&str>,
) {
    let Ok(children) = stm_mapper
        .select_by_parent_conversation_id(agent_id, parent_cid)
        .await
    else {
        return;
    };
    let mut candidate_cids: Vec<String> = children
        .into_iter()
        .filter_map(|r| r.conversation_id)
        .collect::<std::collections::HashSet<_>>()
        .into_iter()
        .collect();
    if candidate_cids.is_empty() {
        return;
    }

    match sub_agent_id {
        Some(target) => {
            let mut matched = Vec::new();
            for cid in &candidate_cids {
                if let Some(sub_ref) = fetch_sub_agent_ref(event_mapper, agent_id, cid).await {
                    if sub_ref.sub_agent_id == target {
                        matched.push(cid.clone());
                    }
                }
            }
            if matched.is_empty() {
                tracing::warn!(
                    "[resume] 完成后清理未匹配到下级会话: parent={}, sub_agent_id={}，保留不删",
                    parent_cid,
                    target
                );
                return;
            }
            candidate_cids = matched;
        }
        None => {
            if candidate_cids.len() != 1 {
                return;
            }
        }
    }

    for cid in candidate_cids {
        match stm_mapper.delete_by_conversation_id(agent_id, &cid).await {
            Ok(deleted) => {
                tracing::info!(
                    "[resume] 清理已完成下级会话短期记忆: conversation_id={}, deleted={}",
                    cid,
                    deleted
                );
            }
            Err(e) => {
                tracing::warn!("[resume] 清理下级会话短期记忆失败: conversation_id={}, err={}", cid, e);
            }
        }
    }
}

/// 互斥重算未决集合：空则重建该会话续跑（多级冒泡的递归触发点）
pub async fn try_resume_if_pending_empty(
    app: &tauri::AppHandle,
    run_data: &AgentRunData,
    agent_id: &str,
    conversation_id: &str,
    quest_id: &str,
    workspace_id: Option<String>,
) -> Result<(), String> {
    let lock = resume_lock_for(conversation_id).await;
    let _guard = lock.lock().await;

    let records = run_data
        .short_term_memory_mapper
        .select_by_conversation_id(agent_id, conversation_id)
        .await
        .map_err(|e| e.to_string())?;
    if records.is_empty() {
        return Err(format!("会话 {} 无记录，无法恢复", conversation_id));
    }
    if !derive_pending_tool_calls(&records).is_empty() {
        tracing::info!("[resume] 会话 {} 未决集合非空，仅落库等待", conversation_id);
        return Ok(());
    }

    resume_conversation(app, run_data, agent_id, conversation_id, &records, quest_id, workspace_id).await
}

// ─── 重建分发（主/子智能体同路径，设计 §5.5-5/§5.6-6 的复用函数） ──

async fn resume_conversation(
    app: &tauri::AppHandle,
    run_data: &AgentRunData,
    agent_id: &str,
    conversation_id: &str,
    records: &[ShortTermMemoryPo],
    quest_id: &str,
    workspace_id: Option<String>,
) -> Result<(), String> {
    let messages = message_convert::convert_to_ai_messages(records.to_vec());
    let context_manager = crab_chatmodel::ChatContextManager::from_messages_with_conversation(
        messages,
        conversation_id,
    );
    let parent_conversation_id = records
        .first()
        .and_then(|r| r.parent_conversation_id.clone());

    match parent_conversation_id {
        None => {
            resume_main_agent(app, run_data, agent_id, conversation_id, context_manager, quest_id, workspace_id).await
        }
        Some(parent_cid) => {
            resume_sub_agent(
                app,
                run_data,
                agent_id,
                conversation_id,
                &parent_cid,
                context_manager,
                quest_id,
                workspace_id,
            )
            .await
        }
    }
}

/// 重建主智能体续跑（answer_ask_user 同款路径；正常完成时补后置维护链）
async fn resume_main_agent(
    app: &tauri::AppHandle,
    run_data: &AgentRunData,
    agent_id: &str,
    conversation_id: &str,
    context_manager: crab_chatmodel::ChatContextManager,
    quest_id: &str,
    workspace_id: Option<String>,
) -> Result<(), String> {
    let chat_req = ChatRequest {
        agent_id: agent_id.to_string(),
        content: String::new(),
        files: None,
        workspace_id: workspace_id.clone().unwrap_or_default(),
        quest_id: quest_id.to_string(),
        workspace_path: None,
    };
    let (chat_agent, runtime, _cid) = stream_chat::build_chat_agent_only(
        app.clone(),
        run_data,
        &chat_req,
        Some(context_manager),
        Some(conversation_id),
        None,
        None,
    )
    .await?;

    run_data
        .chat_agent_registry
        .register(
            quest_id.to_string(),
            ChatAgentHolder {
                agent: chat_agent.clone(),
                agent_id: agent_id.to_string(),
                conversation_id: conversation_id.to_string(),
            },
        )
        .await;

    tracing::info!("[resume] 主智能体重建续跑 conversation_id={}", conversation_id);
    let _result = chat_agent.run_with_existing_context(conversation_id).await;

    // 正常完成（未再次挂起）时收尾同正常 run：后置维护链
    if !chat_agent.is_suspended() {
        runtime.trigger_post_maintenance(conversation_id);
    }

    // 再次挂起/正常完成均注销（对象销毁）；askUser 暂停保留供有状态恢复
    if let Some(agent) = run_data.chat_agent_registry.get(quest_id).await {
        if !agent.is_awaiting_user_input() {
            run_data.chat_agent_registry.unregister(quest_id).await;
        }
    } else {
        run_data.chat_agent_registry.unregister(quest_id).await;
    }
    Ok(())
}

/// 重建子智能体续跑（按 event_record 的 subAgent ref 与 DB 记录），完成后向上冒泡
async fn resume_sub_agent(
    app: &tauri::AppHandle,
    run_data: &AgentRunData,
    agent_id: &str,
    conversation_id: &str,
    parent_cid: &str,
    context_manager: crab_chatmodel::ChatContextManager,
    quest_id: &str,
    workspace_id: Option<String>,
) -> Result<(), String> {
    let sub_ref = fetch_sub_agent_ref(&run_data.event_record_mapper, agent_id, conversation_id)
        .await
        .ok_or_else(|| format!("会话 {} 缺少子智能体标识，无法重建", conversation_id))?;

    // 构建管理器（复用完整装配；主智能体实例弃用）
    let chat_req = ChatRequest {
        agent_id: agent_id.to_string(),
        content: String::new(),
        files: None,
        workspace_id: workspace_id.clone().unwrap_or_default(),
        quest_id: quest_id.to_string(),
        workspace_path: None,
    };
    let (_agent, runtime, _cid) =
        stream_chat::build_chat_agent_only(app.clone(), run_data, &chat_req, None, Some(conversation_id), None, None)
            .await?;
    let manager = runtime
        .sub_agent_manager()
        .ok_or_else(|| "子智能体委派链路未初始化".to_string())?;

    let context = DelegationContext {
        parent_conversation_id: Some(parent_cid.to_string()),
        parent_invocation_id: sub_ref.parent_invocation_id.clone(),
        ..Default::default()
    };
    tracing::info!(
        "[resume] 子智能体重建续跑 sub_agent_id={}, conversation_id={}",
        sub_ref.sub_agent_id,
        conversation_id
    );
    let result = manager
        .resume_sub_agent_with_context(
            &sub_ref.sub_agent_id,
            context_manager,
            conversation_id,
            context,
            Some(sub_ref.invocation_id.clone()),
        )
        .await;

    // 再次挂起：等待下次解决事件，不冒泡
    if result == SUB_AGENT_SUSPENDED_MARKER {
        return Ok(());
    }

    // 向上冒泡：定位父级未决集合中指向本下级的 callSubAgent 调用
    let tool_call_id = find_pending_delegate_call(run_data, agent_id, parent_cid, &sub_ref.sub_agent_id)
        .await
        .ok_or_else(|| {
            format!(
                "父级会话 {} 未决集合中找不到对 {} 的委派调用",
                parent_cid, sub_ref.sub_agent_id
            )
        })?;
    // 向上冒泡（递归上升经 Box::pin 擦除递归 future 尺寸）
    Box::pin(bubble_completion(
        app,
        run_data,
        agent_id,
        quest_id,
        workspace_id,
        &crab_reactmodel::DelegateCompletion {
            parent_conversation_id: parent_cid.to_string(),
            tool_call_id,
            tool_name: "callSubAgent".to_string(),
            sub_agent_id: Some(sub_ref.sub_agent_id.clone()),
            result,
            success: true,
        },
    ))
    .await
}

/// 在父级会话未决集合中查找指向指定子智能体的 callSubAgent 调用
async fn find_pending_delegate_call(
    run_data: &AgentRunData,
    agent_id: &str,
    parent_cid: &str,
    sub_agent_id: &str,
) -> Option<String> {
    let records = run_data
        .short_term_memory_mapper
        .select_by_conversation_id(agent_id, parent_cid)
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

// ─── 级联清理（§5.8 第 3 条） ────────────────────────────────

/// 级联清理：从主会话出发逐级删除各级子智能体的 short_term_memory 行
///
/// 停止命令/中止场景使用：确认等待中的级别无需 resolve（对象已不存在），仅删行；
/// 主会话自身的行保留；raw_memory 与 event_record 保留。
/// 返回删除的总行数。
pub async fn cascade_delete_sub_agent_memory(
    stm_mapper: &Arc<dyn crab_storage::ShortTermMemoryMapper>,
    agent_id: &str,
    root_conversation_id: &str,
) -> Result<u64, String> {
    let mut total = 0u64;
    let mut frontier = vec![root_conversation_id.to_string()];
    let mut visited = std::collections::HashSet::new();

    while let Some(parent) = frontier.pop() {
        if !visited.insert(parent.clone()) {
            continue;
        }
        let children = stm_mapper
            .select_by_parent_conversation_id(agent_id, &parent)
            .await
            .map_err(|e| e.to_string())?;
        let child_cids: Vec<String> = children
            .into_iter()
            .filter_map(|r| r.conversation_id)
            .collect::<std::collections::HashSet<_>>()
            .into_iter()
            .collect();
        for cid in &child_cids {
            total += stm_mapper
                .delete_by_conversation_id(agent_id, cid)
                .await
                .map_err(|e| e.to_string())?;
        }
        frontier.extend(child_cids);
    }

    if total > 0 {
        tracing::info!(
            "[resume] 级联清理子智能体短期记忆: root={}, deleted={}",
            root_conversation_id,
            total
        );
    }
    Ok(total)
}

// ─── 重启恢复（§7 跨重启恢复） ───────────────────────────────

/// 重启恢复扫描：补中断结果、不自动重建（实施记录的决策）
///
/// 扫描存在 RUN_SUSPENDED 事件的候选会话，筛出「末条 assistant Tools 消息存在
/// 未决 callSubAgent」的主会话（parent_conversation_id 为 NULL）——这些是被进程
/// 终止打断的委派。对每个未决 callSubAgent 落一条「执行被应用重启中断」的 tool 结果，
/// 使工具批次闭合；**不触发自动重建续跑**（避免启动时自动跑智能体），
/// 用户下次发消息自然继续。同时级联删除其下挂起的各级子智能体行
/// （确认等待已不可恢复；event_record 回放仍可见历史卡片，
/// 确认提交会因未决校验失败得到明确错误）。
///
/// 返回补写中断结果的会话数。
pub async fn recover_interrupted_delegations(
    stm_mapper: &Arc<dyn crab_storage::ShortTermMemoryMapper>,
    event_mapper: &Arc<dyn crab_storage::EventRecordMapper>,
) -> Result<u32, String> {
    let candidates = event_mapper
        .select_distinct_suspended_conversations()
        .await
        .map_err(|e| e.to_string())?;

    let mut recovered = 0u32;
    for (agent_id, conversation_id) in candidates {
        let records = match stm_mapper
            .select_by_conversation_id(&agent_id, &conversation_id)
            .await
        {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!("[resume] 重启恢复读取会话失败: conversation_id={}, err={}", conversation_id, e);
                continue;
            }
        };
        if records.is_empty() {
            continue;
        }
        // 仅处理主会话（parent_conversation_id 为 NULL）；子智能体会话随主会话级联删除
        if records.first().and_then(|r| r.parent_conversation_id.clone()).is_some() {
            continue;
        }
        let delegate_pendings: Vec<PendingToolCall> = derive_pending_tool_calls(&records)
            .into_iter()
            .filter(|p| p.tool_name == "callSubAgent")
            .collect();
        if delegate_pendings.is_empty() {
            continue;
        }

        let agent_type = records
            .first()
            .map(|r| r.agent_type.clone())
            .unwrap_or_else(|| "main".to_string());
        let quest_id = records.first().and_then(|r| r.quest_id.clone());
        let workspace_id = records.first().and_then(|r| r.workspace_id.clone());
        let max_seq = records.iter().map(|r| r.sequence_no).max().unwrap_or(0);

        for (idx, call) in delegate_pendings.iter().enumerate() {
            persist_tool_result(
                None,
                stm_mapper,
                event_mapper,
                &agent_id,
                &conversation_id,
                &agent_type,
                None,
                max_seq + 1 + idx as i32,
                &call.tool_call_id,
                &call.tool_name,
                "子智能体执行被应用重启中断",
                false,
                quest_id.clone(),
                workspace_id.clone(),
                None,
            )
            .await;
        }
        tracing::info!(
            "[resume] 重启恢复：会话 {} 补写 {} 条委派中断结果",
            conversation_id,
            delegate_pendings.len()
        );

        // 级联删除该主会话下挂起的各级子智能体行（确认等待已不可恢复）
        if let Err(e) = cascade_delete_sub_agent_memory(stm_mapper, &agent_id, &conversation_id).await {
            tracing::warn!("[resume] 重启恢复级联清理失败: conversation_id={}, err={}", conversation_id, e);
        }
        recovered += 1;
    }

    if recovered > 0 {
        tracing::info!("[resume] 重启恢复完成：共处理 {} 个被中断的委派会话", recovered);
    }
    Ok(recovered)
}

// ─── confirm_tool_execution 无状态分支（设计 §5.5） ──────────

/// 挂起会话的工具确认（registry 查不到活 agent 时进入）
///
/// 流程：未决集合校验 → 确认则重建工具集执行该工具 / 拒绝则生成拒绝文本 →
/// 结果落库 → 互斥重算未决集合 → 空则重建该级续跑（后台任务）。
pub async fn confirm_suspended_tool(
    app: &tauri::AppHandle,
    state: &AppState,
    req: &ConfirmToolExecutionRequest,
) -> Result<(), AppError> {
    let quest_id = req.quest_id.clone().unwrap_or_default();

    // 并发占位（与 answer_ask_user 同语义：flags → registry 锁序）
    let stop_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    {
        let mut flags = state.chat_stop_flags.lock().await;
        if flags.contains_key(&quest_id) {
            return Err(AppError::Business("智能体正在运行中，请等待完成".into()));
        }
        flags.insert(quest_id.clone(), stop_flag);
    }

    // 1. 读取挂起会话记录
    let records = match state
        .short_term_memory_mapper
        .select_by_conversation_id(&req.agent_id, &req.conversation_id)
        .await
    {
        Ok(r) => r,
        Err(e) => {
            state.chat_stop_flags.lock().await.remove(&quest_id);
            return Err(e.into());
        }
    };
    if records.is_empty() {
        state.chat_stop_flags.lock().await.remove(&quest_id);
        return Err(AppError::Business("对话上下文丢失，无法恢复".into()));
    }

    // 2. 未决集合校验（重复提交/未知 toolCallId 拒绝）
    let pending = derive_pending_tool_calls(&records);
    let Some(call) = pending.iter().find(|p| p.tool_call_id == req.tool_call_id) else {
        state.chat_stop_flags.lock().await.remove(&quest_id);
        return Err(AppError::Business(
            "该工具调用已处理或不处于待确认状态，请勿重复提交".into(),
        ));
    };
    let call = call.clone();

    let agent_type = records
        .first()
        .map(|r| r.agent_type.clone())
        .unwrap_or_else(|| "main".to_string());
    let parent_conversation_id = records
        .first()
        .and_then(|r| r.parent_conversation_id.clone());
    let max_seq = records.iter().map(|r| r.sequence_no).max().unwrap_or(0);

    // 3. 确认：重建工具集执行该工具；拒绝：生成拒绝文本
    let (result_text, success) = if req.confirmed {
        match execute_confirmed_tool(app, state, req, &call).await {
            Ok(text) => (text, true),
            Err(text) => (text, false),
        }
    } else {
        ("用户拒绝执行该工具".to_string(), true)
    };

    // 4. 结果落库（short_term_memory + ToolCompleted 事件 + 前端推送）
    let run_data = state.extract_run_data();
    let sub_ref = fetch_sub_agent_ref(&run_data.event_record_mapper, &req.agent_id, &req.conversation_id).await;
    persist_tool_result(
        Some(app),
        &run_data.short_term_memory_mapper,
        &run_data.event_record_mapper,
        &req.agent_id,
        &req.conversation_id,
        &agent_type,
        parent_conversation_id,
        max_seq + 1,
        &call.tool_call_id,
        &call.tool_name,
        &result_text,
        success,
        Some(quest_id.clone()),
        req.workspace_id.clone(),
        sub_ref,
    )
    .await;

    // 5. 后台互斥重算未决集合：空则重建该级续跑；非空仅落库等待
    let app_clone = app.clone();
    let agent_id = req.agent_id.clone();
    let conversation_id = req.conversation_id.clone();
    let workspace_id = req.workspace_id.clone();
    let quest_id_clone = quest_id.clone();
    tokio::spawn(async move {
        if let Err(e) = try_resume_if_pending_empty(
            &app_clone,
            &run_data,
            &agent_id,
            &conversation_id,
            &quest_id_clone,
            workspace_id,
        )
        .await
        {
            tracing::warn!("[resume] 确认后重建续跑失败: {}", e);
        }
        run_data.chat_stop_flags.lock().await.remove(&quest_id_clone);
    });

    Ok(())
}

/// 重建工具集并执行已确认的工具调用（`_conversationId` 注入该会话 ID）
async fn execute_confirmed_tool(
    app: &tauri::AppHandle,
    state: &AppState,
    req: &ConfirmToolExecutionRequest,
    call: &PendingToolCall,
) -> Result<String, String> {
    let run_data = state.extract_run_data();
    let chat_req = ChatRequest {
        agent_id: req.agent_id.clone(),
        content: String::new(),
        files: None,
        workspace_id: req.workspace_id.clone().unwrap_or_default(),
        quest_id: req.quest_id.clone().unwrap_or_default(),
        workspace_path: None,
    };
    let (chat_agent, _runtime, _cid) = stream_chat::build_chat_agent_only(
        app.clone(),
        &run_data,
        &chat_req,
        None,
        Some(&req.conversation_id),
        None,
        None,
    )
    .await
    .map_err(|e| format!("重建工具集失败: {}", e))?;

    let tool = chat_agent
        .get_tool(&call.tool_name)
        .ok_or_else(|| format!("错误，未知工具: {}", call.tool_name))?;
    let params: Value = serde_json::from_str(&call.arguments).unwrap_or_else(|_| serde_json::json!({}));
    let result = crab_reactmodel::execute_tool_action(&tool, &req.conversation_id, params).await;
    if result.success {
        Ok(result.result)
    } else {
        Err(result.result)
    }
}

// ─── 测试 ────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn assistant_tools_record(seq: i32, tool_calls: Vec<(&str, &str, &str)>) -> ShortTermMemoryPo {
        let calls: Vec<crab_chatmodel::ToolCall> = tool_calls
            .into_iter()
            .map(|(id, name, args)| crab_chatmodel::ToolCall {
                id: id.to_string(),
                r#type: "function".to_string(),
                function: crab_chatmodel::entity::ToolCallFunction {
                    name: name.to_string(),
                    arguments: args.to_string(),
                },
            })
            .collect();
        let answer = AiAnswer::Tools(crab_chatmodel::AiToolsAnswer {
            content: String::new(),
            reasoning_content: None,
            tool_calls: calls,
            input_token: None,
            output_token: None,
            cached_input_token: None,
        });
        ShortTermMemoryPo {
            id: format!("a{}", seq),
            agent_id: "a1".to_string(),
            upload_file_content: None,
            role: "assistant".to_string(),
            content: Some(serde_json::to_string(&answer).unwrap()),
            agent_type: "main".to_string(),
            conversation_id: Some("conv-1".to_string()),
            parent_conversation_id: None,
            input_token: 0,
            cached_input_token: 0,
            output_token: 0,
            answer_score: None,
            sequence_no: seq,
            workspace_id: None,
            quest_id: None,
            create_time: None,
        }
    }

    fn tool_result_record(seq: i32, tool_call_id: &str) -> ShortTermMemoryPo {
        ShortTermMemoryPo {
            id: format!("t{}", seq),
            agent_id: "a1".to_string(),
            upload_file_content: None,
            role: "tool".to_string(),
            content: Some(
                serde_json::json!({
                    "toolCallId": tool_call_id,
                    "toolName": "anyTool",
                    "result": "ok",
                })
                .to_string(),
            ),
            agent_type: "main".to_string(),
            conversation_id: Some("conv-1".to_string()),
            parent_conversation_id: None,
            input_token: 0,
            cached_input_token: 0,
            output_token: 0,
            answer_score: None,
            sequence_no: seq,
            workspace_id: None,
            quest_id: None,
            create_time: None,
        }
    }

    #[test]
    fn pending_all_unresolved() {
        let records = vec![assistant_tools_record(
            1,
            vec![
                ("tc-1", "callSubAgent", "{\"subAgentId\":\"a\"}"),
                ("tc-2", "runCommand", "{\"command\":\"ls\"}"),
            ],
        )];
        let pending = derive_pending_tool_calls(&records);
        assert_eq!(pending.len(), 2);
        assert_eq!(pending[0].tool_call_id, "tc-1");
        assert_eq!(pending[1].tool_call_id, "tc-2");
    }

    #[test]
    fn pending_partially_resolved() {
        let records = vec![
            assistant_tools_record(
                1,
                vec![
                    ("tc-1", "callSubAgent", "{\"subAgentId\":\"a\"}"),
                    ("tc-2", "runCommand", "{\"command\":\"ls\"}"),
                ],
            ),
            tool_result_record(2, "tc-2"),
        ];
        let pending = derive_pending_tool_calls(&records);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].tool_call_id, "tc-1");
        assert_eq!(pending[0].tool_name, "callSubAgent");
    }

    #[test]
    fn pending_all_resolved_returns_empty() {
        let records = vec![
            assistant_tools_record(1, vec![("tc-1", "runCommand", "{}")]),
            tool_result_record(2, "tc-1"),
        ];
        assert!(derive_pending_tool_calls(&records).is_empty());
    }

    #[test]
    fn pending_duplicate_submission_detected() {
        // 已解决的 toolCallId 不在未决集合中 → 确认命令按重复提交拒绝
        let records = vec![
            assistant_tools_record(1, vec![("tc-1", "runCommand", "{}")]),
            tool_result_record(2, "tc-1"),
        ];
        let pending = derive_pending_tool_calls(&records);
        assert!(!pending.iter().any(|p| p.tool_call_id == "tc-1"));
    }

    #[test]
    fn pending_uses_last_tools_message_only() {
        // 较早的 Tools 消息已全部解决，末条 Tools 消息才是未决判定的基准
        let records = vec![
            assistant_tools_record(1, vec![("tc-old", "runCommand", "{}")]),
            tool_result_record(2, "tc-old"),
            assistant_tools_record(3, vec![("tc-new", "callSubAgent", "{\"subAgentId\":\"b\"}")]),
        ];
        let pending = derive_pending_tool_calls(&records);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].tool_call_id, "tc-new");
    }

    #[test]
    fn pending_empty_when_no_tools_message() {
        let records = vec![tool_result_record(1, "tc-1")];
        assert!(derive_pending_tool_calls(&records).is_empty());
        assert!(derive_pending_tool_calls(&[]).is_empty());
    }

    // ─── 级联清理 / 完成后清理 / 重启恢复（真实 mapper + 内存库） ──

    use crab_storage::{
        DbPool, EventRecordMapper, EventRecordMapperImpl, EventRecordPo, ShortTermMemoryMapper,
        ShortTermMemoryMapperImpl,
    };

    async fn test_mappers() -> (
        Arc<dyn ShortTermMemoryMapper>,
        Arc<dyn EventRecordMapper>,
    ) {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(
                "CREATE TABLE short_term_memory (
                    id VARCHAR(60) PRIMARY KEY,
                    agent_id VARCHAR(60) NOT NULL DEFAULT 'default',
                    upload_file_content TEXT,
                    role VARCHAR(30) NOT NULL DEFAULT 'ai',
                    content TEXT,
                    agent_type VARCHAR(30) NOT NULL DEFAULT 'main',
                    conversation_id VARCHAR(60),
                    parent_conversation_id VARCHAR(60),
                    input_token INTEGER DEFAULT 0,
                    cached_input_token INTEGER DEFAULT 0,
                    output_token INTEGER DEFAULT 0,
                    answer_score DECIMAL(4, 2),
                    sequence_no INTEGER DEFAULT 0,
                    workspace_id VARCHAR(60),
                    quest_id VARCHAR(60),
                    create_time DATETIME DEFAULT CURRENT_TIMESTAMP
                );
                CREATE TABLE event_record (
                    id VARCHAR(60) PRIMARY KEY,
                    agent_id VARCHAR(60) NOT NULL DEFAULT 'default',
                    event_type VARCHAR(60) NOT NULL,
                    agent_type VARCHAR(30) NOT NULL DEFAULT 'main',
                    conversation_id VARCHAR(60),
                    agent_phase VARCHAR(30),
                    visibility VARCHAR(30),
                    payload TEXT,
                    sequence_no INTEGER DEFAULT 0,
                    workspace_id VARCHAR(60),
                    quest_id VARCHAR(60),
                    create_time DATETIME DEFAULT CURRENT_TIMESTAMP
                )",
            )?;
            Ok(())
        })
        .await
        .unwrap();
        (
            Arc::new(ShortTermMemoryMapperImpl::new(db.clone())),
            Arc::new(EventRecordMapperImpl::new(db)),
        )
    }

    fn stm_row(id: &str, agent_id: &str, conv: &str, parent: Option<&str>, seq: i32) -> ShortTermMemoryPo {
        ShortTermMemoryPo {
            id: id.to_string(),
            agent_id: agent_id.to_string(),
            upload_file_content: None,
            role: "user".to_string(),
            content: Some("content".to_string()),
            agent_type: "main".to_string(),
            conversation_id: Some(conv.to_string()),
            parent_conversation_id: parent.map(String::from),
            input_token: 0,
            cached_input_token: 0,
            output_token: 0,
            answer_score: None,
            sequence_no: seq,
            workspace_id: None,
            quest_id: None,
            create_time: None,
        }
    }

    fn event_row(id: &str, agent_id: &str, conv: &str, payload: &str, seq: i32) -> EventRecordPo {
        EventRecordPo {
            id: id.to_string(),
            agent_id: agent_id.to_string(),
            event_type: "CUSTOM".to_string(),
            agent_type: "local".to_string(),
            conversation_id: Some(conv.to_string()),
            agent_phase: None,
            visibility: None,
            payload: Some(payload.to_string()),
            sequence_no: seq as i64,
            workspace_id: None,
            quest_id: None,
            create_time: None,
        }
    }

    fn sub_agent_payload(sub_agent_id: &str) -> String {
        serde_json::json!({
            "type": "RUN_STARTED",
            "subAgent": {
                "subAgentId": sub_agent_id,
                "subAgentName": "子智能体",
                "invocationId": format!("inv-{}", sub_agent_id),
            },
        })
        .to_string()
    }

    #[tokio::test]
    async fn cascade_delete_removes_multi_level_and_isolates() {
        let (stm, _events) = test_mappers().await;
        // root → c1 → g1；另有无关会话与异 agent 行
        for po in [
            stm_row("r0", "a1", "root", None, 1),
            stm_row("r1", "a1", "c1", Some("root"), 2),
            stm_row("r2", "a1", "g1", Some("c1"), 3),
            stm_row("r3", "a1", "other", None, 4),
            stm_row("r4", "a2", "c1", Some("root"), 5),
        ] {
            stm.insert(&po).await.unwrap();
        }

        let deleted = cascade_delete_sub_agent_memory(&stm, "a1", "root").await.unwrap();
        assert_eq!(deleted, 2, "应删除 c1 与 g1 两级子会话行");

        assert_eq!(stm.select_by_conversation_id("a1", "c1").await.unwrap().len(), 0);
        assert_eq!(stm.select_by_conversation_id("a1", "g1").await.unwrap().len(), 0);
        assert_eq!(stm.select_by_conversation_id("a1", "root").await.unwrap().len(), 1, "主会话行保留");
        assert_eq!(stm.select_by_conversation_id("a1", "other").await.unwrap().len(), 1, "无关会话不受影响");
        assert_eq!(stm.select_by_conversation_id("a2", "c1").await.unwrap().len(), 1, "异 agent 行不受影响");
    }

    #[tokio::test]
    async fn cleanup_completed_child_deletes_matched_only() {
        let (stm, events) = test_mappers().await;
        for po in [
            stm_row("c1", "a1", "conv-sub-a", Some("parent"), 1),
            stm_row("c2", "a1", "conv-sub-b", Some("parent"), 2),
        ] {
            stm.insert(&po).await.unwrap();
        }
        events.insert(&event_row("e1", "a1", "conv-sub-a", &sub_agent_payload("sub-a"), 1)).await.unwrap();
        events.insert(&event_row("e2", "a1", "conv-sub-b", &sub_agent_payload("sub-b"), 2)).await.unwrap();

        cleanup_completed_child_memory(&stm, &events, "a1", "parent", Some("sub-a")).await;
        assert_eq!(stm.select_by_conversation_id("a1", "conv-sub-a").await.unwrap().len(), 0, "已完成的 sub-a 会话应被清理");
        assert_eq!(stm.select_by_conversation_id("a1", "conv-sub-b").await.unwrap().len(), 1, "兄弟会话不受影响");

        // 匹配不到目标时宁可保留不误删
        cleanup_completed_child_memory(&stm, &events, "a1", "parent", Some("sub-x")).await;
        assert_eq!(stm.select_by_conversation_id("a1", "conv-sub-b").await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn cleanup_without_sub_agent_id_requires_unique_candidate() {
        let (stm, events) = test_mappers().await;
        for po in [
            stm_row("c1", "a1", "conv-1", Some("parent"), 1),
            stm_row("c2", "a1", "conv-2", Some("parent"), 2),
        ] {
            stm.insert(&po).await.unwrap();
        }
        cleanup_completed_child_memory(&stm, &events, "a1", "parent", None).await;
        assert_eq!(stm.select_by_conversation_id("a1", "conv-1").await.unwrap().len(), 1, "多候选且无 sub_agent_id 时不删");

        stm.delete_by_conversation_id("a1", "conv-2").await.unwrap();
        cleanup_completed_child_memory(&stm, &events, "a1", "parent", None).await;
        assert_eq!(stm.select_by_conversation_id("a1", "conv-1").await.unwrap().len(), 0, "唯一候选时删除");
    }

    #[tokio::test]
    async fn recover_interrupted_delegation_closes_batch_and_cascades() {
        let (stm, events) = test_mappers().await;
        // 主会话：末条 assistant Tools 有未决 callSubAgent（被重启打断）
        let mut assistant = assistant_tools_record(1, vec![
            ("tc-1", "callSubAgent", "{\"subAgentId\":\"sub-a\"}"),
            ("tc-2", "runCommand", "{\"command\":\"ls\"}"),
        ]);
        assistant.conversation_id = Some("conv-main".to_string());
        assistant.id = "a-main".to_string();
        let mut run_done = tool_result_record(2, "tc-2");
        run_done.conversation_id = Some("conv-main".to_string());
        run_done.id = "t-main".to_string();
        stm.insert(&assistant).await.unwrap();
        stm.insert(&run_done).await.unwrap();
        // 下级会话行（挂起，确认等待）
        stm.insert(&stm_row("c1", "a1", "conv-sub", Some("conv-main"), 3)).await.unwrap();
        // RUN_SUSPENDED 事件（候选定位）
        events
            .insert(&event_row(
                "e1",
                "a1",
                "conv-main",
                "{\"type\":\"CUSTOM\",\"name\":\"RUN_SUSPENDED\",\"value\":{\"pendingToolCallIds\":[\"tc-1\"]}}",
                4,
            ))
            .await
            .unwrap();

        let recovered = recover_interrupted_delegations(&stm, &events).await.unwrap();
        assert_eq!(recovered, 1);

        // 未决 callSubAgent 被补写中断结果，批次闭合
        let rows = stm.select_by_conversation_id("a1", "conv-main").await.unwrap();
        assert!(derive_pending_tool_calls(&rows).is_empty(), "中断结果落库后未决集合应为空");
        assert!(rows.iter().any(|r| {
            r.role == "tool"
                && r.content.as_deref().unwrap_or_default().contains("子智能体执行被应用重启中断")
        }));
        // 下级挂起会话被级联删除
        assert_eq!(stm.select_by_conversation_id("a1", "conv-sub").await.unwrap().len(), 0);
    }

    #[tokio::test]
    async fn recover_skips_non_delegate_pending_and_sub_agent_sessions() {
        let (stm, events) = test_mappers().await;
        // 主会话仅有 ASK 未决（非委派）——属用户可恢复确认，不补中断
        let mut ask_only = assistant_tools_record(1, vec![("tc-9", "runCommand", "{}")]);
        ask_only.conversation_id = Some("conv-ask".to_string());
        ask_only.id = "a-ask".to_string();
        stm.insert(&ask_only).await.unwrap();
        events
            .insert(&event_row("e1", "a1", "conv-ask", "{\"type\":\"CUSTOM\",\"name\":\"RUN_SUSPENDED\",\"value\":{}}", 1))
            .await
            .unwrap();
        // 子智能体会话（parent 非空）即使含未决委派也跳过（随主会话级联处理）
        let mut sub_pending = assistant_tools_record(2, vec![("tc-8", "callSubAgent", "{}")]);
        sub_pending.conversation_id = Some("conv-sub".to_string());
        sub_pending.parent_conversation_id = Some("conv-other-main".to_string());
        sub_pending.id = "a-sub".to_string();
        stm.insert(&sub_pending).await.unwrap();
        events
            .insert(&event_row("e2", "a1", "conv-sub", "{\"type\":\"CUSTOM\",\"name\":\"RUN_SUSPENDED\",\"value\":{}}", 2))
            .await
            .unwrap();

        let recovered = recover_interrupted_delegations(&stm, &events).await.unwrap();
        assert_eq!(recovered, 0);
        assert_eq!(stm.select_by_conversation_id("a1", "conv-ask").await.unwrap().len(), 1, "ASK 未决会话保持原样");
        assert_eq!(stm.select_by_conversation_id("a1", "conv-sub").await.unwrap().len(), 1, "子智能体会话不被单独处理");
    }
}
