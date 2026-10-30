//! 对话相关 Tauri 命令
//!
//! 对应 Java: `ChatController` + `ConsoleOutputManager`
//! SSE 流式端点改为 Tauri Command + Event 模式
//!
//! 单运维智能体收敛后：agentId/workspaceId 恒为 default，前端不再传递。

pub mod stream_chat;
pub mod message_convert;
pub mod resume;


use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tauri::{Emitter, State};

use crate::config::{AppState, DEFAULT_AGENT_ID};
use crate::error::{AppError, Res};

// ==================== Tauri Commands ====================

/// AGUI 协议流式对话（对应 `POST /api/chat/agui/stream` SSE）
///
/// 前端通过 `invoke('stream_chat_agui', { req })` 发起，
/// 通过 `listen('agui-event', ...)` 接收流式事件。
#[tauri::command(rename_all = "camelCase")]
pub async fn stream_chat_agui(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    req: ChatRequest,
) -> Result<Res<()>, AppError> {
    stream_chat::handle_stream_chat(app, &state, req, None)
        .await
        .map(|_| Res::ok(()))
}

/// 对话请求（对应 Java `ChatRequest`）
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ChatRequest {
    pub content: String,
    pub files: Option<Vec<AgentUploadFile>>,
    pub quest_id: String,
    /// 用户显式选择的模型编码（远程 = 模型编码，本地 = 该档模型名称）；为空表示自动选择
    pub model: Option<String>,
    /// 选中模型的类型：`remote`（远程高质量模型） / `local`（本地模型）；为空表示自动
    pub model_type: Option<String>,
}

/// 上传文件信息
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AgentUploadFile {
    pub file_name: String,
    pub file_content: String,
    pub file_type: Option<String>,
}

/// 回答 askUser 请求（对应 Java `AnswerAskUserRequest`）
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AnswerAskUserRequest {
    pub conversation_id: String,
    pub answers: Vec<AskUserAnswer>,
    pub quest_id: Option<String>,
}

/// askUser 回答项
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AskUserAnswer {
    pub tool_call_id: String,
    pub answer: String,
}

/// 确认工具执行请求（对应 Java `ConfirmToolExecutionRequest`）
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmToolExecutionRequest {
    pub conversation_id: String,
    pub tool_call_id: String,
    pub confirmed: bool,
    pub quest_id: Option<String>,
    pub tool_name: Option<String>,
    pub cancel_reason: Option<String>,
}

/// 批量确认工具执行请求（前端同批整合后一次性提交，仿 `AnswerAskUserRequest`）
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmToolExecutionsRequest {
    pub conversation_id: String,
    pub decisions: Vec<ConfirmToolExecutionItem>,
    pub quest_id: Option<String>,
}

/// 批量确认项（单条工具调用的确认/拒绝决策）
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmToolExecutionItem {
    pub tool_call_id: String,
    pub confirmed: bool,
    pub tool_name: Option<String>,
    pub cancel_reason: Option<String>,
}

/// 对话记录（对应 Java `ChatRecordVo`）
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ChatRecordVo {
    pub role: String,
    pub content: String,
    pub conversation_id: String,
    pub create_time: Option<String>,
    pub sequence_no: Option<i64>,
}

/// 控制台输出（对应 Java `ConsoleOutputVo`）
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ConsoleOutputVo {
    pub status: String,
    pub output: String,
    pub exit_code: Option<i32>,
}

/// 停止命令结果（对应 Java `StopCommandVo`）
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct StopCommandVo {
    pub success: bool,
    pub message: String,
}

/// 查询对话记录（对应 `GET /api/chat/history`）
#[tauri::command(rename_all = "camelCase")]
pub async fn get_chat_history(
    state: State<'_, AppState>,
    before_time: Option<i64>,
    limit: Option<i32>,
) -> Result<Res<Vec<ChatRecordVo>>, AppError> {
    let limit = limit.unwrap_or(50) as i64;
    let records = state
        .raw_memory_mapper
        .select_latest(limit)
        .await?;

    let vo_list: Vec<ChatRecordVo> = records
        .into_iter()
        .filter(|r| {
            // 过滤不可见角色
            r.role != "tool" && r.role != "function_call"
        })
        .filter(|r| {
            if let Some(bt) = before_time {
                r.create_time
                    .as_ref()
                    .map(|t| t.parse::<i64>().unwrap_or(0) < bt)
                    .unwrap_or(true)
            } else {
                true
            }
        })
        .map(|r| ChatRecordVo {
            role: r.role,
            content: r.content.unwrap_or_default(),
            conversation_id: r.conversation_id.unwrap_or_default(),
            create_time: r.create_time,
            sequence_no: Some(r.sequence_no),
        })
        .collect();

    Ok(Res::ok(vo_list))
}

