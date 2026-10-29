use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::Mutex;
use tokio::task::JoinSet;
use tracing::{debug, error, info, warn};

use crab_chatmodel::{FunctionTool, ToolOutputEmitter};

use crate::entity::{
    CommonToolRunRequest, CommonToolRunResponse, ToolRunResultExecutionRequest,
};
use crate::protocol::InternalEvent;
use crate::tools::{LoadToolCategoryToolsTool, ToolCallAction, ToolCategory};

use super::{
    INTERNAL_CONVERSATION_ID_PARAM, MAX_ASYNC_TOOL_EXECUTION_MILLIS, MAX_DELEGATE_EXECUTION_MILLIS,
    ReactFunctionCallText, ReactModelError, ReactResult, ReactModel, ToolResolver,
};
use super::loop_engine::{new_uuid, preserve_tool_call_id};

impl ReactFunctionCallText {
    /// 工具开始/确认事件派发前的参数补充（如 localRunCommand 的脚本风险评估）
    ///
    /// 返回合并后的工具参数：补充字段随 TOOL_CALL_START / TOOL_PERMISSION_REQUEST
    /// 的 tool_args 一并推送前端，并作为执行参数传入工具。
    pub(super) async fn enrich_action_params(&self, action: &ToolCallAction) -> Value {
        let mut params = action.tool_params.clone();
        if action.parse_error.is_none() {
            if let Some(tool) = resolve_tool(&self.all_tool_map, &self.tool_resolver, &action.tool_name) {
                if let Some(extra) = tool.enrich_start_args(&params).await {
                    if let (Some(obj), Some(extra_obj)) = (params.as_object_mut(), extra.as_object()) {
                        for (k, v) in extra_obj {
                            obj.insert(k.clone(), v.clone());
                        }
                    }
                }
            }
        }
        params
    }

