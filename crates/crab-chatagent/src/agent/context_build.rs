use std::sync::atomic::Ordering;
use std::sync::Arc;

use crab_chatmodel::{AgentUploadFile, ChatContextManager, QualityType};
use crab_chatmodel::openai::OpenChatAiChat;
use crab_chatmodel::server_remote::ServerRemoteChat;
use crab_reactmodel::{
    InternalEvent, InternalEventDispatcher, InternalEventListener, ReactModel,
};

use crate::handler::{
    EventRecordSaveDto, HandlerContext, OriChatRecordSaveDto, ShortChatRecordSaveDto,
};
use crate::protocol::{InternalToAguiEventAdaptor, ProtocolEventAdaptor};
use crate::system_prompt::{SystemPromptHandler, workspace_prompt_lines};
use crate::util::{quest_log_dir, ShortTermMemoryConfig, ShortTermMemoryOrganizer};

use super::model_adapter::ReactModelAdapter;
use super::ChatAgent;

impl ChatAgent {
    /// 构建 ReactModel
    pub(super) fn build_react_model(&self, conversation_id: &str) -> Result<Arc<dyn ReactModel>, String> {
        let config = &self.chat_ai_model_config;
        let vendor = config.vendor.as_deref().unwrap_or("openai");

        // 构建上下文管理器：优先使用注入的 initial_context_manager，否则从短期记忆表加载历史
        let mut context_manager = {
            let mut guard = self.initial_context_manager.lock();
            match guard.take() {
                Some(cm) => cm,
                None => Self::load_context_from_short_memory(
                    self.handler_context.as_ref(),
                    &self.agent_type,
                    conversation_id,
                ),
            }
        };

        // 配置并注入短期记忆压缩器（压缩预算 = 真实上下文窗口 × 触发占比；
        // 显式模型取请求编码，自动选型待响应上报实际模型后按网关路由结果解析）
        let requested_model_code = config
            .model_code
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty() && *m != crab_chatmodel::AUTO_MODEL_PLACEHOLDER)
            .map(|m| m.to_string());
        let compressor_config = ShortTermMemoryConfig {
            context_window_resolver: self.chat_agent_option.context_window_resolver.clone(),
            requested_model_code,
            min_recent_original_record_count: self.chat_agent_option.session_min_ori_window_size,
            keep_recent_session_count: self.chat_agent_option.session_short_size,
            ..ShortTermMemoryConfig::default()
        };
        context_manager.set_compressor(Box::new(ShortTermMemoryOrganizer::new(compressor_config)));
        context_manager.set_vision_enabled(config.multimodal.unwrap_or(false));

        let model: ReactModelAdapter = if vendor.eq_ignore_ascii_case("server_remote") {
            let remote_key = config.remote_server_api_key.as_ref()
                .ok_or("remote_server_api_key 不能为空")?;
            let client_id = config.client_id.as_ref()
                .ok_or("client_id 不能为空")?;
            let public_key = config.public_key.as_ref()
                .ok_or("public_key 不能为空")?;
            let model_url = config.model_url.as_ref()
                .ok_or("model_url 不能为空")?;
            let model_code = config.model_code.as_ref()
                .ok_or("model_code 不能为空")?;

            let mut model = ServerRemoteChat::new(
                None,
                model_url,
                model_code,
                &self.chat_agent_option.agent_id,
                remote_key,
                client_id,
                public_key,
                context_manager,
            )
            // 主智能体与内置子智能体（skill/本体/长期记忆/上下文检索）统一使用 high 档模型
            .with_quality(QualityType::High);
            if cfg!(debug_assertions) {
                model.base_mut().chat_log_dir = Some(quest_log_dir(&self.chat_agent_option.data_dir, "chatLog", &self.chat_agent_option.quest_id).to_string_lossy().into_owned());
            }
            ReactModelAdapter::from_server_remote(model)
        } else {
            let api_key = config.api_key.as_ref()
                .ok_or("api_key 不能为空")?;
            let model_url = config.model_url.as_ref()
                .ok_or("model_url 不能为空")?;
            let model_code = config.model_code.as_ref()
                .ok_or("model_code 不能为空")?;

            let mut model = OpenChatAiChat::new(
                None,
                model_url,
                model_code,
                api_key,
                &self.chat_agent_option.agent_id,
                context_manager,
            );
            if cfg!(debug_assertions) {
                model.base_mut().chat_log_dir = Some(quest_log_dir(&self.chat_agent_option.data_dir, "chatLog", &self.chat_agent_option.quest_id).to_string_lossy().into_owned());
            }
            ReactModelAdapter::from_openai(model)
        };

