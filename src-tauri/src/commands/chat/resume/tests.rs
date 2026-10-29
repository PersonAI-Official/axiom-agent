//! 未决集合推导测试

use crab_chatmodel::AiAnswer;
use crab_storage::ShortTermMemoryPo;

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
        finish_reason: None,
        model: None,
    });
    ShortTermMemoryPo {
        id: format!("a{}", seq),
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
        quest_id: None,
        create_time: None,
    }
}

fn tool_result_record(seq: i32, tool_call_id: &str) -> ShortTermMemoryPo {
    ShortTermMemoryPo {
        id: format!("t{}", seq),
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
        quest_id: None,
        create_time: None,
    }
}

#[test]
fn pending_all_unresolved() {
    let records = vec![assistant_tools_record(
        1,
        vec![
            ("tc-1", "askUser", "{\"question\":\"?\"}"),
            ("tc-2", "localRunCommand", "{\"command\":\"ls\"}"),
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
                ("tc-1", "askUser", "{\"question\":\"?\"}"),
                ("tc-2", "localRunCommand", "{\"command\":\"ls\"}"),
            ],
        ),
        tool_result_record(2, "tc-2"),
    ];
    let pending = derive_pending_tool_calls(&records);
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].tool_call_id, "tc-1");
    assert_eq!(pending[0].tool_name, "askUser");
}

#[test]
fn pending_ask_user_gates_mixed_batch_resume() {
    // 混合批次门控：askUser 未回答（工具已确认但结果未落库）→ 禁止恢复循环；
    // 回答落库后 → 门控解除，可由回答/确认路径续跑
    let confirmed_not_executed = vec![
        assistant_tools_record(
            1,
            vec![
                ("tc-1", "askUser", "{\"question\":\"?\"}"),
                ("tc-2", "localRunCommand", "{\"command\":\"ls\"}"),
            ],
        ),
        // tc-2 已确认：结果推迟到 resume 路径冲刷，此时短期记忆尚无记录
        tool_result_record(2, "tc-2"),
    ];
    assert!(has_pending_ask_user(&confirmed_not_executed));

    // 用户回答 askUser 后：答案作为 tool 结果落库 → 门控解除
    let answered = vec![
        confirmed_not_executed[0].clone(),
        tool_result_record(2, "tc-2"),
        tool_result_record(3, "tc-1"),
    ];
    assert!(!has_pending_ask_user(&answered));
}

#[test]
fn pending_non_ask_user_gates_stateless_answer_resume() {
    // 无状态回答门控：同批权限工具未决策时禁止重建续跑；
    // 权限工具解决（取消占位/执行结果落库）后解除
    let unconfirmed_tool = vec![
        assistant_tools_record(
            1,
            vec![
                ("tc-1", "askUser", "{\"question\":\"?\"}"),
                ("tc-2", "localRunCommand", "{\"command\":\"ls\"}"),
            ],
        ),
        tool_result_record(2, "tc-1"),
    ];
    assert!(has_pending_non_ask_user(&unconfirmed_tool));

    let resolved = vec![
        unconfirmed_tool[0].clone(),
        tool_result_record(2, "tc-1"),
        tool_result_record(3, "tc-2"),
    ];
    assert!(!has_pending_non_ask_user(&resolved));
}

#[test]
fn pending_all_resolved_returns_empty() {
    let records = vec![
        assistant_tools_record(1, vec![("tc-1", "localRunCommand", "{}")]),
        tool_result_record(2, "tc-1"),
    ];
    assert!(derive_pending_tool_calls(&records).is_empty());
}

#[test]
fn pending_duplicate_submission_detected() {
    // 已解决的 toolCallId 不在未决集合中 → 确认命令按重复提交拒绝
    let records = vec![
        assistant_tools_record(1, vec![("tc-1", "localRunCommand", "{}")]),
        tool_result_record(2, "tc-1"),
    ];
    let pending = derive_pending_tool_calls(&records);
    assert!(!pending.iter().any(|p| p.tool_call_id == "tc-1"));
}

