use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::Mutex;
use tokio::task::JoinSet;
use tracing::{error, info, warn};

use crab_chatmodel::{FunctionTool, ToolOutputEmitter};

use crate::entity::{
    CommonToolRunRequest, CommonToolRunResponse, ToolRunResultExecutionRequest,
};
use crate::protocol::InternalEvent;
use crate::tools::{LoadToolCategoryToolsTool, ToolCallAction, ToolCategory};

use super::{
    INTERNAL_CONVERSATION_ID_PARAM, MAX_ASYNC_TOOL_EXECUTION_MILLIS, ReactFunctionCallText,
    ReactModelError, ReactResult, ReactModel, ToolResolver,
};
use super::loop_engine::{new_uuid, preserve_tool_call_id};

impl ReactFunctionCallText {
    /// 并行执行工具调用
    ///
    /// 对应 Java: `ReactFunctionCallText.executeActionsAsync()`
    pub(super) async fn execute_actions_async(&self, actions: Vec<ToolCallAction>) -> Vec<ToolRunResultExecutionRequest> {
        let mut results: Vec<(usize, ToolRunResultExecutionRequest)> = Vec::with_capacity(actions.len());
        let mut join_set: JoinSet<(usize, ToolRunResultExecutionRequest)> = JoinSet::new();

        for (i, action) in actions.iter().enumerate() {
            let exec_id = action.tool_call_id.clone();
            let tool_name = action.tool_name.clone();
            let raw_expression = action.raw_expression.clone();
            let tool_params = action.tool_params.clone();

            // 派发 ToolStarted 事件
            self.event_dispatcher.dispatch(&InternalEvent::tool_started(
                &self.conversation_id,
                Some(self.agent_id.clone()),
                &exec_id,
                &tool_name,
                tool_params.clone(),
                &raw_expression,
            ));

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
                    stream_type,
                ));
            });

            join_set.spawn(async move {
                let tool_req = CommonToolRunRequest {
                    r#type: "commonToolRunRequest".to_string(),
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
        }

        // 等待所有任务完成 (带超时)
        loop {
            match tokio::time::timeout(
                Duration::from_millis(MAX_ASYNC_TOOL_EXECUTION_MILLIS),
                join_set.join_next(),
            )
            .await
            {
                Ok(Some(Ok((i, result)))) => {
                    // 派发 ToolCompleted 事件
                    self.dispatch_tool_completed(&result);
                    results.push((i, result));
                }
                Ok(Some(Err(e))) => {
                    error!("工具执行任务异常: {}", e);
                }
                Ok(None) => break,
                Err(_) => {
                    // 超时
                    join_set.abort_all();
                    warn!("工具执行超时");
                    break;
                }
            }
        }

        // 对超时/异常导致未返回结果的工具调用，补失败结果并派发 ToolCompleted，
        // 避免上下文中出现“有 tool_calls 无 tool 响应”的悬挂调用
        let completed_indices: HashSet<usize> = results.iter().map(|(i, _)| *i).collect();
        for (i, action) in actions.iter().enumerate() {
            if !completed_indices.contains(&i) {
                let failure = build_tool_execution_request(
                    &action.tool_call_id,
                    &action.tool_name,
                    &action.tool_params,
                    "工具执行超时或异常，未返回结果",
                    false,
                    None,
                );
                self.dispatch_tool_completed(&failure);
                results.push((i, failure));
            }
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

        tokio::spawn(async move {
            let tool_req = CommonToolRunRequest {
                r#type: "commonToolRunRequest".to_string(),
                tool_name: tool_name.clone(),
                tool_params,
                ori_content: raw_expression,
                execution_id: tool_call_id.clone(),
            };

            let response = execute_tool_request(
                &ai_model,
                &all_tool_map,
                &tool_resolver,
                &conversation_id,
                &loaded_tool_names,
                &tool_category_map,
                &tool_req,
            )
            .await;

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
                let sub_agent_id = tool_req
                    .tool_params
                    .get("sub_agent_id")
                    .or_else(|| tool_req.tool_params.get("subAgentId"))
                    .and_then(|v| v.as_str())
                    .map(String::from);
                handler(super::DelegateCompletion {
                    parent_conversation_id: conversation_id.clone(),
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
            &request.result,
            request.success,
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

            let params: Value = serde_json::from_str(raw_arguments).unwrap_or_else(|_| json!({}));

            let tool_call_id = preserve_tool_call_id(&tool_call.id, i, &mut used_tool_call_ids);

            // 构建规范化 toolCall JSON
            let normalized = json!({
                "id": tool_call_id,
                "type": "function",
                "function": {
                    "name": tool_name,
                    "arguments": params.to_string(),
                }
            });

            actions.push(ToolCallAction::new(
                tool_call_id,
                tool_name.clone(),
                params,
                normalized.to_string(),
            ));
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

    /// 处理加载分类工具
    ///
    /// 对应 Java: `ReactFunctionCallText.handleLoadToolCategoryTools()`
    pub(super) async fn handle_load_tool_category_tools(&self, category_id: &str) -> Result<(), String> {
        let category = self.resolve_category(category_id);
        let category = category.ok_or_else(|| format!("未找到工具分类: categoryId={}", category_id))?;

        for definition in &category.tools {
            let tool_name = definition.tool_name.trim();
            if tool_name.is_empty() {
                continue;
            }

            let loaded = self.loaded_tool_names.lock().await;
            if loaded.contains(tool_name) {
                continue;
            }
            drop(loaded);

            // 安装临时工具
            self.install_tmp_tool(tool_name, &definition.tool).await;

            let mut loaded = self.loaded_tool_names.lock().await;
            loaded.insert(tool_name.to_string());
        }

        Ok(())
    }

    /// 安装临时工具到模型
    ///
    /// 对应 Java: `ReactFunctionCallText.installTmpTool()`
    async fn install_tmp_tool(&self, tool_name: &str, tool: &Arc<dyn FunctionTool>) {
        let merge_lock = self.ai_model.tmp_tools_merge_lock();
        let _merge_lock = merge_lock.lock().await;

        let mut merged: Vec<Arc<dyn FunctionTool>> = Vec::new();
        let mut names: HashSet<String> = HashSet::new();

        let tmp_tools = self.ai_model.get_tmp_function_tools();
        for tmp_tool in &tmp_tools {
            let name = tmp_tool.name().trim();
            if name.is_empty() {
                continue;
            }
            if names.insert(name.to_string()) {
                merged.push(tmp_tool.clone());
            }
        }

        if names.insert(tool_name.to_string()) {
            merged.push(tool.clone());
        }

        self.ai_model.set_tmp_function_tools(merged);
    }

    /// 解析工具分类
    ///
    /// 对应 Java: `ReactFunctionCallText.resolveCategory()`
    fn resolve_category(&self, category_id: &str) -> Option<ToolCategory> {
        let normalized = category_id.trim();
        if normalized.is_empty() {
            return None;
        }
        self.tool_category_map.get(normalized).cloned()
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
    let mut scoped_params = if params.is_object() {
        params
    } else {
        json!({})
    };
    if let Some(obj) = scoped_params.as_object_mut() {
        obj.insert(
            INTERNAL_CONVERSATION_ID_PARAM.to_string(),
            json!(conversation_id),
        );
    }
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
    let mut scoped_params = if tool_req.tool_params.is_object() {
        tool_req.tool_params.clone()
    } else {
        json!({})
    };

    // 添加 conversationId 参数
    if let Some(obj) = scoped_params.as_object_mut() {
        obj.insert(
            INTERNAL_CONVERSATION_ID_PARAM.to_string(),
            json!(conversation_id),
        );
    }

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
async fn handle_load_tool_category_tools_static(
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
    let merge_lock = ai_model.tmp_tools_merge_lock();
    let _merge_lock = merge_lock.lock().await;

    let mut newly_loaded: Vec<String> = Vec::new();
    for definition in &category.tools {
        let tool_name = definition.tool_name.trim();
        if tool_name.is_empty() {
            continue;
        }

        let loaded = loaded_tool_names.lock().await;
        if loaded.contains(tool_name) {
            continue;
        }
        drop(loaded);

        // 安装临时工具
        let mut merged: Vec<Arc<dyn FunctionTool>> = Vec::new();
        let mut names: HashSet<String> = HashSet::new();

        let tmp_tools = ai_model.get_tmp_function_tools();
        for tmp_tool in &tmp_tools {
            let name = tmp_tool.name().trim();
            if !name.is_empty() && names.insert(name.to_string()) {
                merged.push(tmp_tool.clone());
            }
        }

        if names.insert(tool_name.to_string()) {
            merged.push(definition.tool.clone());
        }

        ai_model.set_tmp_function_tools(merged);

        let mut loaded = loaded_tool_names.lock().await;
        loaded.insert(tool_name.to_string());
        newly_loaded.push(tool_name.to_string());
    }

    let resolved_id = if !category.category_id.trim().is_empty() {
        category.category_id.trim()
    } else {
        category.name.trim()
    };

    let message = if newly_loaded.is_empty() {
        format!("分类 {} 的工具此前已全部加载，无新增工具", resolved_id)
    } else {
        format!(
            "已加载分类 {} 下工具：{}",
            resolved_id,
            newly_loaded.join(", ")
        )
    };

    // 本地执行分类：附加当前执行环境信息，避免首次命令语法错误
    let message = if normalized == "localExec" {
        format!("{}\n\n{}", message, local_exec_env_info())
    } else {
        message
    };

    CommonToolRunResponse::success(message)
}

/// 获取本地执行环境信息（OS、架构、Shell 语法提示、当前目录）
fn local_exec_env_info() -> String {
    let os = if cfg!(target_os = "windows") {
        "Windows"
    } else if cfg!(target_os = "linux") {
        "Linux"
    } else if cfg!(target_os = "macos") {
        "macOS"
    } else {
        std::env::consts::OS
    };
    let arch = std::env::consts::ARCH;
    let cwd = std::env::current_dir()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "(未知)".to_string());

    if cfg!(target_os = "windows") {
        format!(
            "当前执行环境:\n\
             - 操作系统: {}\n\
             - 架构: {}\n\
             - Shell: PowerShell（请使用 PowerShell 语法）\n\
             - 当前目录: {}\n\
             - 语法提示: 环境变量用 $env:NAME；路径分隔用 \\ 或 /；\
             命令链接用 ; 而非 &&；列出文件用 Get-ChildItem 或 dir",
            os, arch, cwd
        )
    } else {
        format!(
            "当前执行环境:\n\
             - 操作系统: {}\n\
             - 架构: {}\n\
             - Shell: sh（请使用 bash/sh 语法）\n\
             - 当前目录: {}\n\
             - 语法提示: 环境变量用 $NAME；路径分隔用 /；\
             命令链接用 && 或 ;；列出文件用 ls",
            os, arch, cwd
        )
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

/// 参数校验
///
/// 对应 Java: `ReactFunctionCallText.validateParams()`
fn validate_params(tool: &dyn FunctionTool, params: &Value) -> Result<(), String> {
    let parameters = tool.parameters();
    for param in &parameters {
        let param_name = &param.name;
        let contains = params
            .get(param_name)
            .map(|v| !v.is_null())
            .unwrap_or(false);

        if !contains {
            if param.required == Some(true) {
                return Err(format!(
                    "{} 缺少必填参数 {}",
                    tool.name(),
                    param_name
                ));
            }
            continue;
        }

        let actual_value = params.get(param_name).unwrap();

        if param.required == Some(true) {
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
        "integer" | "int" | "long" => value.is_i64() || value.is_u64(),
        "boolean" | "bool" => value.is_boolean(),
        "array" | "list" => value.is_array(),
        "object" | "map" => value.is_object(),
        _ => true,
    }
}
