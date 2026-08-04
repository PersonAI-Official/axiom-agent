//! 无状态恢复引擎（销毁-重建模型）
//!
//! 设计文档：docs/2026-07-22-子智能体工具确认-销毁重建设计.md §5.1/§5.5/§5.6
//!
//! - 未决集合推导：末条 assistant Tools 消息的 tool_calls − 已有 tool 结果记录
//! - 确认后无状态重建（`confirm_tool_execution` 无状态分支入口）
//! - 完成冒泡：委派任务结果落父级会话 + 未决重算 + 父级重建续跑（多级递归）
//! - 按会话互斥的重建触发（防并行下级同时完成导致父级被重建两次）

mod pending;
mod bubble;
mod cleanup;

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
use crate::config::AgentRunData;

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
        stream_chat::build_chat_agent_only(app.clone(), run_data, &chat_req, None, Some(conversation_id), None)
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
            role: "assistant".to_string(),
            content: Some(serde_json::to_string(&answer).unwrap()),
            agent_type: "main".to_string(),
            conversation_id: Some("conv-1".to_string()),
            parent_conversation_id: None,
            input_token: 0,
            cached_input_token: 0,
            output_token: 0,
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
                    role VARCHAR(30) NOT NULL DEFAULT 'ai',
                    content TEXT,
                    agent_type VARCHAR(30) NOT NULL DEFAULT 'main',
                    conversation_id VARCHAR(60),
                    parent_conversation_id VARCHAR(60),
                    input_token INTEGER DEFAULT 0,
                    cached_input_token INTEGER DEFAULT 0,
                    output_token INTEGER DEFAULT 0,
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
            role: "user".to_string(),
            content: Some("content".to_string()),
            agent_type: "main".to_string(),
            conversation_id: Some(conv.to_string()),
            parent_conversation_id: parent.map(String::from),
            input_token: 0,
            cached_input_token: 0,
            output_token: 0,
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