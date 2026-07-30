//! 对话相关 Tauri 命令
//!
//! 对应 Java: `ChatController` + `ConsoleOutputManager`
//! SSE 流式端点改为 Tauri Command + Event 模式

pub mod stream_chat;
pub mod message_convert;
pub mod resume;


use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tauri::{Emitter, State};

use crate::config::AppState;
use crate::error::{AppError, Res};

// ==================== Tauri Commands ====================

/// AGUI 协议流式对话（对应 `POST /api/chat/agui/stream` SSE）
///
/// 前端通过 `invoke('stream_chat_agui', { req })` 发起，
/// 通过 `listen('agui-event', ...)` 接收流式事件。
#[tauri::command(rename_all = "camelCase")]
pub async fn stream_chat_agui(
    app: tauri::AppHandle,
    window: tauri::Window,
    state: State<'_, AppState>,
    req: ChatRequest,
) -> Result<Res<()>, AppError> {
    stream_chat::handle_stream_chat(app, &state, req, window.label().to_string())
        .await
        .map(|_| Res::ok(()))
}

/// 对话请求（对应 Java `ChatRequest`）
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ChatRequest {
    pub agent_id: String,
    pub content: String,
    pub files: Option<Vec<AgentUploadFile>>,
    pub workspace_id: String,
    pub quest_id: String,
    pub workspace_path: Option<String>,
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
    pub agent_id: String,
    pub conversation_id: String,
    pub answers: Vec<AskUserAnswer>,
    pub workspace_id: Option<String>,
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
    pub agent_id: String,
    pub conversation_id: String,
    pub tool_call_id: String,
    pub confirmed: bool,
    pub workspace_id: Option<String>,
    pub quest_id: Option<String>,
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
    agent_id: String,
    before_time: Option<i64>,
    limit: Option<i32>,
) -> Result<Res<Vec<ChatRecordVo>>, AppError> {
    if agent_id.is_empty() {
        return Err(AppError::Validation("agentId不能为空".into()));
    }

    let limit = limit.unwrap_or(50) as i64;
    let records = state
        .raw_memory_mapper
        .select_by_agent_id(&agent_id, limit)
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
#[tauri::command(rename_all = "camelCase")]
pub async fn get_chat_history_event(
    state: State<'_, AppState>,
    agent_id: String,
    workspace_id: String,
    quest_id: String,
    page: Option<i32>,
) -> Result<Res<Vec<serde_json::Value>>, AppError> {
    if agent_id.is_empty() {
        return Err(AppError::Validation("agentId不能为空".into()));
    }
    if quest_id.is_empty() {
        return Err(AppError::Validation("questId不能为空".into()));
    }

    let page = page.unwrap_or(1);
    let page_size = 50i64;
    let offset = (page as i64 - 1) * page_size;

    let events = state
        .event_record_mapper
        .select_by_workspace(&agent_id, &workspace_id, &quest_id, page_size + offset)
        .await?;

    let vo_list: Vec<serde_json::Value> = events
        .into_iter()
        .skip(offset as usize)
        .rev()
        .filter_map(|e| {
            e.payload.and_then(|p| serde_json::from_str(&p).ok())
        })
        .collect();

    Ok(Res::ok(vo_list))
}

/// 清空短期记忆（对应 `GET /api/chat/clearShortMemory`）
#[tauri::command(rename_all = "camelCase")]
pub async fn clear_short_memory(
    state: State<'_, AppState>,
    agent_id: String,
    _workspace_id: String,
    _quest_id: String,
) -> Result<Res<bool>, AppError> {
    if agent_id.is_empty() {
        return Err(AppError::Validation("agentId不能为空".into()));
    }
    // 同一 agent 有任意 quest 在运行时禁止清空，避免清掉运行中 quest 依赖的短期记忆
    if state.chat_agent_registry.is_agent_running(&agent_id).await {
        return Err(AppError::Business("智能体正在运行中，请停止后再操作".into()));
    }
    state
        .short_term_memory_mapper
        .delete_by_agent_id(&agent_id)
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
    agent_id: String,
    conversation_id: String,
    quest_id: String,
) -> Result<Res<bool>, AppError> {
    if agent_id.is_empty() {
        return Err(AppError::Validation("agentId不能为空".into()));
    }
    if conversation_id.is_empty() {
        return Err(AppError::Validation("conversationId不能为空".into()));
    }
    if quest_id.is_empty() {
        return Err(AppError::Validation("questId不能为空".into()));
    }
    // 同一 agent 有任意 quest 在运行时禁止删除，避免清掉运行中 quest 依赖的记忆
    if state.chat_agent_registry.is_agent_running(&agent_id).await {
        return Err(AppError::Business("智能体正在运行中，请停止后再操作".into()));
    }

    let since = state
        .event_record_mapper
        .select_min_create_time_by_conversation(&agent_id, &conversation_id)
        .await?
        .ok_or_else(|| AppError::Business("消息不存在或已被删除".into()))?;

    // 删除前收集受影响范围，用于级联清理长期记忆与事件日志文件
    let raw_ids = state
        .raw_memory_mapper
        .select_ids_since(&agent_id, &quest_id, &since)
        .await?;
    let conversation_ids = state
        .event_record_mapper
        .select_distinct_conversation_ids_since(&agent_id, &quest_id, &since)
        .await?;

    state
        .event_record_mapper
        .delete_since(&agent_id, &quest_id, &since)
        .await?;
    state
        .raw_memory_mapper
        .delete_since(&agent_id, &quest_id, &since)
        .await?;
    state
        .short_term_memory_mapper
        .delete_since(&agent_id, &quest_id, &since)
        .await?;

    // 长期记忆：删除引用这些原始记录的 DialogueSummary 节点
    // （触发器级联清 FTS/vec/content），再清孤儿边
    let summary_ids = state
        .kg_entities_mapper
        .select_dialogue_summary_ids_by_raw_refs(&agent_id, &raw_ids)
        .await?;
    if !summary_ids.is_empty() {
        for id in &summary_ids {
            state.kg_entities_mapper.delete(&agent_id, id).await?;
        }
        state
            .kg_relations_mapper
            .delete_by_node_ids(&agent_id, &summary_ids)
            .await?;
    }

    // 尽力删除事件日志文件，失败不影响结果
    let chat_event_dir = state.data_dir.join("chatEvent").join(&quest_id);
    for cid in &conversation_ids {
        let path = chat_event_dir.join(format!("{}.log", cid));
        if let Err(e) = std::fs::remove_file(&path) {
            if e.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!("[chat] 删除事件日志文件失败: {}, path={}", e, path.display());
            }
        }
    }

    Ok(Res::ok(true))
}