    /// 并行执行工具调用
    ///
    /// 对应 Java: `ReactFunctionCallText.executeActionsAsync()`
    ///
    /// 整批共享一个总超时与停止令牌：超时/停止/任务 panic 均为未能产出结果的
    /// 调用合成失败结果并照常派发 ToolCompleted，保证上下文消息配对完整。
    pub(super) async fn execute_actions_async(&self, actions: Vec<ToolCallAction>) -> Vec<ToolRunResultExecutionRequest> {
        let mut results: Vec<(usize, ToolRunResultExecutionRequest)> = Vec::with_capacity(actions.len());
        let mut join_set: JoinSet<(usize, ToolRunResultExecutionRequest)> = JoinSet::new();
        let mut task_indices: HashMap<tokio::task::Id, usize> = HashMap::new();

        for (i, action) in actions.iter().enumerate() {
            let exec_id = action.tool_call_id.clone();
            let tool_name = action.tool_name.clone();
            let raw_expression = action.raw_expression.clone();
            // 工具开始事件派发前的参数补充（如 localRunCommand 的脚本风险评估）：
            // 补充字段随 ToolStarted 的 tool_args 一并推送前端，并作为执行参数传入工具
            let tool_params = self.enrich_action_params(action).await;

            // 派发 ToolStarted 事件
            self.event_dispatcher.dispatch(&InternalEvent::tool_started(
                &self.conversation_id,
                Some(self.agent_id.clone()),
                &exec_id,
                &tool_name,
                tool_params.clone(),
                &raw_expression,
            ));

            // 参数 JSON 解析失败：不执行任务，直接合成失败结果反馈给模型
            if let Some(parse_error) = &action.parse_error {
                let result = build_tool_execution_request(
                    &exec_id,
                    &tool_name,
                    &tool_params,
                    &format!("参数 JSON 解析失败: {}", parse_error),
                    false,
                    None,
                );
                self.dispatch_tool_completed(&result);
                results.push((i, result));
                continue;
            }

            // 准备 spawn 所需的数据
            let ai_model = self.ai_model.clone();
            let all_tool_map = self.all_tool_map.clone();
            let tool_resolver = self.tool_resolver.clone();
            let conversation_id = self.conversation_id.clone();
            let loaded_tool_names = self.loaded_tool_names.clone();
            let tool_category_map = self.tool_category_map.clone();
            let stop_flag = self.external_stop_requested.clone();
            let tool_name_clone = tool_name.clone();
            let exec_id_clone = exec_id.clone();
            let tool_params_clone = tool_params.clone();

            // 工具流式输出发射器：工具执行期间通过任务上下文上报增量输出，
            // 转发为 ToolLogChunk（对外 TOOL_CALL_CHUNK）事件
            let emitter_dispatcher = self.event_dispatcher.clone();
            let emitter_conversation_id = self.conversation_id.clone();
            let emitter_agent_id = self.agent_id.clone();
            let emitter_tool_call_id = exec_id.clone();
            let emitter_tool_name = tool_name.clone();
            let output_emitter: ToolOutputEmitter = Arc::new(move |delta: &str, stream_type: &str| {
                emitter_dispatcher.dispatch(&InternalEvent::tool_log_chunk(
                    emitter_conversation_id.clone(),
                    Some(emitter_agent_id.clone()),
                    emitter_tool_call_id.clone(),
                    emitter_tool_name.clone(),
                    delta,
                    crate::protocol::ToolLogStreamType::from(stream_type),
                ));
            });

            let abort_handle = join_set.spawn(async move {
                let tool_req = CommonToolRunRequest {
                    tool_name: tool_name_clone.clone(),
                    tool_params: tool_params_clone.clone(),
                    ori_content: raw_expression.clone(),
                    execution_id: exec_id_clone.clone(),
                };

                let response = if stop_flag.load(std::sync::atomic::Ordering::Relaxed) {
                    CommonToolRunResponse::new(
                        format!("[{}] 已停止执行", tool_name_clone),
                        false,
                    )
                } else {
                    crab_chatmodel::scope_tool_output_emitter(
                        output_emitter,
                        execute_tool_request(
                            &ai_model,
                            &all_tool_map,
                            &tool_resolver,
                            &conversation_id,
                            &loaded_tool_names,
                            &tool_category_map,
                            &tool_req,
                        ),
                    )
                    .await
                };

                let result = build_tool_execution_request(
                    &exec_id_clone,
                    &tool_name_clone,
                    &tool_params_clone,
                    &response.result,
                    response.success,
                    response.executor_id.as_deref(),
                )
                .with_images(response.images);

                (i, result)
            });
            task_indices.insert(abort_handle.id(), i);
        }

        // 等待所有任务完成：整批总超时 + 停止令牌取消
        let cancel_token = self.cancel_token();
        let deadline = tokio::time::Instant::now() + Duration::from_millis(MAX_ASYNC_TOOL_EXECUTION_MILLIS);
        let mut timed_out = false;
        let mut cancelled = false;
        let mut panic_reasons: HashMap<usize, String> = HashMap::new();

        loop {
            tokio::select! {
                biased;
                item = join_set.join_next_with_id() => {
                    match item {
                        Some(Ok((task_id, (i, result)))) => {
                            task_indices.remove(&task_id);
                            // 派发 ToolCompleted 事件
                            self.dispatch_tool_completed(&result);
                            results.push((i, result));
                        }
                        Some(Err(e)) => {
                            error!("工具执行任务异常: {}", e);
                            if let Some(i) = task_indices.remove(&e.id()) {
                                panic_reasons.insert(i, e.to_string());
                            }
                        }
                        None => break,
                    }
                }
                _ = cancel_token.cancelled() => {
                    cancelled = true;
                    join_set.abort_all();
                    warn!("工具执行被停止请求取消");
                    break;
                }
                _ = tokio::time::sleep_until(deadline) => {
                    timed_out = true;
                    join_set.abort_all();
                    warn!("工具执行整批超时");
                    break;
                }
            }
        }

        // 为未能产出结果的调用合成失败结果并照常派发事件，
        // 保证 assistant tool_calls 消息与 tool 结果消息配对完整
        let done: HashSet<usize> = results.iter().map(|(i, _)| *i).collect();
        for (i, action) in actions.iter().enumerate() {
            if done.contains(&i) {
                continue;
            }
            let reason = if let Some(panic_reason) = panic_reasons.get(&i) {
                format!("[{}] 工具执行异常: {}", action.tool_name, panic_reason)
            } else if cancelled || self.is_stop_requested() {
                format!("[{}] 已停止执行", action.tool_name)
            } else if timed_out {
                format!("[{}] 工具执行超时", action.tool_name)
            } else {
                format!("[{}] 工具执行异常", action.tool_name)
            };
            let result = build_tool_execution_request(
                &action.tool_call_id,
                &action.tool_name,
                &action.tool_params,
                &reason,
                false,
                None,
            );
            self.dispatch_tool_completed(&result);
            results.push((i, result));
        }

        // 按原始 tool_calls 顺序排序
        results.sort_by_key(|(i, _)| *i);

        results.into_iter().map(|(_, r)| r).collect()
    }

