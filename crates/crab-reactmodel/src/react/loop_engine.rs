use std::collections::HashSet;

use tracing::{error, info, warn};

use crab_chatmodel::{AiAnswer, AgentUploadFile};

use crate::entity::{AiResultFunctionCall, QuestionStartExecutionRequest, ToolRunResultExecutionRequest};
use crate::protocol::InternalEvent;
use crate::tools::ToolPermissionType;

use serde_json::Value;

use super::{
    ASK_USER_TOOL_NAME, ReactFunctionCallText, ReactResult, ToolCallAction,
};

impl ReactFunctionCallText {
    /// 发送结构化 Agent 请求
    ///
    /// 对应 Java: `ReactFunctionCallText.sendStructuredAgent()`
    pub(super) async fn send_structured_agent(
        &self,
        question: &str,
        upload_file_list: Vec<AgentUploadFile>,
    ) -> ReactResult<AiResultFunctionCall> {
        let mut ai_result = AiResultFunctionCall::default();

        if self.is_stop_requested() {
            self.finalize_stopped_result(&mut ai_result);
            return Ok(ai_result);
        }

        // 派发 RunStarted 事件
        let question_request = QuestionStartExecutionRequest::new(question, upload_file_list.clone());
        let run_started_message_id = new_uuid();
        self.event_dispatcher.dispatch(&InternalEvent::run_started(
            &self.conversation_id,
            &run_started_message_id,
            question_request,
        ));

        match self.send_structured_agent_inner(question, upload_file_list, &mut ai_result).await {
            Ok(()) => {
                // 挂起退出：RUN_SUSPENDED 已在循环内派发，不再派发 RunFinished，
                // 等待下级完成/用户确认后无状态重建续跑
                if self.suspended.load(std::sync::atomic::Ordering::Relaxed) {
                    ai_result.suspended = true;
                    info!(
                        "ReAct 循环挂起退出，conversationId={}",
                        self.conversation_id
                    );
                    return Ok(ai_result);
                }
                // 派发 RunFinished 事件
                let finished_msg_id = new_uuid();
                self.event_dispatcher.dispatch(&InternalEvent::run_finished(
                    &self.conversation_id,
                    &finished_msg_id,
                    ai_result.clone(),
                ));
                Ok(ai_result)
            }
            Err(e) => {
                error!("ReAct 执行失败: {}", e);
                ai_result.content = format!("错误: {}", e);
                self.dispatch_run_error(&e);
                Err(e)
            }
        }
    }

    /// send_structured_agent 的内部实现
    async fn send_structured_agent_inner(
        &self,
        question: &str,
        upload_file_list: Vec<AgentUploadFile>,
        ai_result: &mut AiResultFunctionCall,
    ) -> ReactResult<()> {
        let cm = self.ai_model.context_manager().await;
        // 记录写入前的消息数，首次请求失败时回滚本轮写入，避免重试时消息重复入栈
        let rollback_len = cm.read().await.context_record_count();

        // 添加背景知识（空时跳过，避免产生空的 assistant 消息）
        let background_know = self.background_know.read().await.clone();
        if !background_know.trim().is_empty() {
            cm.write().await.add_assistant_message(&background_know, None);
        }

        // 添加用户消息 (空 question 且无上传文件时跳过)
        if !question.trim().is_empty() || !upload_file_list.is_empty() {
            cm.write().await.add_user_message_with_files(question, &upload_file_list);
        }

        // 首次请求前刷新动态系统提示词段（覆盖历史上下文中已获取的技能详情）
        self.refresh_dynamic_system_prompt().await;

        // 调用 AI 模型（可被停止请求取消）
        let ai_answer = match self.send_to_ai_stream_cancellable().await {
            Ok(answer) => answer,
            Err(e) => {
                // 停止导致的取消：保留上下文，走停止收尾，不派发 run_error
                if self.is_stop_requested() {
                    self.finalize_stopped_result(ai_result);
                    ai_result.body_json = Some(self.ai_model.get_request_body().await);
                    return Ok(());
                }
                cm.write().await.truncate_records(rollback_len);
                return Err(e);
            }
        };

        // 处理 ReAct 循环
        self.process_structured_loop(ai_answer, ai_result).await
    }

    /// 处理结构化 ReAct 循环
    ///
    /// 对应 Java: `ReactFunctionCallText.processStructuredLoop()`
    ///
    /// 每次迭代处理一条模型回答并计数；达到最大迭代次数时退出循环，
    /// 由循环后的超限分支写入提示文本，保证 RunFinished 不携带空回答。
    pub(super) async fn process_structured_loop(&self, initial_answer: AiAnswer, ai_result: &mut AiResultFunctionCall) -> ReactResult<()> {
        let mut current_think_count: usize = 0;
        let mut current_ai_answer = initial_answer;
        let mut latest_reasoning = None;
        let mut empty_answer_seen = false;
        // 本轮运行内按「同一工具连续失败」计数：参数变化、模型耗时都不清零，
        // 但中间出现其它工具调用（或该工具自身成功）即重新开始计数。
        let mut failure_detector = ToolFailureDetector::default();

        loop {
            if self.is_stop_requested()
                || self.awaiting_user_input.load(std::sync::atomic::Ordering::Relaxed)
                || self.suspended.load(std::sync::atomic::Ordering::Relaxed)
                || current_think_count >= self.max_time
            {
                break;
            }
            current_think_count += 1;

            let mut next_prompt: Option<String> = None;

            match &current_ai_answer {
                AiAnswer::Tools(tools_answer) => {
                    if tools_answer
                        .reasoning_content
                        .as_deref()
                        .map(|text| !text.trim().is_empty())
                        .unwrap_or(false)
                    {
                        latest_reasoning = tools_answer.reasoning_content.clone();
                    }
                    match self.parse_tool_calls(&tools_answer.tool_calls).await {
                        Ok(tool_call_actions) => {
                            // 用户可能在本轮模型生成工具调用期间发送 steer 消息。
                            // 在执行刚生成的工具前先消费新输入，避免旧计划先落地；
                            // 下一轮模型将基于追加消息重新判断是否仍需调用这些工具。
                            if self.drain_pending_user_messages().await {
                                failure_detector = ToolFailureDetector::default();
                                next_prompt = Some(
                                    "用户在工具执行前补充了新的指令。请优先处理最新消息，并重新判断后续操作。"
                                        .to_string(),
                                );
                            } else {
                                // 死循环检测：连续相同工具 + 相同参数 + 相邻间隔小于阈值，
                                // 判定 LLM 陷入死循环，主动停止并报错
                                let repeat_warning =
                                    self.check_loop_detection(&tool_call_actions).await?;

                                // 添加助手工具调用消息到上下文
                                let cm = self.ai_model.context_manager().await;
                                cm.write().await.add_assistant_tool_call_message(
                                    &tools_answer.content,
                                    self.build_assistant_tool_calls(&tool_call_actions),
                                    tools_answer.reasoning_content.as_deref(),
                                );

                                // 处理工具调用
                                let results = self.handle_tool_call_response(tool_call_actions).await;

                                // 停止、askUser 或挂起优先正常退出，取消结果不计作失败循环。
                                if self.is_stop_requested()
                                    || self.awaiting_user_input.load(std::sync::atomic::Ordering::Relaxed)
                                    || self.suspended.load(std::sync::atomic::Ordering::Relaxed)
                                {
                                    break;
                                }
                                let failure_warning =
                                    failure_detector.record(&results, &self.loop_detection)?;
                                // 成功调用 restart_tools 会重置重复链；该步的重复提醒随之作废
                                let restarted = self.note_loop_results(&results).await;
                                let mut warnings: Vec<String> = Vec::new();
                                if !restarted {
                                    if let Some(warning) = repeat_warning {
                                        warnings.push(warning);
                                    }
                                }
                                if let Some(warning) = failure_warning {
                                    warnings.push(warning);
                                }
                                if !warnings.is_empty() {
                                    let warning_text = warnings.join("\n");
                                    next_prompt = Some(match next_prompt.take() {
                                        Some(existing) => format!("{existing}\n{warning_text}"),
                                        None => warning_text,
                                    });
                                }
                            }
                        }
                        Err(e) => {
                            error!("工具执行失败: {}", e);
                            let error_id = new_uuid();
                            self.event_dispatcher.dispatch(&InternalEvent::run_error(
                                &self.conversation_id,
                                &error_id,
                                e.to_string(),
                                None,
                            ));
                            next_prompt = Some(format!("工具执行失败。错误原因: {}", e));
                        }
                    }
                }
                AiAnswer::Text(text_answer) => {
                    if text_answer
                        .reasoning_content
                        .as_deref()
                        .map(|text| !text.trim().is_empty())
                        .unwrap_or(false)
                    {
                        latest_reasoning = text_answer.reasoning_content.clone();
                    }
                    // 输出被长度上限截断（finish_reason=length）或空文本回答：
                    // 不作为最终回答结束，提示模型收敛思考后继续循环，
                    // 避免残缺/空回答被当作最终答复静默结束
                    let truncated = current_ai_answer.is_truncated();
                    let empty_content = text_answer.content.trim().is_empty();
                    if truncated || empty_content {
                        empty_answer_seen |= empty_content;
                        warn!(
                            "模型回答异常（truncated={}, empty={}, finish_reason={:?}），提示后继续循环, conversationId={}",
                            truncated,
                            empty_content,
                            text_answer.finish_reason,
                            self.conversation_id
                        );
                        // 截断时已流出的部分内容仍写入上下文；空回答跳过，避免产生空 assistant 消息
                        if !text_answer.content.is_empty() {
                            let cm = self.ai_model.context_manager().await;
                            cm.write().await.add_assistant_message(
                                &text_answer.content,
                                text_answer.reasoning_content.as_deref(),
                            );
                        }
                        next_prompt = Some(if truncated {
                            "你的上一次回答因达到输出长度上限被截断。请收敛思考长度，直接给出后续行动（调用工具）或完整且简短的最终答复。".to_string()
                        } else {
                            "你的上一次回答内容为空。请直接给出后续行动（调用工具）或最终答复。".to_string()
                        });
                    } else {
                        // 添加助手消息到上下文
                        let cm = self.ai_model.context_manager().await;
                        cm.write().await.add_assistant_message(
                            &text_answer.content,
                            text_answer.reasoning_content.as_deref(),
                        );

                        // 最终回答收尾前排空运行中追加的用户消息：
                        // 有新消息则不结束本次运行，落入下方公共路径请求下一轮回答
                        if !self.drain_pending_user_messages().await {
                            let ai_response = preprocess_ai_response(&text_answer.content);

                            // 处理最终回答
                            self.handle_structured_decision_response(text_answer, ai_result, &ai_response).await;
                            return Ok(());
                        }
                    }
                }
            }

            // 检查剩余执行次数：接近上限时把剩余次数提示带给模型
            //（工具结果路径同样送达，作为追加用户消息注入下一轮请求）
            let remaining = self.max_time.saturating_sub(current_think_count);
            if remaining == 0 {
                if empty_answer_seen {
                    // 空回答后的恢复提示必须至少请求模型一次，否则提示只进入上下文却不生效。
                    current_ai_answer = match self.request_next_ai_answer(next_prompt).await {
                        Ok(answer) => answer,
                        Err(e) => {
                            if self.is_stop_requested() {
                                break;
                            }
                            return Err(e);
                        }
                    };
                    continue;
                }
                break;
            }
            if remaining <= 5 {
                let hint = remaining_hint_text(remaining);
                next_prompt = Some(match next_prompt.take() {
                    Some(prompt) => format!("{}\n{}", prompt, hint),
                    None => hint,
                });
            }
            if self.is_stop_requested() {
                break;
            }

            // 循环中压缩上下文：防止长循环中工具结果无限累积撑爆上下文，
            // 压缩结果经 rebuild_chat_record_list 自动进入下一次 LLM 请求；
            // 消息条数低于门槛时跳过，避免短会话每轮 O(n) 压缩开销
            let cm = self.ai_model.context_manager().await;
            if cm.read().await.context_record_count() >= super::COMPRESS_MIN_RECORDS {
                cm.write().await.compress_context_in_loop();
            }

            // 请求下一轮 AI 回答
            current_ai_answer = match self.request_next_ai_answer(next_prompt).await {
                Ok(answer) => answer,
                Err(e) => {
                    // 停止导致的取消：走循环后停止收尾，不派发 run_error
                    if self.is_stop_requested() {
                        break;
                    }
                    return Err(e);
                }
            };
        }

        // 循环结束后的处理
        if self.is_stop_requested() {
            self.finalize_stopped_result(ai_result);
            ai_result.body_json = Some(self.ai_model.get_request_body().await);
            return Ok(());
        }

        if self.suspended.load(std::sync::atomic::Ordering::Relaxed) {
            ai_result.suspended = true;
            ai_result.body_json = Some(self.ai_model.get_request_body().await);
            info!(
                "ReAct 循环挂起退出（委派/无状态确认等待），conversationId={}",
                self.conversation_id
            );
            return Ok(());
        }

        if self.awaiting_user_input.load(std::sync::atomic::Ordering::Relaxed) {
            ai_result.awaiting_user_input = true;
            ai_result.body_json = Some(self.ai_model.get_request_body().await);
            info!(
                "askUser 已触发，ReactAgent 循环已暂停，conversationId={}",
                self.conversation_id
            );
            return Ok(());
        }

        if current_think_count >= self.max_time {
            ai_result.content = format!("已超过最大调用次数 {} 次，请重新提问", self.max_time);
            let body_json = self.ai_model.get_request_body().await;
            ai_result.body_json = Some(body_json.clone());
            error!("AI 请求内容: {}", body_json);
        } else if ai_result.content.trim().is_empty()
            && !ai_result.awaiting_user_input
            && !ai_result.suspended
        {
            // 空正文可能是模型连续只输出 reasoning，或空回答重试后循环自然结束。
            // 给用户一个可理解的结果，避免协议层把空内容替换成英文占位提示。
            ai_result.thought_content = latest_reasoning.or_else(|| ai_result.thought_content.clone());
            ai_result.content = ai_result
                .thought_content
                .as_deref()
                .map(str::trim)
                .filter(|thought| !thought.is_empty())
                .map(|thought| format!("模型未生成最终答复。最近一次思考过程：\n\n{}", thought))
                .unwrap_or_else(|| {
                    if empty_answer_seen {
                        "模型连续返回空答复，请检查模型配置后重试。".to_string()
                    } else {
                        "模型没有生成可显示的答复，请重试。".to_string()
                    }
                });
        }
        Ok(())
    }