/// 开启新会话（对应 `POST /api/chat/newSession`）
#[tauri::command(rename_all = "camelCase")]
pub async fn start_new_session(
    state: State<'_, AppState>,
    agent_id: String,
    _workspace_id: String,
    _quest_id: String,
) -> Result<Res<bool>, AppError> {
    if agent_id.is_empty() {
        return Err(AppError::Validation("agentId不能为空".into()));
    }
    // 同一 agent 有任意 quest 在运行时禁止清空，避免清掉运行中 quest 依赖的短期记忆
    if state.chat_agent_registry.is_agent_running(&agent_id).await {
        return Err(AppError::Business("智能体正在运行中，请停止后再操作".into()));
    }
    // 清空短期记忆即为新会话
    state
        .short_term_memory_mapper
        .delete_by_agent_id(&agent_id)
        .await?;
    Ok(Res::ok(true))
}

/// 停止 AI 应答（对应 `POST /api/chat/stopAnswering`）
#[tauri::command(rename_all = "camelCase")]
pub async fn stop_answering(
    state: State<'_, AppState>,
    agent_id: String,
    _conversation_id: String,
    quest_id: String,
) -> Result<Res<bool>, AppError> {
    if agent_id.is_empty() {
        return Err(AppError::Validation("agentId不能为空".into()));
    }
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
    // 停止全部子智能体执行与后置维护链
    crab_chatagent::stop_all_sub_agents();
    // 级联清理该 quest 下各级子智能体的 short_term_memory 行（§5.8 第 3 条）；
    // 确认等待中的级别对象本就不存在，仅删行，主会话行与 raw_memory/event_record 保留
    if !_conversation_id.is_empty() {
        let run_data = state.extract_run_data();
        if let Err(e) = resume::cascade_delete_sub_agent_memory(
            &run_data.short_term_memory_mapper,
            &agent_id,
            &_conversation_id,
        )
        .await
        {
            tracing::warn!("[chat] 停止后级联清理子智能体短期记忆失败: {}", e);
        }
    }
    Ok(Res::ok(true))
}

