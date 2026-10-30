//! 无状态恢复引擎（销毁-重建模型）
//!
//! - 未决集合推导：末条 assistant Tools 消息的 tool_calls − 已有 tool 结果记录
//! - 完成冒泡：委派任务结果落父级会话 + 未决重算 + 父级重建续跑（多级递归）
//! - 按会话互斥的重建触发（防并行下级同时完成导致父级被重建两次）

mod pending;
mod bubble;
mod cleanup;

#[cfg(test)]
mod tests;

pub use pending::*;
pub use bubble::*;
pub use cleanup::*;

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use tokio::sync::Mutex;

use crab_chatagent::handler::DelegationContext;
use crab_chatagent::SUB_AGENT_SUSPENDED_MARKER;
use crab_storage::ShortTermMemoryPo;

use super::{message_convert, stream_chat, ChatRequest};
use crate::config::chat_agent_registry::ChatAgentHolder;
use crate::config::{AgentRunData, DEFAULT_AGENT_ID};

// ─── 重建互斥（并发重建互斥） ───────────────────────────────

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

// ─── 重建分发（主/子智能体同路径） ──────────────────────────

async fn resume_conversation(
    app: &tauri::AppHandle,
    run_data: &AgentRunData,
    conversation_id: &str,
    records: &[ShortTermMemoryPo],
    quest_id: &str,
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
            resume_main_agent(app, run_data, conversation_id, context_manager, quest_id).await
        }
        Some(parent_cid) => {
            resume_sub_agent(
                app,
                run_data,
                conversation_id,
                &parent_cid,
                context_manager,
                quest_id,
            )
            .await
        }
    }
}

/// 重建主智能体续跑（answer_ask_user 同款路径；正常完成时补后置维护链）
async fn resume_main_agent(
    app: &tauri::AppHandle,
    run_data: &AgentRunData,
    conversation_id: &str,
    context_manager: crab_chatmodel::ChatContextManager,
    quest_id: &str,
) -> Result<(), String> {
    let chat_req = ChatRequest {
        content: String::new(),
        files: None,
        quest_id: quest_id.to_string(),
        model: None,
        model_type: None,
    };
    // 追问队列：重建续跑期间沿用该 quest 已登记的队列（暂停/挂起期间入队的消息
    // 由重建后的循环入口排空），否则新建登记——续跑期间消息不再被并发检查拒绝
    let pending_queue = stream_chat::ensure_pending_queue(run_data, quest_id).await;
    let (chat_agent, runtime, _cid) = stream_chat::build_chat_agent_only(
        app.clone(),
        run_data,
        &chat_req,
        Some(context_manager),
        Some(conversation_id),
        None,
        Some(pending_queue),
    )
    .await?;

    run_data
        .chat_agent_registry
        .register(
            quest_id.to_string(),
            ChatAgentHolder {
                agent: chat_agent.clone(),
                agent_id: DEFAULT_AGENT_ID.to_string(),
                conversation_id: conversation_id.to_string(),
                sub_agent_manager: runtime.sub_agent_manager(),
            },
        )
        .await;

    tracing::info!("[resume] 主智能体重建续跑 conversation_id={}", conversation_id);
    let _result = chat_agent.run_with_existing_context(conversation_id).await;

    // 正常完成（未再次挂起）时收尾同正常 run：后置维护链
    if !chat_agent.is_suspended() {
        runtime.trigger_post_maintenance(conversation_id);
    }

    // 暂停/挂起态保留队列占位，供后续恢复续跑排空；否则无未消费消息时摘除
    let paused = match run_data.chat_agent_registry.get(quest_id).await {
        Some(agent) => agent.is_awaiting_user_input() || agent.is_suspended(),
        None => false,
    };
    // 再次挂起/正常完成均注销（对象销毁）；askUser 暂停保留供有状态恢复
    if let Some(agent) = run_data.chat_agent_registry.get(quest_id).await {
        if !agent.is_awaiting_user_input() {
            run_data.chat_agent_registry.unregister(quest_id).await;
        }
    } else {
        run_data.chat_agent_registry.unregister(quest_id).await;
    }
    if !paused {
        stream_chat::detach_pending_queue_if_empty(run_data, quest_id).await;
    }
    Ok(())
}

/// 重建子智能体续跑（按 event_record 的 subAgent ref 与注册表记录），完成后向上冒泡
async fn resume_sub_agent(
    app: &tauri::AppHandle,
    run_data: &AgentRunData,
    conversation_id: &str,
    parent_cid: &str,
    context_manager: crab_chatmodel::ChatContextManager,
    quest_id: &str,
) -> Result<(), String> {
    let sub_ref = fetch_sub_agent_ref(&run_data.event_record_mapper, conversation_id)
        .await
        .ok_or_else(|| format!("会话 {} 缺少子智能体标识，无法重建", conversation_id))?;

    // 构建管理器（复用完整装配；主智能体实例弃用）
    let chat_req = ChatRequest {
        content: String::new(),
        files: None,
        quest_id: quest_id.to_string(),
        model: None,
        model_type: None,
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
    let tool_call_id = find_pending_delegate_call(run_data, parent_cid, &sub_ref.sub_agent_id)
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
        quest_id,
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