    /// 请求下一轮 AI 回答
    ///
    /// 对应 Java: `ReactFunctionCallText.requestNextAiAnswer()`
    ///
    /// 失败时返回 Err（与首次请求一致的错误路径），由外层统一派发 run_error，
    /// 不再伪装成最终文本回答；追加提示（如剩余次数警告）在工具结果路径同样送达。
    pub(super) async fn request_next_ai_answer(
        &self,
        next_prompt: Option<String>,
    ) -> ReactResult<AiAnswer> {
        // 每轮迭代请求前刷新动态系统提示词段（如循环内新获取的技能详情）
        self.refresh_dynamic_system_prompt().await;

        // 运行中追加发送的用户消息：在请求模型前排空并插入当前会话上下文
        self.drain_pending_user_messages().await;

        if let Some(prompt) = next_prompt {
            let cm = self.ai_model.context_manager().await;
            cm.write().await.add_user_message_to_current(&prompt);
        }

        self.send_to_ai_stream_cancellable().await
    }

    /// 排空运行中追加发送的用户消息，逐条插入当前会话上下文并派发 UserMessage 事件
    /// （供记忆持久化与前端历史回放识别）；返回是否有消息被注入
    pub(super) async fn drain_pending_user_messages(&self) -> bool {
        let pending: Vec<crate::entity::PendingUserMessage> = {
            let mut queue = self.pending_user_messages.lock().await;
            queue.drain(..).collect()
        };
        if pending.is_empty() {
            return false;
        }
        info!(
            "运行中收到 {} 条新用户消息，插入上下文继续对话, conversationId={}",
            pending.len(),
            self.conversation_id
        );
        for msg in pending {
            {
                let cm = self.ai_model.context_manager().await;
                let mut guard = cm.write().await;
                if msg.files.is_empty() {
                    guard.add_user_message_to_current(&msg.content);
                } else {
                    guard.add_user_message_with_files_to_current(&msg.content, &msg.files);
                }
            }
            self.event_dispatcher.dispatch(&InternalEvent::user_message(
                &self.conversation_id,
                &new_uuid(),
                QuestionStartExecutionRequest::new(msg.content, msg.files),
            ));
        }
        // 新一轮人类输入开启新的重复/失败链
        self.loop_detector.lock().await.reset();
        true
    }

    /// 发送到 AI（流式），可被停止请求取消：停止令牌触发时立即放弃在途请求
    ///
    /// 上下文超长（context-length）类模型错误时，先做一轮循环内压缩再重试一次（D4），
    /// 仍失败才走原错误路径；其余错误不重试。
    async fn send_to_ai_stream_cancellable(&self) -> ReactResult<AiAnswer> {
        match self.send_to_ai_stream_once().await {
            Ok(answer) => {
                // 记录本次调用的真实 prompt_tokens 与实际上报模型，供循环内压缩按真实口径判断
                // （prompt_tokens 含系统提示词与工具定义开销；实际模型用于解析真实上下文窗口，
                // 自动选型时为网关路由结果）
                if answer.input_token().is_some() || answer.model().is_some() {
                    let cm = self.ai_model.context_manager().await;
                    let mut guard = cm.write().await;
                    if let Some(input_token) = answer.input_token() {
                        guard.set_last_call_input_token(input_token);
                    }
                    if let Some(model) = answer.model() {
                        guard.set_last_call_model(model);
                    }
                }
                Ok(answer)
            }
            Err(e) if is_context_length_error(&e) && !self.is_stop_requested() => {
                warn!(
                    "模型请求因上下文超长失败，执行循环内压缩后重试一次: conversationId={}, error={}",
                    self.conversation_id, e
                );
                let cm = self.ai_model.context_manager().await;
                cm.write().await.compress_context_in_loop();
                self.send_to_ai_stream_once().await
            }
            Err(e) => Err(e),
        }
    }

    /// 单次流式请求（停止令牌触发时立即放弃在途请求）
    async fn send_to_ai_stream_once(&self) -> ReactResult<AiAnswer> {
        let cancel_token = self.cancel_token();
        tokio::select! {
            _ = cancel_token.cancelled() => {
                Err(super::ReactModelError::Model(crab_chatmodel::ChatModelError::Model(
                    "已停止执行".to_string(),
                )))
            }
            result = self.ai_model.send_to_ai_stream(&self.conversation_id) => {
                result.map_err(super::ReactModelError::Model)
            }
        }
    }

    /// 处理最终回答
    ///
    /// 对应 Java: `ReactFunctionCallText.handleStructuredDecisionResponse()`
    async fn handle_structured_decision_response(
        &self,
        ai_answer: &crab_chatmodel::AiTextAnswer,
        ai_result: &mut AiResultFunctionCall,
        final_answer: &str,
    ) {
        ai_result.content = final_answer.to_string();
        ai_result.thought_content = ai_answer.reasoning_content.clone();
        ai_result.body_json = Some(self.ai_model.get_request_body().await);
        ai_result.input_token = ai_answer.input_token;
        ai_result.output_token = ai_answer.output_token;
        ai_result.cached_input_token = ai_answer.cached_input_token;
    }

    /// 死循环检测：连续相同工具 + 相同参数的重复调用
    ///
    /// 每轮迭代按批检查：本批调用签名（工具名 + 参数序列）与上一批完全相同
    /// 且相邻间隔小于阈值时累加连续计数，达到阈值判定 LLM 陷入死循环，
    /// 返回 `LoopDetected` 错误主动停止循环（由统一错误路径派发 run_error）；
    /// 签名变化或相邻间隔超过阈值时重新计数。
    async fn check_loop_detection(
        &self,
        actions: &[ToolCallAction],
    ) -> ReactResult<Option<String>> {
        let signature: Vec<(String, Value)> = actions
            .iter()
            .map(|a| (a.tool_name.clone(), a.tool_params.clone()))
            .collect();
        let now = std::time::Instant::now();
        self.loop_detector
            .lock()
            .await
            .record(signature, now, &self.loop_detection)
            .map_err(super::ReactModelError::LoopDetected)
    }

    /// 工具结果返回后更新重复链；返回是否命中 restart_tools 成功调用并重置。
    async fn note_loop_results(&self, results: &[ToolRunResultExecutionRequest]) -> bool {
        self.loop_detector
            .lock()
            .await
            .note_results(results, &self.loop_detection.restart_tools)
    }

