use std::collections::HashSet;

use tracing::{error, info};

use crab_chatmodel::{AiAnswer, AgentUploadFile};

use crate::entity::{AiResultFunctionCall, QuestionStartExecutionRequest};
use crate::protocol::InternalEvent;
use crate::tools::ToolPermissionType;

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
                let error_msg = e.to_string();
                error!("ReAct 执行失败: {}", error_msg);
                ai_result.content = format!("错误: {}", error_msg);

                let error_id = new_uuid();
                self.event_dispatcher.dispatch(&InternalEvent::run_error(
                    &self.conversation_id,
                    &error_id,
                    error_msg,
                    Some("reActLoop".to_string()),
                ));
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
        // 添加背景知识（空时跳过，避免产生空的 assistant 消息）
        let background_know = self.background_know.read().await.clone();
        if !background_know.trim().is_empty() {
            let cm = self.ai_model.context_manager();
            cm.write().await.add_assistant_message(&background_know, None);
        }

        // 添加用户消息 (空 question 且无上传文件时跳过)
        if !question.trim().is_empty() || !upload_file_list.is_empty() {
            let cm = self.ai_model.context_manager();
            cm.write().await.add_user_message_with_files(question, &upload_file_list);
        }

        // 调用 AI 模型
        let ai_answer = self
            .ai_model
            .send_to_ai_stream(&self.conversation_id)
            .await?;

        // 处理 ReAct 循环
        self.process_structured_loop(ai_answer, ai_result).await;

        Ok(())
    }

    /// 处理结构化 ReAct 循环
    ///
    /// 对应 Java: `ReactFunctionCallText.processStructuredLoop()`
    pub(super) async fn process_structured_loop(&self, initial_answer: AiAnswer, ai_result: &mut AiResultFunctionCall) {
        let mut current_think_count: usize = 0;
        let mut current_ai_answer = Some(initial_answer);
        let mut iteration_exhausted = false;

        while current_think_count < self.max_time
            && current_ai_answer.is_some()
            && !self.is_stop_requested()
            && !self.awaiting_user_input.load(std::sync::atomic::Ordering::Relaxed)
            && !self.suspended.load(std::sync::atomic::Ordering::Relaxed)
        {
            let ai_answer = current_ai_answer.unwrap();
            let mut next_prompt: Option<String> = None;
            let mut continue_with_tool_results = false;

            match &ai_answer {
                AiAnswer::Tools(tools_answer) => {
                    match self.parse_tool_calls(&tools_answer.tool_calls).await {
                        Ok(tool_call_actions) => {
                            // 添加助手工具调用消息到上下文
                            let cm = self.ai_model.context_manager();
                            cm.write().await.add_assistant_tool_call_message(
                                &tools_answer.content,
                                self.build_assistant_tool_calls(&tool_call_actions),
                                tools_answer.reasoning_content.as_deref(),
                            );

                            // 处理工具调用
                            self.handle_tool_call_response(tool_call_actions).await;

                            // askUser 工具触发或挂起退出后立即结束循环
                            if self.awaiting_user_input.load(std::sync::atomic::Ordering::Relaxed)
                                || self.suspended.load(std::sync::atomic::Ordering::Relaxed)
                            {
                                break;
                            }
                            continue_with_tool_results = true;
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
                    // 添加助手消息到上下文
                    let cm = self.ai_model.context_manager();
                    cm.write().await.add_assistant_message(
                        &text_answer.content,
                        text_answer.reasoning_content.as_deref(),
                    );

                    let ai_response = preprocess_ai_response(&text_answer.content);

                    // 处理最终回答
                    self.handle_structured_decision_response(text_answer, ai_result, &ai_response);
                    return;
                }
            }

            // 检查剩余执行次数
            let remaining = self.max_time.saturating_sub(current_think_count + 1);
            if remaining <= 5 {
                if let Some(np) = next_prompt.take() {
                    next_prompt = Some(append_remaining_hint(np, remaining));
                }
            }
            if remaining == 0 {
                iteration_exhausted = true;
                break;
            }
            if self.is_stop_requested() {
                break;
            }

            // 循环中压缩上下文：防止长循环中工具结果无限累积撑爆上下文，
            // 压缩结果经 rebuild_chat_record_list 自动进入下一次 LLM 请求
            let cm = self.ai_model.context_manager();
            cm.write().await.compress_context_in_loop();

            // 请求下一轮 AI 回答
            current_ai_answer = Some(self.request_next_ai_answer(next_prompt, continue_with_tool_results).await);
            current_think_count += 1;
        }

        // 循环结束后的处理
        if self.is_stop_requested() {
            self.finalize_stopped_result(ai_result);
            ai_result.body_json = Some(self.ai_model.get_request_body());
            return;
        }

        if self.suspended.load(std::sync::atomic::Ordering::Relaxed) {
            ai_result.suspended = true;
            ai_result.body_json = Some(self.ai_model.get_request_body());
            info!(
                "ReAct 循环挂起退出（委派/无状态确认等待），conversationId={}",
                self.conversation_id
            );
            return;
        }

        if self.awaiting_user_input.load(std::sync::atomic::Ordering::Relaxed) {
            ai_result.awaiting_user_input = true;
            ai_result.body_json = Some(self.ai_model.get_request_body());
            info!(
                "askUser 已触发，ReactAgent 循环已暂停，conversationId={}",
                self.conversation_id
            );
            return;
        }

        if iteration_exhausted {
            ai_result.content = format!("已超过最大调用次数 {} 次，请重新提问", self.max_time);
            ai_result.body_json = Some(self.ai_model.get_request_body());
            error!("AI 请求内容: {}", self.ai_model.get_request_body());
        }
    }

    /// 请求下一轮 AI 回答
    ///
    /// 对应 Java: `ReactFunctionCallText.requestNextAiAnswer()`
    pub(super) async fn request_next_ai_answer(
        &self,
        next_prompt: Option<String>,
        continue_with_tool_results: bool,
    ) -> AiAnswer {
        if continue_with_tool_results {
            return self
                .ai_model
                .send_to_ai_stream(&self.conversation_id)
                .await
                .unwrap_or_else(|e| self.ai_request_failed(e));
        }

        if let Some(prompt) = next_prompt {
            let cm = self.ai_model.context_manager();
            cm.write().await.add_user_message_to_current(&prompt);
        }

        self.ai_model
            .send_to_ai_stream(&self.conversation_id)
            .await
            .unwrap_or_else(|e| self.ai_request_failed(e))
    }

    /// 循环中 AI 请求失败：记录日志并派发 run_error 事件，
    /// 错误文本作为最终回答返回，避免静默中断为空回答
    fn ai_request_failed(&self, e: crab_chatmodel::ChatModelError) -> AiAnswer {
        let error_msg = e.to_string();
        error!("ReAct 循环中 AI 请求失败: {}", error_msg);
        let error_id = new_uuid();
        self.event_dispatcher.dispatch(&InternalEvent::run_error(
            &self.conversation_id,
            &error_id,
            error_msg.clone(),
            None,
        ));
        AiAnswer::Text(crab_chatmodel::AiTextAnswer {
            content: format!("错误: {}", error_msg),
            reasoning_content: None,
            input_token: None,
            output_token: None,
            cached_input_token: None,
        })
    }

    /// 处理最终回答
    ///
    /// 对应 Java: `ReactFunctionCallText.handleStructuredDecisionResponse()`
    fn handle_structured_decision_response(
        &self,
        ai_answer: &crab_chatmodel::AiTextAnswer,
        ai_result: &mut AiResultFunctionCall,
        final_answer: &str,
    ) {
        ai_result.content = final_answer.to_string();
        ai_result.thought_content = ai_answer.reasoning_content.clone();
        ai_result.body_json = Some(self.ai_model.get_request_body());
        ai_result.input_token = ai_answer.input_token;
        ai_result.output_token = ai_answer.output_token;
        ai_result.cached_input_token = ai_answer.cached_input_token;
    }

    /// 处理工具调用响应
    ///
    /// 对应 Java: `ReactFunctionCallText.handleToolCallResponse()`
    ///
    /// 三组分组：Run（直接执行）/ Ask（权限确认）/ Delegate（callSubAgent 派生）。
    /// 含 Delegate 的批次在派生后挂起退出；无状态挂起模式下 Ask 组同样挂起退出。
    async fn handle_tool_call_response(&self, tool_call_actions: Vec<ToolCallAction>) {
        // 三组分组：Delegate（委派工具）、Ask（需用户确认）、Run（直接执行）
        let mut delegate_actions = Vec::new();
        let mut ask_actions = Vec::new();
        let mut run_actions = Vec::new();
        for action in tool_call_actions {
            if self.delegate_tool_names.contains(&action.tool_name) {
                delegate_actions.push(action);
            } else if matches!(
                self.tool_permission_checker
                    .as_ref()
                    .and_then(|checker| checker.get_permission(&action.tool_name)),
                Some(ToolPermissionType::Ask)
            ) {
                ask_actions.push(action);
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
        for result in &results {
            if result.tool_name == ASK_USER_TOOL_NAME {
                self.awaiting_user_input.store(true, std::sync::atomic::Ordering::Relaxed);
                continue;
            }
            let cm = self.ai_model.context_manager();
            cm.write()
                .await
                .add_tool_result_message(&result.id, &result.result, Some(&result.tool_name));
        }

        // 图片结果统一在所有工具结果消息之后写入图片上下文，
        // 避免多模态用户消息插入 tool 消息之间破坏 tool_calls 消息序列
        for result in &results {
            if result.tool_name == ASK_USER_TOOL_NAME || result.images.is_empty() {
                continue;
            }
            let cm = self.ai_model.context_manager();
            cm.write()
                .await
                .add_tool_result_images(&result.tool_name, &result.images);
        }

        // 挂起判定：有待派生的 Delegate，或无状态挂起模式下的 Ask 批次
        let suspend =
            !spawn_actions.is_empty() || (self.stateless_suspend && !ask_actions.is_empty());

        let mut pending_tool_call_ids: Vec<String> = Vec::new();

        // Ask 组：挂起场景下只派发确认事件（重建时按末条 assistant 消息推导未决集合）；
        // 非挂起场景维持内存版暂存 + 等待确认流程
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
    }
}

// ─── 辅助函数 ────────────────────────────────────────────────

/// 生成 UUID (无连字符)
pub(super) fn new_uuid() -> String {
    uuid::Uuid::new_v4().to_string().replace('-', "")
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

    // 去除 markdown 代码块标记
    let normalized = regex_first_replace(normalized, r"^(?:```|~~~)[^\n]*\n", "");
    let normalized = trim_end_code_fence(&normalized);

    // 修复 markdown 标题缺少空格
    let normalized = fix_markdown_headings(&normalized);

    normalized.trim().to_string()
}

/// 简单的正则首匹配替换 (避免引入 regex 依赖)
fn regex_first_replace(input: &str, _pattern: &str, replacement: &str) -> String {
    // 简化实现：去除开头的 ``` 或 ~~~ 行
    let trimmed = input.trim_start();
    if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
        if let Some(pos) = trimmed.find('\n') {
            return format!("{}{}", replacement, &trimmed[pos + 1..]);
        }
    }
    input.to_string()
}

/// 去除结尾的 markdown 代码块闭合标记 (``` 或 ~~~)
fn trim_end_code_fence(input: &str) -> String {
    let trimmed = input.trim_end();
    let fence = if trimmed.ends_with("```") {
        "```"
    } else if trimmed.ends_with("~~~") {
        "~~~"
    } else {
        return input.to_string();
    };

    let pattern = format!("\n{}", fence);
    if let Some(pos) = trimmed.rfind(&pattern) {
        return trimmed[..pos].to_string();
    }
    input.to_string()
}

/// 修复 markdown 标题缺少空格 (#标题 -> # 标题)
/// 注意：跳过 fenced code block 内的行，避免破坏代码内容。
fn fix_markdown_headings(input: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let mut in_code_block = false;
    for line in input.lines() {
        if line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~") {
            in_code_block = !in_code_block;
            result.push_str(line);
            result.push('\n');
            continue;
        }
        if !in_code_block {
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

/// 追加剩余执行次数提示
///
/// 对应 Java: `ReactFunctionCallText.appendRemainingExecutionsHint()`
fn append_remaining_hint(prompt: String, remaining: usize) -> String {
    let warning = format!(
        "注意：行动次数还剩 {} 次，超过后将停止当前思维链执行。未完成的任务请立即记录到备忘录，后续可通过定时任务继续执行。",
        remaining
    );
    format!("{}\n{}", prompt, warning)
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};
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
        tmp_tools: std::sync::Mutex<Vec<Arc<dyn FunctionTool>>>,
        merge_lock: Arc<Mutex<()>>,
    }

    impl MockReactModel {
        fn new() -> Self {
            Self {
                context_manager: Arc::new(RwLock::new(ChatContextManager::new())),
                tmp_tools: std::sync::Mutex::new(Vec::new()),
                merge_lock: Arc::new(Mutex::new(())),
            }
        }
    }

    #[async_trait::async_trait]
    impl ReactModel for MockReactModel {
        fn set_system(&self, _system: String) {}
        fn set_event_dispatcher(&self, _dispatcher: ChatModelEventDispatcher) {}
        fn set_enable_function_call(&self, _enable: bool) {}
        fn set_enable_thinking(&self, _enable: bool) {}
        fn set_enable_json_return(&self, _enable: bool) {}
        fn set_function_tools(&self, _tools: Vec<Arc<dyn FunctionTool>>) {}
        fn get_tmp_function_tools(&self) -> Vec<Arc<dyn FunctionTool>> {
            self.tmp_tools.lock().unwrap().clone()
        }
        fn set_tmp_function_tools(&self, tools: Vec<Arc<dyn FunctionTool>>) {
            *self.tmp_tools.lock().unwrap() = tools;
        }
        fn tmp_tools_merge_lock(&self) -> Arc<Mutex<()>> {
            self.merge_lock.clone()
        }
        fn context_manager(&self) -> Arc<RwLock<ChatContextManager>> {
            self.context_manager.clone()
        }
        async fn send_to_ai_stream(
            &self,
            _conversation_id: &str,
        ) -> Result<AiAnswer, ChatModelError> {
            Ok(AiAnswer::Text(crab_chatmodel::AiTextAnswer {
                content: "done".to_string(),
                reasoning_content: None,
                input_token: None,
                output_token: None,
                cached_input_token: None,
            }))
        }
        fn get_request_body(&self) -> String {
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

    // ─── 测试装配 ────────────────────────────────────────────

    struct EngineFixture {
        engine: ReactFunctionCallText,
        events: Arc<std::sync::Mutex<Vec<InternalEvent>>>,
        executed: Arc<std::sync::Mutex<Vec<String>>>,
    }

    #[allow(clippy::too_many_arguments)]
    fn build_engine(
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
        let category = ToolCategory {
            category_id: "test".to_string(),
            name: "test".to_string(),
            desc: String::new(),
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
            engine: builder.build().expect("构建引擎失败"),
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
        );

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
        );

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
        );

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
    async fn main_agent_ask_batch_keeps_in_memory_permission_flow() {
        let mut perms = HashMap::new();
        perms.insert("askTool".to_string(), ToolPermissionType::Ask);
        let fixture = build_engine(
            &["askTool"],
            Some(Arc::new(MapChecker { map: perms })),
            HashSet::new(),
            None,
            false,
        );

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
}