    /// 派生委派任务（Delegate 组）
    ///
    /// 为每个 callSubAgent 调用派生独立 tokio 任务：任务仅持有依赖的 Arc 克隆，
    /// 不借用本级任何栈上状态；结果不写本级上下文（完成冒泡路径负责落库，
    /// 本步骤任务完成后仅记日志）。`_conversationId` 参数由 `execute_tool_request`
    /// 注入本级会话 ID，作为子智能体的 parent_conversation_id 贯通。
    ///
    /// 兜底保障：启动前/运行中检查停止令牌，执行带总超时，panic 经监督任务捕获；
    /// 任何失败路径都会合成为失败完成回调，保证已挂起的父会话必定被唤醒，不允许永久挂起。
    pub(super) fn spawn_delegate_action(&self, action: &ToolCallAction) {
        // 派发 ToolStarted 事件（ToolCompleted 由完成冒泡路径负责，此处不派发）
        self.event_dispatcher.dispatch(&InternalEvent::tool_started(
            &self.conversation_id,
            Some(self.agent_id.clone()),
            &action.tool_call_id,
            &action.tool_name,
            action.tool_params.clone(),
            &action.raw_expression,
        ));

        let ai_model = self.ai_model.clone();
        let all_tool_map = self.all_tool_map.clone();
        let tool_resolver = self.tool_resolver.clone();
        let conversation_id = self.conversation_id.clone();
        let loaded_tool_names = self.loaded_tool_names.clone();
        let tool_category_map = self.tool_category_map.clone();
        let tool_call_id = action.tool_call_id.clone();
        let tool_name = action.tool_name.clone();
        let tool_params = action.tool_params.clone();
        let raw_expression = action.raw_expression.clone();
        let completion_handler = self.delegate_completion_handler.clone();
        let cancel_token = self.cancel_token();
        let stop_flag = self.external_stop_requested.clone();
        let sub_agent_id = action
            .tool_params
            .get("sub_agent_id")
            .or_else(|| action.tool_params.get("subAgentId"))
            .and_then(|v| v.as_str())
            .map(String::from);

        let exec_tool_name = tool_name.clone();
        let exec_tool_call_id = tool_call_id.clone();
        let exec_conversation_id = conversation_id.clone();
        let task = tokio::spawn(async move {
            let tool_req = CommonToolRunRequest {
                tool_name: exec_tool_name.clone(),
                tool_params,
                ori_content: raw_expression,
                execution_id: exec_tool_call_id,
            };

            // 启动前停止检查
            if stop_flag.load(std::sync::atomic::Ordering::Relaxed) {
                return CommonToolRunResponse::error(format!("[{}] 已停止执行", exec_tool_name));
            }

            // 运行中停止取消 + 整次执行总超时
            tokio::select! {
                _ = cancel_token.cancelled() => {
                    CommonToolRunResponse::error(format!("[{}] 已停止执行", exec_tool_name))
                }
                response = tokio::time::timeout(
                    Duration::from_millis(MAX_DELEGATE_EXECUTION_MILLIS),
                    execute_tool_request(
                        &ai_model,
                        &all_tool_map,
                        &tool_resolver,
                        &exec_conversation_id,
                        &loaded_tool_names,
                        &tool_category_map,
                        &tool_req,
                    ),
                ) => {
                    match response {
                        Ok(r) => r,
                        Err(_) => CommonToolRunResponse::error(format!(
                            "[{}] 委派任务执行超时",
                            exec_tool_name
                        )),
                    }
                }
            }
        });

        // 监督任务：捕获 panic/异常终止，任何路径都触发完成回调唤醒父会话
        tokio::spawn(async move {
            let response = match task.await {
                Ok(response) => response,
                Err(e) => {
                    error!(
                        "委派任务异常终止: toolCallId={}, tool={}, 原因={}",
                        tool_call_id, tool_name, e
                    );
                    CommonToolRunResponse::error(format!(
                        "[{}] 委派任务执行异常: {}",
                        tool_name, e
                    ))
                }
            };

            if response.success {
                info!(
                    "委派任务完成: toolCallId={}, tool={}, 结果长度={}",
                    tool_call_id,
                    tool_name,
                    response.result.len()
                );
            } else {
                warn!(
                    "委派任务失败: toolCallId={}, tool={}, 原因={}",
                    tool_call_id, tool_name, response.result
                );
            }

            // 完成冒泡回调（由上层实现：结果落父级会话 + 未决重算 + 父级重建）
            if let Some(handler) = completion_handler {
                handler(super::DelegateCompletion {
                    parent_conversation_id: conversation_id,
                    tool_call_id,
                    tool_name,
                    sub_agent_id,
                    result: response.result,
                    success: response.success,
                });
            }
        });
    }