/// 回答 askUser 工具交互（对应 `POST /api/chat/answerAskUser` SSE）
///
/// 无状态恢复路径：从 `short_term_memory` 重建对话上下文，创建全新 ChatAgent
/// 继续执行 ReAct 循环。原 ChatAgent 已在 askUser 暂停后注销。
#[tauri::command(rename_all = "camelCase")]
pub async fn answer_ask_user(
    _app: tauri::AppHandle,
    state: State<'_, AppState>,
    req: AnswerAskUserRequest,
) -> Result<Res<()>, AppError> {
    // 1. 参数校验
    if req.agent_id.is_empty() {
        return Err(AppError::Validation("agentId不能为空".into()));
    }
    let quest_id = req.quest_id.clone().unwrap_or_default();
    if quest_id.is_empty() {
        return Err(AppError::Validation("questId不能为空".into()));
    }
    if req.answers.is_empty() {
        return Err(AppError::Validation("answers不能为空".into()));
    }

    tracing::info!(
        "[chat] answer_ask_user agent_id={}, conversation_id={}, answers={}",
        req.agent_id,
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

    // 4. 转换为 AiMessage 列表
    let mut messages = message_convert::convert_to_ai_messages(records);

    // 5. 追加用户答案为 ToolResultMessage（关联 askUser tool_call_id）
    //    同时持久化到 short_term_memory，确保多轮 askUser 重建时上下文完整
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
            agent_id: req.agent_id.clone(),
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
            workspace_id: req.workspace_id.clone(),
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
            agent_id: req.agent_id.clone(),
            event_type: "CUSTOM".to_string(),
            agent_type: "main".into(),
            conversation_id: Some(req.conversation_id.clone()),
            agent_phase: None,
            visibility: None,
            payload: serde_json::to_string(&answered_event).ok(),
            sequence_no: (base_seq + idx as i32) as i64,
            workspace_id: req.workspace_id.clone(),
            quest_id: req.quest_id.clone(),
            create_time: Some(chrono::Utc::now().to_rfc3339()),
        };
        if let Err(e) = state.event_record_mapper.insert(&event_po).await {
            tracing::warn!("[chat] answer_ask_user 持久化已回答事件失败: {}", e);
        }
        if let Err(e) = _app.emit("agui-event", &answered_event) {
            tracing::warn!("[chat] answer_ask_user 推送已回答事件失败: {}", e);
        }

        messages.push(crab_chatmodel::AiMessage::ToolResult(
            crab_chatmodel::entity::ToolResultMessage {
                role: "tool".into(),
                name: Some("askUser".into()),
                tool_call_id: answer.tool_call_id.clone(),
                content: answer.answer.clone(),
            },
        ));
    }

    // 6. 重建 ChatContextManager（保留原 conversation_id）
    let context_manager = crab_chatmodel::ChatContextManager::from_messages_with_conversation(
        messages,
        &req.conversation_id,
    );

    // 7. 提取运行依赖 + 构造 ChatRequest
    let run_data = state.extract_run_data();
    let chat_req = ChatRequest {
        agent_id: req.agent_id.clone(),
        content: String::new(),
        files: None,
        workspace_id: req.workspace_id.clone().unwrap_or_default(),
        quest_id: quest_id.clone(),
        workspace_path: None,
    };

    let agent_id = req.agent_id.clone();
    let conversation_id = req.conversation_id.clone();
    let app_clone = _app.clone();

    // 9. spawn 后台 task
    tokio::spawn(async move {
        let build_result = stream_chat::build_chat_agent_only(
            app_clone.clone(),
            &run_data,
            &chat_req,
            Some(context_manager),
            Some(&conversation_id),
            None,
            None,
        )
        .await;

        match build_result {
            Ok((chat_agent, _runtime, _cid)) => {
                // 注册到 ChatAgentRegistry
                run_data.chat_agent_registry.register(
                    quest_id.clone(),
                    crate::config::chat_agent_registry::ChatAgentHolder {
                        agent: chat_agent.clone(),
                        agent_id: agent_id.clone(),
                        conversation_id: conversation_id.clone(),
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
        // 注销智能体：若再次 askUser 暂停则保留（is_awaiting_user_input 返回 true）
        if let Some(agent) = run_data.chat_agent_registry.get(&quest_id).await {
            if !agent.is_awaiting_user_input() {
                run_data.chat_agent_registry.unregister(&quest_id).await;
            }
        } else {
            run_data.chat_agent_registry.unregister(&quest_id).await;
        }
    });

    Ok(Res::ok(()))
}

/// 确认/拒绝工具执行（对应 `POST /api/chat/confirmToolExecution` SSE）
#[tauri::command(rename_all = "camelCase")]
pub async fn confirm_tool_execution(
    _app: tauri::AppHandle,
    state: State<'_, AppState>,
    req: ConfirmToolExecutionRequest,
) -> Result<Res<()>, AppError> {
    if req.agent_id.is_empty() {
        return Err(AppError::Validation("agentId不能为空".into()));
    }
    let quest_id = req.quest_id.clone().unwrap_or_default();
    if quest_id.is_empty() {
        return Err(AppError::Validation("questId不能为空".into()));
    }

    tracing::info!(
        "[chat] confirm_tool_execution agent_id={}, tool_call_id={}, confirmed={}",
        req.agent_id,
        req.tool_call_id,
        req.confirmed
    );

    // 从注册表获取运行中的 ChatAgent
    let agent = match state.chat_agent_registry.get(&quest_id).await {
        Some(agent) => agent,
        None => {
            // 无状态分支：挂起会话（委派即挂起/无状态确认等待）的确认恢复。
            // 主智能体 ASK 内存版流程（registry 有活 agent）不受影响。
            tracing::info!(
                "[chat] confirm_tool_execution 走无状态恢复分支 agent_id={}, conversation_id={}",
                req.agent_id,
                req.conversation_id
            );
            resume::confirm_suspended_tool(&_app, &state, &req).await?;
            return Ok(Res::ok(()));
        }
    };

    // 解析待确认的工具权限调用
    let _resolve_result = agent
        .resolve_pending_permission_tool_call(&req.tool_call_id, req.confirmed)
        .await;

    // 在后台恢复 ReAct 循环
    let agent_id = req.agent_id.clone();
    let registry = state.chat_agent_registry.clone();
    tokio::spawn(async move {
        let result = agent.resume().await;
        tracing::info!("[chat] confirm_tool_execution 恢复完成 agent_id={}, result_len={}", agent_id, result.len());
        // 恢复完成后，若智能体不再等待用户输入则注销
        if let Some(a) = registry.get(&quest_id).await {
            if !a.is_awaiting_user_input() {
                registry.unregister(&quest_id).await;
            }
        }
    });

    Ok(Res::ok(()))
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
    agent_id: String,
    quest_id: String,
) -> Result<Res<bool>, AppError> {
    if agent_id.is_empty() {
        return Err(AppError::Validation("agentId不能为空".into()));
    }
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