/// 查询对话事件历史（对应 `GET /api/chat/historyEvent`）
///
/// 使用 keyset 游标分页代替 offset 分页，避免 O(N²) 累积读取。
/// beforeCreateTime 和 beforeSeq 构成游标，都为空时取最新一页。
#[tauri::command(rename_all = "camelCase")]
pub async fn get_chat_history_event(
    state: State<'_, AppState>,
    quest_id: String,
    before_create_time: Option<String>,
    before_seq: Option<i64>,
) -> Result<Res<Vec<serde_json::Value>>, AppError> {
    if quest_id.is_empty() {
        return Err(AppError::Validation("questId不能为空".into()));
    }

    let page_size = 200i64;

    let events = state
        .event_record_mapper
        .select_by_quest_before(
            &quest_id,
            before_create_time,
            before_seq,
            page_size,
        )
        .await?;

    let vo_list: Vec<serde_json::Value> = events
        .into_iter()
        .rev()
        .filter_map(|e| {
            let sequence_no = e.sequence_no;
            let conversation_id = e.conversation_id.clone();
            let create_time = e.create_time.clone();
            e.payload
                .and_then(|p| serde_json::from_str::<serde_json::Value>(&p).ok())
                .map(|mut v| {
                    // 注入持久化序号、会话 ID 和创建时间，供前端执行记录去重与分页游标使用
                    if let Some(obj) = v.as_object_mut() {
                        obj.insert("sequenceNo".to_string(), sequence_no.into());
                        if let Some(ct) = create_time {
                            obj.insert("createTime".to_string(), ct.into());
                        }
                        if !obj.contains_key("conversationId") {
                            if let Some(cid) = conversation_id {
                                obj.insert("conversationId".to_string(), cid.into());
                            }
                        }
                    }
                    v
                })
        })
        .collect();

    Ok(Res::ok(vo_list))
}

/// 清空短期记忆（对应 `GET /api/chat/clearShortMemory`）
#[tauri::command(rename_all = "camelCase")]
pub async fn clear_short_memory(
    state: State<'_, AppState>,
) -> Result<Res<bool>, AppError> {
    // 有任意 quest 在运行时禁止清空，避免清掉运行中 quest 依赖的短期记忆
    if state.chat_agent_registry.is_any_running().await {
        return Err(AppError::Business("智能体正在运行中，请停止后再操作".into()));
    }
    state
        .short_term_memory_mapper
        .delete_all()
        .await?;
    Ok(Res::ok(true))
}

/// 删除某条对话消息及其后续所有对话（对应 `POST /api/chat/deleteMessages`）
///
/// 以目标会话最早的 event_record create_time 为边界，删除该 quest 下边界之后
/// 的 event_record / raw_memory / short_term_memory，并级联清理引用这些
/// raw_memory 的 DialogueSummary 长期记忆节点与孤儿边、事件日志文件。
#[tauri::command(rename_all = "camelCase")]
pub async fn delete_chat_messages(
    state: State<'_, AppState>,
    conversation_id: String,
    quest_id: String,
) -> Result<Res<bool>, AppError> {
    if conversation_id.is_empty() {
        return Err(AppError::Validation("conversationId不能为空".into()));
    }
    if quest_id.is_empty() {
        return Err(AppError::Validation("questId不能为空".into()));
    }
    // 有任意 quest 在运行时禁止删除，避免清掉运行中 quest 依赖的记忆
    if state.chat_agent_registry.is_any_running().await {
        return Err(AppError::Business("智能体正在运行中，请停止后再操作".into()));
    }

    let since = state
        .event_record_mapper
        .select_min_create_time_by_conversation(&conversation_id)
        .await?
        .ok_or_else(|| AppError::Business("消息不存在或已被删除".into()))?;

    // 删除前收集受影响范围，用于级联清理长期记忆与事件日志文件
    let raw_ids = state
        .raw_memory_mapper
        .select_ids_since(&quest_id, &since)
        .await?;
    let conversation_ids = state
        .event_record_mapper
        .select_distinct_conversation_ids_since(&quest_id, &since)
        .await?;

    state
        .event_record_mapper
        .delete_since(&quest_id, &since)
        .await?;
    state
        .raw_memory_mapper
        .delete_since(&quest_id, &since)
        .await?;
    state
        .short_term_memory_mapper
        .delete_since(&quest_id, &since)
        .await?;

    // 长期记忆：删除引用这些原始记录的 DialogueSummary 节点
    // （触发器级联清 FTS/vec/content），再清孤儿边
    let summary_ids = state
        .kg_entities_mapper
        .select_dialogue_summary_ids_by_raw_refs(&raw_ids)
        .await?;
    if !summary_ids.is_empty() {
        for id in &summary_ids {
            state.kg_entities_mapper.delete(id).await?;
        }
        state
            .kg_relations_mapper
            .delete_by_node_ids(&summary_ids)
            .await?;
    }

    // 尽力删除事件日志文件，失败不影响结果
    if let Some(chat_event_dir) =
        crab_chatagent::util::find_quest_log_dir(&state.data_dir.to_string_lossy(), "chatEvent", &quest_id)
    {
        for cid in &conversation_ids {
            let path = chat_event_dir.join(format!("{}.log", cid));
            if let Err(e) = std::fs::remove_file(&path) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!("[chat] 删除事件日志文件失败: {}, path={}", e, path.display());
                }
            }
        }
    }

    Ok(Res::ok(true))
}

/// 开启新会话（对应 `POST /api/chat/newSession`）
#[tauri::command(rename_all = "camelCase")]
pub async fn start_new_session(
    state: State<'_, AppState>,
) -> Result<Res<bool>, AppError> {
    // 有任意 quest 在运行时禁止清空，避免清掉运行中 quest 依赖的短期记忆
    if state.chat_agent_registry.is_any_running().await {
        return Err(AppError::Business("智能体正在运行中，请停止后再操作".into()));
    }
    // 清空短期记忆即为新会话
    state
        .short_term_memory_mapper
        .delete_all()
        .await?;
    Ok(Res::ok(true))
}

/// 停止 AI 应答（对应 `POST /api/chat/stopAnswering`）
#[tauri::command(rename_all = "camelCase")]
pub async fn stop_answering(
    state: State<'_, AppState>,
    quest_id: String,
) -> Result<Res<bool>, AppError> {
    if quest_id.is_empty() {
        return Err(AppError::Validation("questId不能为空".into()));
    }
    // 设置停止标志
    let flags = state.chat_stop_flags.lock().await;
    if let Some(flag) = flags.get(&quest_id) {
        flag.store(true, Ordering::Relaxed);
    }
    // 同时通过 ChatAgentRegistry 停止 ReAct 循环
    state.chat_agent_registry.stop_agent(&quest_id).await;
    Ok(Res::ok(true))
}