    /// 派发 ToolCompleted 事件
    fn dispatch_tool_completed(&self, request: &ToolRunResultExecutionRequest) {
        let message_id = format!("tool-result:{}", new_uuid());
        self.event_dispatcher.dispatch(&InternalEvent::tool_completed(
            &self.conversation_id,
            Some(self.agent_id.clone()),
            &request.id,
            &request.tool_name,
            request.params.clone(),
            request.result(),
            request.success(),
            &message_id,
        ));
    }

    /// 解析工具调用
    ///
    /// 对应 Java: `ReactFunctionCallText.parseToolCalls()`
    pub(super) async fn parse_tool_calls(
        &self,
        tool_calls: &[crab_chatmodel::ToolCall],
    ) -> ReactResult<Vec<ToolCallAction>> {
        if tool_calls.is_empty() {
            return Err(ReactModelError::InvalidArgument("tool_calls 不能为空".to_string()));
        }

        let mut actions = Vec::new();
        let mut used_tool_call_ids = HashSet::new();

        for (i, tool_call) in tool_calls.iter().enumerate() {
            let tool_name = &tool_call.function.name;
            if tool_name.is_empty() {
                return Err(ReactModelError::InvalidArgument(
                    "模型返回的 tool_call 缺少工具名称".to_string(),
                ));
            }

            let raw_arguments = if tool_call.function.arguments.is_empty() {
                "{}"
            } else {
                &tool_call.function.arguments
            };

            let (params, parse_error) = match serde_json::from_str::<Value>(raw_arguments) {
                Ok(value) => (value, None),
                Err(e) => {
                    warn!(
                        "工具参数 JSON 解析失败: tool={}, arguments={}, 原因={}",
                        tool_name, raw_arguments, e
                    );
                    (json!({}), Some(e.to_string()))
                }
            };

            let tool_call_id = preserve_tool_call_id(&tool_call.id, i, &mut used_tool_call_ids);

            // 构建规范化 toolCall JSON
            let normalized = json!({
                "id": tool_call_id,
                "type": "function",
                "function": {
                    "name": tool_name,
                    "arguments": raw_arguments,
                }
            });

            let action = ToolCallAction::new(
                tool_call_id,
                tool_name.clone(),
                params,
                normalized.to_string(),
            );
            actions.push(match parse_error {
                Some(err) => action.with_parse_error(err),
                None => action,
            });
        }

        if actions.is_empty() {
            return Err(ReactModelError::InvalidArgument("tool_calls 不能为空".to_string()));
        }

        Ok(actions)
    }

    /// 构建助手工具调用消息
    ///
    /// 对应 Java: `ReactFunctionCallText.buildAssistantToolCalls()`
    pub(super) fn build_assistant_tool_calls(&self, actions: &[ToolCallAction]) -> Vec<crab_chatmodel::ToolCall> {
        actions
            .iter()
            .filter_map(|action| {
                serde_json::from_str::<crab_chatmodel::ToolCall>(&action.raw_expression).ok()
            })
            .collect()
    }
}

// ─── 辅助函数 ────────────────────────────────────────────────

