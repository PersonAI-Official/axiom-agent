// ─── 任务执行 ──────────────────────────────────────────────

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use crab_chatagent::{AguiEvent, AguiEventHandler};
use crab_serverapi::relay;
use crab_serverapi::relay::{AskUserAnswerMessage, ChatSendMessage, QuestNewMessage};
use tokio::sync::{mpsc, Mutex};

use tauri::Emitter;

use crate::commands::agent_init::{self, AgentInitContext};
use crate::commands::chat::message_convert;
use crate::commands::chat::stream_chat::build_chat_agent_only;
use crate::commands::chat::ChatRequest;
use crate::config::AgentRunData;

use super::{ensure_quest_record, resolve_default_workspace, resolve_quest_workspace, QuestMeta, RelayInner};

/// 处理 quest.new：构建智能体并运行，AGUI 事件上行
pub(crate) async fn handle_quest_new(
    app: tauri::AppHandle,
    run_data: AgentRunData,
    inner: Arc<Mutex<RelayInner>>,
    tx: mpsc::Sender<String>,
    msg: QuestNewMessage,
) {
    let quest_id = msg.quest_id.clone();
    let agent_id = msg.agent_id.clone();
    let content = msg.content.clone();

    tracing::info!(
        "[relay] 收到任务 quest_id={}, agent_id={}, content_len={}",
        quest_id,
        agent_id,
        content.len()
    );

    // 并发检查 + stop_flag 占位
    let stop_flag = Arc::new(AtomicBool::new(false));
    {
        let mut flags = run_data.chat_stop_flags.lock().await;
        if flags.contains_key(&quest_id)
            || run_data
                .chat_agent_registry
                .is_running(&quest_id)
                .await
        {
            let _ = tx
                .send(relay::build_quest_done(
                    &quest_id,
                    "error",
                    Some("智能体正在运行中"),
                ))
                .await;
            return;
        }
        flags.insert(quest_id.clone(), stop_flag);
    }

    // 解析 workspace_id：传入 > 智能体首个工作空间
    let workspace_id = if let Some(ws) = &msg.workspace_id {
        if !ws.is_empty() {
            ws.clone()
        } else {
            resolve_default_workspace(&run_data, &agent_id).await
        }
    } else {
        resolve_default_workspace(&run_data, &agent_id).await
    };

    if workspace_id.is_empty() {
        let _ = tx
            .send(relay::build_quest_done(
                &quest_id,
                "error",
                Some("智能体没有关联的工作空间"),
            ))
            .await;
        run_data.chat_stop_flags.lock().await.remove(&quest_id);
        return;
    }

    // 确保 quest_info 记录存在（手机端发起的任务也要在本地留痕）
    ensure_quest_record(&run_data, &quest_id, &workspace_id, &content).await;

    let req = ChatRequest {
        agent_id: agent_id.clone(),
        content: content.clone(),
        files: None,
        workspace_id: workspace_id.clone(),
        quest_id: quest_id.clone(),
        workspace_path: None,
    };

    // 构建 AGUI 事件处理器：emit 到前端 + 上行为 chat.event
    let tx_for_events = tx.clone();
    let quest_id_for_events = quest_id.clone();
    let inner_for_events = inner.clone();
    let app_for_handler = app.clone();
    let agui_handler: AguiEventHandler = Arc::new(move |event: AguiEvent| {
        let _ = app_for_handler.emit("agui-event", &event);

        // 计算自增 seq
        let seq = {
            let mut guard = match inner_for_events.try_lock() {
                Ok(g) => g,
                Err(_) => {
                    tracing::warn!("[relay] 获取锁失败，跳过事件上行");
                    return;
                }
            };
            let meta = guard.quest_meta.entry(quest_id_for_events.clone()).or_insert(QuestMeta {
                agent_id: String::new(),
                conversation_id: String::new(),
                seq: 0,
            });
            meta.seq += 1;
            meta.seq
        };

        let event_json = match serde_json::to_value(&event) {
            Ok(v) => v,
            Err(_) => return,
        };
        let msg = relay::build_chat_event(&quest_id_for_events, seq, &event_json);
        let _ = tx_for_events.try_send(msg);

        // 终态事件 -> quest.done
        match &event {
            AguiEvent::RunFinished { .. } => {
                let done = relay::build_quest_done(&quest_id_for_events, "finished", None);
                let _ = tx_for_events.try_send(done);
            }
            AguiEvent::RunError { message, .. } => {
                let done = relay::build_quest_done(
                    &quest_id_for_events,
                    "error",
                    Some(message),
                );
                let _ = tx_for_events.try_send(done);
            }
            _ => {}
        }
    });

    // 构建智能体
    let (chat_agent, runtime, conversation_id) = match build_chat_agent_only(
        app.clone(),
        &run_data,
        &req,
        None,
        None,
        Some(agui_handler),
    )
    .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::error!("[relay] 构建智能体失败: {e}");
            let _ = tx
                .send(relay::build_quest_done(&quest_id, "error", Some(&e)))
                .await;
            run_data.chat_stop_flags.lock().await.remove(&quest_id);
            return;
        }
    };

    // 记录元数据
    {
        let mut guard = inner.lock().await;
        guard.quest_meta.insert(
            quest_id.clone(),
            QuestMeta {
                agent_id: agent_id.clone(),
                conversation_id: conversation_id.clone(),
                seq: 0,
            },
        );
    }

    // 首次启动初始化
    let embedding_model =
        crate::commands::agent_init::build_embedding_model(&run_data.system_config_mapper)
            .await;
    let init_ctx = AgentInitContext {
        agent_id: agent_id.clone(),
        system_config_mapper: run_data.system_config_mapper.clone(),
        app_metadata_mapper: run_data.app_metadata_mapper.clone(),
        kg_entities_mapper: run_data.kg_entities_mapper.clone(),
        kg_entity_content_mapper: run_data.kg_entity_content_mapper.clone(),
        kg_relations_mapper: run_data.kg_relations_mapper.clone(),
        skill_mapper: run_data.skill_mapper.clone(),
        skill_resource_mapper: run_data.skill_resource_mapper.clone(),
        data_dir: run_data.data_dir.clone(),
        resource_dir: run_data.resource_dir.clone(),
    };
    agent_init::initialize_agent(&init_ctx, embedding_model.as_ref()).await;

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
        "[relay] 开始运行智能体 agent_id={}, conversation_id={}",
        agent_id,
        conversation_id
    );

    // 运行 ReAct 循环
    let _result = runtime
        .run_agent(&chat_agent, &conversation_id, &content, vec![])
        .await;

    tracing::info!("[relay] 智能体运行完成 quest_id={}", quest_id);

    // 清理
    {
        let mut flags = run_data.chat_stop_flags.lock().await;
        flags.remove(&quest_id);
    }
    if let Some(a) = run_data.chat_agent_registry.get(&quest_id).await {
        if !a.is_awaiting_user_input() {
            run_data.chat_agent_registry.unregister(&quest_id).await;
            inner.lock().await.quest_meta.remove(&quest_id);
        }
    } else {
        run_data.chat_agent_registry.unregister(&quest_id).await;
        inner.lock().await.quest_meta.remove(&quest_id);
    }
}