/// 回答 askUser 工具交互（对应 `POST /api/chat/answerAskUser` SSE）
///
/// 混合批次门控：同轮工具调用同时包含 askUser 与权限确认工具时，先提交的
/// 一方只落库不续跑，待同批全部回答且决策完毕才恢复 ReAct 循环——
/// 提前续跑会以悬空 askUser tool_call 请求模型，且智能体脱离等待输入状态
/// 会让另一方提交被并发检查拒绝。
///
/// 有状态恢复：智能体仍在注册表时，答案同步写入其活跃上下文，延迟续跑由
/// 确认路径直接 resume（保留其已确认未执行的工具队列）。
/// 无状态恢复路径：从 `short_term_memory` 重建对话上下文，创建全新 ChatAgent
/// 继续执行 ReAct 循环；重建前冲刷旧智能体已确认未执行的工具调用。
#[tauri::command(rename_all = "camelCase")]
pub async fn answer_ask_user(
    _app: tauri::AppHandle,
    state: State<'_, AppState>,
    req: AnswerAskUserRequest,
) -> Result<Res<()>, AppError> {
    // 1. 参数校验
    let quest_id = req.quest_id.clone().unwrap_or_default();
    if quest_id.is_empty() {
        return Err(AppError::Validation("questId不能为空".into()));
    }
    if req.answers.is_empty() {
        return Err(AppError::Validation("answers不能为空".into()));
    }

    let agent_id = DEFAULT_AGENT_ID.to_string();

    tracing::info!(
        "[chat] answer_ask_user conversation_id={}, answers={}",
        req.conversation_id,
        req.answers.len()
    );

    // 2. 并发检查 + stop_flag 占位在同一锁内完成（锁顺序 flags → registry）
    //    askUser/权限确认暂停的智能体允许恢复（is_awaiting_user_input 返回 true）
    let stop_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    {
        let mut flags = state.chat_stop_flags.lock().await;
        if flags.contains_key(&quest_id) {
            return Err(AppError::Business("智能体正在运行中，请等待完成".into()));
        }
        if let Some(agent) = state.chat_agent_registry.get(&quest_id).await {
            if !agent.is_awaiting_user_input() {
                return Err(AppError::Business("智能体正在运行中，请等待完成".into()));
            }
        }
        flags.insert(quest_id.clone(), stop_flag);
    }

    // 3. 从 short_term_memory 加载对话上下文（失败时清理占位 stop_flag）
    let records = match state
        .short_term_memory_mapper
        .select_by_conversation_id(&req.conversation_id)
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

    // 重复提交检查：上下文中已存在相同 toolCallId 的 askUser 答案记录时拒绝
    let submitted_ids: std::collections::HashSet<&str> = req
        .answers
        .iter()
        .map(|a| a.tool_call_id.as_str())
        .collect();
    let already_answered = records.iter().any(|r| {
        if r.role != "tool" {
            return false;
        }
        let Some(content) = r.content.as_deref() else {
            return false;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(content) else {
            return false;
        };
        value
            .get("toolCallId")
            .and_then(|v| v.as_str())
            .map(|id| submitted_ids.contains(id))
            .unwrap_or(false)
    });
    if already_answered {
        state.chat_stop_flags.lock().await.remove(&quest_id);
        return Err(AppError::Business("该问题已提交过回答，请勿重复提交".into()));
    }

    // 记录最大 sequence_no，用于持久化用户答案时递增
    let max_seq = records.iter().map(|r| r.sequence_no).max().unwrap_or(0);

    // 无状态混合批次门控依据：
    // 同批是否存在非 askUser 的未决调用（权限工具未决策）——有则暂不重建续跑
    let stateless_tool_pending = resume::has_pending_non_ask_user(&records);

    // 5. 追加用户答案：持久化到 short_term_memory，确保多轮 askUser 重建时上下文完整
    //    （重建上下文在后台任务内冲刷已确认调用后从短期记忆重载，见 spawn 块）
    let base_seq = max_seq + 1;
    for (idx, answer) in req.answers.iter().enumerate() {
        let content_json = serde_json::json!({
            "toolCallId": answer.tool_call_id,
            "toolName": "askUser",
            "result": answer.answer,
        })
        .to_string();

        // 持久化到 short_term_memory
        let po = crab_storage::ShortTermMemoryPo {
            id: uuid::Uuid::new_v4().to_string(),
            upload_file_content: None,
            role: "tool".into(),
            content: Some(content_json.clone()),
            agent_type: "main".into(),
            conversation_id: Some(req.conversation_id.clone()),
            parent_conversation_id: None,
            input_token: 0,
            cached_input_token: 0,
            output_token: 0,
            answer_score: None,
            sequence_no: base_seq + idx as i32,
            quest_id: req.quest_id.clone(),
            create_time: Some(chrono::Utc::now().to_rfc3339()),
        };
        if let Err(e) = state.short_term_memory_mapper.insert(&po).await {
            tracing::warn!("[chat] answer_ask_user 持久化答案失败: {}", e);
        }

        // 持久化"已回答"事件到 event_record，供历史回放恢复卡片已回答状态；
        // 同时实时推送给前端，兜底乐观更新
        let answered_event = crab_chatagent::protocol::AguiEvent::Custom {
            conversation_id: req.conversation_id.clone(),
            agent_id: "main".to_string(),
            timestamp: chrono::Utc::now(),
            name: "ASK_USER_ANSWERED".to_string(),
            value: serde_json::json!({
                "toolCallId": answer.tool_call_id,
                "answer": answer.answer,
            }),
        };
        let event_po = crab_storage::EventRecordPo {
            id: uuid::Uuid::new_v4().to_string(),
            event_type: "CUSTOM".to_string(),
            agent_type: "main".into(),
            conversation_id: Some(req.conversation_id.clone()),
            agent_phase: None,
            visibility: None,
            payload: serde_json::to_string(&answered_event).ok(),
            sequence_no: (base_seq + idx as i32) as i64,
            quest_id: req.quest_id.clone(),
            create_time: Some(chrono::Utc::now().to_rfc3339()),
        };
        if let Err(e) = state.event_record_mapper.insert(&event_po).await {
            tracing::warn!("[chat] answer_ask_user 持久化已回答事件失败: {}", e);
        }
        if let Err(e) = _app.emit("agui-event", &answered_event) {
            tracing::warn!("[chat] answer_ask_user 推送已回答事件失败: {}", e);
        }
    }

    // 5.5 有状态恢复分支：智能体仍在注册表（等待输入）时，把答案同步写入其活跃
    // 上下文；同批仍有未决策权限工具时暂不续跑，留待 confirm_tool_executions 恢复。
    // 无注册智能体（应用重启/已回收）时走下方无状态重建路径，此时若短期记忆中
    // 同批仍有未决策权限工具，同样暂不重建续跑（悬空 tool_call），留待确认路径恢复
    let live_agent = state.chat_agent_registry.get(&quest_id).await;
    if let Some(agent) = &live_agent {
        if let Some(cm) = agent.context_manager().await {
            let mut guard = cm.write().await;
            for answer in &req.answers {
                guard.add_tool_result_message(&answer.tool_call_id, &answer.answer, Some("askUser"));
            }
        }
        if !agent.pending_permission_all_resolved().await {
            tracing::info!(
                "[chat] answer_ask_user 同批仍有待确认工具，暂不续跑（等 confirm_tool_executions 恢复）"
            );
            state.chat_stop_flags.lock().await.remove(&quest_id);
            return Ok(Res::ok(()));
        }
    } else if stateless_tool_pending {
        tracing::info!(
            "[chat] answer_ask_user 同批仍有待确认工具（无状态），暂不续跑（等确认路径恢复）"
        );
        state.chat_stop_flags.lock().await.remove(&quest_id);
        return Ok(Res::ok(()));
    }

    // 6. 重建上下文在后台任务内完成：冲刷已确认调用落库后从短期记忆重载，
    //    保证重建上下文同时包含用户答案与冲刷的工具结果（tool_calls 配对完整）

    // 7. 提取运行依赖 + 构造 ChatRequest
    let mut run_data = state.extract_run_data();
    // 重建智能体沿用该会话的运行实例（ops 绑定白名单 / 审计归属），与并发运行隔离
    if let Some(handlers) = state.ops_handlers.for_session(&quest_id) {
        run_data.ops_handlers = handlers;
    }
    let chat_req = ChatRequest {
        content: String::new(),
        files: None,
        quest_id: quest_id.clone(),
        model: None,
        model_type: None,
    };

    let conversation_id = req.conversation_id.clone();
    let app_clone = _app.clone();

    // 9. spawn 后台 task
    tokio::spawn(async move {
        // 重建会弃用旧 ReAct 引擎：先冲刷其中已确认未执行的权限调用（混合批次
        // 先确认工具、后回答提问时暂存在旧引擎队列里），结果经 ToolCompleted
        // 事件落库，随后重载短期记忆才能得到配对完整的重建上下文
        if let Some(agent) = run_data.chat_agent_registry.get(&quest_id).await {
            if let Some(flushed) = agent.flush_confirmed_permission_actions().await {
                tracing::info!("[chat] answer_ask_user 冲刷已确认工具调用: {}", flushed);
            }
        }

        // 追问队列：沿用该 quest 已登记的队列（暂停期间入队的消息由重建后的循环排空），
        // 否则新建登记——恢复续跑不再是「运行中但拒绝消息」的黑洞
        let pending_queue = stream_chat::ensure_pending_queue(&run_data, &quest_id).await;

        // 冲刷后重载短期记忆（含同步阶段已落库的用户答案 + 冲刷落库的工具结果）
        let fresh_records = run_data
            .short_term_memory_mapper
            .select_by_conversation_id(&conversation_id)
            .await
            .unwrap_or_default();
        let rebuilt = if fresh_records.is_empty() {
            Err("对话上下文丢失，无法恢复".to_string())
        } else {
            let fresh_messages = message_convert::convert_to_ai_messages(fresh_records);
            let context_manager = crab_chatmodel::ChatContextManager::from_messages_with_conversation(
                fresh_messages,
                &conversation_id,
            );
            stream_chat::build_chat_agent_only(
                app_clone.clone(),
                &run_data,
                &chat_req,
                Some(context_manager),
                Some(&conversation_id),
                None,
                Some(pending_queue.clone()),
            )
            .await
        };

        match rebuilt {
            Ok((chat_agent, runtime, _cid)) => {
                // 注册到 ChatAgentRegistry
                run_data.chat_agent_registry.register(
                    quest_id.clone(),
                    crate::config::chat_agent_registry::ChatAgentHolder {
                        agent: chat_agent.clone(),
                        agent_id: agent_id.clone(),
                        conversation_id: conversation_id.clone(),
                        sub_agent_manager: runtime.sub_agent_manager(),
                    },
                ).await;

                tracing::info!(
                    "[chat] answer_ask_user 恢复执行 agent_id={}, conversation_id={}",
                    agent_id,
                    conversation_id
                );

                // 运行 ReAct 循环（不走 run_agent）
                let result = chat_agent.run_with_existing_context(&conversation_id).await;
                tracing::info!(
                    "[chat] answer_ask_user 恢复完成 agent_id={}, result_len={}",
                    agent_id,
                    result.len()
                );
                // 正常完成（未挂起）时收尾同正常 run：后置维护链
                if !chat_agent.is_suspended() {
                    runtime.trigger_post_maintenance(&conversation_id);
                }
            }
            Err(e) => {
                tracing::error!("[chat] answer_ask_user 重建失败: {}", e);
                let _ = app_clone.emit(
                    "agui-event",
                    serde_json::json!({
                        "type": "RUN_ERROR",
                        "data": {
                            "agent_id": &agent_id,
                            "quest_id": &quest_id,
                            "conversation_id": &conversation_id,
                            "message": format!("恢复失败: {}", e),
                        }
                    }),
                );
            }
        }

        // 清理 stop_flag
        {
            let mut flags = run_data.chat_stop_flags.lock().await;
            flags.remove(&quest_id);
        }
        // 暂停/挂起态（再次等待输入或委派挂起）保留队列占位，供后续恢复续跑排空；
        // 否则无未消费消息时摘除，仍有消息则留给下一次运行的首轮排空（不静默丢弃）
        let paused = match run_data.chat_agent_registry.get(&quest_id).await {
            Some(agent) => agent.is_awaiting_user_input() || agent.is_suspended(),
            None => false,
        };
        // 注销智能体：若再次 askUser 暂停则保留（is_awaiting_user_input 返回 true）
        if let Some(agent) = run_data.chat_agent_registry.get(&quest_id).await {
            if !agent.is_awaiting_user_input() {
                run_data.chat_agent_registry.unregister(&quest_id).await;
            }
        } else {
            run_data.chat_agent_registry.unregister(&quest_id).await;
        }
        if !paused {
            stream_chat::detach_pending_queue_if_empty(&run_data, &quest_id).await;
        }
    });

    Ok(Res::ok(()))
}

/// 批量确认/拒绝工具执行（对应前端同批整合后一次性提交，仿 `answer_ask_user`）
///
/// 逐条记录决策并推送 TOOL_PERMISSION_RESOLVED；同批全部决策完毕才在后台恢复
/// ReAct 循环（确认后的工具统一执行在 resume 路径内完成，本命令立即返回，
/// 不阻塞在工具执行/二次确认等待上）。同批 askUser 提问尚未全部回答时同样
/// 暂不恢复（混合批次门控，留待 answer_ask_user 续跑）；拒绝时取消占位结果
/// 落库短期记忆，保证延迟重建路径上下文 tool_calls 配对完整
#[tauri::command(rename_all = "camelCase")]
pub async fn confirm_tool_executions(
    _app: tauri::AppHandle,
    state: State<'_, AppState>,
    req: ConfirmToolExecutionsRequest,
) -> Result<Res<()>, AppError> {
    let quest_id = req.quest_id.clone().unwrap_or_default();
    if quest_id.is_empty() {
        return Err(AppError::Validation("questId不能为空".into()));
    }
    if req.decisions.is_empty() {
        return Err(AppError::Validation("decisions不能为空".into()));
    }

    tracing::info!(
        "[chat] confirm_tool_executions conversation_id={}, decisions={}",
        req.conversation_id,
        req.decisions.len()
    );

    // 注册表无运行中的智能体（应用重启/已回收，用户确认的是历史回放卡片）：
    // 逐条回退无状态确认恢复（与单条命令一致）
    let Some(agent) = state.chat_agent_registry.get(&quest_id).await else {
        for item in &req.decisions {
            let single = ConfirmToolExecutionRequest {
                conversation_id: req.conversation_id.clone(),
                tool_call_id: item.tool_call_id.clone(),
                confirmed: item.confirmed,
                quest_id: req.quest_id.clone(),
                tool_name: item.tool_name.clone(),
                cancel_reason: item.cancel_reason.clone(),
            };
            confirm_tool_execution_stateless(&_app, &state, single).await?;
        }
        return Ok(Res::ok(()));
    };

    // 事件序号：批量内逐条递增；记录保留用于未决推导（同批 askUser 待回答门控）
    let records = state
        .short_term_memory_mapper
        .select_by_conversation_id(&req.conversation_id)
        .await
        .unwrap_or_default();
    let mut max_seq = records.iter().map(|r| r.sequence_no).max().unwrap_or(0);
    let run_data = state.extract_run_data();

    for item in &req.decisions {
        // 解析待确认的工具权限调用（仅记录决策，确认后的执行推迟到 resume 路径）
        let resolved = agent
            .resolve_pending_permission_tool_call(
                &item.tool_call_id,
                item.confirmed,
                item.cancel_reason.as_deref(),
            )
            .await;
        let action = resolved.map(|(_, action)| action);
        let tool_name = item
            .tool_name
            .clone()
            .or_else(|| action.as_ref().map(|a| a.tool_name.clone()))
            .unwrap_or_default();
        let reason = resolved_cancel_reason_str(item.cancel_reason.as_deref());

        // 拒绝 localRunCommand 时落一条 cancelled 脚本执行记录（内容取 pending 调用的 arguments）
        if !item.confirmed && tool_name == "localRunCommand" {
            let arguments = action
                .as_ref()
                .map(|a| a.tool_params.clone())
                .unwrap_or_else(|| serde_json::json!({}));
            insert_cancelled_script_record(
                &state.script_exec_record_mapper,
                &quest_id,
                &arguments,
                &reason,
            )
            .await;
        }

        // 拒绝 ops 内部确认工具时落一条 cancelled 运维审计（保持审计连续性）
        if !item.confirmed {
            let arguments = action
                .as_ref()
                .map(|a| a.tool_params.clone())
                .unwrap_or_else(|| serde_json::json!({}));
            insert_cancelled_ops_audit(&state, &tool_name, &arguments, &reason).await;
        }

        // 持久化 + 推送 TOOL_PERMISSION_RESOLVED 事件（与单条命令一致）
        max_seq += 1;
        emit_tool_permission_resolved(
            &_app,
            &state.event_record_mapper,
            &req.conversation_id,
            "main",
            &item.tool_call_id,
            &tool_name,
            item.confirmed,
            if item.confirmed { "" } else { &reason },
            max_seq as i64,
            Some(quest_id.clone()),
        )
        .await;

        // 拒绝时补写取消占位结果到短期记忆：resolve 只把占位写入了活跃上下文，
        // 混合批次（同批 askUser 待回答）延迟续跑走重建路径时上下文从短期记忆
        // 重建，缺失会导致重建后 tool_calls 悬空（与无状态路径行为对齐）
        if !item.confirmed {
            max_seq += 1;
            resume::persist_tool_result(
                Some(&_app),
                &run_data.short_term_memory_mapper,
                &run_data.event_record_mapper,
                &req.conversation_id,
                "main",
                None,
                max_seq,
                &item.tool_call_id,
                &tool_name,
                &format!("用户取消执行该工具。取消原因：{}", reason),
                false,
                Some(quest_id.clone()),
                None,
            )
            .await;
        }
    }

    // 同批待确认全部决策完才恢复 ReAct 循环（与单条命令一致）
    if !agent.pending_permission_all_resolved().await {
        tracing::info!("[chat] confirm_tool_executions 同批仍有待确认工具，暂不恢复");
        return Ok(Res::ok(()));
    }

    // 混合批次门控：同批 askUser 提问尚未全部回答时不恢复循环。此时续跑会带着
    // 悬空的 askUser tool_call（无工具结果）请求模型，且智能体脱离等待输入状态后
    // answer_ask_user 会被并发检查拒绝（前端表现为"提交回答失败"）；
    // 留待回答路径（answer_ask_user）冲刷已确认调用并重建续跑
    if resume::has_pending_ask_user(&records) {
        tracing::info!("[chat] confirm_tool_executions 同批仍有待回答的 askUser 提问，暂不恢复");
        return Ok(Res::ok(()));
    }

    // 在后台恢复 ReAct 循环
    let registry = state.chat_agent_registry.clone();
    let pending_queues = state.chat_pending_messages.clone();
    tokio::spawn(async move {
        let result = agent.resume().await;
        tracing::info!(
            "[chat] confirm_tool_executions 恢复完成 result_len={}",
            result.len()
        );
        // 恢复完成后，若智能体不再等待用户输入则注销；恢复期间/暂停期间入队的消息
        // 由同一队列句柄在循环入口排空，收尾时仅在无未消费消息且不再暂停时摘除占位
        let paused = match registry.get(&quest_id).await {
            Some(a) => a.is_awaiting_user_input() || a.is_suspended(),
            None => false,
        };
        if let Some(a) = registry.get(&quest_id).await {
            if !a.is_awaiting_user_input() {
                registry.unregister(&quest_id).await;
            }
        }
        if !paused {
            let mut queues = pending_queues.lock().await;
            let empty = match queues.get(&quest_id) {
                Some(queue) => queue.lock().await.is_empty(),
                None => true,
            };
            if empty {
                queues.remove(&quest_id);
            }
        }
    });

    Ok(Res::ok(()))
}

/// 无状态确认恢复（应用重启/智能体已回收后，用户确认历史回放的权限卡片）：
/// 从 short_term_memory 推导未决集合，独立执行/取消该工具调用并落库，
/// 再按未决重算重建续跑（仿 answer_ask_user 销毁-重建模型 + bubble_completion 未决重算）。
async fn confirm_tool_execution_stateless(
    app: &tauri::AppHandle,
    state: &AppState,
    req: ConfirmToolExecutionRequest,
) -> Result<Res<()>, AppError> {
    let quest_id = req.quest_id.clone().unwrap_or_default();
    tracing::info!(
        "[chat] confirm_tool_executions 走无状态恢复 tool_call_id={}, confirmed={}",
        req.tool_call_id,
        req.confirmed
    );

    // 1. 加载上下文 + 未决集合推导（末条 assistant Tools 消息 − 已有 tool 结果记录）
    let records = state
        .short_term_memory_mapper
        .select_by_conversation_id(&req.conversation_id)
        .await?;
    if records.is_empty() {
        return Err(AppError::Business("对话上下文丢失，无法恢复".into()));
    }
    let pending = resume::derive_pending_tool_calls(&records);
    let Some(pending_call) = pending.iter().find(|p| p.tool_call_id == req.tool_call_id) else {
        return Err(AppError::Business("该工具调用已处理或不存在".into()));
    };
    let tool_name = pending_call.tool_name.clone();
    let arguments: serde_json::Value =
        serde_json::from_str(&pending_call.arguments).unwrap_or_else(|_| serde_json::json!({}));
    let max_seq = records.iter().map(|r| r.sequence_no).max().unwrap_or(0);
    let reason = resolved_cancel_reason_str(req.cancel_reason.as_deref());

    // 拒绝 localRunCommand 时落一条 cancelled 脚本执行记录（与有状态路径一致）
    if !req.confirmed && tool_name == "localRunCommand" {
        insert_cancelled_script_record(&state.script_exec_record_mapper, &quest_id, &arguments, &reason).await;
    }

    // 拒绝 ops 内部确认工具时落一条 cancelled 运维审计（与有状态路径一致）
    if !req.confirmed {
        insert_cancelled_ops_audit(state, &tool_name, &arguments, &reason).await;
    }

    // 2. 持久化 + 推送 TOOL_PERMISSION_RESOLVED（与有状态路径一致）
    emit_tool_permission_resolved(
        app,
        &state.event_record_mapper,
        &req.conversation_id,
        "main",
        &req.tool_call_id,
        &tool_name,
        req.confirmed,
        if req.confirmed { "" } else { &reason },
        (max_seq + 1) as i64,
        Some(quest_id.clone()),
    )
    .await;

    // 3. 产出工具结果：确认则独立执行该调用，拒绝则写取消占位（保证上下文 tool_calls 配对完整）
    let mut run_data = state.extract_run_data();
    // 无状态恢复按会话取回运行实例（ops 绑定白名单 / 审计归属），与并发运行隔离
    if let Some(handlers) = state.ops_handlers.for_session(&quest_id) {
        run_data.ops_handlers = handlers;
    }
    let (result_text, success) = if req.confirmed {
        let chat_req = ChatRequest {
            content: String::new(),
            files: None,
            quest_id: quest_id.clone(),
            model: None,
            model_type: None,
        };
        // 仅需工具实例（execute_tool_action 注入 _conversationId，不依赖上下文），
        // 上下文由后续 resume 重建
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
        .map_err(AppError::Business)?;
        let Some(tool) = chat_agent.get_tool(&tool_name) else {
            return Err(AppError::Business(format!("工具 {} 不存在或未加载", tool_name)));
        };
        // 补充参数（如 localRunCommand 的风险评估字段），与引擎确认前派发行为一致
        let mut params = arguments.clone();
        if let Some(extra) = tool.enrich_start_args(&params).await {
            if let (Some(obj), Some(extra_obj)) = (params.as_object_mut(), extra.as_object()) {
                for (k, v) in extra_obj {
                    obj.insert(k.clone(), v.clone());
                }
            }
        }
        let result = crab_reactmodel::execute_tool_action(&tool, &req.conversation_id, params).await;
        (result.result.clone(), result.success)
    } else {
        (format!("用户取消执行该工具。取消原因：{}", reason), false)
    };

    // 4. 结果落库 + 推送 TOOL_CALL_END（前端权限卡片对应的工具条目据此填充结果）
    resume::persist_tool_result(
        Some(app),
        &run_data.short_term_memory_mapper,
        &run_data.event_record_mapper,
        &req.conversation_id,
        "main",
        None,
        max_seq + 1,
        &req.tool_call_id,
        &tool_name,
        &result_text,
        success,
        Some(quest_id.clone()),
        None,
    )
    .await;

    // 5. 未决重算：同批全部解决后重建续跑（后台执行，与有状态路径的 spawn resume 一致）
    let app_clone = app.clone();
    let conversation_id = req.conversation_id.clone();
    tokio::spawn(async move {
        if let Err(e) =
            resume::try_resume_if_pending_empty(&app_clone, &run_data, &conversation_id, &quest_id).await
        {
            tracing::warn!("[chat] confirm_tool_executions 无状态恢复失败: {}", e);
        }
    });

    Ok(Res::ok(()))
}

/// 取取消原因：值去除空白后非空则用原值，否则默认"用户取消执行"
pub(crate) fn resolved_cancel_reason_str(reason: Option<&str>) -> String {
    reason
        .map(|r| r.trim())
        .filter(|r| !r.is_empty())
        .unwrap_or("用户取消执行")
        .to_string()
}

/// 拒绝执行 localRunCommand 时落一条 cancelled 脚本执行记录（内容从 pending 调用的 arguments 提取）
pub(crate) async fn insert_cancelled_script_record(
    mapper: &Arc<dyn crab_storage::ScriptExecRecordMapper>,
    quest_id: &str,
    arguments: &serde_json::Value,
    cancel_reason: &str,
) {
    let po = crab_storage::ScriptExecRecordPo {
        id: uuid::Uuid::new_v4().to_string(),
        quest_id: quest_id.to_string(),
        script_content: arguments
            .get("commandContent")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        script_desc: arguments
            .get("scriptDesc")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        risk_level: String::new(),
        exec_status: "cancelled".to_string(),
        exec_permission: "ASK".to_string(),
        error_content: String::new(),
        cancel_reason: cancel_reason.to_string(),
        create_time: None,
    };
    if let Err(e) = mapper.insert(&po).await {
        tracing::warn!("[chat] 脚本执行取消记录写入失败: {}", e);
    }
}

/// 拒绝执行 ops 内部确认工具（AGENT_GATE_TOOLS）时落一条 cancelled 运维审计。
///
/// 审计连续性：原 handler 内确认流的取消审计随确认上移到引擎权限卡后，
/// 改由权限卡决策处补写；确认执行侧的 success/failed 审计仍由工具执行路径写入。
pub(crate) async fn insert_cancelled_ops_audit(
    state: &AppState,
    tool_name: &str,
    arguments: &serde_json::Value,
    cancel_reason: &str,
) {
    use crate::config::handler_context::ops_handlers::{
        truncate_chars, OpsAuditEntry, AGENT_GATE_TOOLS, AUDIT_CANCELLED, LOCAL_SERVER_ID,
        LOCAL_SERVER_NAME,
    };
    if !AGENT_GATE_TOOLS.contains(&tool_name) {
        return;
    }
    let deps = state.ops_handlers.deps.clone();
    // 命令摘要：工具名 + 关键参数（与执行路径审计的 tool_command 语义对齐）
    let key_param = arguments
        .get("command")
        .or_else(|| arguments.get("commandContent"))
        .or_else(|| arguments.get("path"))
        .or_else(|| arguments.get("filePath"))
        .or_else(|| arguments.get("dirPath"))
        .or_else(|| arguments.get("fileUuid"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let command = truncate_chars(format!("{} {}", tool_name, key_param).trim(), 500);
    let (server_id, server_name) = match arguments.get("serverId").and_then(|v| v.as_str()) {
        Some(sid) if !sid.is_empty() => {
            let name = deps
                .server_po(sid)
                .map(|po| po.name)
                .unwrap_or_else(|_| sid.to_string());
            (sid.to_string(), name)
        }
        _ => (LOCAL_SERVER_ID.to_string(), LOCAL_SERVER_NAME.to_string()),
    };
    deps.write_audit(OpsAuditEntry {
        session_id: None,
        server_id,
        server_name,
        operator: "agent".to_string(),
        intent: arguments
            .get("intent")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        explanation: arguments
            .get("riskLevelDesc")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        command,
        risk: arguments
            .get("riskLevel")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        status: AUDIT_CANCELLED.to_string(),
        output: Some(format!("用户取消执行，原因：{}", cancel_reason)),
        exit_code: None,
        duration_ms: 0,
        confirmed_by: None,
    });
}

/// 构造 TOOL_PERMISSION_RESOLVED 事件：持久化到 event_record（供历史回放）+ 实时推送前端
///
/// 仿 ASK_USER_ANSWERED 先例
#[allow(clippy::too_many_arguments)]
pub(crate) async fn emit_tool_permission_resolved(
    app: &tauri::AppHandle,
    event_mapper: &Arc<dyn crab_storage::EventRecordMapper>,
    conversation_id: &str,
    agent_type: &str,
    tool_call_id: &str,
    tool_name: &str,
    confirmed: bool,
    cancel_reason: &str,
    sequence_no: i64,
    quest_id: Option<String>,
) {
    let value = serde_json::json!({
        "conversationId": conversation_id,
        "agentId": agent_type,
        "toolCallId": tool_call_id,
        "toolName": tool_name,
        "confirmed": confirmed,
        "cancelReason": cancel_reason,
    });
    let event = crab_chatagent::protocol::AguiEvent::Custom {
        conversation_id: conversation_id.to_string(),
        agent_id: agent_type.to_string(),
        timestamp: chrono::Utc::now(),
        name: "TOOL_PERMISSION_RESOLVED".to_string(),
        value,
    };
    let event_po = crab_storage::EventRecordPo {
        id: uuid::Uuid::new_v4().to_string(),
        event_type: "CUSTOM".to_string(),
        agent_type: agent_type.to_string(),
        conversation_id: Some(conversation_id.to_string()),
        agent_phase: None,
        visibility: None,
        payload: serde_json::to_string(&event).ok(),
        sequence_no,
        quest_id,
        create_time: Some(chrono::Utc::now().to_rfc3339()),
    };
    if let Err(e) = event_mapper.insert(&event_po).await {
        tracing::warn!("[chat] 持久化 TOOL_PERMISSION_RESOLVED 事件失败: {}", e);
    }
    if let Err(e) = app.emit("agui-event", &event) {
        tracing::warn!("[chat] 推送 TOOL_PERMISSION_RESOLVED 事件失败: {}", e);
    }
}

/// 获取控制台输出（对应 `GET /api/chat/console/output`）
#[tauri::command(rename_all = "camelCase")]
pub async fn get_console_output(
    state: State<'_, AppState>,
    executor_id: String,
) -> Result<Res<ConsoleOutputVo>, AppError> {
    if executor_id.is_empty() {
        return Err(AppError::Validation("executorId不能为空".into()));
    }

    let vo = match state.shell_session_pool.get_output(&executor_id).await {
        Some((status, output)) => ConsoleOutputVo {
            status: status.status_str().into(),
            output,
            exit_code: status.exit_code(),
        },
        None => ConsoleOutputVo {
            status: "NOT_FOUND".into(),
            output: String::new(),
            exit_code: None,
        },
    };

    Ok(Res::ok(vo))
}

/// 查询是否正在应答（对应 `GET /api/chat/answering`）
#[tauri::command(rename_all = "camelCase")]
pub async fn get_answering_status(
    state: State<'_, AppState>,
    quest_id: String,
) -> Result<Res<bool>, AppError> {
    if quest_id.is_empty() {
        return Err(AppError::Validation("questId不能为空".into()));
    }
    let flags = state.chat_stop_flags.lock().await;
    let answering = flags.contains_key(&quest_id);
    Ok(Res::ok(answering))
}

/// 停止正在运行的命令（对应 `POST /api/chat/console/stop`）
#[tauri::command(rename_all = "camelCase")]
pub async fn stop_command(
    state: State<'_, AppState>,
    executor_id: String,
) -> Result<Res<StopCommandVo>, AppError> {
    if executor_id.is_empty() {
        return Err(AppError::Validation("executorId不能为空".into()));
    }

    let result = state
        .shell_session_pool
        .stop_command(&executor_id)
        .await
        .unwrap_or(false);

    Ok(Res::ok(StopCommandVo {
        success: result,
        message: if result { "已停止".into() } else { "未找到执行器或命令已结束".into() },
    }))
}