/// 独立执行单个工具调用（无状态确认重建路径）
///
/// 注入 `_conversationId` 参数并完成参数校验后执行工具。
/// 供挂起确认后的无状态恢复路径执行已确认的工具调用：
/// 该调用在挂起前已派发 TOOL_PERMISSION_REQUEST，恢复时不经过引擎批执行。
pub async fn execute_tool_action(
    tool: &Arc<dyn FunctionTool>,
    conversation_id: &str,
    params: Value,
) -> crab_chatmodel::FunctionToolResult {
    if !params.is_object() {
        warn!(
            "工具参数不是 JSON 对象，按参数非法处理: tool={}, params={}",
            tool.name(),
            params
        );
        return crab_chatmodel::FunctionToolResult::failure(
            "参数校验失败: 工具参数必须是 JSON 对象".to_string(),
            "reactFunctionCall",
        );
    }
    let mut scoped_params = params;
    if let Some(obj) = scoped_params.as_object_mut() {
        obj.insert(
            INTERNAL_CONVERSATION_ID_PARAM.to_string(),
            json!(conversation_id),
        );
    }
    coerce_param_types(tool.as_ref(), &mut scoped_params);
    if let Err(e) = validate_params(tool.as_ref(), &scoped_params) {
        return crab_chatmodel::FunctionToolResult::failure(
            format!("参数校验失败: {}", e),
            "reactFunctionCall",
        );
    }
    tool.execute(scoped_params).await
}

/// 构建工具执行结果请求
///
/// 对应 Java: `ReactFunctionCallText.buildToolExecutionRequest()`
fn build_tool_execution_request(
    exec_id: &str,
    tool_name: &str,
    tool_params: &Value,
    single_result: &str,
    success: bool,
    executor_id: Option<&str>,
) -> ToolRunResultExecutionRequest {
    let result = format!("[{}] {}", tool_name, if single_result.is_empty() { "" } else { single_result });
    if let Some(eid) = executor_id {
        ToolRunResultExecutionRequest::with_executor(exec_id, tool_name, tool_params.clone(), result, success, eid)
    } else {
        ToolRunResultExecutionRequest::new(exec_id, tool_name, tool_params.clone(), result, success)
    }
}

/// 执行工具请求
///
/// 对应 Java: `ReactFunctionCallText.executeToolRequest()`
async fn execute_tool_request(
    ai_model: &Arc<dyn ReactModel>,
    all_tool_map: &HashMap<String, Arc<dyn FunctionTool>>,
    tool_resolver: &ToolResolver,
    conversation_id: &str,
    _loaded_tool_names: &Arc<Mutex<HashSet<String>>>,
    tool_category_map: &HashMap<String, ToolCategory>,
    tool_req: &CommonToolRunRequest,
) -> CommonToolRunResponse {
    // 先尝试内部工具 (loadToolCategoryTools)
    if let Some(response) = execute_internal_tool(
        tool_category_map,
        ai_model,
        _loaded_tool_names,
        &tool_req.tool_name,
        &tool_req.tool_params,
    )
    .await
    {
        return response;
    }

    // 解析工具
    let tool_name = tool_req.tool_name.trim();
    let tool = resolve_tool(all_tool_map, tool_resolver, tool_name);

    let tool = match tool {
        Some(t) => t,
        None => return CommonToolRunResponse::error(format!("错误，未知工具: {}", tool_name)),
    };

    // 准备参数
    if !tool_req.tool_params.is_object() {
        warn!(
            "工具参数不是 JSON 对象，按参数非法处理: tool={}, params={}",
            tool_name, tool_req.tool_params
        );
        return CommonToolRunResponse::error(format!(
            "参数校验失败: 工具 {} 的参数必须是 JSON 对象",
            tool_name
        ));
    }
    let mut scoped_params = tool_req.tool_params.clone();

    // 添加 conversationId 参数
    if let Some(obj) = scoped_params.as_object_mut() {
        obj.insert(
            INTERNAL_CONVERSATION_ID_PARAM.to_string(),
            json!(conversation_id),
        );
    }

    // 模型可能把数组/对象等参数以 JSON 字符串形式双重编码，先按声明类型矫正
    coerce_param_types(tool.as_ref(), &mut scoped_params);

    // 参数校验
    if let Err(e) = validate_params(tool.as_ref(), &scoped_params) {
        return CommonToolRunResponse::error(format!("参数校验失败: {}", e));
    }

    // 执行工具
    match tool.execute(scoped_params).await {
        result if result.success => {
            CommonToolRunResponse::success(result.result).with_images(result.images)
        }
        result => CommonToolRunResponse::error(result.result),
    }
}