/// 处理移动端 chat.send：新对话或续接已有 quest 发送消息
pub(crate) async fn handle_chat_send(
    app: tauri::AppHandle,
    run_data: AgentRunData,
    inner: Arc<Mutex<RelayInner>>,
    tx: mpsc::Sender<String>,
    msg: ChatSendMessage,
) {
    // quest_id 存在则续接，否则新建
    let is_new_quest;
    let quest_id = match msg.quest_id {
        Some(id) if !id.is_empty() => {
            is_new_quest = false;
            id
        }
        _ => {
            is_new_quest = true;
            uuid::Uuid::new_v4().to_string().replace('-', "")
        }
    };
    let agent_id = msg.agent_id.clone();
    let content = msg.content.clone();

    tracing::info!(
        "[relay] 收到 chat.send quest_id={}, agent_id={}, content_len={}",
        quest_id,
        agent_id,
        content.len()
    );

    // 立即回复 chat.send.result，使移动端创建/更新 quest 并显示用户消息
    let _ = tx
        .send(relay::build_chat_send_result(&msg.client_msg_id, &quest_id))
        .await;

    // 并发检查 + stop_flag 占位
    let stop_flag = Arc::new(AtomicBool::new(false));
    {
        let mut flags = run_data.chat_stop_flags.lock().await;
        if flags.contains_key(&quest_id)
            || run_data
                .chat_agent_registry
                .is_running(&quest_id)
                .await
        {
            let _ = tx
                .send(relay::build_quest_done(
                    &quest_id,
                    "error",
                    Some("智能体正在运行中"),
                ))
                .await;
            return;
        }
        flags.insert(quest_id.clone(), stop_flag);
    }

    // 解析 workspace_id：新对话从 agent 查询，续接从 quest_info 查询
    let workspace_id = if is_new_quest {
        if let Some(ws) = &msg.workspace_id {
            if !ws.is_empty() {
                ws.clone()
            } else {
                resolve_default_workspace(&run_data, &agent_id).await
            }
        } else {
            resolve_default_workspace(&run_data, &agent_id).await
        }
    } else if let Some(ws) = &msg.workspace_id {
        if !ws.is_empty() {
            ws.clone()
        } else {
            resolve_quest_workspace(&run_data, &quest_id).await
        }
    } else {
        resolve_quest_workspace(&run_data, &quest_id).await
    };

    if workspace_id.is_empty() {
        let _ = tx
            .send(relay::build_quest_done(
                &quest_id,
                "error",
                Some("无法找到任务关联的工作空间"),
            ))
            .await;
        run_data.chat_stop_flags.lock().await.remove(&quest_id);
        return;
    }

    // 新对话时确保 quest_info 记录存在
    if is_new_quest {
        ensure_quest_record(&run_data, &quest_id, &workspace_id, &content).await;
    }

    let req = ChatRequest {
        agent_id: agent_id.clone(),
        content: content.clone(),
        files: None,
        workspace_id: workspace_id.clone(),
        quest_id: quest_id.clone(),
        workspace_path: None,
    };

    // 构建 AGUI 事件处理器：emit 到前端 + 上行为 chat.event
    let tx_for_events = tx.clone();
    let quest_id_for_events = quest_id.clone();
    let inner_for_events = inner.clone();
    let app_for_handler = app.clone();
    let agui_handler: AguiEventHandler = Arc::new(move |event: AguiEvent| {
        let _ = app_for_handler.emit("agui-event", &event);

        let seq = {
            let mut guard = match inner_for_events.try_lock() {
                Ok(g) => g,
                Err(_) => {
                    tracing::warn!("[relay] 获取锁失败，跳过事件上行");
                    return;
                }
            };
            let meta = guard.quest_meta.entry(quest_id_for_events.clone()).or_insert(QuestMeta {
                agent_id: String::new(),
                conversation_id: String::new(),
                seq: 0,
            });
            meta.seq += 1;
            meta.seq
        };

        let event_json = match serde_json::to_value(&event) {
            Ok(v) => v,
            Err(_) => return,
        };
        let msg = relay::build_chat_event(&quest_id_for_events, seq, &event_json);
        let _ = tx_for_events.try_send(msg);

        match &event {
            AguiEvent::RunFinished { .. } => {
                let done = relay::build_quest_done(&quest_id_for_events, "finished", None);
                let _ = tx_for_events.try_send(done);
            }
            AguiEvent::RunError { message, .. } => {
                let done = relay::build_quest_done(
                    &quest_id_for_events,
                    "error",
                    Some(message),
                );
                let _ = tx_for_events.try_send(done);
            }
            _ => {}
        }
    });

    // 构建智能体
    let (chat_agent, runtime, conversation_id) = match build_chat_agent_only(
        app.clone(),
        &run_data,
        &req,
        None,
        None,
        Some(agui_handler),
    )
    .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::error!("[relay] chat.send 构建智能体失败: {e}");
            let _ = tx
                .send(relay::build_quest_done(&quest_id, "error", Some(&e)))
                .await;
            run_data.chat_stop_flags.lock().await.remove(&quest_id);
            return;
        }
    };

    // 记录元数据
    {
        let mut guard = inner.lock().await;
        guard.quest_meta.insert(
            quest_id.clone(),
            QuestMeta {
                agent_id: agent_id.clone(),
                conversation_id: conversation_id.clone(),
                seq: 0,
            },
        );
    }

    // 初始化
    let embedding_model =
        crate::commands::agent_init::build_embedding_model(&run_data.system_config_mapper)
            .await;
    let init_ctx = AgentInitContext {
        agent_id: agent_id.clone(),
        system_config_mapper: run_data.system_config_mapper.clone(),
        app_metadata_mapper: run_data.app_metadata_mapper.clone(),
        kg_entities_mapper: run_data.kg_entities_mapper.clone(),
        kg_entity_content_mapper: run_data.kg_entity_content_mapper.clone(),
        kg_relations_mapper: run_data.kg_relations_mapper.clone(),
        skill_mapper: run_data.skill_mapper.clone(),
        skill_resource_mapper: run_data.skill_resource_mapper.clone(),
        data_dir: run_data.data_dir.clone(),
        resource_dir: run_data.resource_dir.clone(),
    };
    agent_init::initialize_agent(&init_ctx, embedding_model.as_ref()).await;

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
        "[relay] chat.send 开始运行智能体 agent_id={}, conversation_id={}",
        agent_id,
        conversation_id
    );

    // 运行 ReAct 循环
    let _result = runtime
        .run_agent(&chat_agent, &conversation_id, &content, vec![])
        .await;

    tracing::info!("[relay] chat.send 智能体运行完成 quest_id={}", quest_id);

    // 清理
    {
        let mut flags = run_data.chat_stop_flags.lock().await;
        flags.remove(&quest_id);
    }
    if let Some(a) = run_data.chat_agent_registry.get(&quest_id).await {
        if !a.is_awaiting_user_input() {
            run_data.chat_agent_registry.unregister(&quest_id).await;
            inner.lock().await.quest_meta.remove(&quest_id);
        }
    } else {
        run_data.chat_agent_registry.unregister(&quest_id).await;
        inner.lock().await.quest_meta.remove(&quest_id);
    }
}