#[test]
fn pending_uses_last_tools_message_only() {
    // 较早的 Tools 消息已全部解决，末条 Tools 消息才是未决判定的基准
    let records = vec![
        assistant_tools_record(1, vec![("tc-old", "localRunCommand", "{}")]),
        tool_result_record(2, "tc-old"),
        assistant_tools_record(3, vec![("tc-new", "askUser", "{\"question\":\"?\"}")]),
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

// ─── 级联清理 / 完成后清理 / 重启恢复（真实 mapper + 内存库，从 back 移植适配） ──

use std::sync::Arc;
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
                upload_file_content TEXT,
                role VARCHAR(30) NOT NULL DEFAULT 'ai',
                content TEXT,
                agent_type VARCHAR(30) NOT NULL DEFAULT 'main',
                conversation_id VARCHAR(60),
                parent_conversation_id VARCHAR(60),
                input_token INTEGER DEFAULT 0,
                cached_input_token INTEGER DEFAULT 0,
                output_token INTEGER DEFAULT 0,
                answer_score REAL,
                sequence_no INTEGER DEFAULT 0,
                quest_id VARCHAR(60),
                create_time DATETIME DEFAULT CURRENT_TIMESTAMP
            );
            CREATE TABLE event_record (
                id VARCHAR(60) PRIMARY KEY,
                event_type VARCHAR(60) NOT NULL,
                agent_type VARCHAR(30) NOT NULL DEFAULT 'main',
                conversation_id VARCHAR(60),
                agent_phase VARCHAR(30),
                visibility VARCHAR(30),
                payload TEXT,
                sequence_no INTEGER DEFAULT 0,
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

fn stm_row(id: &str, conv: &str, parent: Option<&str>, seq: i32) -> ShortTermMemoryPo {
    ShortTermMemoryPo {
        id: id.to_string(),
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
        quest_id: None,
        create_time: None,
    }
}

fn event_row(id: &str, conv: &str, payload: &str, seq: i32) -> EventRecordPo {
    EventRecordPo {
        id: id.to_string(),
        event_type: "CUSTOM".to_string(),
        agent_type: "local".to_string(),
        conversation_id: Some(conv.to_string()),
        agent_phase: None,
        visibility: None,
        payload: Some(payload.to_string()),
        sequence_no: seq as i64,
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
    // root → c1 → g1；另有无关会话
    for po in [
        stm_row("r0", "root", None, 1),
        stm_row("r1", "c1", Some("root"), 2),
        stm_row("r2", "g1", Some("c1"), 3),
        stm_row("r3", "other", None, 4),
    ] {
        stm.insert(&po).await.unwrap();
    }

    let deleted = cascade_delete_sub_agent_memory(&stm, "root").await.unwrap();
    assert_eq!(deleted, 2, "应删除 c1 与 g1 两级子会话行");

    assert_eq!(stm.select_by_conversation_id("c1").await.unwrap().len(), 0);
    assert_eq!(stm.select_by_conversation_id("g1").await.unwrap().len(), 0);
    assert_eq!(stm.select_by_conversation_id("root").await.unwrap().len(), 1, "主会话行保留");
    assert_eq!(stm.select_by_conversation_id("other").await.unwrap().len(), 1, "无关会话不受影响");
}

#[tokio::test]
async fn cleanup_completed_child_deletes_matched_only() {
    let (stm, events) = test_mappers().await;
    for po in [
        stm_row("c1", "conv-sub-a", Some("parent"), 1),
        stm_row("c2", "conv-sub-b", Some("parent"), 2),
    ] {
        stm.insert(&po).await.unwrap();
    }
    events.insert(&event_row("e1", "conv-sub-a", &sub_agent_payload("sub-a"), 1)).await.unwrap();
    events.insert(&event_row("e2", "conv-sub-b", &sub_agent_payload("sub-b"), 2)).await.unwrap();

    cleanup_completed_child_memory(&stm, &events, "parent", Some("sub-a")).await;
    assert_eq!(stm.select_by_conversation_id("conv-sub-a").await.unwrap().len(), 0, "已完成的 sub-a 会话应被清理");
    assert_eq!(stm.select_by_conversation_id("conv-sub-b").await.unwrap().len(), 1, "兄弟会话不受影响");

    // 匹配不到目标时宁可保留不误删
    cleanup_completed_child_memory(&stm, &events, "parent", Some("sub-x")).await;
    assert_eq!(stm.select_by_conversation_id("conv-sub-b").await.unwrap().len(), 1);
}

#[tokio::test]
async fn cleanup_without_sub_agent_id_requires_unique_candidate() {
    let (stm, events) = test_mappers().await;
    for po in [
        stm_row("c1", "conv-1", Some("parent"), 1),
        stm_row("c2", "conv-2", Some("parent"), 2),
    ] {
        stm.insert(&po).await.unwrap();
    }
    cleanup_completed_child_memory(&stm, &events, "parent", None).await;
    assert_eq!(stm.select_by_conversation_id("conv-1").await.unwrap().len(), 1, "多候选且无 sub_agent_id 时不删");

    stm.delete_by_conversation_id("conv-2").await.unwrap();
    cleanup_completed_child_memory(&stm, &events, "parent", None).await;
    assert_eq!(stm.select_by_conversation_id("conv-1").await.unwrap().len(), 0, "唯一候选时删除");
}

#[tokio::test]
async fn recover_interrupted_delegation_closes_batch_and_cascades() {
    let (stm, events) = test_mappers().await;
    // 主会话：末条 assistant Tools 有未决 callSubAgent（被重启打断）
    let mut assistant = assistant_tools_record(1, vec![
        ("tc-1", "callSubAgent", "{\"subAgentId\":\"sub-a\"}"),
        ("tc-2", "localRunCommand", "{\"command\":\"ls\"}"),
    ]);
    assistant.conversation_id = Some("conv-main".to_string());
    assistant.id = "a-main".to_string();
    let mut run_done = tool_result_record(2, "tc-2");
    run_done.conversation_id = Some("conv-main".to_string());
    run_done.id = "t-main".to_string();
    stm.insert(&assistant).await.unwrap();
    stm.insert(&run_done).await.unwrap();
    // 下级会话行（挂起，确认等待）
    stm.insert(&stm_row("c1", "conv-sub", Some("conv-main"), 3)).await.unwrap();
    // RUN_SUSPENDED 事件（候选定位）
    events
        .insert(&event_row(
            "e1",
            "conv-main",
            "{\"type\":\"CUSTOM\",\"name\":\"RUN_SUSPENDED\",\"value\":{\"pendingToolCallIds\":[\"tc-1\"]}}",
            4,
        ))
        .await
        .unwrap();

    let recovered = recover_interrupted_delegations(&stm, &events).await.unwrap();
    assert_eq!(recovered, 1);

    // 未决 callSubAgent 被补写中断结果，批次闭合
    let rows = stm.select_by_conversation_id("conv-main").await.unwrap();
    assert!(derive_pending_tool_calls(&rows).is_empty(), "中断结果落库后未决集合应为空");
    assert!(rows.iter().any(|r| {
        r.role == "tool"
            && r.content.as_deref().unwrap_or_default().contains("子智能体执行被应用重启中断")
    }));
    // 下级挂起会话被级联删除
    assert_eq!(stm.select_by_conversation_id("conv-sub").await.unwrap().len(), 0);
}

#[tokio::test]
async fn recover_skips_non_delegate_pending_and_sub_agent_sessions() {
    let (stm, events) = test_mappers().await;
    // 主会话仅有 ASK 未决（非委派）——属用户可恢复确认，不补中断
    let mut ask_only = assistant_tools_record(1, vec![("tc-9", "localRunCommand", "{}")]);
    ask_only.conversation_id = Some("conv-ask".to_string());
    ask_only.id = "a-ask".to_string();
    stm.insert(&ask_only).await.unwrap();
    events
        .insert(&event_row("e1", "conv-ask", "{\"type\":\"CUSTOM\",\"name\":\"RUN_SUSPENDED\",\"value\":{}}", 1))
        .await
        .unwrap();
    // 子智能体会话（parent 非空）即使含未决委派也跳过（随主会话级联处理）
    let mut sub_pending = assistant_tools_record(2, vec![("tc-8", "callSubAgent", "{}")]);
    sub_pending.conversation_id = Some("conv-sub".to_string());
    sub_pending.parent_conversation_id = Some("conv-other-main".to_string());
    sub_pending.id = "a-sub".to_string();
    stm.insert(&sub_pending).await.unwrap();
    events
        .insert(&event_row("e2", "conv-sub", "{\"type\":\"CUSTOM\",\"name\":\"RUN_SUSPENDED\",\"value\":{}}", 2))
        .await
        .unwrap();

    let recovered = recover_interrupted_delegations(&stm, &events).await.unwrap();
    assert_eq!(recovered, 0);
    assert_eq!(stm.select_by_conversation_id("conv-ask").await.unwrap().len(), 1, "ASK 未决会话保持原样");
    assert_eq!(stm.select_by_conversation_id("conv-sub").await.unwrap().len(), 1, "子智能体会话不被单独处理");
}