/// 执行内部工具
///
/// 对应 Java: `ReactFunctionCallText.executeInternalTool()`
async fn execute_internal_tool(
    tool_category_map: &HashMap<String, ToolCategory>,
    ai_model: &Arc<dyn ReactModel>,
    loaded_tool_names: &Arc<Mutex<HashSet<String>>>,
    tool_name: &str,
    tool_params: &Value,
) -> Option<CommonToolRunResponse> {
    let normalized = tool_name.trim();
    if normalized == LoadToolCategoryToolsTool::FUNCTION_NAME {
        let category_id = tool_params
            .get("categoryId")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        return Some(handle_load_tool_category_tools_static(
            tool_category_map,
            ai_model,
            loaded_tool_names,
            category_id,
        )
        .await);
    }
    None
}

/// 处理加载分类工具 (静态方法)
pub(crate) async fn handle_load_tool_category_tools_static(
    tool_category_map: &HashMap<String, ToolCategory>,
    ai_model: &Arc<dyn ReactModel>,
    loaded_tool_names: &Arc<Mutex<HashSet<String>>>,
    category_id: &str,
) -> CommonToolRunResponse {
    let normalized = category_id.trim();
    let category = match tool_category_map.get(normalized) {
        Some(c) => c.clone(),
        None => {
            return CommonToolRunResponse::error(format!(
                "未找到工具分类: categoryId={}",
                category_id
            ))
        }
    };

    // 循环外持锁，保证整个分类的工具安装原子性
    let merge_lock = ai_model.tmp_tools_merge_lock().await;
    let _merge_lock = merge_lock.lock().await;

    debug!(
        "[loadToolCategoryTools] 开始加载分类: categoryId={}, 分类工具数={}, loaded_tool_names 已有数={}",
        category_id,
        category.tools.len(),
        loaded_tool_names.lock().await.len(),
    );

    let mut newly_loaded: Vec<String> = Vec::new();
    for definition in &category.tools {
        let tool_name = definition.tool_name.trim();
        if tool_name.is_empty() {
            continue;
        }

        let loaded = loaded_tool_names.lock().await;
        if loaded.contains(tool_name) {
            debug!(
                "[loadToolCategoryTools] 跳过已加载工具: tool={}, categoryId={}",
                tool_name, category_id,
            );
            continue;
        }
        drop(loaded);

        // 安装临时工具
        let mut merged: Vec<Arc<dyn FunctionTool>> = Vec::new();
        let mut names: HashSet<String> = HashSet::new();

        let tmp_tools = ai_model.get_tmp_function_tools().await;
        debug!(
            "[loadToolCategoryTools] 安装前 tmp_function_tools 大小={}, 工具名={}, categoryId={}, 当前 tmp_tools={:?}",
            tmp_tools.len(),
            tool_name,
            category_id,
            tmp_tools.iter().map(|t| t.name().to_string()).collect::<Vec<_>>(),
        );

        for tmp_tool in &tmp_tools {
            let name = tmp_tool.name().trim();
            if !name.is_empty() && names.insert(name.to_string()) {
                merged.push(tmp_tool.clone());
            }
        }

        if names.insert(tool_name.to_string()) {
            merged.push(definition.tool.clone());
        }

        debug!(
            "[loadToolCategoryTools] 安装后 merged 大小={}, 新增工具={}, categoryId={}",
            merged.len(),
            tool_name,
            category_id,
        );

        ai_model.set_tmp_function_tools(merged).await;

        let mut loaded = loaded_tool_names.lock().await;
        loaded.insert(tool_name.to_string());
        newly_loaded.push(tool_name.to_string());
    }

    // 加载完成后，检查 tmp_function_tools 的内容
    let final_tmp = ai_model.get_tmp_function_tools().await;
    let final_names: Vec<String> = final_tmp.iter().map(|t| t.name().to_string()).collect();
    let loaded_count = loaded_tool_names.lock().await.len();
    debug!(
        "[loadToolCategoryTools] 加载完成: categoryId={}, 新增工具数={}, loaded_tool_names 总数={}, tmp_function_tools 工具列表={:?}",
        category_id,
        newly_loaded.len(),
        loaded_count,
        final_names,
    );

    let resolved_id = if !category.category_id.trim().is_empty() {
        category.category_id.trim()
    } else {
        category.name.trim()
    };

    if newly_loaded.is_empty() {
        let mut msg = format!("分类 {} 的工具此前已全部加载，无新增工具", resolved_id);
        if let Some(notice) = &category.load_notice {
            msg.push_str("。\n");
            msg.push_str(notice);
        }
        CommonToolRunResponse::success(msg)
    } else {
        let mut msg = format!(
            "已加载分类 {} 下工具：{}",
            resolved_id,
            newly_loaded.join(", ")
        );
        if let Some(notice) = &category.load_notice {
            msg.push_str("。\n");
            msg.push_str(notice);
        }
        CommonToolRunResponse::success(msg)
    }
}

