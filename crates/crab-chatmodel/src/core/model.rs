//! 对话模型接口与共享逻辑
//!
//! 对应 Java: `ChatAiModel` 接口 + `AbstractChatAiModel` 抽象类

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{json, Value};
use thiserror::Error;
use tokio::sync::{Mutex, RwLock};

use crate::context::ChatContextManager;
use crate::entity::{
    AiAnswer, AiMessage, AiTextAnswer, AiToolsAnswer, ToolCall, ToolCallFunction,
};
use crate::event::{ChatModelEvent, EventDispatcher};
use crate::tool::FunctionTool;

/// 对话模型错误
#[derive(Debug, Error)]
pub enum ChatModelError {
    #[error("HTTP请求失败: {0}")]
    Http(#[from] reqwest::Error),

    #[error("JSON错误: {0}")]
    Json(#[from] serde_json::Error),

    #[error("模型错误: {0}")]
    Model(String),

    #[error("远程服务错误: {0}")]
    Remote(String),
}

pub type ChatResult<T> = std::result::Result<T, ChatModelError>;

/// 拼接错误及其 source 链（reqwest 顶层 Display 会隐藏超时/连接重置等根因）
pub fn format_error_chain(err: &dyn std::error::Error) -> String {
    let mut msg = err.to_string();
    let mut source = err.source();
    while let Some(cause) = source {
        msg.push_str(&format!(" <- {cause}"));
        source = cause.source();
    }
    msg
}

/// 对话模型接口
///
/// 对应 Java: `ChatAiModel` 接口
#[async_trait::async_trait]
pub trait ChatAiModel: Send + Sync {
    /// 同步请求
    async fn send_to_ai(&self, conversation_id: &str) -> ChatResult<AiAnswer>;

    /// SSE 流式请求
    async fn send_to_ai_stream(&self, conversation_id: &str) -> ChatResult<AiAnswer>;
}

/// 对话模型共享状态
///
/// 对应 Java: `AbstractChatAiModel` 的字段部分
pub struct ChatModelBase {
    /// 系统提示词
    pub system: Option<String>,
    /// 模型 API 地址
    pub llm_url: String,
    /// 模型编码
    pub llm_code: String,
    /// API 密钥
    pub api_key: String,
    /// 智能体名称 (日志标识)
    pub agent_name: String,
    /// 上下文管理器
    pub context_manager: Arc<RwLock<ChatContextManager>>,
    /// 是否开启工具调用
    pub enable_function_call: bool,
    /// 是否返回 JSON 格式
    pub enable_json_return: bool,
    /// 是否开启思考链
    pub enable_thinking: bool,
    /// 最大输出 token 数（None 则不传 max_tokens，由服务端决定）
    pub max_tokens: Option<usize>,
    /// 持久工具列表
    pub function_tools: Vec<Arc<dyn FunctionTool>>,
    /// 临时工具列表
    pub tmp_function_tools: Vec<Arc<dyn FunctionTool>>,
    /// 事件分发器
    pub event_dispatcher: EventDispatcher,
    /// 对话日志输出目录（None 则不写日志）
    pub chat_log_dir: Option<String>,
    /// 临时工具安装合并锁（避免并行 loadToolCategoryTools 读-改-写数据竞争）
    pub tmp_tools_merge_lock: Arc<Mutex<()>>,
}

impl ChatModelBase {
    /// 构建 OpenAI 格式请求体
    ///
    /// 对应 Java: `AbstractChatAiModel.buildBaseRequestBody()`
    pub async fn build_base_request_body(&self, stream: bool) -> Value {
        let context = self.context_manager.read().await;
        let messages = self.build_messages(&context);

        let mut body = json!({
            "model": self.llm_code,
            "messages": messages,
        });

        if stream {
            body["stream"] = json!(true);
            body["stream_options"] = json!({ "include_usage": true });
        }

        // 工具调用
        if self.enable_function_call {
            let tools = self.build_tool_definitions();
            if !tools.is_empty() {
                body["tools"] = Value::Array(tools);
                body["tool_choice"] = json!("auto");
                body["parallel_tool_calls"] = json!(true);
            }
        }

        // JSON 格式返回
        if self.enable_json_return {
            body["response_format"] = json!({ "type": "json_object" });
        } else {
            body["response_format"] = json!({ "type": "text" });
        }

        // 思考链
        if self.enable_thinking {
            body["enable_thinking"] = json!(true);
        }

        // 最大输出 token 数
        if let Some(max_tokens) = self.max_tokens {
            body["max_tokens"] = json!(max_tokens);
        }

        body
    }

    /// 构建 messages 数组
    fn build_messages(&self, context: &ChatContextManager) -> Vec<Value> {
        let mut messages = Vec::new();

        // 系统消息
        if let Some(ref system) = self.system {
            messages.push(json!({
                "role": "system",
                "content": system,
            }));
        }

        // 对话历史
        for msg in context.chat_record_list() {
            messages.push(self.convert_ai_message(msg));
        }

        messages
    }

    /// 将 AiMessage 转为 JSON
    ///
    /// 对应 Java: `AbstractChatAiModel.convertAiMessage()`
    fn convert_ai_message(&self, msg: &AiMessage) -> Value {
        match msg {
            AiMessage::User(m) => json!({
                "role": "user",
                "content": m.content,
            }),
            AiMessage::UserList(m) => {
                let content: Vec<Value> = m
                    .content
                    .iter()
                    .filter_map(|item| match item {
                        crate::entity::UserMessageItem::Text { text } => {
                            if text.is_empty() {
                                None
                            } else {
                                Some(json!({ "type": "text", "text": text }))
                            }
                        }
                        crate::entity::UserMessageItem::Image { image_url } => {
                            if image_url.url.is_empty() {
                                None
                            } else {
                                Some(json!({
                                    "type": "image_url",
                                    "image_url": { "url": image_url.url }
                                }))
                            }
                        }
                    })
                    .collect();
                json!({
                    "role": "user",
                    "content": content,
                })
            }
            AiMessage::Assistant(m) => {
                let mut obj = json!({
                    "role": "assistant",
                    "content": m.content,
                });
                if let Some(ref reasoning) = m.reasoning_content {
                    obj["reasoning_content"] = json!(reasoning);
                }
                obj
            }
            AiMessage::Tools(m) => {
                let mut obj = json!({
                    "role": "assistant",
                    "content": m.content,
                });
                if let Some(ref reasoning) = m.reasoning_content {
                    obj["reasoning_content"] = json!(reasoning);
                }
                obj["tool_calls"] = serde_json::to_value(&m.tool_calls).unwrap_or(json!([]));
                obj
            }
            AiMessage::ToolResult(m) => {
                let mut obj = json!({
                    "role": "tool",
                    "tool_call_id": m.tool_call_id,
                    "content": m.content,
                });
                // 移除 name 字段 (部分 API 不兼容)
                if let Some(ref name) = m.name {
                    obj["name"] = json!(name);
                }
                obj
            }
        }
    }

    /// 构建工具定义 JSON 数组
    ///
    /// 对应 Java: `AbstractChatAiModel.buildToolDefinitions()`
    pub fn build_tool_definitions(&self) -> Vec<Value> {
        let tools = self.collect_visible_function_tools();
        let mut seen_names = std::collections::HashSet::new();
        let mut result = Vec::new();

        let names_before_dedup: Vec<String> = tools.iter().map(|t| t.name().to_string()).collect();
        tracing::info!(
            "[build_tool_definitions] collect_visible_function_tools 返回 {} 个工具: {:?}",
            tools.len(),
            names_before_dedup,
        );

        for tool in &tools {
            let name = tool.name();
            if seen_names.contains(name) {
                continue;
            }
            seen_names.insert(name.to_string());

            let parameters = self.build_tool_schema(*tool);
            result.push(json!({
                "type": "function",
                "function": {
                    "name": name,
                    "description": tool.description(),
                    "parameters": parameters,
                }
            }));
        }

        tracing::info!(
            "[build_tool_definitions] 去重后生成 {} 个工具定义, 工具名列表: {:?}",
            result.len(),
            result.iter().map(|v| v["function"]["name"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>(),
        );

        result
    }

    /// 构建工具参数 JSON Schema
    fn build_tool_schema(&self, tool: &dyn FunctionTool) -> Value {
        let params = tool.parameters();
        let mut properties = serde_json::Map::new();
        let mut required = Vec::new();

        for param in &params {
            let schema_type = Self::normalize_json_schema_type(&param.r#type);
            let schema = match param.schema.as_ref().and_then(|s| s.as_object()) {
                Some(raw) => {
                    let mut schema = raw.clone();
                    schema
                        .entry("type")
                        .or_insert_with(|| json!(schema_type));
                    if !param.description.is_empty() {
                        schema
                            .entry("description")
                            .or_insert_with(|| json!(param.description.clone()));
                    }
                    Value::Object(schema)
                }
                None => {
                    let mut schema = json!({
                        "type": schema_type,
                        "description": param.description,
                    });

                    // 特殊类型处理
                    if schema_type == "object" {
                        schema["additionalProperties"] = json!(true);
                    } else if schema_type == "array" {
                        schema["items"] = json!({ "type": "string" });
                    }
                    schema
                }
            };

            properties.insert(param.name.clone(), schema);

            if param.required == Some(true) {
                required.push(param.name.clone());
            }
        }

        json!({
            "type": "object",
            "additionalProperties": false,
            "properties": properties,
            "required": required,
        })
    }

    /// Java 类型 -> JSON Schema 类型映射
    fn normalize_json_schema_type(type_str: &str) -> String {
        match type_str.to_lowercase().as_str() {
            "int" | "long" => "integer",
            "bool" => "boolean",
            "list" => "array",
            "map" => "object",
            "" => "string",
            _ => type_str,
        }
        .to_string()
    }

    /// 合并可见工具列表
    fn collect_visible_function_tools(&self) -> Vec<&dyn FunctionTool> {
        let mut tools: Vec<&dyn FunctionTool> = Vec::new();
        for t in &self.function_tools {
            tools.push(t.as_ref());
        }
        for t in &self.tmp_function_tools {
            tools.push(t.as_ref());
        }
        tools
    }

    // ─── 响应解析 ────────────────────────────────────────────

    /// 从非流式响应解析 AiAnswer
    ///
    /// 对应 Java: `AbstractChatAiModel.buildAiAnswerFromResponse()`
    pub fn build_ai_answer_from_response(
        &self,
        response: &Value,
        _body_content: &str,
    ) -> AiAnswer {
        let message = &response["choices"][0]["message"];
        let content = message["content"]
            .as_str()
            .unwrap_or("")
            .to_string();
        let reasoning_content = Self::extract_thinking_content(message);
        let tool_calls = Self::extract_tool_calls(message);

        let (input_token, output_token, cached_input_token) = Self::extract_tokens(response);
        let finish_reason = response["choices"][0]
            .get("finish_reason")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let model = response
            .get("model")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());

        if !tool_calls.is_empty() {
            AiAnswer::Tools(AiToolsAnswer {
                content,
                reasoning_content,
                tool_calls,
                input_token,
                output_token,
                cached_input_token,
                finish_reason,
                model,
            })
        } else {
            AiAnswer::Text(AiTextAnswer {
                content,
                reasoning_content,
                input_token,
                output_token,
                cached_input_token,
                finish_reason,
                model,
            })
        }
    }

    /// 从消息中提取推理内容
    ///
    /// 检查 `reasoning_content`、`reasoning`、`thinking` 三种字段名
    pub fn extract_thinking_content(message: &Value) -> Option<String> {
        ["reasoning_content", "reasoning", "thinking"]
            .iter()
            .find_map(|field| message.get(*field).and_then(|v| v.as_str()).map(|s| s.to_string()))
    }

    /// 从消息中提取工具调用
    pub fn extract_tool_calls(message: &Value) -> Vec<ToolCall> {
        if let Some(tool_calls) = message.get("tool_calls").and_then(|v| v.as_array()) {
            tool_calls
                .iter()
                .filter_map(|tc| {
                    Some(ToolCall {
                        id: tc["id"].as_str().unwrap_or("").to_string(),
                        r#type: tc["type"].as_str().unwrap_or("function").to_string(),
                        function: ToolCallFunction {
                            name: tc["function"]["name"].as_str().unwrap_or("").to_string(),
                            arguments: tc["function"]["arguments"]
                                .as_str()
                                .unwrap_or("")
                                .to_string(),
                        },
                    })
                })
                .collect()
        } else {
            Vec::new()
        }
    }

    /// 从响应中提取 token 用量
    pub fn extract_tokens(response: &Value) -> (Option<i64>, Option<i64>, Option<i64>) {
        let usage = &response["usage"];
        let input_token = usage.get("prompt_tokens").and_then(|v| v.as_i64());
        let output_token = usage.get("completion_tokens").and_then(|v| v.as_i64());

        // 缓存 token: 检查两种字段名
        let cached_input_token = usage
            .get("prompt_tokens_details")
            .and_then(|d| d.get("cached_tokens"))
            .or_else(|| usage.get("input_tokens_details").and_then(|d| d.get("cached_tokens")))
            .and_then(|v| v.as_i64());

        (input_token, output_token, cached_input_token)
    }

    // ─── 流式增量合并 ────────────────────────────────────────

    /// 合并增量 tool_calls (流式模式)
    ///
    /// 按 index 累加，function.name 和 function.arguments 为追加模式
    ///
    /// 对应 Java: `AbstractChatAiModel.mergeDeltaToolCalls()`
    pub fn merge_delta_tool_calls(
        delta_tool_calls: &Value,
        accumulator: &mut BTreeMap<i64, Value>,
    ) {
        if let Some(tool_calls) = delta_tool_calls.as_array() {
            for tc in tool_calls {
                let index = tc["index"].as_i64().unwrap_or(0);

                let entry = accumulator
                    .entry(index)
                    .or_insert_with(|| json!({
                        "index": index,
                        "id": "",
                        "type": "function",
                        "function": {
                            "name": "",
                            "arguments": ""
                        }
                    }));

                // ID (覆盖模式)
                if let Some(id) = tc.get("id").and_then(|v| v.as_str()) {
                    if !id.is_empty() {
                        entry["id"] = json!(id);
                    }
                }

                // function.name (追加模式)
                if let Some(name) = tc.get("function").and_then(|f| f.get("name")).and_then(|v| v.as_str()) {
                    if !name.is_empty() {
                        let current = entry["function"]["name"].as_str().unwrap_or("");
                        entry["function"]["name"] = json!(format!("{current}{name}"));
                    }
                }

                // function.arguments (追加模式)
                if let Some(args) = tc.get("function").and_then(|f| f.get("arguments")).and_then(|v| v.as_str()) {
                    let current = entry["function"]["arguments"].as_str().unwrap_or("");
                    entry["function"]["arguments"] = json!(format!("{current}{args}"));
                }
            }
        }
    }

    /// 将累加器转为 ToolCall 列表
    pub fn build_merged_tool_calls(accumulator: &BTreeMap<i64, Value>) -> Vec<ToolCall> {
        accumulator
            .values()
            .map(|tc| ToolCall {
                id: tc["id"].as_str().unwrap_or("").to_string(),
                r#type: tc["type"].as_str().unwrap_or("function").to_string(),
                function: ToolCallFunction {
                    name: tc["function"]["name"].as_str().unwrap_or("").to_string(),
                    arguments: tc["function"]["arguments"]
                        .as_str()
                        .unwrap_or("")
                        .to_string(),
                },
            })
            .collect()
    }

    // ─── 事件分发 ────────────────────────────────────────────

    /// 分发事件
    pub fn dispatch_event(&self, event: &ChatModelEvent) {
        self.event_dispatcher.dispatch(event);
    }

    // ─── 对话日志 ────────────────────────────────────────────

    /// 写入对话日志 JSON 文件
    ///
    /// 文件路径: {chat_log_dir}/{conversation_id}/{yyyyMMdd_HHmmss_fff}.json
    /// chat_log_dir 为 None 时跳过写入
    /// 写入失败仅记录警告，不影响主流程
    pub async fn write_chat_log(
        &self,
        conversation_id: &str,
        request_body: &Value,
        response: Option<&Value>,
        error: Option<&str>,
        tokens: (Option<i64>, Option<i64>, Option<i64>),
    ) {
        let base_dir = match &self.chat_log_dir {
            Some(d) => d,
            None => return,
        };

        // 目录结构: {chat_log_dir}/{conversation_id}/
        let dir = format!("{}/{}", base_dir, conversation_id);
        let _ = tokio::fs::create_dir_all(&dir).await;

        let now = chrono::Local::now();
        let timestamp = now.format("%Y-%m-%d %H:%M:%S").to_string();
        // 文件名附加毫秒，避免同一秒内多次请求互相覆盖
        let filename = format!("{}.json", now.format("%Y%m%d_%H%M%S_%3f"));
        let filepath = format!("{}/{}", dir, filename);

        let log_entry = json!({
            "timestamp": timestamp,
            "conversation_id": conversation_id,
            "request": request_body,
            "response": response,
            "tokens": {
                "input": tokens.0,
                "output": tokens.1,
                "cached_input": tokens.2,
            },
            "success": error.is_none(),
            "error": error,
        });

        let content = serde_json::to_string_pretty(&log_entry).unwrap_or_else(|_| log_entry.to_string());
        if let Err(e) = tokio::fs::write(&filepath, content).await {
            tracing::warn!("写入对话日志失败: {}", e);
        }
    }
}