/// 处理 chat.askUser.answer：从 short_term_memory 重建上下文，追加用户答案，继续执行
pub(crate) async fn handle_ask_user_answer(
    app: tauri::AppHandle,
    run_data: AgentRunData,
    inner: Arc<Mutex<RelayInner>>,
    tx: mpsc::Sender<String>,
    msg: AskUserAnswerMessage,
) {
    let quest_id = msg.quest_id.clone();
    let agent_id = msg.agent_id.clone();

    // 从 quest_meta 获取 conversation_id
    let conversation_id = {
        let inner_guard = inner.lock().await;
        inner_guard.quest_meta.get(&quest_id).map(|m| m.conversation_id.clone())
    };
    let conversation_id = match conversation_id {
        Some(id) if !id.is_empty() => id,
        _ => {
            tracing::error!("[relay] askUser 未找到 quest 元数据 quest_id={}", quest_id);
            let _ = tx.send(relay::build_quest_done(
                &quest_id, "error", Some("任务上下文未找到"),
            )).await;
            return;
        }
    };

    tracing::info!(
        "[relay] askUser 回答 quest_id={}, agent_id={}, conversation_id={}, answers={}",
        quest_id, agent_id, conversation_id, msg.answers.len()
    );

    // 并发检查 + stop_flag 占位
    let stop_flag = Arc::new(AtomicBool::new(false));
    {
        let mut flags = run_data.chat_stop_flags.lock().await;
        if flags.contains_key(&quest_id) {
            let _ = tx.send(relay::build_quest_done(
                &quest_id, "error", Some("智能体正在运行中"),
            )).await;
            return;
        }
        if let Some(agent) = run_data.chat_agent_registry.get(&quest_id).await {
            if !agent.is_awaiting_user_input() {
                let _ = tx.send(relay::build_quest_done(
                    &quest_id, "error", Some("智能体正在运行中"),
                )).await;
                return;
            }
        }
        flags.insert(quest_id.clone(), stop_flag);
    }

    // 从 short_term_memory 加载对话上下文
    let records = match run_data
        .short_term_memory_mapper
        .select_by_conversation_id(&agent_id, &conversation_id)
        .await
    {
        Ok(r) => r,
        Err(e) => {
            tracing::error!("[relay] askUser 加载上下文失败: {e}");
            run_data.chat_stop_flags.lock().await.remove(&quest_id);
            let _ = tx.send(relay::build_quest_done(
                &quest_id, "error", Some("对话上下文加载失败"),
            )).await;
            return;
        }
    };
    if records.is_empty() {
        run_data.chat_stop_flags.lock().await.remove(&quest_id);
        let _ = tx.send(relay::build_quest_done(
            &quest_id, "error", Some("对话上下文丢失"),
        )).await;
        return;
    }

    let max_seq = records.iter().map(|r| r.sequence_no).max().unwrap_or(0);
    let mut messages = message_convert::convert_to_ai_messages(records);

    // 获取 workspace_id
    let workspace_id = msg.workspace_id.clone().unwrap_or_default();

    // 追加用户答案为 ToolResultMessage + 持久化
    let base_seq = max_seq + 1;
    for (idx, answer) in msg.answers.iter().enumerate() {
        let content_json = serde_json::json!({
            "toolCallId": answer.tool_call_id,
            "toolName": "askUser",
            "result": answer.answer,
        }).to_string();

        let po = crab_storage::ShortTermMemoryPo {
            id: uuid::Uuid::new_v4().to_string(),
            agent_id: agent_id.clone(),
            role: "tool".into(),
            content: Some(content_json),
            agent_type: "main".into(),
            conversation_id: Some(conversation_id.clone()),
            parent_conversation_id: None,
            input_token: 0,
            cached_input_token: 0,
            output_token: 0,
            sequence_no: base_seq + idx as i32,
            workspace_id: Some(workspace_id.clone()),
            quest_id: Some(quest_id.clone()),
            create_time: Some(chrono::Utc::now().to_rfc3339()),
        };
        if let Err(e) = run_data.short_term_memory_mapper.insert(&po).await {
            tracing::warn!("[relay] askUser 持久化答案失败: {e}");
        }

        // 持久化 ASK_USER_ANSWERED 事件
        let answered_event = crab_chatagent::AguiEvent::Custom {
            conversation_id: conversation_id.clone(),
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
            agent_id: agent_id.clone(),
            event_type: "CUSTOM".to_string(),
            agent_type: "main".into(),
            conversation_id: Some(conversation_id.clone()),
            agent_phase: None,
            visibility: None,
            payload: serde_json::to_string(&answered_event).ok(),
            sequence_no: (base_seq + idx as i32) as i64,
            workspace_id: Some(workspace_id.clone()),
            quest_id: Some(quest_id.clone()),
            create_time: Some(chrono::Utc::now().to_rfc3339()),
        };
        if let Err(e) = run_data.event_record_mapper.insert(&event_po).await {
            tracing::warn!("[relay] askUser 持久化已回答事件失败: {e}");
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

    // 重建 ChatContextManager
    let context_manager = crab_chatmodel::ChatContextManager::from_messages_with_conversation(
        messages,
        &conversation_id,
    );

    let req = ChatRequest {
        agent_id: agent_id.clone(),
        content: String::new(),
        files: None,
        workspace_id: workspace_id.clone(),
        quest_id: quest_id.clone(),
        workspace_path: None,
    };

    // 构建 AGUI 事件处理器
    let tx_for_events = tx.clone();
    let quest_id_for_events = quest_id.clone();
    let inner_for_events = inner.clone();
    let agui_handler: AguiEventHandler = Arc::new(move |event: AguiEvent| {
        let seq = {
            let mut guard = match inner_for_events.try_lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            let meta = guard.quest_meta.entry(quest_id_for_events.clone()).or_insert(QuestMeta {
                agent_id: String::new(),
                conversation_id: String::new(),
                seq: 0,
            });
            meta.seq += 1;
            meta.seq
        };

        let event_json = match serde_json::to_value(&event) {
            Ok(v) => v,
            Err(_) => return,
        };
        let msg = relay::build_chat_event(&quest_id_for_events, seq, &event_json);
        let _ = tx_for_events.try_send(msg);

        match &event {
            AguiEvent::RunFinished { .. } => {
                let done = relay::build_quest_done(&quest_id_for_events, "finished", None);
                let _ = tx_for_events.try_send(done);
            }
            AguiEvent::RunError { message, .. } => {
                let done = relay::build_quest_done(&quest_id_for_events, "error", Some(message));
                let _ = tx_for_events.try_send(done);
            }
            _ => {}
        }
    });

    // 构建智能体
    let (chat_agent, runtime, _cid) = match build_chat_agent_only(
        app,
        &run_data,
        &req,
        Some(context_manager),
        Some(&conversation_id),
        Some(agui_handler),
    ).await {
        Ok(v) => v,
        Err(e) => {
            tracing::error!("[relay] askUser 重建智能体失败: {e}");
            run_data.chat_stop_flags.lock().await.remove(&quest_id);
            let _ = tx.send(relay::build_quest_done(&quest_id, "error", Some(&e))).await;
            return;
        }
    };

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
        "[relay] askUser 恢复执行 agent_id={}, conversation_id={}",
        agent_id, conversation_id
    );

    // 运行 ReAct 循环
    let result = chat_agent.run_with_existing_context(&conversation_id).await;
    tracing::info!(
        "[relay] askUser 恢复完成 quest_id={}, result_len={}",
        quest_id, result.len()
    );

    // 清理
    {
        let mut flags = run_data.chat_stop_flags.lock().await;
        flags.remove(&quest_id);
    }
    if let Some(a) = run_data.chat_agent_registry.get(&quest_id).await {
        if !a.is_awaiting_user_input() {
            run_data.chat_agent_registry.unregister(&quest_id).await;
            inner.lock().await.quest_meta.remove(&quest_id);
        }
    } else {
        run_data.chat_agent_registry.unregister(&quest_id).await;
        inner.lock().await.quest_meta.remove(&quest_id);
    }
}