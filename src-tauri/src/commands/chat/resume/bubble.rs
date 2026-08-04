//! 完成冒泡：委派任务结果落父级会话 + 未决重算 + 父级重建续跑（多级递归）

use std::future::Future;
use std::pin::Pin;

use crab_chatagent::SUB_AGENT_SUSPENDED_MARKER;

use crate::config::AgentRunData;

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
pub(super) fn bubble_completion<'a>(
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
        let sub_ref = super::fetch_sub_agent_ref(&run_data.event_record_mapper, &agent_id_owned, parent_cid).await;

        // 失败/超时同样落 tool 结果（失败原因文本），让父级重建后自行降级处理
        let result_text = if completion.success {
            completion.result.clone()
        } else {
            format!("委派任务执行失败: {}", completion.result)
        };
        super::persist_tool_result(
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
        super::cleanup_completed_child_memory(
            &run_data.short_term_memory_mapper,
            &run_data.event_record_mapper,
            &agent_id_owned,
            parent_cid,
            completion.sub_agent_id.as_deref(),
        )
        .await;

        super::try_resume_if_pending_empty(&app, run_data, &agent_id_owned, parent_cid, &quest_id_owned, workspace_id).await
    })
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
    let lock = super::resume_lock_for(conversation_id).await;
    let _guard = lock.lock().await;

    let records = run_data
        .short_term_memory_mapper
        .select_by_conversation_id(agent_id, conversation_id)
        .await
        .map_err(|e| e.to_string())?;
    if records.is_empty() {
        return Err(format!("会话 {} 无记录，无法恢复", conversation_id));
    }
    if !super::derive_pending_tool_calls(&records).is_empty() {
        tracing::info!("[resume] 会话 {} 未决集合非空，仅落库等待", conversation_id);
        return Ok(());
    }

    super::resume_conversation(app, run_data, agent_id, conversation_id, &records, quest_id, workspace_id).await
}