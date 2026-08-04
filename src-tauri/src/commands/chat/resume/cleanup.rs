//! 清理逻辑：级联删除子智能体短期记忆、完成后清理、重启恢复

use std::sync::Arc;

/// 删除已完成下级的 short_term_memory 行
///
/// 候选为父级会话的全部下级会话（select_by_parent_conversation_id）：
/// - 携带 sub_agent_id 时按会话事件中的 subAgent ref 精确匹配，匹配不到宁可保留不误删；
/// - 未携带时仅在唯一候选时删除。
pub async fn cleanup_completed_child_memory(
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
                if let Some(sub_ref) = super::fetch_sub_agent_ref(event_mapper, agent_id, cid).await {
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
        let delegate_pendings: Vec<super::PendingToolCall> = super::derive_pending_tool_calls(&records)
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
            super::persist_tool_result(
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