/// 解析工具
///
/// 对应 Java: `ReactFunctionCallText.resolveTool()`
fn resolve_tool(
    all_tool_map: &HashMap<String, Arc<dyn FunctionTool>>,
    tool_resolver: &ToolResolver,
    tool_name: &str,
) -> Option<Arc<dyn FunctionTool>> {
    let normalized = tool_name.trim();
    if normalized.is_empty() {
        return None;
    }

    if let Some(tool) = all_tool_map.get(normalized) {
        return Some(tool.clone());
    }

    tool_resolver(normalized)
}

/// 参数类型矫正
///
/// 部分模型会把数组/对象/数值参数以 JSON 字符串形式传递（双重编码），
/// 导致类型校验失败且远端服务（如 MCP Server）也无法识别。
/// 执行前按工具声明的参数类型尝试将字符串解析还原为目标类型；
/// 解析失败或还原后类型仍不匹配时保持原值，交由校验报错反馈给模型。
fn coerce_param_types(tool: &dyn FunctionTool, params: &mut Value) {
    let Some(obj) = params.as_object_mut() else {
        return;
    };
    for param in tool.parameters() {
        let Some(value) = obj.get_mut(&param.name) else {
            continue;
        };
        let Some(s) = value.as_str() else {
            continue;
        };
        let normalized = param.r#type.trim().to_lowercase();
        let parsed = match normalized.as_str() {
            "array" | "list" | "object" | "map" => serde_json::from_str::<Value>(s).ok(),
            "number" => s.trim().parse::<f64>().ok().map(|n| json!(n)),
            "integer" | "int" | "long" => s.trim().parse::<i64>().ok().map(|n| json!(n)),
            "boolean" | "bool" => match s.trim().to_lowercase().as_str() {
                "true" => Some(json!(true)),
                "false" => Some(json!(false)),
                _ => None,
            },
            _ => None,
        };
        if let Some(v) = parsed {
            if is_param_type_compatible(&v, &param.r#type) {
                debug!(
                    "[coerce_param_types] 工具 {} 参数 {} 由字符串还原为 {}",
                    tool.name(),
                    param.name,
                    param.r#type
                );
                *value = v;
            }
        }
    }
}

/// 参数校验
///
/// 对应 Java: `ReactFunctionCallText.validateParams()`
fn validate_params(tool: &dyn FunctionTool, params: &Value) -> Result<(), String> {
    let parameters = tool.parameters();
    for param in &parameters {
        let param_name = &param.name;

        let actual_value = match params.get(param_name) {
            Some(value) if !value.is_null() => value,
            _ => {
                if param.required == Some(true) {
                    return Err(format!(
                        "{} 缺少必填参数 {}",
                        tool.name(),
                        param_name
                    ));
                }
                continue;
            }
        };

        if param.required == Some(true) && !param.allow_empty {
            if let Some(s) = actual_value.as_str() {
                if s.trim().is_empty() {
                    return Err(format!(
                        "{} 参数 {} 不能为空字符串",
                        tool.name(),
                        param_name
                    ));
                }
            }
        }

        if !is_param_type_compatible(actual_value, &param.r#type) {
            return Err(format!(
                "错误，工具 {} 参数 {} 类型不符合约定，期望: {}",
                tool.name(),
                param_name,
                param.r#type
            ));
        }
    }

    Ok(())
}