    /// 处理工具调用响应
    ///
    /// 对应 Java: `ReactFunctionCallText.handleToolCallResponse()`
    ///
    /// 三组分组：Run（直接执行）/ Ask（权限确认）/ Delegate（callSubAgent 派生）。
    /// Ask 候选先补充参数（预评估注入 riskLevel 等）再经参数感知决策钩子判定
    /// （如风险等级门槛：低于门槛降级为 Run 直接执行）。
    /// 含 Delegate 的批次在派生后挂起退出；无状态挂起模式下 Ask 组同样挂起退出。
    async fn handle_tool_call_response(
        &self,
        tool_call_actions: Vec<ToolCallAction>,
    ) -> Vec<ToolRunResultExecutionRequest> {
        // 三组分组：Delegate（委派工具）、Ask（需用户确认）、Run（直接执行）
        let mut delegate_actions = Vec::new();
        let mut ask_actions = Vec::new();
        let mut run_actions = Vec::new();
        for action in tool_call_actions {
            if self.delegate_tool_names.contains(&action.tool_name) {
                delegate_actions.push(action);
                continue;
            }
            let is_ask = matches!(
                self.tool_permission_checker
                    .as_ref()
                    .and_then(|checker| checker.get_permission(&action.tool_name)),
                Some(ToolPermissionType::Ask)
            );
            if is_ask {
                // Ask 候选：先补充参数（如预评估注入的风险等级），
                // 再交参数感知决策钩子（可能按门槛降级为 Run）
                let params = self.enrich_action_params(&action).await;
                let mut enriched_action = action;
                enriched_action.tool_params = params.clone();
                let decision = self
                    .tool_permission_checker
                    .as_ref()
                    .and_then(|checker| checker.decide_with_params(&enriched_action.tool_name, &params));
                if matches!(decision, Some(ToolPermissionType::Ask)) {
                    ask_actions.push(enriched_action);
                } else {
                    run_actions.push(enriched_action);
                }
            } else {
                run_actions.push(action);
            }
        }

        // Delegate 派生前校验：校验失败的调用转 Run 组同步执行，
        // 由工具自身产出错误文本走正常结果落库路径，不因此触发挂起
        let mut spawn_actions = Vec::new();
        for action in delegate_actions {
            let valid = match &self.delegate_validator {
                Some(validator) => validator(&action).is_ok(),
                None => true,
            };
            if valid {
                spawn_actions.push(action);
            } else {
                run_actions.push(action);
            }
        }

        // 先执行 Run 组工具，结果立即写入上下文（askUser 工具特殊处理：不写上下文，只设标志）
        let results = self.execute_actions_async(run_actions).await;
        let cm = self.ai_model.context_manager().await;
        for result in &results {
            if result.tool_name == ASK_USER_TOOL_NAME {
                self.awaiting_user_input.store(true, std::sync::atomic::Ordering::Relaxed);
                continue;
            }
            cm.write()
                .await
                .add_tool_result_message(&result.id, result.result(), Some(&result.tool_name));
        }

        // 图片结果统一在所有工具结果消息之后写入图片上下文，
        // 避免多模态用户消息插入 tool 消息之间破坏 tool_calls 消息序列
        for result in &results {
            if result.tool_name == ASK_USER_TOOL_NAME || result.images().is_empty() {
                continue;
            }
            cm.write()
                .await
                .add_tool_result_images(&result.tool_name, result.images());
        }

        // 挂起判定：有待派生的 Delegate，或无状态挂起模式下的 Ask 批次
        let suspend =
            !spawn_actions.is_empty() || (self.stateless_suspend && !ask_actions.is_empty());

        let mut pending_tool_call_ids: Vec<String> = Vec::new();

        // Ask 组：挂起场景下只派发确认事件（重建时按末条 assistant 消息推导未决集合）；
        // 非挂起场景维持内存版暂存 + 等待确认流程。
        // ask_actions 在分组时已补充参数（预评估风险等级等），确认卡片直接展示
        if !ask_actions.is_empty() {
            if suspend {
                for action in &ask_actions {
                    self.event_dispatcher.dispatch(&InternalEvent::tool_permission_request(
                        &self.conversation_id,
                        Some(self.agent_id.clone()),
                        &action.tool_call_id,
                        &action.tool_name,
                        action.tool_params.clone(),
                        &action.raw_expression,
                    ));
                    pending_tool_call_ids.push(action.tool_call_id.clone());
                }
            } else {
                let mut pending = self.pending_permission_tool_calls.lock().await;
                for action in &ask_actions {
                    // 暂存 enrich 后的 action，确认后执行可直接读取补充字段
                    pending.insert(action.tool_call_id.clone(), action.clone());

                    // 派发权限确认请求事件
                    self.event_dispatcher.dispatch(&InternalEvent::tool_permission_request(
                        &self.conversation_id,
                        Some(self.agent_id.clone()),
                        &action.tool_call_id,
                        &action.tool_name,
                        action.tool_params.clone(),
                        &action.raw_expression,
                    ));
                }
                drop(pending);

                // 设置等待用户输入标志
                self.awaiting_user_input.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }

        // Delegate 组：每个委派调用派生独立 tokio 任务执行，
        // 结果不写本级上下文（由完成冒泡路径落库，本步骤任务完成后仅记日志）
        for action in &spawn_actions {
            pending_tool_call_ids.push(action.tool_call_id.clone());
            self.spawn_delegate_action(action);
        }

        if suspend {
            self.suspended.store(true, std::sync::atomic::Ordering::Relaxed);
            self.event_dispatcher.dispatch(&InternalEvent::run_suspended(
                &self.conversation_id,
                Some(self.agent_id.clone()),
                pending_tool_call_ids,
                new_uuid(),
            ));
        }
        results
    }
}

// ─── 辅助函数 ────────────────────────────────────────────────

/// 同一工具**连续**失败 5 次即停止本轮运行。
///
/// 「连续」按工具结果顺序判定：中途出现任何其它工具的调用（无论成功还是失败），
/// 或者该工具自身成功，都立即清零并从该处重新开始计数。因此「失败 → 换个工具试
/// → 再失败」这类换参数/换工具的正常试探不会被误判为死循环；只有模型在同一条
/// 工具上连续撞墙（含同一批次内连续多次失败）才停止。
#[derive(Default)]
struct ToolFailureDetector {
    /// 最近一次失败的工具名与它当前连续失败的次数
    last_failed: Option<(String, usize)>,
}

impl ToolFailureDetector {
    fn record(
        &mut self,
        results: &[ToolRunResultExecutionRequest],
        config: &super::LoopDetectionConfig,
    ) -> ReactResult<Option<String>> {
        if config.failure_stop_after == 0 && config.failure_warn_after == 0 {
            return Ok(None);
        }
        let mut warning: Option<String> = None;
        for result in results {
            // 任一次成功都中断连续链条（含该工具自身成功）
            if result.success() {
                self.last_failed = None;
                warning = None;
                continue;
            }
            let count = match self.last_failed.take() {
                // 与上一次失败是同一工具：连续计数 +1
                Some((name, count)) if name == result.tool_name => count + 1,
                // 换了工具（或首次失败）：重新开始计数
                _ => 1,
            };
            if config.failure_stop_after > 0 && count >= config.failure_stop_after {
                return Err(super::ReactModelError::LoopDetected(format!(
                    "工具 {} 已连续失败 {} 次（其间没有调用其它工具），即使更换参数也不再重试，已主动停止执行。请根据工具错误检查参数和前置条件。",
                    result.tool_name, count
                )));
            }
            if config.failure_warn_after > 0
                && count == config.failure_warn_after
                && warning.is_none()
            {
                let stop_hint = if config.failure_stop_after > 0 {
                    format!("，继续失败将在第 {} 次主动停止执行", config.failure_stop_after)
                } else {
                    String::new()
                };
                warning = Some(format!(
                    "检测到工具连续失败：工具 {} 已连续失败 {} 次（其间没有调用其它工具）{}。请根据工具错误检查参数与前置条件，或更换工具/方法，不要继续重试相同工具。",
                    result.tool_name, count, stop_hint
                ));
            }
            self.last_failed = Some((result.tool_name.clone(), count));
        }
        Ok(warning)
    }
}

/// 生成 UUID (无连字符)
pub(super) fn new_uuid() -> String {
    uuid::Uuid::new_v4().to_string().replace('-', "")
}

/// 判定是否为「上下文超长」类模型错误（D4）
///
/// chatmodel 层把厂商错误透传为 `ChatModelError::Model("HTTP {status}: {body}")`，
/// 无结构化字段，只能按状态码与错误消息特征匹配：
/// - HTTP 413（请求体过大）；
/// - 消息包含主流厂商（OpenAI 兼容/DeepSeek/通义/智谱等）上下文长度错误的特征词。
pub(super) fn is_context_length_error(err: &super::ReactModelError) -> bool {
    let super::ReactModelError::Model(model_err) = err else {
        return false;
    };
    let msg = model_err.to_string().to_lowercase();
    if msg.contains("http 413") {
        return true;
    }
    const CONTEXT_LENGTH_MARKERS: &[&str] = &[
        "context_length_exceeded",
        "context length",
        "maximum context",
        "context window",
        "too many tokens",
        "token limit",
        "prompt is too long",
        "too large",
        "reduce the length",
        "input length",
        "max_tokens",
        "上下文",
        "输入长度",
    ];
    CONTEXT_LENGTH_MARKERS.iter().any(|m| msg.contains(m))
}

/// 保留工具调用 ID (防止重复)
///
/// 对应 Java: `ReactFunctionCallText.preserveToolCallId()`
pub(super) fn preserve_tool_call_id(raw_id: &str, index: usize, used: &mut HashSet<String>) -> String {
    let mut candidate = raw_id.trim().to_string();
    if candidate.is_empty() {
        candidate = format!("call_{}", new_uuid());
    }

    let base_id = candidate.clone();
    let mut duplicate_index = index;
    while used.contains(&candidate) {
        candidate = format!("{}_{}", base_id, duplicate_index);
        duplicate_index += 1;
    }
    used.insert(candidate.clone());
    candidate
}

/// 压缩空白字符
///
/// 对应 Java: `prompt.replaceAll("\\n\\s+\\n", "\n\n").replaceAll("\\s+", " ")`
pub(super) fn compress_whitespace(input: &str) -> String {
    // 先折叠连续空行中的空白
    let mut result = String::with_capacity(input.len());
    let mut prev_was_newline = false;

    for ch in input.chars() {
        if ch == '\n' {
            if prev_was_newline {
                // 连续换行，跳过中间的空白
                result.push('\n');
            } else {
                result.push('\n');
                prev_was_newline = true;
            }
        } else if ch.is_whitespace() && ch != ' ' {
            // 其他空白字符替换为空格
            result.push(' ');
            prev_was_newline = false;
        } else if ch == ' ' && prev_was_newline {
            // 跳过换行后的空格
            continue;
        } else {
            result.push(ch);
            prev_was_newline = false;
        }
    }

    // 将连续空格压缩为单个空格
    let mut compressed = String::with_capacity(result.len());
    let mut last_space = false;
    for ch in result.chars() {
        if ch == ' ' {
            if !last_space {
                compressed.push(' ');
            }
            last_space = true;
        } else {
            compressed.push(ch);
            last_space = false;
        }
    }

    compressed
}

/// 预处理 AI 回答
///
/// 对应 Java: `ReactFunctionCallText.preprocessAiResponse()`
fn preprocess_ai_response(ai_response: &str) -> String {
    if ai_response.trim().is_empty() {
        return String::new();
    }

    let normalized = ai_response.replace("\r\n", "\n").replace('\r', "\n");
    let normalized = normalized.trim();

    // 剥离确属多余的外层代码块包裹（整个回答被一对裸围栏完整包住的情况）
    let normalized = unwrap_outer_code_fence(normalized);

    // 修复 markdown 标题缺少空格（代码块内不改写）
    let normalized = fix_markdown_headings(&normalized);

    // 修复 markdown 表格格式（代码块内不改写）
    let normalized = fix_markdown_tables(&normalized);

    normalized.trim().to_string()
}

/// 剥离外层代码块包裹：仅当整个回答被一对裸围栏（``` 或 ~~~，无语言标记）
/// 完整包裹（开围栏为首行、闭围栏为末行、中间无其他围栏行）时剥除外层；
/// 其余情况（带语言标记、非整体包裹、围栏不配对）原样保留
fn unwrap_outer_code_fence(input: &str) -> String {
    let trimmed = input.trim();
    let fence = if trimmed.starts_with("```") {
        "```"
    } else if trimmed.starts_with("~~~") {
        "~~~"
    } else {
        return input.to_string();
    };

    // 开围栏行必须是裸围栏（无语言标记等信息串）
    let Some(open_end) = trimmed.find('\n') else {
        return input.to_string();
    };
    if trimmed[..open_end].trim() != fence {
        return input.to_string();
    }

    let body = &trimmed[open_end + 1..];
    // 闭围栏必须独占末行，且中间无其他同种围栏行
    let body_trimmed = body.trim_end();
    if !body_trimmed.ends_with(fence) {
        return input.to_string();
    }
    let inner = &body_trimmed[..body_trimmed.len() - fence.len()];
    if !inner.ends_with('\n') {
        return input.to_string();
    }
    if inner.lines().any(|line| line.trim_start().starts_with(fence)) {
        return input.to_string();
    }

    inner.to_string()
}

/// 修复 markdown 标题缺少空格 (#标题 -> # 标题)，代码块（```/~~~ 围栏）内不改写
fn fix_markdown_headings(input: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let mut fence_marker: Option<&str> = None;
    for line in input.lines() {
        let trimmed_line = line.trim_start();
        match fence_marker {
            Some(marker) => {
                if trimmed_line.starts_with(marker) {
                    fence_marker = None;
                }
                result.push_str(line);
                result.push('\n');
                continue;
            }
            None => {
                if trimmed_line.starts_with("```") {
                    fence_marker = Some("```");
                    result.push_str(line);
                    result.push('\n');
                    continue;
                }
                if trimmed_line.starts_with("~~~") {
                    fence_marker = Some("~~~");
                    result.push_str(line);
                    result.push('\n');
                    continue;
                }
            }
        }
        let trimmed = line.trim_start_matches(' ');
        if trimmed.starts_with('#') {
            let hashes: String = trimmed.chars().take_while(|&c| c == '#').collect();
            let rest = &trimmed[hashes.len()..];
            if !rest.is_empty() && !rest.starts_with(' ') && !rest.starts_with('#') {
                result.push_str(&hashes);
                result.push(' ');
                result.push_str(rest);
                result.push('\n');
                continue;
            }
        }
        result.push_str(line);
        result.push('\n');
    }
    // 去除末尾多余换行
    if result.ends_with('\n') {
        result.pop();
    }
    result
}

/// 修复 markdown 表格格式，代码块（```/~~~ 围栏）内不改写：
/// 表头缺分隔行时自动补上；分隔行列数与表头不一致时按表头列数重建（保留对齐标记）；
/// 表体行单元格不足时补空单元格；统一补齐行首尾 `|`；表格与前后正文之间留空行
fn fix_markdown_tables(input: &str) -> String {
    let lines: Vec<&str> = input.lines().collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut fence_marker: Option<&str> = None;
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim_start();
        if let Some(marker) = fence_marker {
            if trimmed.starts_with(marker) {
                fence_marker = None;
            }
            out.push(line.to_string());
            i += 1;
            continue;
        }
        if trimmed.starts_with("```") {
            fence_marker = Some("```");
            out.push(line.to_string());
            i += 1;
            continue;
        }
        if trimmed.starts_with("~~~") {
            fence_marker = Some("~~~");
            out.push(line.to_string());
            i += 1;
            continue;
        }

        if is_table_line(line) {
            let mut j = i;
            // 已识别出表格后，续行放宽为含至少 1 个未转义 `|`（兼容缺外侧管道的表体行）
            while j < lines.len() && is_table_continuation_line(lines[j]) {
                j += 1;
            }
            let run = &lines[i..j];
            if run.len() >= 2 {
                // 表格与前后正文之间留空行，避免被渲染器并入段落
                if out.last().is_some_and(|prev| !prev.trim().is_empty()) {
                    out.push(String::new());
                }
                out.extend(fix_table_run(run));
                if j < lines.len() && !lines[j].trim().is_empty() {
                    out.push(String::new());
                }
            } else {
                out.push(line.to_string());
            }
            i = j;
            continue;
        }

        out.push(line.to_string());
        i += 1;
    }
    out.join("\n")
}

/// 判断是否为表格候选行：以 `|` 开头，或含至少 2 个未转义 `|`
fn is_table_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.starts_with('|') {
        return true;
    }
    count_unescaped_pipes(trimmed) >= 2
}

/// 判断是否为表格续行（已识别表格后的放宽条件）：含至少 1 个未转义 `|`
fn is_table_continuation_line(line: &str) -> bool {
    let trimmed = line.trim();
    !trimmed.is_empty() && count_unescaped_pipes(trimmed) >= 1
}

fn count_unescaped_pipes(line: &str) -> usize {
    let mut count = 0;
    let mut prev_escape = false;
    for ch in line.chars() {
        if ch == '|' && !prev_escape {
            count += 1;
        }
        prev_escape = ch == '\\' && !prev_escape;
    }
    count
}

/// 按未转义 `|` 切分表格行，去掉首尾外侧管道产生的空单元格
fn split_table_row(line: &str) -> Vec<String> {
    let mut cells = Vec::new();
    let mut current = String::new();
    let mut chars = line.trim().chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' && chars.peek() == Some(&'|') {
            current.push(ch);
            current.push(chars.next().unwrap());
            continue;
        }
        if ch == '|' {
            cells.push(current.trim().to_string());
            current.clear();
        } else {
            current.push(ch);
        }
    }
    cells.push(current.trim().to_string());
    if cells.first().is_some_and(|c| c.is_empty()) {
        cells.remove(0);
    }
    if cells.last().is_some_and(|c| c.is_empty()) {
        cells.pop();
    }
    cells
}

/// 判断是否为分隔行：每个单元格形如 `:---`、`---:`、`:--:` 或 `---`
fn is_separator_row(cells: &[String]) -> bool {
    !cells.is_empty()
        && cells.iter().all(|cell| {
            let core = cell.strip_prefix(':').unwrap_or(cell);
            let core = core.strip_suffix(':').unwrap_or(core);
            !core.is_empty() && core.chars().all(|c| c == '-')
        })
}

/// 按表头列数重建分隔行，保留原有列的对齐标记
fn rebuild_separator(sep: &[String], column_count: usize) -> Vec<String> {
    (0..column_count)
        .map(|i| {
            let cell = sep.get(i).map(|s| s.as_str()).unwrap_or("");
            match (cell.starts_with(':'), cell.ends_with(':')) {
                (true, true) => ":--:".to_string(),
                (true, false) => ":--".to_string(),
                (false, true) => "--:".to_string(),
                (false, false) => "---".to_string(),
            }
        })
        .collect()
}

fn format_table_row(cells: &[String]) -> String {
    format!("| {} |", cells.join(" | "))
}

/// 修复一段连续表格行：补/重建分隔行、表体行补齐单元格、统一外侧管道
fn fix_table_run(run: &[&str]) -> Vec<String> {
    let rows: Vec<Vec<String>> = run.iter().map(|line| split_table_row(line)).collect();
    let column_count = rows[0].len();
    if column_count == 0 {
        return run.iter().map(|line| line.to_string()).collect();
    }

    let has_separator = rows.len() > 1 && is_separator_row(&rows[1]);
    let mut out = Vec::with_capacity(run.len() + 1);
    out.push(format_table_row(&rows[0]));
    let separator = if has_separator {
        rebuild_separator(&rows[1], column_count)
    } else {
        rebuild_separator(&[], column_count)
    };
    out.push(format_table_row(&separator));

    let body_start = if has_separator { 2 } else { 1 };
    for row in &rows[body_start..] {
        let mut cells = row.clone();
        while cells.len() < column_count {
            cells.push(String::new());
        }
        out.push(format_table_row(&cells));
    }
    out
}