        Ok(Arc::new(model))
    }

    /// 构建事件分发器
    ///
    /// 注册两个监听器：
    /// 1. 内部事件监听器（记忆持久化：用户消息 / 工具结果 / AI回复 -> raw_memory + short_memory）
    /// 2. AGUI 事件监听器（转换 -> 转发前端 -> 保存到 event_record 表）
    pub(super) fn build_event_dispatcher(&self, _conversation_id: &str) -> Arc<InternalEventDispatcher> {
        let mut dispatcher = InternalEventDispatcher::new();

        // ── Listener 1: 内部事件 -> 记忆持久化 ──────────────────────
        let handler_ctx = self.handler_context.clone();
        let agent_type = self.agent_type.clone();
        let workspace_id_str = self.handler_context.workspace_id().to_string();
        let quest_id_str = self.handler_context.quest_id().to_string();
        // 主智能体与交互式子智能体写 short_term_memory；后台子智能体不写
        let (write_short_memory, parent_conversation_id) =
            super::resolve_short_memory_scope(&self.short_term_memory_mode, &agent_type);

        let internal_listener: InternalEventListener = Arc::new(move |event: &InternalEvent| {
            let memory_ori = handler_ctx.memory_ori_handler();
            let memory_short = handler_ctx.memory_short_handler();
            let shared_seq = handler_ctx.shared_sequence();

            match event {
                // 用户消息 -> raw_memory (role="user")
                // （RunStarted：新一轮提问；UserMessage：运行中追加发送插入上下文的消息）
                InternalEvent::RunStarted {
                    conversation_id,
                    input,
                    timestamp,
                    ..
                }
                | InternalEvent::UserMessage {
                    conversation_id,
                    input,
                    timestamp,
                    ..
                } => {
                    if input.question.is_empty() && input.upload_file_list.is_empty() {
                        return;
                    }
                    let seq = shared_seq.fetch_add(1, Ordering::SeqCst) + 1;
                    let upload_files: Vec<AgentUploadFile> = input.upload_file_list.clone();
                    let content = build_user_content_json(&input.question, &upload_files);

                    let ori_dto = OriChatRecordSaveDto {
                        role: "user".to_string(),
                        content: content.clone(),
                        agent_type: agent_type.clone(),
                        conversation_id: conversation_id.clone(),
                        upload_file_list: upload_files,
                        input_token: Some(0),
                        output_token: Some(0),
                        cached_input_token: Some(0),
                        create_time: *timestamp,
                        sequence_no: seq,
                        workspace_id: Some(workspace_id_str.clone()),
                        quest_id: Some(quest_id_str.clone()),
                    };
                    memory_ori.add(ori_dto);

                    if write_short_memory {
                        let short_dto = ShortChatRecordSaveDto {
                            role: "user".to_string(),
                            content,
                            agent_type: agent_type.clone(),
                            conversation_id: conversation_id.clone(),
                            parent_conversation_id: parent_conversation_id.clone(),
                            input_token: Some(0),
                            output_token: Some(0),
                            cached_input_token: Some(0),
                            upload_file_list: Vec::new(),
                            create_time: *timestamp,
                            sequence_no: seq,
                            workspace_id: Some(workspace_id_str.clone()),
                            quest_id: Some(quest_id_str.clone()),
                        };
                        memory_short.save_instance_memory(&[short_dto]);
                    }
                }

                // 工具结果 -> raw_memory (role="tool")，跳过 askUser 工具
                InternalEvent::ToolCompleted {
                    conversation_id,
                    tool_call_id,
                    tool_name,
                    result,
                    timestamp,
                    ..
                } => {
                    if tool_name == "askUser" {
                        return;
                    }
                    let seq = shared_seq.fetch_add(1, Ordering::SeqCst) + 1;
                    let content = build_tool_result_content_json(tool_call_id, tool_name, result);

                    let ori_dto = OriChatRecordSaveDto {
                        role: "tool".to_string(),
                        content: content.clone(),
                        agent_type: agent_type.clone(),
                        conversation_id: conversation_id.clone(),
                        upload_file_list: Vec::new(),
                        input_token: Some(0),
                        output_token: Some(0),
                        cached_input_token: Some(0),
                        create_time: *timestamp,
                        sequence_no: seq,
                        workspace_id: Some(workspace_id_str.clone()),
                        quest_id: Some(quest_id_str.clone()),
                    };
                    memory_ori.add(ori_dto);

                    if write_short_memory {
                        let short_dto = ShortChatRecordSaveDto {
                            role: "tool".to_string(),
                            content,
                            agent_type: agent_type.clone(),
                            conversation_id: conversation_id.clone(),
                            parent_conversation_id: parent_conversation_id.clone(),
                            input_token: Some(0),
                            output_token: Some(0),
                            cached_input_token: Some(0),
                            upload_file_list: Vec::new(),
                            create_time: *timestamp,
                            sequence_no: seq,
                            workspace_id: Some(workspace_id_str.clone()),
                            quest_id: Some(quest_id_str.clone()),
                        };
                        memory_short.save_instance_memory(&[short_dto]);
                    }
                }

                // AI 回复 -> raw_memory (role="assistant")，带 token 统计
                InternalEvent::ModelRunFinished {
                    conversation_id,
                    result,
                    timestamp,
                    ..
                } => {
                    let seq = shared_seq.fetch_add(1, Ordering::SeqCst) + 1;
                    let content = serde_json::to_string(result).unwrap_or_default();
                    let input_token = result.input_token();
                    let output_token = result.output_token();
                    let cached_input_token = result.cached_input_token();

                    let ori_dto = OriChatRecordSaveDto {
                        role: "assistant".to_string(),
                        content: content.clone(),
                        agent_type: agent_type.clone(),
                        conversation_id: conversation_id.clone(),
                        upload_file_list: Vec::new(),
                        input_token,
                        output_token,
                        cached_input_token,
                        create_time: *timestamp,
                        sequence_no: seq,
                        workspace_id: Some(workspace_id_str.clone()),
                        quest_id: Some(quest_id_str.clone()),
                    };
                    memory_ori.add(ori_dto);

                    if write_short_memory {
                        let short_dto = ShortChatRecordSaveDto {
                            role: "assistant".to_string(),
                            content,
                            agent_type: agent_type.clone(),
                            conversation_id: conversation_id.clone(),
                            parent_conversation_id: parent_conversation_id.clone(),
                            input_token,
                            output_token,
                            cached_input_token,
                            upload_file_list: Vec::new(),
                            create_time: *timestamp,
                            sequence_no: seq,
                            workspace_id: Some(workspace_id_str.clone()),
                            quest_id: Some(quest_id_str.clone()),
                        };
                        memory_short.save_instance_memory(&[short_dto]);
                    }
                }

                _ => {}
            }
        });
        dispatcher.add_listener(internal_listener);

        // ── Listener 2: AGUI 事件 -> 转发前端 + 保存到 event_record ──
        let adaptor = Arc::new(InternalToAguiEventAdaptor::new());
        adaptor.set_sub_agent_ref(self.sub_agent_ref.clone());
        let agui_handler = self.agui_event_handler.clone();
        let handler_ctx_for_event = self.handler_context.clone();
        let agent_type_for_event = self.agent_type.clone();
        let workspace_id_for_event = self.handler_context.workspace_id().to_string();
        let quest_id_for_event = self.handler_context.quest_id().to_string();

        let agui_listener: InternalEventListener = Arc::new(move |event: &InternalEvent| {
            let agui_events = adaptor.adapt(event);
            let memory_ori = handler_ctx_for_event.memory_ori_handler();
            let shared_seq = handler_ctx_for_event.shared_sequence();

            for agui_event in agui_events {
                // 转发前端
                agui_handler(agui_event.clone());

                // 保存到 event_record（过滤流式 chunk 事件）
                let event_type = agui_event.event_type();
                if event_type == "TEXT_MESSAGE_CHUNK"
                    || event_type == "REASONING_MESSAGE_CHUNK"
                    || event_type == "TOOL_CALL_CHUNK"
                {
                    continue;
                }

                let seq = shared_seq.fetch_add(1, Ordering::SeqCst) + 1;
                let payload = serde_json::to_string(&agui_event).unwrap_or_default();

                let dto = EventRecordSaveDto {
                    event_type: event_type.to_string(),
                    agent_type: agent_type_for_event.clone(),
                    conversation_id: agui_event.conversation_id().to_string(),
                    agent_phase: agui_event.phase().map(|p| p.code().to_string()),
                    visibility: agui_event.visibility().map(|v| v.code().to_string()),
                    payload,
                    create_time: agui_event.timestamp(),
                    sequence_no: seq,
                    workspace_id: Some(workspace_id_for_event.clone()),
                    quest_id: Some(quest_id_for_event.clone()),
                };

                memory_ori.add_event(dto);
            }
        });
        dispatcher.add_listener(agui_listener);

        Arc::new(dispatcher)
    }

    /// 构建系统提示词
    ///
    /// 三分流：
    /// 1. 设置了 `sub_agent_prompt_identity`（local/virtual 子智能体）→ `SystemPromptHandler`
    ///    子智能体模式全量组装：人设/灵魂段替换为子智能体自己的信息，
    ///    提示词按实际注册工具集与生效权限 map 裁剪；
    /// 2. 设置了 `system_prompt_override`（内置后台子智能体）→ 以覆盖内容为基础，
    ///    追加工作空间地址说明（覆盖提示词为静态文本，不含运行时工作空间信息）；
    /// 3. 否则 → 主智能体 `SystemPromptHandler` 多段组装。
    ///
    /// `question` 为当前用户消息，用于技能数量超限时检索相关技能注入提示词；
    /// 恢复会话等无新消息的场景传 None，退化为使用短期记忆中的历史用户消息。
    pub(super) fn build_system_prompt(&self, question: Option<&str>) -> String {
        // 加载短期记忆（供技能检索注入使用）；子智能体同样读主会话的短期记忆
        let short_term_memory = self.handler_context
            .memory_short_handler()
            .get_short_term_memory_list(Some("main"));

        if let Some(identity) = &self.sub_agent_prompt_identity {
            let handler = SystemPromptHandler::new(
                Some(self.handler_context.agent_config_handler_arc()),
                Some(self.handler_context.skill_handler_arc()),
                Some(self.handler_context.workspace().to_string()),
                Some(self.prompt_permission_map.clone().unwrap_or_default()),
            )
            .with_embedding_provider(self.embedding_provider.clone())
            .with_sub_agent_handler(Some(self.handler_context.sub_agent_handler_arc()))
            .with_sub_agent_identity(identity.clone())
            .with_available_tools(self.tool_map.keys().cloned().collect())
            .with_usage_level(self.chat_agent_option.usage_level)
            .with_sub_agent_delegation_enabled(self.tool_map.contains_key("callSubAgent"));
            return handler.build_system_prompt(&short_term_memory, question);
        }
        if let Some(prompt) = &self.system_prompt_override {
            let workspace = self.handler_context.workspace().trim();
            if workspace.is_empty() {
                return prompt.clone();
            }
            return format!(
                "{}\n\n## 工作环境\n\n{}",
                prompt,
                workspace_prompt_lines(workspace)
            );
        }

        let handler = SystemPromptHandler::new(
            Some(self.handler_context.agent_config_handler_arc()),
            Some(self.handler_context.skill_handler_arc()),
            Some(self.handler_context.workspace().to_string()),
            Some(self.handler_context.tool_permission_map().clone()),
        )
        .with_embedding_provider(self.embedding_provider.clone())
        .with_bound_servers_prompt(self.bound_servers_prompt.clone())
        .with_bound_datasources_prompt(self.bound_datasources_prompt.clone())
        .with_sub_agent_handler(Some(self.handler_context.sub_agent_handler_arc()))
        .with_usage_level(self.chat_agent_option.usage_level)
        // askUser 未注册（无人值守自动化流程）时提示词不添加相关描述
        .with_ask_user_enabled(self.tool_map.contains_key("askUser"))
        .with_sub_agent_delegation_enabled(self.tool_map.contains_key("callSubAgent"));

        handler.build_system_prompt(&short_term_memory, question)
    }

    /// 从短期记忆表加载历史记录，构建 `ChatContextManager`
    ///
    /// 把 `short_term_memory` 表中的历史记录转换为 `ContextRecord`，
    /// 保留各记录原有的 `conversation_id`，供 `compress_context` 区分当前会话与历史会话。
    fn load_context_from_short_memory(
        handler_context: &dyn HandlerContext,
        agent_type: &str,
        conversation_id: &str,
    ) -> ChatContextManager {
        let short_memory = handler_context
            .memory_short_handler()
            .get_short_term_memory_list(Some(agent_type));

        let mut context_records = Vec::new();
        for record in short_memory {
            let Some(msg) = ShortTermMemoryOrganizer::parse_short_memory_content_as_ai_message(
                &record.role,
                &record.content,
            ) else {
                continue;
            };
            let content = match serde_json::to_string(&msg) {
                Ok(c) => c,
                Err(e) => {
                    tracing::warn!("[load_context] AiMessage 序列化失败: {}", e);
                    continue;
                }
            };
            context_records.push(crab_chatmodel::context::ContextRecord {
                conversation_id: record.conversation_id.clone(),
                role: record.role.clone(),
                content,
                create_time: record.create_time,
            });
        }

        ChatContextManager::from_context_records(context_records, conversation_id)
    }
}

// ─── 记忆内容构建辅助函数 ──────────────────────────────────────

/// 构建用户消息内容 JSON
fn build_user_content_json(question: &str, upload_files: &[AgentUploadFile]) -> String {
    if upload_files.is_empty() {
        return question.to_string();
    }
    let files_json: Vec<serde_json::Value> = upload_files
        .iter()
        .map(|f| {
            serde_json::json!({
                "name": f.name,
                "url": f.url,
            })
        })
        .collect();
    serde_json::json!({
        "question": question,
        "uploadFileList": files_json,
    })
    .to_string()
}

/// 构建工具结果内容 JSON
fn build_tool_result_content_json(
    tool_call_id: &str,
    tool_name: &str,
    result: &str,
) -> String {
    serde_json::json!({
        "toolCallId": tool_call_id,
        "toolName": tool_name,
        "result": result,
    })
    .to_string()
}