/// 检查参数类型是否兼容
///
/// 对应 Java: `ReactFunctionCallText.isParamTypeCompatible()`
fn is_param_type_compatible(value: &Value, expected_type: &str) -> bool {
    if expected_type.trim().is_empty() {
        return true;
    }

    let normalized = expected_type.trim().to_lowercase();
    match normalized.as_str() {
        "string" => value.is_string(),
        "number" => value.is_number(),
        "integer" | "int" | "long" => {
            value.is_i64()
                || value.is_u64()
                || value.as_f64().map(|f| f.fract() == 0.0).unwrap_or(false)
        }
        "boolean" | "bool" => value.is_boolean(),
        "array" | "list" => value.is_array(),
        "object" | "map" => value.is_object(),
        _ => true,
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crab_chatmodel::{FunctionToolParam, FunctionToolResult};

    struct StubTool {
        params: Vec<FunctionToolParam>,
    }

    #[async_trait::async_trait]
    impl FunctionTool for StubTool {
        fn name(&self) -> &str {
            "stub"
        }

        fn description(&self) -> &str {
            "stub"
        }

        fn parameters(&self) -> Vec<FunctionToolParam> {
            self.params.clone()
        }

        async fn execute(&self, _arguments: Value) -> FunctionToolResult {
            FunctionToolResult::success("ok", "stub")
        }
    }

    fn stub_tool(params: Vec<FunctionToolParam>) -> StubTool {
        StubTool { params }
    }

    #[test]
    fn test_coerce_stringified_array_and_object() {
        let tool = stub_tool(vec![
            FunctionToolParam::new("data", "array", Some(true), ""),
            FunctionToolParam::new("options", "object", Some(false), ""),
        ]);
        let mut params = json!({
            "data": "[{\"name\": \"Rust\", \"value\": 8}]",
            "options": "{\"color\": \"red\"}",
        });
        coerce_param_types(&tool, &mut params);
        assert!(params["data"].is_array());
        assert_eq!(params["data"][0]["name"], "Rust");
        assert!(params["options"].is_object());
        assert_eq!(params["options"]["color"], "red");
        assert!(validate_params(&tool, &params).is_ok());
    }

    #[test]
    fn test_coerce_stringified_number_and_boolean() {
        let tool = stub_tool(vec![
            FunctionToolParam::new("count", "integer", Some(false), ""),
            FunctionToolParam::new("ratio", "number", Some(false), ""),
            FunctionToolParam::new("flag", "boolean", Some(false), ""),
        ]);
        let mut params = json!({
            "count": "42",
            "ratio": "0.5",
            "flag": "true",
        });
        coerce_param_types(&tool, &mut params);
        assert_eq!(params["count"], json!(42));
        assert_eq!(params["ratio"], json!(0.5));
        assert_eq!(params["flag"], json!(true));
        assert!(validate_params(&tool, &params).is_ok());
    }

    #[test]
    fn test_coerce_keeps_unparseable_or_mismatched_values() {
        let tool = stub_tool(vec![
            FunctionToolParam::new("data", "array", Some(true), ""),
            FunctionToolParam::new("title", "string", Some(false), ""),
        ]);
        let mut params = json!({
            "data": "not json at all",
            "title": "[1, 2]",
        });
        coerce_param_types(&tool, &mut params);
        // 无法解析为数组：保持原值，交由 validate_params 报错
        assert_eq!(params["data"], json!("not json at all"));
        assert!(validate_params(&tool, &params).is_err());
        // string 类型参数即使内容像 JSON 也不做矫正
        assert_eq!(params["title"], json!("[1, 2]"));
    }

    #[test]
    fn test_coerce_mismatched_json_type_not_applied() {
        let tool = stub_tool(vec![FunctionToolParam::new("data", "array", Some(true), "")]);
        let mut params = json!({ "data": "{\"a\": 1}" });
        coerce_param_types(&tool, &mut params);
        // 字符串可解析为 JSON 但不是数组，不替换
        assert_eq!(params["data"], json!("{\"a\": 1}"));
    }
}