/// 剩余执行次数提示文本
///
/// 对应 Java: `ReactFunctionCallText.appendRemainingExecutionsHint()`
fn remaining_hint_text(remaining: usize) -> String {
    format!(
        "注意：行动次数还剩 {} 次，超过后将停止当前思维链执行。未完成的任务请立即记录到备忘录，后续可通过定时任务继续执行。",
        remaining
    )
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet, VecDeque};
    use std::sync::Arc;

    use crab_chatmodel::{
        ChatContextManager, ChatModelError, EventDispatcher as ChatModelEventDispatcher,
        FunctionTool, FunctionToolParam, FunctionToolResult,
    };
    use serde_json::{json, Value};
    use tokio::sync::{Mutex, RwLock};

    use crate::event::InternalEventDispatcher;
    use crate::react::{DelegateValidator, ReactFunctionCallTextBuilder, ReactModel};
    use crate::tools::{ToolCallAction, ToolCategory, ToolDefinition, ToolPermissionChecker};

    // ─── Mock ReactModel ─────────────────────────────────────

    struct MockReactModel {
        context_manager: Arc<RwLock<ChatContextManager>>,
        tmp_tools: Mutex<Vec<Arc<dyn FunctionTool>>>,
        merge_lock: Arc<Mutex<()>>,
        systems: Arc<Mutex<Vec<String>>>,
        script: Mutex<VecDeque<Result<AiAnswer, ChatModelError>>>,
    }

    impl MockReactModel {
        fn new() -> Self {
            Self {
                context_manager: Arc::new(RwLock::new(ChatContextManager::new())),
                tmp_tools: Mutex::new(Vec::new()),
                merge_lock: Arc::new(Mutex::new(())),
                systems: Arc::new(Mutex::new(Vec::new())),
                script: Mutex::new(VecDeque::new()),
            }
        }

        fn with_script(answers: Vec<Result<AiAnswer, ChatModelError>>) -> Self {
            let model = Self::new();
            if let Ok(mut script) = model.script.try_lock() {
                script.extend(answers);
            }
            model
        }
    }

    #[async_trait::async_trait]
    impl ReactModel for MockReactModel {
        async fn set_system(&self, system: String) {
            self.systems.lock().await.push(system);
        }
        async fn set_event_dispatcher(&self, _dispatcher: ChatModelEventDispatcher) {}
        async fn set_enable_function_call(&self, _enable: bool) {}
        async fn set_enable_thinking(&self, _enable: bool) {}
        async fn set_enable_json_return(&self, _enable: bool) {}
        async fn set_function_tools(&self, _tools: Vec<Arc<dyn FunctionTool>>) {}
        async fn get_tmp_function_tools(&self) -> Vec<Arc<dyn FunctionTool>> {
            self.tmp_tools.lock().await.clone()
        }
        async fn set_tmp_function_tools(&self, tools: Vec<Arc<dyn FunctionTool>>) {
            *self.tmp_tools.lock().await = tools;
        }
        async fn tmp_tools_merge_lock(&self) -> Arc<Mutex<()>> {
            self.merge_lock.clone()
        }
        async fn context_manager(&self) -> Arc<RwLock<ChatContextManager>> {
            self.context_manager.clone()
        }
        async fn send_to_ai_stream(
            &self,
            _conversation_id: &str,
        ) -> Result<AiAnswer, ChatModelError> {
            if let Some(step) = self.script.lock().await.pop_front() {
                return step;
            }
            Ok(AiAnswer::Text(crab_chatmodel::AiTextAnswer {
                content: "done".to_string(),
                reasoning_content: None,
                input_token: None,
                output_token: None,
                cached_input_token: None,
                finish_reason: None,
                model: None,

            }))
        }
        async fn get_request_body(&self) -> String {
            String::new()
        }
    }

    // ─── Mock 工具与权限检查器 ────────────────────────────────

    struct RecordingTool {
        tool_name: String,
        result: String,
        executed: Arc<std::sync::Mutex<Vec<String>>>,
    }

    #[async_trait::async_trait]
    impl FunctionTool for RecordingTool {
        fn name(&self) -> &str {
            &self.tool_name
        }
        fn description(&self) -> &str {
            "mock tool"
        }
        fn parameters(&self) -> Vec<FunctionToolParam> {
            vec![]
        }
        async fn execute(&self, _arguments: Value) -> FunctionToolResult {
            self.executed.lock().unwrap().push(self.tool_name.clone());
            FunctionToolResult::success(self.result.clone(), "mock")
        }
    }

    struct MapChecker {
        map: HashMap<String, ToolPermissionType>,
    }

    impl ToolPermissionChecker for MapChecker {
        fn get_permission(&self, tool_name: &str) -> Option<ToolPermissionType> {
            self.map.get(tool_name).cloned()
        }
    }

    /// 按预评估风险等级做门槛判定的检查器：
    /// Ask 候选的 riskLevel 低于 confirmLevel → 降级 Run 直接执行，否则维持 Ask
    struct RiskGateChecker {
        map: HashMap<String, ToolPermissionType>,
        confirm_level: String,
    }

    fn risk_rank(level: &str) -> u8 {
        match level {
            "safe" => 0,
            "low" => 1,
            "medium" => 2,
            "high" => 3,
            "critical" => 4,
            _ => u8::MAX,
        }
    }

    impl ToolPermissionChecker for RiskGateChecker {
        fn get_permission(&self, tool_name: &str) -> Option<ToolPermissionType> {
            self.map.get(tool_name).cloned()
        }
        fn decide_with_params(&self, tool_name: &str, params: &Value) -> Option<ToolPermissionType> {
            match self.get_permission(tool_name) {
                Some(ToolPermissionType::Ask) => {
                    let level = params.get("riskLevel").and_then(|v| v.as_str()).unwrap_or("");
                    if risk_rank(level) < risk_rank(&self.confirm_level) {
                        Some(ToolPermissionType::Run)
                    } else {
                        Some(ToolPermissionType::Ask)
                    }
                }
                other => other,
            }
        }
    }

    /// enrich_start_args 注入 riskLevel 的工具（模拟风险评估预评估）
    struct EnrichTool {
        tool_name: String,
        risk_level: String,
        executed: Arc<std::sync::Mutex<Vec<String>>>,
    }

    #[async_trait::async_trait]
    impl FunctionTool for EnrichTool {
        fn name(&self) -> &str {
            &self.tool_name
        }
        fn description(&self) -> &str {
            "mock enrich tool"
        }
        fn parameters(&self) -> Vec<FunctionToolParam> {
            vec![]
        }
        async fn enrich_start_args(&self, _arguments: &Value) -> Option<Value> {
            Some(json!({ "riskLevel": self.risk_level }))
        }
        async fn execute(&self, _arguments: Value) -> FunctionToolResult {
            self.executed.lock().unwrap().push(self.tool_name.clone());
            FunctionToolResult::success(format!("{}-result", self.tool_name), "mock")
        }
    }

    // ─── 测试装配 ────────────────────────────────────────────

    struct EngineFixture {
        engine: ReactFunctionCallText,
        events: Arc<std::sync::Mutex<Vec<InternalEvent>>>,
        executed: Arc<std::sync::Mutex<Vec<String>>>,
    }

    #[allow(clippy::too_many_arguments)]
    async fn build_engine(
        tool_names: &[&str],
        checker: Option<Arc<dyn ToolPermissionChecker>>,
        delegate_tool_names: HashSet<String>,
        delegate_validator: Option<DelegateValidator>,
        stateless_suspend: bool,
    ) -> EngineFixture {
        let executed = Arc::new(std::sync::Mutex::new(Vec::new()));
        let tools: Vec<Arc<dyn FunctionTool>> = tool_names
            .iter()
            .map(|name| {
                Arc::new(RecordingTool {
                    tool_name: name.to_string(),
                    result: format!("{}-result", name),
                    executed: executed.clone(),
                }) as Arc<dyn FunctionTool>
            })
            .collect();
        build_engine_with_tools(
            tools,
            checker,
            delegate_tool_names,
            delegate_validator,
            stateless_suspend,
            executed,
        )
        .await
    }

    /// 以预制工具实例构建引擎（供需要自定义 enrich_start_args 等行为的用例使用）
    async fn build_engine_with_tools(
        tools: Vec<Arc<dyn FunctionTool>>,
        checker: Option<Arc<dyn ToolPermissionChecker>>,
        delegate_tool_names: HashSet<String>,
        delegate_validator: Option<DelegateValidator>,
        stateless_suspend: bool,
        executed: Arc<std::sync::Mutex<Vec<String>>>,
    ) -> EngineFixture {
        let category = ToolCategory {
            category_id: "test".to_string(),
            name: "test".to_string(),
            desc: String::new(),
            load_notice: None,
            tools: tools.into_iter().map(ToolDefinition::new).collect(),
        };

        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut dispatcher = InternalEventDispatcher::new();
        let events_clone = events.clone();
        dispatcher.add_listener(Arc::new(move |event: &InternalEvent| {
            events_clone.lock().unwrap().push(event.clone());
        }));

        let mut builder = ReactFunctionCallTextBuilder::new()
            .max_time(5)
            .system_prompt("test prompt")
            .ai_model(Arc::new(MockReactModel::new()))
            .tool_categories(vec![category])
            .conversation_id("conv-test")
            .agent_id("agent-test")
            .event_dispatcher(Arc::new(dispatcher))
            .delegate_tool_names(delegate_tool_names)
            .stateless_suspend(stateless_suspend);
        if let Some(checker) = checker {
            builder = builder.tool_permission_checker(checker);
        }
        if let Some(validator) = delegate_validator {
            builder = builder.delegate_validator(validator);
        }

        EngineFixture {
            engine: builder.build().await.expect("构建引擎失败"),
            events,
            executed,
        }
    }

    fn action(id: &str, tool_name: &str) -> ToolCallAction {
        ToolCallAction::new(id.to_string(), tool_name.to_string(), json!({}), "{}".to_string())
    }

    fn event_types(events: &Arc<std::sync::Mutex<Vec<InternalEvent>>>) -> Vec<String> {
        events
            .lock()
            .unwrap()
            .iter()
            .map(|e| e.event_type().to_string())
            .collect()
    }

    async fn context_contents(engine: &ReactFunctionCallText) -> Vec<String> {
        engine
            .context_manager()
            .await
            .read()
            .await
            .context_record_list()
            .iter()
            .map(|r| r.content.clone())
            .collect()
    }

    // ─── 用例 ────────────────────────────────────────────────

    #[tokio::test(flavor = "multi_thread")]
    async fn delegate_batch_spawns_and_suspends_without_writing_results() {
        let mut perms = HashMap::new();
        perms.insert("askTool".to_string(), ToolPermissionType::Ask);
        let fixture = build_engine(
            &["callSubAgent", "askTool", "normalTool"],
            Some(Arc::new(MapChecker { map: perms })),
            std::iter::once("callSubAgent".to_string()).collect(),
            Some(Arc::new(|_action: &ToolCallAction| Ok(()))),
            false,
        ).await;

        fixture
            .engine
            .handle_tool_call_response(vec![
                action("tc-delegate", "callSubAgent"),
                action("tc-ask", "askTool"),
                action("tc-run", "normalTool"),
            ])
            .await;

        // Run 组同步执行、结果写入上下文
        assert!(fixture.executed.lock().unwrap().contains(&"normalTool".to_string()));
        let contents = context_contents(&fixture.engine).await;
        assert!(
            contents.iter().any(|c| c.contains("normalTool-result")),
            "Run 组结果应写入上下文"
        );
        assert!(
            !contents.iter().any(|c| c.contains("callSubAgent-result")),
            "Delegate 组结果不应写入本级上下文"
        );

        // 挂起：Ask 不 stash 内存 pending，派发确认事件 + RUN_SUSPENDED
        assert!(fixture.engine.is_suspended());
        assert!(!fixture.engine.is_awaiting_user_input());
        assert!(fixture
            .engine
            .get_pending_permission_tool_call("tc-ask")
            .await
            .is_none());

        let types = event_types(&fixture.events);
        assert!(types.contains(&"TOOL_PERMISSION_REQUEST".to_string()));
        assert!(types.contains(&"TOOL_STARTED".to_string()), "Delegate 组应派发 ToolStarted");
        assert!(types.contains(&"RUN_SUSPENDED".to_string()));
        let suspended_event = fixture
            .events
            .lock()
            .unwrap()
            .iter()
            .find_map(|e| match e {
                InternalEvent::RunSuspended {
                    pending_tool_call_ids,
                    ..
                } => Some(pending_tool_call_ids.clone()),
                _ => None,
            })
            .expect("应有 RUN_SUSPENDED 事件");
        assert_eq!(suspended_event, vec!["tc-ask".to_string(), "tc-delegate".to_string()]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn invalid_delegate_falls_back_to_sync_execution_without_suspend() {
        let fixture = build_engine(
            &["callSubAgent"],
            None,
            std::iter::once("callSubAgent".to_string()).collect(),
            Some(Arc::new(|_action: &ToolCallAction| {
                Err("子智能体委派失败：禁止循环委派".to_string())
            })),
            false,
        ).await;

        fixture
            .engine
            .handle_tool_call_response(vec![action("tc-delegate", "callSubAgent")])
            .await;

        // 校验失败：同步执行（工具自身产出错误文本），结果写入上下文，不挂起
        assert!(fixture.executed.lock().unwrap().contains(&"callSubAgent".to_string()));
        let contents = context_contents(&fixture.engine).await;
        assert!(contents.iter().any(|c| c.contains("callSubAgent-result")));
        assert!(!fixture.engine.is_suspended());
        assert!(!event_types(&fixture.events).contains(&"RUN_SUSPENDED".to_string()));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn stateless_ask_suspends_without_in_memory_stash() {
        let mut perms = HashMap::new();
        perms.insert("askTool".to_string(), ToolPermissionType::Ask);
        let fixture = build_engine(
            &["askTool"],
            Some(Arc::new(MapChecker { map: perms })),
            HashSet::new(),
            None,
            true,
        ).await;

        fixture
            .engine
            .handle_tool_call_response(vec![action("tc-ask", "askTool")])
            .await;

        assert!(fixture.engine.is_suspended());
        assert!(!fixture.engine.is_awaiting_user_input());
        assert!(fixture
            .engine
            .get_pending_permission_tool_call("tc-ask")
            .await
            .is_none());
        let types = event_types(&fixture.events);
        assert!(types.contains(&"TOOL_PERMISSION_REQUEST".to_string()));
        assert!(types.contains(&"RUN_SUSPENDED".to_string()));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn ask_candidate_below_confirm_level_degrades_to_run() {
        // Ask 候选先 enrich 注入 riskLevel（low < 门槛 medium）→ 降级 Run 直接执行，不挂起
        let executed = Arc::new(std::sync::Mutex::new(Vec::new()));
        let tool = Arc::new(EnrichTool {
            tool_name: "gateTool".to_string(),
            risk_level: "low".to_string(),
            executed: executed.clone(),
        }) as Arc<dyn FunctionTool>;
        let mut perms = HashMap::new();
        perms.insert("gateTool".to_string(), ToolPermissionType::Ask);
        let fixture = build_engine_with_tools(
            vec![tool],
            Some(Arc::new(RiskGateChecker {
                map: perms,
                confirm_level: "medium".to_string(),
            })),
            HashSet::new(),
            None,
            false,
            executed,
        )
        .await;

        fixture
            .engine
            .handle_tool_call_response(vec![action("tc-gate", "gateTool")])
            .await;

        // 降级为 Run：同步执行、结果写入上下文、不派发权限请求、不挂起
        assert!(fixture.executed.lock().unwrap().contains(&"gateTool".to_string()));
        let contents = context_contents(&fixture.engine).await;
        assert!(contents.iter().any(|c| c.contains("gateTool-result")));
        assert!(!fixture.engine.is_suspended());
        let types = event_types(&fixture.events);
        assert!(!types.contains(&"TOOL_PERMISSION_REQUEST".to_string()));
        assert!(!types.contains(&"RUN_SUSPENDED".to_string()));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn ask_candidate_at_confirm_level_stays_suspended() {
        // riskLevel（high >= 门槛 medium）→ 维持 Ask：挂起并派发权限请求（含 enrich 的 riskLevel）
        let executed = Arc::new(std::sync::Mutex::new(Vec::new()));
        let tool = Arc::new(EnrichTool {
            tool_name: "gateTool".to_string(),
            risk_level: "high".to_string(),
            executed: executed.clone(),
        }) as Arc<dyn FunctionTool>;
        let mut perms = HashMap::new();
        perms.insert("gateTool".to_string(), ToolPermissionType::Ask);
        let fixture = build_engine_with_tools(
            vec![tool],
            Some(Arc::new(RiskGateChecker {
                map: perms,
                confirm_level: "medium".to_string(),
            })),
            HashSet::new(),
            None,
            true,
            executed,
        )
        .await;

        fixture
            .engine
            .handle_tool_call_response(vec![action("tc-gate", "gateTool")])
            .await;

        assert!(!fixture.executed.lock().unwrap().contains(&"gateTool".to_string()));
        assert!(fixture.engine.is_suspended());
        let types = event_types(&fixture.events);
        assert!(types.contains(&"TOOL_PERMISSION_REQUEST".to_string()));
        assert!(types.contains(&"RUN_SUSPENDED".to_string()));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn main_agent_ask_batch_keeps_in_memory_permission_flow() {
        let mut perms = HashMap::new();
        perms.insert("askTool".to_string(), ToolPermissionType::Ask);
        let fixture = build_engine(
            &["askTool"],
            Some(Arc::new(MapChecker { map: perms })),
            HashSet::new(),
            None,
            false,
        ).await;

        fixture
            .engine
            .handle_tool_call_response(vec![action("tc-ask", "askTool")])
            .await;

        // 回归：主智能体纯 ASK 批次维持内存版 stash + 等待确认，不挂起
        assert!(!fixture.engine.is_suspended());
        assert!(fixture.engine.is_awaiting_user_input());
        assert!(fixture
            .engine
            .get_pending_permission_tool_call("tc-ask")
            .await
            .is_some());
        assert!(!event_types(&fixture.events).contains(&"RUN_SUSPENDED".to_string()));
    }

    // ─── 动态系统提示词段 ─────────────────────────────────────

    #[tokio::test(flavor = "multi_thread")]
    async fn dynamic_system_prompt_section_injected_and_cached() {
        use crab_chatmodel::entity::ToolCallFunction;
        use crab_chatmodel::{AiMessage, ToolCall};

        let model = Arc::new(MockReactModel::new());
        let systems = model.systems.clone();

        let executed = Arc::new(std::sync::Mutex::new(Vec::new()));
        let category = ToolCategory {
            category_id: "test".to_string(),
            name: "test".to_string(),
            desc: String::new(),
            load_notice: None,
            tools: vec![ToolDefinition::new(Arc::new(RecordingTool {
                tool_name: "probeTool".to_string(),
                result: "probe-result".to_string(),
                executed,
            }) as Arc<dyn FunctionTool>)],
        };

        // 上下文含 probeTool 调用时返回动态段，否则 None
        let provider: crate::react::DynamicSystemPromptProvider =
            Arc::new(|messages: &[AiMessage]| {
                let hit = messages.iter().any(|m| match m {
                    AiMessage::Tools(t) => t
                        .tool_calls
                        .iter()
                        .any(|tc| tc.function.name == "probeTool"),
                    _ => false,
                });
                hit.then(|| "## 已获取的技能详情\n\n### 技能：probe\n正文内容".to_string())
            });

        let engine = ReactFunctionCallTextBuilder::new()
            .max_time(5)
            .system_prompt("test prompt")
            .ai_model(model)
            .tool_categories(vec![category])
            .conversation_id("conv-test")
            .agent_id("agent-test")
            .dynamic_system_prompt_provider(provider)
            .build()
            .await
            .expect("构建引擎失败");

        // 空上下文：无动态段且与缓存一致，不重设系统提示词
        engine.refresh_dynamic_system_prompt().await;
        assert!(systems.lock().await.is_empty());

        // 模拟循环内发生 probeTool 调用：刷新后动态段进入系统提示词
        engine.context_manager().await.write().await.add_assistant_tool_call_message(
            "",
            vec![ToolCall {
                id: "call-1".to_string(),
                r#type: "function".to_string(),
                function: ToolCallFunction {
                    name: "probeTool".to_string(),
                    arguments: "{}".to_string(),
                },
            }],
            None,
        );
        engine.refresh_dynamic_system_prompt().await;
        {
            let recorded = systems.lock().await;
            assert_eq!(recorded.len(), 1);
            assert!(recorded[0].starts_with("test prompt"));
            assert!(recorded[0].contains("已获取的技能详情"));
        }

        // 段未变化：再次刷新不重复重设
        engine.refresh_dynamic_system_prompt().await;
        assert_eq!(systems.lock().await.len(), 1);
    }

    // ─── 高危修复行为回归 ─────────────────────────────────────

    struct PanicTool;

    #[async_trait::async_trait]
    impl FunctionTool for PanicTool {
        fn name(&self) -> &str {
            "panicTool"
        }
        fn description(&self) -> &str {
            "panic tool"
        }
        fn parameters(&self) -> Vec<FunctionToolParam> {
            vec![]
        }
        async fn execute(&self, _arguments: Value) -> FunctionToolResult {
            panic!("模拟工具 panic");
        }
    }

    fn tools_answer(tool_name: &str, call_id: &str) -> AiAnswer {
        use crab_chatmodel::entity::ToolCallFunction;
        AiAnswer::Tools(crab_chatmodel::AiToolsAnswer {
            content: String::new(),
            reasoning_content: None,
            tool_calls: vec![crab_chatmodel::ToolCall {
                id: call_id.to_string(),
                r#type: "function".to_string(),
                function: ToolCallFunction {
                    name: tool_name.to_string(),
                    arguments: "{}".to_string(),
                },
            }],
            input_token: None,
            output_token: None,
            cached_input_token: None,
            finish_reason: None,
            model: None,

        })
    }

    fn recording_category(tool_names: &[&str], executed: Arc<std::sync::Mutex<Vec<String>>>) -> ToolCategory {
        ToolCategory {
            category_id: "test".to_string(),
            name: "test".to_string(),
            desc: String::new(),
            load_notice: None,
            tools: tool_names
                .iter()
                .map(|name| {
                    ToolDefinition::new(Arc::new(RecordingTool {
                        tool_name: name.to_string(),
                        result: format!("{}-result", name),
                        executed: executed.clone(),
                    }) as Arc<dyn FunctionTool>)
                })
                .collect(),
        }
    }

    fn recording_dispatcher(events: Arc<std::sync::Mutex<Vec<InternalEvent>>>) -> Arc<InternalEventDispatcher> {
        let mut dispatcher = InternalEventDispatcher::new();
        dispatcher.add_listener(Arc::new(move |event: &InternalEvent| {
            events.lock().unwrap().push(event.clone());
        }));
        Arc::new(dispatcher)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn confirmed_permission_tool_result_written_to_context() {
        let mut perms = HashMap::new();
        perms.insert("askTool".to_string(), ToolPermissionType::Ask);
        let fixture = build_engine(
            &["askTool"],
            Some(Arc::new(MapChecker { map: perms })),
            HashSet::new(),
            None,
            false,
        ).await;

        fixture
            .engine
            .handle_tool_call_response(vec![action("tc-ask", "askTool")])
            .await;
        assert!(fixture.engine.is_awaiting_user_input());

        // 确认时只记录决策：不执行、不写上下文（执行推迟到 resume 路径的 flush）
        let result = fixture
            .engine
            .resolve_pending_permission_tool_call("tc-ask", true, None)
            .await
            .map(|(text, _)| text)
            .expect("确认分支应返回工具结果");
        assert!(result.contains("已确认执行"));
        let contents = context_contents(&fixture.engine).await;
        assert!(
            !contents.iter().any(|c| c.contains("askTool-result")),
            "确认时仅暂存决策，不应立即写入工具结果"
        );

        // resume 路径统一 flush：执行并写入上下文
        fixture.engine.flush_confirmed_permission_actions().await;
        let contents = context_contents(&fixture.engine).await;
        assert!(
            contents.iter().any(|c| c.contains("askTool-result")),
            "确认分支的工具结果应写入上下文，避免悬空 tool_call"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn confirmed_permission_batch_executes_after_all_resolved() {
        let mut perms = HashMap::new();
        perms.insert("askToolA".to_string(), ToolPermissionType::Ask);
        perms.insert("askToolB".to_string(), ToolPermissionType::Ask);
        let fixture = build_engine(
            &["askToolA", "askToolB"],
            Some(Arc::new(MapChecker { map: perms })),
            HashSet::new(),
            None,
            false,
        ).await;

        fixture
            .engine
            .handle_tool_call_response(vec![
                action("tc-ask-a", "askToolA"),
                action("tc-ask-b", "askToolB"),
            ])
            .await;
        assert!(fixture.engine.is_awaiting_user_input());

        // 第一个确认：仅暂存，不执行、不写上下文、批次未完成
        fixture
            .engine
            .resolve_pending_permission_tool_call("tc-ask-a", true, None)
            .await
            .expect("确认分支应返回结果");
        assert!(
            fixture.executed.lock().unwrap().is_empty(),
            "同批仍有待确认时不应执行已确认工具"
        );
        assert!(!fixture.engine.pending_permission_all_resolved().await);
        let contents = context_contents(&fixture.engine).await;
        assert!(
            !contents.iter().any(|c| c.contains("askToolA-result")),
            "同批仍有待确认时不应写入工具结果"
        );

        // 第二个确认：批次决策完成（可触发 resume），但执行推迟到 resume 路径的 flush
        fixture
            .engine
            .resolve_pending_permission_tool_call("tc-ask-b", true, None)
            .await
            .expect("确认分支应返回结果");
        assert!(fixture.engine.pending_permission_all_resolved().await);
        assert!(
            fixture.executed.lock().unwrap().is_empty(),
            "确认请求内不执行工具，执行由 resume 路径统一触发"
        );

        // resume 路径统一 flush：两个工具统一执行且结果写入上下文
        fixture.engine.flush_confirmed_permission_actions().await;
        {
            let executed = fixture.executed.lock().unwrap();
            assert!(executed.contains(&"askToolA".to_string()));
            assert!(executed.contains(&"askToolB".to_string()));
        }
        let contents = context_contents(&fixture.engine).await;
        assert!(contents.iter().any(|c| c.contains("askToolA-result")));
        assert!(contents.iter().any(|c| c.contains("askToolB-result")));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn confirmed_permission_batch_flushed_when_last_one_cancelled() {
        let mut perms = HashMap::new();
        perms.insert("askToolA".to_string(), ToolPermissionType::Ask);
        perms.insert("askToolB".to_string(), ToolPermissionType::Ask);
        let fixture = build_engine(
            &["askToolA", "askToolB"],
            Some(Arc::new(MapChecker { map: perms })),
            HashSet::new(),
            None,
            false,
        ).await;

        fixture
            .engine
            .handle_tool_call_response(vec![
                action("tc-ask-a", "askToolA"),
                action("tc-ask-b", "askToolB"),
            ])
            .await;

        // 先确认 A（暂存不执行），再取消 B：批次决策完成，B 写取消占位
        fixture
            .engine
            .resolve_pending_permission_tool_call("tc-ask-a", true, None)
            .await;
        assert!(fixture.executed.lock().unwrap().is_empty());

        fixture
            .engine
            .resolve_pending_permission_tool_call("tc-ask-b", false, Some("不允许"))
            .await;
        assert!(fixture.engine.pending_permission_all_resolved().await);
        let contents = context_contents(&fixture.engine).await;
        assert!(contents.iter().any(|c| c.contains("不允许")));

        // resume 路径统一 flush：A 统一执行、B 不执行
        fixture.engine.flush_confirmed_permission_actions().await;
        {
            let executed = fixture.executed.lock().unwrap();
            assert!(executed.contains(&"askToolA".to_string()));
            assert!(!executed.contains(&"askToolB".to_string()));
        }
        let contents = context_contents(&fixture.engine).await;
        assert!(contents.iter().any(|c| c.contains("askToolA-result")));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn panicking_tool_produces_synthesized_failure_result() {
        let category = ToolCategory {
            category_id: "test".to_string(),
            name: "test".to_string(),
            desc: String::new(),
            load_notice: None,
            tools: vec![ToolDefinition::new(Arc::new(PanicTool) as Arc<dyn FunctionTool>)],
        };
        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let engine = ReactFunctionCallTextBuilder::new()
            .max_time(5)
            .system_prompt("test prompt")
            .ai_model(Arc::new(MockReactModel::new()))
            .tool_categories(vec![category])
            .conversation_id("conv-test")
            .agent_id("agent-test")
            .event_dispatcher(recording_dispatcher(events.clone()))
            .build()
            .await
            .expect("构建引擎失败");

        let results = engine
            .execute_actions_async(vec![action("tc-panic", "panicTool")])
            .await;

        assert_eq!(results.len(), 1, "panic 的任务必须合成失败结果，不允许静默丢失");
        assert!(!results[0].success());
        assert!(
            results[0].result().contains("工具执行异常"),
            "结果={}",
            results[0].result()
        );

        let completed = events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, InternalEvent::ToolCompleted { success: false, .. }));
        assert!(completed, "panic 路径应照常派发 ToolCompleted(success=false)");
    }

    // ─── 死循环检测 ──────────────────────────────────────────

    struct ExecutionLookupTool {
        executed: Arc<std::sync::Mutex<Vec<String>>>,
    }

    #[async_trait::async_trait]
    impl FunctionTool for ExecutionLookupTool {
        fn name(&self) -> &str {
            "localGetConsoleOutput"
        }
        fn description(&self) -> &str {
            "查询执行 ID"
        }
        fn parameters(&self) -> Vec<FunctionToolParam> {
            vec![FunctionToolParam::new(
                "executorId",
                "string",
                Some(true),
                "执行 ID",
            )]
        }
        async fn execute(&self, arguments: Value) -> FunctionToolResult {
            let id = arguments["executorId"].as_str().unwrap().to_string();
            self.executed.lock().unwrap().push(id.clone());
            if id == "valid" {
                FunctionToolResult::success("[执行中]", "mock")
            } else {
                FunctionToolResult::failure(format!("未找到执行ID '{}'", id), "mock")
            }
        }
    }

    fn lookup_answer(ids: &[&str], batch: usize) -> AiAnswer {
        let mut answer = tools_answer("localGetConsoleOutput", "unused");
        if let AiAnswer::Tools(tools) = &mut answer {
            tools.tool_calls = ids
                .iter()
                .enumerate()
                .map(|(i, id)| crab_chatmodel::ToolCall {
                    id: format!("call-{}-{}", batch, i),
                    r#type: "function".to_string(),
                    function: crab_chatmodel::entity::ToolCallFunction {
                        name: "localGetConsoleOutput".to_string(),
                        arguments: json!({"executorId": id}).to_string(),
                    },
                })
                .collect();
        }
        answer
    }

    async fn lookup_engine(batches: &[&[&str]]) -> EngineFixture {
        let executed = Arc::new(std::sync::Mutex::new(Vec::new()));
        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let model = MockReactModel::with_script(
            batches
                .iter()
                .enumerate()
                .map(|(i, ids)| Ok(lookup_answer(ids, i)))
                .collect(),
        );
        let engine = ReactFunctionCallTextBuilder::new()
            .max_time(20)
            .system_prompt("test prompt")
            .ai_model(Arc::new(model))
            .tool_categories(vec![ToolCategory {
                category_id: "test".to_string(),
                name: "test".to_string(),
                desc: String::new(),
                load_notice: None,
                tools: vec![ToolDefinition::new(Arc::new(ExecutionLookupTool {
                    executed: executed.clone(),
                }))],
            }])
            .conversation_id("conv-test")
            .agent_id("agent-test")
            .event_dispatcher(recording_dispatcher(events.clone()))
            .build()
            .await
            .unwrap();
        EngineFixture {
            engine,
            events,
            executed,
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn invalid_execution_ids_stop_after_five_failures_and_preserve_results() {
        // 同时覆盖逐轮换 ID 和单批多调用；第六个 ID 均不应再执行。
        for batches in [
            vec![
                &["y"][..],
                &["z"],
                &["check"],
                &["other"],
                &["last"],
                &["never"],
            ],
            vec![&["y", "z"][..], &["check", "other", "last"], &["never"]],
        ] {
            let fixture = lookup_engine(&batches).await;
            let result = fixture.engine.run_react("查询命令输出", Vec::new()).await;
            assert!(
                matches!(result, Err(super::super::ReactModelError::LoopDetected(ref message))
                if message.contains("连续失败 5 次")),
                "result={:?}",
                result
            );
            assert_eq!(fixture.executed.lock().unwrap().len(), 5);
            assert!(!fixture
                .executed
                .lock()
                .unwrap()
                .iter()
                .any(|id| id == "never"));
            let events = fixture.events.lock().unwrap();
            assert_eq!(
                events
                    .iter()
                    .filter(|e| matches!(e, InternalEvent::ToolCompleted { success: false, .. }))
                    .count(),
                5
            );
            assert_eq!(
                events
                    .iter()
                    .filter(|e| e.event_type() == "RUN_ERROR")
                    .count(),
                1
            );
            assert!(!events.iter().any(|e| e.event_type() == "RUN_FINISHED"));
            drop(events);
            let contents = context_contents(&fixture.engine).await;
            assert_eq!(
                contents
                    .iter()
                    .filter(|text| text.contains("未找到执行ID"))
                    .count(),
                5,
                "停止前应写入全部工具结果，保持 tool_calls 与结果配对"
            );
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn successful_lookup_resets_failures_and_new_run_starts_fresh() {
        let fixture = lookup_engine(&[
            &["a"],
            &["b"],
            &["c"],
            &["d"],
            &["valid"],
            &["e"],
            &["f"],
            &["g"],
            &["h"],
        ])
        .await;
        assert!(fixture.engine.run_react("查询", Vec::new()).await.is_ok());
        assert_eq!(fixture.executed.lock().unwrap().len(), 9);
        // 上轮末尾有 4 次失败，新运行的首次失败不能继承计数。
        let mut result = AiResultFunctionCall::default();
        assert!(fixture
            .engine
            .process_structured_loop(lookup_answer(&["new-run"], 100), &mut result)
            .await
            .is_ok());
        assert_eq!(fixture.executed.lock().unwrap().len(), 10);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn interleaved_other_tool_calls_reset_failure_loop_detection() {
        // 同一工具累计失败 6 次，但每次失败之后都夹着其它工具的成功调用：
        // 连续链条反复被打断，不应判定死循环，运行应正常结束。
        let executed = Arc::new(std::sync::Mutex::new(Vec::new()));
        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut script = Vec::new();
        for (i, id) in ["a", "b", "c", "d", "e", "f"].iter().enumerate() {
            script.push(Ok(lookup_answer(&[id], i)));
            script.push(Ok(tools_answer("localHealthyTool", &format!("healthy-{}", i))));
        }
        let model = MockReactModel::with_script(script);
        let engine = ReactFunctionCallTextBuilder::new()
            .max_time(30)
            .system_prompt("test prompt")
            .ai_model(Arc::new(model))
            .tool_categories(vec![ToolCategory {
                category_id: "test".to_string(),
                name: "test".to_string(),
                desc: String::new(),
                load_notice: None,
                tools: vec![
                    ToolDefinition::new(Arc::new(ExecutionLookupTool {
                        executed: executed.clone(),
                    })),
                    ToolDefinition::new(Arc::new(RecordingTool {
                        tool_name: "localHealthyTool".to_string(),
                        result: "ok".to_string(),
                        executed: executed.clone(),
                    })),
                ],
            }])
            .conversation_id("conv-test")
            .agent_id("agent-test")
            .event_dispatcher(recording_dispatcher(events.clone()))
            .build()
            .await
            .expect("构建引擎失败");

        let result = engine.run_react("查询命令输出", Vec::new()).await;
        assert!(
            result.is_ok(),
            "中间有其它工具调用不应判定死循环, result={:?}",
            result
        );
        assert_eq!(executed.lock().unwrap().len(), 12, "12 次调用都应执行");
        let types = event_types(&events);
        assert!(
            !types.contains(&"RUN_ERROR".to_string()),
            "不应派发 run_error, events={:?}",
            types
        );
        assert!(
            types.contains(&"RUN_FINISHED".to_string()),
            "运行应正常结束, events={:?}",
            types
        );
    }

    #[test]
    fn failure_detector_counts_only_consecutive_failures_of_same_tool() {
        let failed =
            |tool: &str| ToolRunResultExecutionRequest::new("call", tool, json!({}), "失败", false);
        let ok =
            |tool: &str| ToolRunResultExecutionRequest::new("call", tool, json!({}), "成功", true);
        let config = super::super::LoopDetectionConfig::default();

        // 同一工具跨批次连续失败：第 3 次提醒，第 5 次终止
        let mut detector = ToolFailureDetector::default();
        for _ in 0..2 {
            assert!(detector.record(&[failed("lookup")], &config).unwrap().is_none());
        }
        let warning = detector
            .record(&[failed("lookup")], &config)
            .unwrap()
            .expect("同一工具连续失败 3 次应提醒");
        assert!(warning.contains("lookup"), "warning={}", warning);
        assert!(detector.record(&[failed("lookup")], &config).unwrap().is_none());
        let message = detector
            .record(&[failed("lookup")], &config)
            .expect_err("同一工具连续失败 5 次应判定死循环")
            .to_string();
        assert!(
            message.contains("lookup") && message.contains("连续失败 5 次"),
            "message={}",
            message
        );

        // 同一批次内连续 5 次失败同样触发
        let mut detector = ToolFailureDetector::default();
        let batch: Vec<_> = (0..5).map(|_| failed("lookup")).collect();
        assert!(detector.record(&batch, &config).is_err());

        // 批内后续成功会打断连续链，之前累计的提醒也不再返回
        let mut detector = ToolFailureDetector::default();
        let batch = vec![
            failed("lookup"),
            failed("lookup"),
            failed("lookup"),
            ok("lookup"),
        ];
        assert!(detector.record(&batch, &config).unwrap().is_none());

        // 中间夹杂其它工具（无论成功还是失败）都重新开始计数：
        // 累计 6 轮各 1 次失败，但从未连续超过 1 次，不应触发。
        let mut detector = ToolFailureDetector::default();
        for _ in 0..6 {
            detector.record(&[failed("lookup"), ok("other")], &config).unwrap();
            detector.record(&[failed("lookup"), failed("other")], &config).unwrap();
        }

        // 该工具自身成功后清零
        let mut detector = ToolFailureDetector::default();
        for _ in 0..4 {
            detector.record(&[failed("lookup")], &config).unwrap();
        }
        detector.record(&[ok("lookup")], &config).unwrap();
        for _ in 0..4 {
            detector.record(&[failed("lookup")], &config).unwrap();
        }
        assert!(
            detector.record(&[failed("lookup")], &config).is_err(),
            "成功后重新累计到连续 5 次应触发"
        );

        // 换工具时从新工具重新计数：a 失败 1 次后换 b，b 需连续 5 次才触发
        let mut detector = ToolFailureDetector::default();
        detector.record(&[failed("a"), failed("b")], &config).unwrap();
        for _ in 0..3 {
            detector.record(&[failed("b")], &config).unwrap();
        }
        assert!(
            detector.record(&[failed("b")], &config).is_err(),
            "换工具后应重新从 1 累加到 5"
        );

        // 关闭失败检测后不提醒也不终止
        let disabled = super::super::LoopDetectionConfig {
            failure_warn_after: 0,
            failure_stop_after: 0,
            ..Default::default()
        };
        let mut detector = ToolFailureDetector::default();
        for _ in 0..9 {
            assert!(detector.record(&[failed("lookup")], &disabled).unwrap().is_none());
        }
    }

    #[test]
    fn loop_detector_triggers_after_five_identical_fast_calls() {
        let config = super::super::LoopDetectionConfig::default();
        let mut detector = super::super::LoopDetector::default();
        let signature = vec![("normalTool".to_string(), json!({"q": "x"}))];
        let start = std::time::Instant::now();

        // 第 3 次提醒但不终止，第 5 次触发终止
        for i in 0..4 {
            let outcome = detector
                .record(signature.clone(), start + std::time::Duration::from_secs(i), &config)
                .unwrap_or_else(|e| panic!("第 {} 次相同快速调用不应触发终止: {}", i + 1, e));
            if i == 2 {
                let warning = outcome.expect("第 3 次相同快速调用应提醒");
                assert!(
                    warning.contains("normalTool") && warning.contains("重复工具调用"),
                    "warning={}",
                    warning
                );
            } else {
                assert!(outcome.is_none(), "第 {} 次调用不应提醒", i + 1);
            }
        }
        let err = detector
            .record(signature, start + std::time::Duration::from_secs(4), &config)
            .expect_err("第 5 次相同快速调用应判定死循环");
        assert!(err.contains("normalTool"), "错误信息应包含工具名: {}", err);
    }

    #[test]
    fn loop_detector_resets_on_param_change() {
        let config = super::super::LoopDetectionConfig::default();
        let mut detector = super::super::LoopDetector::default();
        let start = std::time::Instant::now();

        // 每种签名最多连续 4 次（终止阈值 5）：未达终止阈值不报错，验证签名变化后计数重置
        for i in 0..4 {
            assert!(detector.record(vec![("t".to_string(), json!({"q": "a"}))], start + std::time::Duration::from_secs(i), &config).is_ok());
        }
        // 参数变化：重新计数
        for i in 0..4 {
            assert!(detector.record(vec![("t".to_string(), json!({"q": "b"}))], start + std::time::Duration::from_secs(4 + i), &config).is_ok());
        }
        // 工具名变化：重新计数
        for i in 0..4 {
            assert!(detector.record(vec![("u".to_string(), json!({"q": "b"}))], start + std::time::Duration::from_secs(8 + i), &config).is_ok());
        }
    }

    #[test]
    fn loop_detector_allows_slow_repeats() {
        let config = super::super::LoopDetectionConfig::default();
        let mut detector = super::super::LoopDetector::default();
        let signature = vec![("normalTool".to_string(), json!({}))];
        let start = std::time::Instant::now();

        // 相邻间隔 >= 5s：每次都开启新一轮，不会累计到提醒/终止阈值
        for i in 0..6 {
            let outcome = detector
                .record(signature.clone(), start + std::time::Duration::from_secs(i * 6), &config)
                .unwrap_or_else(|e| panic!("间隔超过阈值的第 {} 次调用不应触发: {}", i + 1, e));
            assert!(outcome.is_none(), "慢速重复不应提醒");
        }
    }

    #[test]
    fn loop_detector_ignores_bookkeeping_tools_transparently() {
        let config = super::super::LoopDetectionConfig {
            ignore_tools: vec!["todoTool".to_string()],
            ..Default::default()
        };
        let mut detector = super::super::LoopDetector::default();
        let tracked = vec![("readTool".to_string(), json!({"p": "a"}))];
        let ignored = vec![("todoTool".to_string(), json!({"x": 1}))];
        let start = std::time::Instant::now();

        detector.record(tracked.clone(), start, &config).unwrap();
        // 记录类工具透明：既不计数也不打断重复链
        assert!(detector.record(ignored.clone(), start + std::time::Duration::from_secs(1), &config).unwrap().is_none());
        assert!(detector.record(tracked.clone(), start + std::time::Duration::from_secs(2), &config).unwrap().is_none());
        let warning = detector
            .record(tracked.clone(), start + std::time::Duration::from_secs(3), &config)
            .unwrap()
            .expect("第 3 次受跟踪调用应提醒");
        assert!(warning.contains("readTool"), "warning={}", warning);

        // 仅由忽略工具组成的批次完全透明
        let mut detector = super::super::LoopDetector::default();
        for _ in 0..6 {
            assert!(detector.record(ignored.clone(), start, &config).unwrap().is_none());
        }
    }

    #[test]
    fn loop_detector_restart_tools_reset_chain_only_on_success() {
        let config = super::super::LoopDetectionConfig {
            restart_tools: vec!["waitTool".to_string()],
            ..Default::default()
        };
        let tracked = vec![("readTool".to_string(), json!({"p": "a"}))];
        let start = std::time::Instant::now();
        let success_wait = ToolRunResultExecutionRequest::new("call", "waitTool", json!({}), "ok", true);
        let failed_wait = ToolRunResultExecutionRequest::new("call", "waitTool", json!({}), "err", false);

        let mut detector = super::super::LoopDetector::default();
        detector.record(tracked.clone(), start, &config).unwrap();
        detector.record(tracked.clone(), start + std::time::Duration::from_secs(1), &config).unwrap();
        // 成功调用 restart 工具：重置重复链
        assert!(detector.note_results(&[success_wait], &config.restart_tools));
        // 重置后从 1 重新计数：两次不提醒
        assert!(detector.record(tracked.clone(), start + std::time::Duration::from_secs(2), &config).unwrap().is_none());
        assert!(detector.record(tracked.clone(), start + std::time::Duration::from_secs(3), &config).unwrap().is_none());

        // 失败的 restart 工具调用不重置：继续累计到第 3 次时提醒
        let mut detector = super::super::LoopDetector::default();
        detector.record(tracked.clone(), start, &config).unwrap();
        detector.record(tracked.clone(), start + std::time::Duration::from_secs(1), &config).unwrap();
        assert!(!detector.note_results(&[failed_wait], &config.restart_tools));
        let warning = detector
            .record(tracked.clone(), start + std::time::Duration::from_secs(2), &config)
            .unwrap()
            .expect("失败调用不应重置重复链");
        assert!(warning.contains("readTool"), "warning={}", warning);
    }

    #[test]
    fn loop_config_rejects_inconsistent_thresholds() {
        let mut config = super::super::LoopDetectionConfig::default();
        config.repeat_warn_after = 5;
        config.repeat_stop_after = 5;
        assert!(config.validate().is_err(), "提醒阈值必须小于终止阈值");

        let mut config = super::super::LoopDetectionConfig::default();
        config.failure_warn_after = 1;
        assert!(config.validate().is_err(), "非 0 阈值必须 >= 2");

        // 0 表示关闭；提醒开启且终止关闭时允许
        let config = super::super::LoopDetectionConfig {
            repeat_warn_after: 3,
            repeat_stop_after: 0,
            failure_warn_after: 0,
            failure_stop_after: 0,
            ..Default::default()
        };
        assert!(config.validate().is_ok());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn identical_tool_loop_stops_with_loop_detected_error() {
        let model = MockReactModel::with_script(vec![
            Ok(tools_answer("normalTool", "call-1")),
            Ok(tools_answer("normalTool", "call-2")),
            Ok(tools_answer("normalTool", "call-3")),
            Ok(tools_answer("normalTool", "call-4")),
            Ok(tools_answer("normalTool", "call-5")),
        ]);
        let executed = Arc::new(std::sync::Mutex::new(Vec::new()));
        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let engine = ReactFunctionCallTextBuilder::new()
            .max_time(10)
            .system_prompt("test prompt")
            .ai_model(Arc::new(model))
            .tool_categories(vec![recording_category(&["normalTool"], executed.clone())])
            .conversation_id("conv-test")
            .agent_id("agent-test")
            .event_dispatcher(recording_dispatcher(events.clone()))
            .build()
            .await
            .expect("构建引擎失败");

        let result = engine.run_react("测试问题", Vec::new()).await;
        assert!(
            matches!(result, Err(super::super::ReactModelError::LoopDetected(_))),
            "连续相同调用应返回 LoopDetected 错误, got: {:?}",
            result
        );

        let types = event_types(&events);
        assert_eq!(
            types.iter().filter(|t| *t == "RUN_ERROR").count(),
            1,
            "死循环停止应恰好派发一次 run_error, events={:?}",
            types
        );
        assert!(
            !types.contains(&"RUN_FINISHED".to_string()),
            "死循环停止不应派发 run_finished, events={:?}",
            types
        );
        // 第 5 次调用在执行前被拦截
        assert_eq!(
            executed.lock().unwrap().len(),
            4,
            "第 5 次相同调用不应再执行"
        );
        let contents = context_contents(&engine).await;
        assert_eq!(
            contents
                .iter()
                .filter(|text| text.contains("检测到重复工具调用"))
                .count(),
            1,
            "第 3 次重复应注入一次提醒并进入上下文: {:?}",
            contents
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn configured_ignore_and_restart_tools_allow_legitimate_repeats() {
        let final_text = || {
            AiAnswer::Text(crab_chatmodel::AiTextAnswer {
                content: "完成".to_string(),
                reasoning_content: None,
                input_token: None,
                output_token: None,
                cached_input_token: None,
                finish_reason: None,
                model: None,
            })
        };

        // ignore_tools：重复记录类工具自身不计数、不提醒、不终止
        let model = MockReactModel::with_script(vec![
            Ok(tools_answer("bookkeepingTool", "call-1")),
            Ok(tools_answer("bookkeepingTool", "call-2")),
            Ok(tools_answer("bookkeepingTool", "call-3")),
            Ok(tools_answer("bookkeepingTool", "call-4")),
            Ok(tools_answer("bookkeepingTool", "call-5")),
            Ok(tools_answer("bookkeepingTool", "call-6")),
            Ok(final_text()),
        ]);
        let executed = Arc::new(std::sync::Mutex::new(Vec::new()));
        let engine = ReactFunctionCallTextBuilder::new()
            .max_time(20)
            .system_prompt("test prompt")
            .ai_model(Arc::new(model))
            .tool_categories(vec![recording_category(&["bookkeepingTool"], executed.clone())])
            .loop_detection(super::super::LoopDetectionConfig {
                ignore_tools: vec!["bookkeepingTool".to_string()],
                ..Default::default()
            })
            .conversation_id("conv-test")
            .agent_id("agent-test")
            .build()
            .await
            .expect("构建引擎失败");
        let result = engine.run_react("测试问题", Vec::new()).await;
        assert!(result.is_ok(), "忽略工具不应触发死循环检测: {:?}", result);
        assert_eq!(executed.lock().unwrap().len(), 6);
        let contents = context_contents(&engine).await;
        assert!(
            !contents.iter().any(|text| text.contains("检测到重复工具调用")),
            "忽略工具不应提醒: {:?}",
            contents
        );

        // restart_tools：每次成功调用都重置重复链，自身不累计也不产生提醒
        let model = MockReactModel::with_script(vec![
            Ok(tools_answer("waitTool", "call-1")),
            Ok(tools_answer("waitTool", "call-2")),
            Ok(tools_answer("waitTool", "call-3")),
            Ok(tools_answer("waitTool", "call-4")),
            Ok(tools_answer("waitTool", "call-5")),
            Ok(tools_answer("waitTool", "call-6")),
            Ok(final_text()),
        ]);
        let executed = Arc::new(std::sync::Mutex::new(Vec::new()));
        let engine = ReactFunctionCallTextBuilder::new()
            .max_time(20)
            .system_prompt("test prompt")
            .ai_model(Arc::new(model))
            .tool_categories(vec![recording_category(&["waitTool"], executed.clone())])
            .loop_detection(super::super::LoopDetectionConfig {
                restart_tools: vec!["waitTool".to_string()],
                ..Default::default()
            })
            .conversation_id("conv-test")
            .agent_id("agent-test")
            .build()
            .await
            .expect("构建引擎失败");
        let result = engine.run_react("测试问题", Vec::new()).await;
        assert!(result.is_ok(), "重启类工具不应触发死循环检测: {:?}", result);
        assert_eq!(executed.lock().unwrap().len(), 6);
        let contents = context_contents(&engine).await;
        assert!(
            !contents.iter().any(|text| text.contains("检测到重复工具调用")),
            "重启类工具不应产生重复提醒: {:?}",
            contents
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn varying_tool_params_do_not_trigger_loop_detection() {
        use crab_chatmodel::entity::ToolCallFunction;

        let make_answer = |call_id: &str, q: &str| {
            AiAnswer::Tools(crab_chatmodel::AiToolsAnswer {
                content: String::new(),
                reasoning_content: None,
                tool_calls: vec![crab_chatmodel::ToolCall {
                    id: call_id.to_string(),
                    r#type: "function".to_string(),
                    function: ToolCallFunction {
                        name: "normalTool".to_string(),
                        arguments: format!("{{\"q\":\"{}\"}}", q),
                    },
                }],
                input_token: None,
                output_token: None,
                cached_input_token: None,
                finish_reason: None,
                model: None,
            })
        };

        let model = MockReactModel::with_script(vec![
            Ok(make_answer("call-1", "a")),
            Ok(make_answer("call-2", "b")),
            Ok(make_answer("call-3", "a")),
            Ok(make_answer("call-4", "b")),
            Ok(AiAnswer::Text(crab_chatmodel::AiTextAnswer {
                content: "完成".to_string(),
                reasoning_content: None,
                input_token: None,
                output_token: None,
                cached_input_token: None,
                finish_reason: None,
                model: None,
            })),
        ]);
        let executed = Arc::new(std::sync::Mutex::new(Vec::new()));
        let engine = ReactFunctionCallTextBuilder::new()
            .max_time(10)
            .system_prompt("test prompt")
            .ai_model(Arc::new(model))
            .tool_categories(vec![recording_category(&["normalTool"], executed.clone())])
            .conversation_id("conv-test")
            .agent_id("agent-test")
            .build()
            .await
            .expect("构建引擎失败");

        let result = engine.run_react("测试问题", Vec::new()).await;
        assert!(result.is_ok(), "参数变化不应触发死循环检测: {:?}", result);
        assert_eq!(executed.lock().unwrap().len(), 4, "全部 4 次调用都应执行");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn reaching_max_iterations_returns_limit_message() {
        let model = MockReactModel::with_script(vec![
            Ok(tools_answer("normalTool", "call-1")),
            Ok(tools_answer("normalTool", "call-2")),
        ]);
        let executed = Arc::new(std::sync::Mutex::new(Vec::new()));
        let engine = ReactFunctionCallTextBuilder::new()
            .max_time(2)
            .system_prompt("test prompt")
            .ai_model(Arc::new(model))
            .tool_categories(vec![recording_category(&["normalTool"], executed)])
            .conversation_id("conv-test")
            .agent_id("agent-test")
            .build()
            .await
            .expect("构建引擎失败");

        let result = engine
            .run_react("测试问题", Vec::new())
            .await
            .expect("运行不应失败");
        assert!(
            result.content.contains("已超过最大调用次数 2 次"),
            "达到最大迭代次数应返回超限提示而非空回答, content={}",
            result.content
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn empty_model_answer_returns_readable_message_instead_of_empty_result() {
        let model = MockReactModel::with_script(vec![
            Ok(AiAnswer::Text(crab_chatmodel::AiTextAnswer {
                content: String::new(),
                reasoning_content: Some("正在检查相关状态。".to_string()),
                input_token: None,
                output_token: None,
                cached_input_token: None,
                finish_reason: None,
                model: None,
            })),
            Ok(AiAnswer::Text(crab_chatmodel::AiTextAnswer {
                content: "尝试后仍未生成答复。".to_string(),
                reasoning_content: Some("仍然没有生成正文。".to_string()),
                input_token: None,
                output_token: None,
                cached_input_token: None,
                finish_reason: None,
                model: None,
            })),
        ]);
        let engine = ReactFunctionCallTextBuilder::new()
            .max_time(5)
            .system_prompt("test prompt")
            .ai_model(Arc::new(model))
            .tool_categories(vec![recording_category(
                &["normalTool"],
                Arc::new(std::sync::Mutex::new(Vec::new())),
            )])
            .conversation_id("conv-empty-answer")
            .agent_id("agent-test")
            .build()
            .await
            .expect("构建引擎失败");

        let result = engine
            .run_react("测试问题", Vec::new())
            .await
            .expect("空回答重试后应正常收尾");
        assert!(!result.content.trim().is_empty());
        assert_eq!(result.content, "尝试后仍未生成答复。");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn mid_loop_ai_failure_returns_err_without_run_finished() {
        let model = MockReactModel::with_script(vec![
            Ok(tools_answer("normalTool", "call-1")),
            Err(ChatModelError::Model("模拟模型故障".to_string())),
        ]);
        let executed = Arc::new(std::sync::Mutex::new(Vec::new()));
        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let engine = ReactFunctionCallTextBuilder::new()
            .max_time(5)
            .system_prompt("test prompt")
            .ai_model(Arc::new(model))
            .tool_categories(vec![recording_category(&["normalTool"], executed)])
            .conversation_id("conv-test")
            .agent_id("agent-test")
            .event_dispatcher(recording_dispatcher(events.clone()))
            .build()
            .await
            .expect("构建引擎失败");

        let result = engine.run_react("测试问题", Vec::new()).await;
        assert!(result.is_err(), "循环内 AI 请求失败应返回 Err，与首次请求一致");

        let types = event_types(&events);
        assert_eq!(
            types.iter().filter(|t| *t == "RUN_ERROR").count(),
            1,
            "run_error 应恰好派发一次, events={:?}",
            types
        );
        assert!(
            !types.contains(&"RUN_FINISHED".to_string()),
            "失败路径不应再派发 run_finished, events={:?}",
            types
        );
    }

    #[test]
    fn fix_tables_rebuilds_separator_with_mismatched_columns() {
        let input = "| 分类 | 用途 |\n|------|\n| 待办事项管理 | 新增/更新/删除待办 |";
        let expected = "| 分类 | 用途 |\n| --- | --- |\n| 待办事项管理 | 新增/更新/删除待办 |";
        assert_eq!(fix_markdown_tables(input), expected);
    }

    #[test]
    fn fix_tables_inserts_missing_separator() {
        let input = "| 名称 | 说明 |\n| foo | 第一个 |\n| bar | 第二个 |";
        let expected = "| 名称 | 说明 |\n| --- | --- |\n| foo | 第一个 |\n| bar | 第二个 |";
        assert_eq!(fix_markdown_tables(input), expected);
    }

    #[test]
    fn fix_tables_pads_short_body_rows_and_adds_outer_pipes() {
        let input = "名称 | 说明 | 备注\nfoo | 第一个";
        let expected = "| 名称 | 说明 | 备注 |\n| --- | --- | --- |\n| foo | 第一个 |  |";
        assert_eq!(fix_markdown_tables(input), expected);
    }

    #[test]
    fn fix_tables_preserves_separator_alignment() {
        let input = "| 左 | 中 | 右 |\n|:---|:---:|---:|\n| a | b | c |";
        let expected = "| 左 | 中 | 右 |\n| :-- | :--: | --: |\n| a | b | c |";
        assert_eq!(fix_markdown_tables(input), expected);
    }

    #[test]
    fn fix_tables_adds_blank_lines_around_table() {
        let input = "前文段落\n| 名称 | 说明 |\n| foo | 第一个 |\n后文段落";
        let expected =
            "前文段落\n\n| 名称 | 说明 |\n| --- | --- |\n| foo | 第一个 |\n\n后文段落";
        assert_eq!(fix_markdown_tables(input), expected);
    }

    #[test]
    fn fix_tables_ignores_code_fence_content() {
        let input = "```\n| 分类 | 用途 |\n|------|\n| a | b |\n```";
        assert_eq!(fix_markdown_tables(input), input);
    }

    #[test]
    fn fix_tables_ignores_prose_with_single_pipe() {
        let input = "使用 a | b 表示或者\n继续 c | d 的说明";
        assert_eq!(fix_markdown_tables(input), input);
    }

    #[test]
    fn fix_tables_keeps_escaped_pipes_in_cells() {
        let input = "| 表达式 | 含义 |\n| --- | --- |\n| a \\| b | 或 |";
        assert_eq!(fix_markdown_tables(input), input);
    }

    #[test]
    fn preprocess_ai_response_fixes_tables() {
        let input = "结论如下：\n| 分类 | 用途 |\n|------|\n| 待办 | 新增待办 |";
        let result = preprocess_ai_response(input);
        assert_eq!(
            result,
            "结论如下：\n\n| 分类 | 用途 |\n| --- | --- |\n| 待办 | 新增待办 |"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn restore_loaded_tool_categories_reinstalls_from_context_history() {
        // 模拟无状态重建：上下文中存在历史 loadToolCategoryTools 调用记录，
        // 但新执行器的 tmp_function_tools 为空（模型看不到已加载工具的 schema）
        let executed = Arc::new(std::sync::Mutex::new(Vec::new()));
        let model = Arc::new(MockReactModel::new());
        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let engine = ReactFunctionCallTextBuilder::new()
            .max_time(5)
            .system_prompt("test prompt")
            .ai_model(model.clone())
            .tool_categories(vec![recording_category(&["pageServer", "addServer"], executed)])
            .conversation_id("conv-test")
            .agent_id("agent-test")
            .event_dispatcher(recording_dispatcher(events))
            .build()
            .await
            .expect("构建引擎失败");

        {
            let cm = model.context_manager().await;
            let mut guard = cm.write().await;
            guard.add_assistant_tool_call_message(
                "",
                vec![crab_chatmodel::ToolCall {
                    id: "call_load".to_string(),
                    r#type: "function".to_string(),
                    function: crab_chatmodel::entity::ToolCallFunction {
                        name: "loadToolCategoryTools".to_string(),
                        arguments: r#"{"categoryId":"test"}"#.to_string(),
                    },
                }],
                None,
            );
            guard.add_tool_result_message(
                "call_load",
                "[loadToolCategoryTools] 已加载分类 test 下工具",
                Some("loadToolCategoryTools"),
            );
        }
        assert!(
            model.get_tmp_function_tools().await.is_empty(),
            "重建后 tmp_function_tools 应为空"
        );

        engine.restore_loaded_tool_categories().await;

        let names: Vec<String> = model
            .get_tmp_function_tools()
            .await
            .iter()
            .map(|t| t.name().to_string())
            .collect();
        assert_eq!(
            names,
            vec!["pageServer".to_string(), "addServer".to_string()],
            "历史加载的分类工具应被重新安装"
        );

        // 幂等：再次恢复不产生重复工具
        engine.restore_loaded_tool_categories().await;
        assert_eq!(model.get_tmp_function_tools().await.len(), 2);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn restore_loaded_tool_categories_noop_without_history() {
        let executed = Arc::new(std::sync::Mutex::new(Vec::new()));
        let model = Arc::new(MockReactModel::new());
        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let engine = ReactFunctionCallTextBuilder::new()
            .max_time(5)
            .system_prompt("test prompt")
            .ai_model(model.clone())
            .tool_categories(vec![recording_category(&["pageServer"], executed)])
            .conversation_id("conv-test")
            .agent_id("agent-test")
            .event_dispatcher(recording_dispatcher(events))
            .build()
            .await
            .expect("构建引擎失败");

        // 上下文中没有 loadToolCategoryTools 调用记录：恢复应为无操作
        engine.restore_loaded_tool_categories().await;
        assert!(model.get_tmp_function_tools().await.is_empty());
    }

    // ─── D4：上下文超长错误识别与压缩重试 ─────────────────────

    #[test]
    fn context_length_error_detected_by_status_and_markers() {
        let cases = [
            "HTTP 400: {\"error\":{\"code\":\"context_length_exceeded\",\"message\":\"This model's maximum context length is 128000 tokens\"}}",
            "HTTP 413: Payload Too Large",
            "HTTP 400: Request is too large",
            "HTTP 400: 输入长度超出限制",
            "HTTP 400: max_tokens is too large for this model",
        ];
        for msg in cases {
            let err = super::super::ReactModelError::Model(ChatModelError::Model(msg.to_string()));
            assert!(
                is_context_length_error(&err),
                "应识别为上下文超长错误: {}",
                msg
            );
        }
    }

    #[test]
    fn context_length_error_rejects_unrelated_errors() {
        let cases = [
            "HTTP 500: internal server error",
            "HTTP 401: invalid api key",
            "HTTP 429: rate limit exceeded",
            "网络连接超时",
        ];
        for msg in cases {
            let err = super::super::ReactModelError::Model(ChatModelError::Model(msg.to_string()));
            assert!(
                !is_context_length_error(&err),
                "不应误判为上下文超长: {}",
                msg
            );
        }
        // 非模型错误（工具执行/参数等）一律不触发压缩重试
        let tool_err = super::super::ReactModelError::ToolExecution("context length".to_string());
        assert!(!is_context_length_error(&tool_err));
    }

    /// 计数压缩器：透传记录，仅统计调用次数（验证重试前确实执行了压缩）
    struct CountingCompressor {
        calls: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl crab_chatmodel::context::ContextCompressor for CountingCompressor {
        fn compress(
            &self,
            request: &crab_chatmodel::context::CompressRequest,
        ) -> crab_chatmodel::context::CompressResult {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let mut records = request.existing_short_memory_records.clone();
            records.extend(request.current_conversation_records.clone());
            crab_chatmodel::context::CompressResult {
                records_to_save: records,
            }
        }
        fn box_clone(&self) -> Box<dyn crab_chatmodel::context::ContextCompressor> {
            Box::new(Self {
                calls: self.calls.clone(),
            })
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn context_length_error_retries_once_after_compression() {
        let model = MockReactModel::with_script(vec![
            Err(ChatModelError::Model(
                "HTTP 400: {\"error\":{\"code\":\"context_length_exceeded\"}}".to_string(),
            )),
            Ok(AiAnswer::Text(crab_chatmodel::AiTextAnswer {
                content: "压缩后成功".to_string(),
                reasoning_content: None,
                input_token: None,
                output_token: None,
                cached_input_token: None,
                finish_reason: None,
                model: None,
            })),
        ]);
        let compress_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        model
            .context_manager
            .write()
            .await
            .set_compressor(Box::new(CountingCompressor {
                calls: compress_calls.clone(),
            }));
        let executed = Arc::new(std::sync::Mutex::new(Vec::new()));
        let engine = ReactFunctionCallTextBuilder::new()
            .max_time(5)
            .system_prompt("test prompt")
            .ai_model(Arc::new(model))
            .tool_categories(vec![recording_category(&["normalTool"], executed)])
            .conversation_id("conv-test")
            .agent_id("agent-test")
            .build()
            .await
            .expect("构建引擎失败");

        let result = engine
            .run_react("测试问题", Vec::new())
            .await
            .expect("上下文超长应压缩后重试成功");
        assert_eq!(result.content, "压缩后成功");
        assert!(
            compress_calls.load(std::sync::atomic::Ordering::SeqCst) >= 1,
            "重试前应执行一轮上下文压缩"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn context_length_error_retry_exhausted_returns_err() {
        // 压缩后重试仍超长：走原错误路径，不无限重试
        let model = MockReactModel::with_script(vec![
            Err(ChatModelError::Model(
                "HTTP 400: maximum context length exceeded".to_string(),
            )),
            Err(ChatModelError::Model(
                "HTTP 400: maximum context length exceeded".to_string(),
            )),
        ]);
        let compress_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        model
            .context_manager
            .write()
            .await
            .set_compressor(Box::new(CountingCompressor {
                calls: compress_calls.clone(),
            }));
        let executed = Arc::new(std::sync::Mutex::new(Vec::new()));
        let engine = ReactFunctionCallTextBuilder::new()
            .max_time(5)
            .system_prompt("test prompt")
            .ai_model(Arc::new(model))
            .tool_categories(vec![recording_category(&["normalTool"], executed)])
            .conversation_id("conv-test")
            .agent_id("agent-test")
            .build()
            .await
            .expect("构建引擎失败");

        let result = engine.run_react("测试问题", Vec::new()).await;
        assert!(result.is_err(), "压缩重试仍失败应走原错误路径");
        assert_eq!(
            compress_calls.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "首次请求失败后只压缩重试一次"
        );
    }
}
