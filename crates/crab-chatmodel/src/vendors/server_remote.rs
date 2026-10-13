//! 远程服务对话模型实现
//!
//! 对应 Java: `instance/ServerRemoteChat.java`
//!
//! 通过 crab-serverapi 的 ChatCompletionsClient 调用远程网关，
//! 请求体经混合加密传输。

use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::Utc;
use serde_json::Value;
use tokio::sync::{Mutex, RwLock};
use tracing;

use crate::context::ChatContextManager;
use crate::entity::{AiAnswer, AiTextAnswer, AiToolsAnswer};
use crate::event::ChatModelEvent;
use crate::model::{ChatAiModel, ChatModelBase, ChatModelError, ChatResult};
use crate::tool::FunctionTool;
use crab_serverapi::gateway::{ChatCompletionsClient, QualityType};

/// 自动选型占位模型编码。
/// 该值不代表真实模型：请求网关时必须从请求体剔除 `model` 字段，由网关按
/// `quality_type` 质量档位路由；网关对非空 `model` 字段会按显式选择精确匹配模型编码。
pub const AUTO_MODEL_PLACEHOLDER: &str = "default";

/// 产品编码（可选，随网关请求头 `X-Product-Code` 上报，服务端据此在用量记录中标注调用来源产品）
pub const PRODUCT_CODE: &str = "axiom-agent";

/// 产品版本号（可选，与产品编码搭配，随网关请求头 `X-Product-Version` 上报，服务端据此在用量记录中标注调用来源产品；
/// 取 Cargo 包版本（与工作区版本同源），避免手写常量与服务端最低版本校验脱节）
pub const PRODUCT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// 远程服务对话模型
///
/// 对应 Java: `ServerRemoteChat`
pub struct ServerRemoteChat {
    base: ChatModelBase,
    /// 远程服务 API 密钥 (作为 token)
    remote_server_api_key: String,
    /// 刷新令牌
    refresh_token: Option<String>,
    /// 客户端 ID
    client_id: String,
    /// 公钥
    public_key: String,
    /// 对话质量
    quality_type: QualityType,
}

impl ServerRemoteChat {
    /// 将 SDK 0.2 的网关路由错误映射为前端可识别的事件码。
    fn remote_error_code(error: &crab_serverapi::ServerApiError) -> i32 {
        match error {
            crab_serverapi::ServerApiError::Gateway { status, .. } => *status as i32,
            crab_serverapi::ServerApiError::Business { code, .. } => *code,
            _ => 500,
        }
    }

    /// 创建实例
    pub fn new(
        system: Option<String>,
        server_base_url: impl Into<String>,
        llm_code: impl Into<String>,
        agent_name: impl Into<String>,
        remote_server_api_key: impl Into<String>,
        client_id: impl Into<String>,
        public_key: impl Into<String>,
        context_manager: ChatContextManager,
    ) -> Self {
        Self {
            base: ChatModelBase {
                system,
                llm_url: server_base_url.into(),
                llm_code: llm_code.into(),
                api_key: String::new(), // 远程模式不使用 apiKey
                agent_name: agent_name.into(),
                context_manager: Arc::new(RwLock::new(context_manager)),
                enable_function_call: false,
                enable_json_return: false,
                enable_thinking: false,
                max_tokens: None,
                function_tools: Vec::new(),
                tmp_function_tools: Vec::new(),
                event_dispatcher: crate::event::EventDispatcher::new(),
                chat_log_dir: None,
                tmp_tools_merge_lock: Arc::new(Mutex::new(())),
            },
            remote_server_api_key: remote_server_api_key.into(),
            refresh_token: None,
            client_id: client_id.into(),
            public_key: public_key.into(),
            quality_type: QualityType::High,
        }
    }

    /// 获取共享状态引用
    pub fn base(&self) -> &ChatModelBase {
        &self.base
    }

    /// 获取共享状态可变引用
    pub fn base_mut(&mut self) -> &mut ChatModelBase {
        &mut self.base
    }

    /// 设置刷新令牌
    pub fn with_refresh_token(mut self, token: impl Into<String>) -> Self {
        self.refresh_token = Some(token.into());
        self
    }

    /// 设置对话质量
    pub fn with_quality(mut self, quality: QualityType) -> Self {
        self.quality_type = quality;
        self
    }

    /// 添加持久工具
    pub fn add_function_tool(&mut self, tool: Arc<dyn FunctionTool>) -> &mut Self {
        self.base.function_tools.push(tool);
        self
    }

    /// 添加临时工具
    pub fn add_tmp_function_tool(&mut self, tool: Arc<dyn FunctionTool>) -> &mut Self {
        self.base.tmp_function_tools.push(tool);
        self
    }

    /// 开启工具调用
    pub fn enable_function_call(&mut self, enable: bool) -> &mut Self {
        self.base.enable_function_call = enable;
        self
    }

    /// 开启 JSON 返回
    pub fn enable_json_return(&mut self, enable: bool) -> &mut Self {
        self.base.enable_json_return = enable;
        self
    }

    /// 开启思考链
    pub fn enable_thinking(&mut self, enable: bool) -> &mut Self {
        self.base.enable_thinking = enable;
        self
    }

    /// 构建授权上下文
    fn build_context(&self) -> crab_serverapi::AuthorizedClientContext {
        let mut ctx = crab_serverapi::AuthorizedClientContext::new()
            .with_token(&self.remote_server_api_key)
            .with_client_id(&self.client_id)
            .with_public_key(&self.public_key)
            .with_product_code(PRODUCT_CODE)
            .with_product_version(PRODUCT_VERSION);
        if let Some(ref token) = self.refresh_token {
            ctx = ctx.with_refresh_token(token);
        }
        ctx
    }

    /// 创建网关客户端
    fn build_client(&self) -> ChatResult<ChatCompletionsClient> {
        ChatCompletionsClient::new(&self.base.llm_url)
            .map_err(|e| ChatModelError::Remote(e.to_string()))
    }

    /// 构建网关请求体。
    /// 自动选型（`model` 为占位编码或空）时剔除 `model` 字段，
    /// 交由网关按 `quality_type` 质量档位路由；显式选择的真实模型编码则原样携带。
    async fn build_gateway_request_body(&self, stream: bool) -> Value {
        let mut body = self.base.build_base_request_body(stream).await;
        let is_placeholder = body
            .get("model")
            .and_then(|v| v.as_str())
            .map(|m| m.trim().is_empty() || m == AUTO_MODEL_PLACEHOLDER)
            .unwrap_or(false);
        if is_placeholder {
            if let Some(obj) = body.as_object_mut() {
                obj.remove("model");
            }
        }
        body
    }
}

#[async_trait::async_trait]
impl ChatAiModel for ServerRemoteChat {
    /// 同步请求 (通过远程网关)
    ///
    /// 对应 Java: `ServerRemoteChat.sendToAi()`
    async fn send_to_ai(&self, conversation_id: &str) -> ChatResult<AiAnswer> {
        let message_id = uuid::Uuid::new_v4().to_string();

        self.base.dispatch_event(&ChatModelEvent::RunStarted {
            conversation_id: conversation_id.to_string(),
            message_id: message_id.clone(),
            timestamp: Utc::now(),
        });

        // 构建请求体
        let body = self.build_gateway_request_body(false).await;
        let raw_json = serde_json::to_string(&body).unwrap_or_default();

        // 调用远程网关
        let client = self.build_client()?;
        let context = self.build_context();

        let response = match client
            .create(&context, &raw_json, Some(self.quality_type), Some(conversation_id))
            .await
        {
            Ok(r) => r,
            Err(e) => {
                let error_msg = e.to_string();
                self.base.dispatch_event(&ChatModelEvent::RunError {
                    conversation_id: conversation_id.to_string(),
                    message_id: message_id.clone(),
                    code: Self::remote_error_code(&e),
                    message: error_msg.clone(),
                    timestamp: Utc::now(),
                });
                self.base.write_chat_log(conversation_id, &body, None, Some(&error_msg), (None, None, None)).await;
                return Err(ChatModelError::Remote(error_msg));
            }
        };

        // 网关可能以 HTTP 200 返回业务错误 JSON（{"error": ...}），显式识别为失败
        if let Some(err) = response.get("error") {
            let error_msg = format!("远程网关返回错误: {}", err);
            tracing::error!("[send_to_ai/ServerRemote] {}", error_msg);
            self.base.dispatch_event(&ChatModelEvent::RunError {
                conversation_id: conversation_id.to_string(),
                message_id: message_id.clone(),
                code: 500,
                message: error_msg.clone(),
                timestamp: Utc::now(),
            });
            self.base.write_chat_log(conversation_id, &body, Some(&response), Some(&error_msg), (None, None, None)).await;
            return Err(ChatModelError::Remote(error_msg));
        }

        // 解析响应
        let answer = self.base.build_ai_answer_from_response(&response, &raw_json);
        let (input_token, output_token, cached_input_token) = ChatModelBase::extract_tokens(&response);

        self.base.dispatch_event(&ChatModelEvent::RunFinished {
            conversation_id: conversation_id.to_string(),
            message_id,
            result: answer.clone(),
            timestamp: Utc::now(),
        });

        self.base.write_chat_log(conversation_id, &body, Some(&response), None, (input_token, output_token, cached_input_token)).await;
        Ok(answer)
    }

    /// 流式请求 (通过远程网关 SSE)
    ///
    /// 对应 Java: `ServerRemoteChat.sendToAiStream()`
    async fn send_to_ai_stream(&self, conversation_id: &str) -> ChatResult<AiAnswer> {
        let message_id = uuid::Uuid::new_v4().to_string();

        self.base.dispatch_event(&ChatModelEvent::RunStarted {
            conversation_id: conversation_id.to_string(),
            message_id: message_id.clone(),
            timestamp: Utc::now(),
        });

        // 构建流式请求体
        let body = self.build_gateway_request_body(true).await;
        if let Some(tools) = body.get("tools") {
            let tool_names: Vec<String> = tools
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| {
                            v.get("function")
                                .and_then(|f| f.get("name"))
                                .and_then(|n| n.as_str())
                                .map(|s| s.to_string())
                        })
                        .collect()
                })
                .unwrap_or_default();
            tracing::info!(
                "[send_to_ai_stream/ServerRemote] 请求体 tools 包含 {} 个工具: {:?}",
                tool_names.len(),
                tool_names,
            );
        } else {
            tracing::warn!("[send_to_ai_stream/ServerRemote] 请求体中没有 tools 参数!");
        }
        let raw_json = serde_json::to_string(&body).unwrap_or_default();

        // 调用远程网关流式接口
        let client = self.build_client()?;
        let context = self.build_context();

        // 流式状态
        let mut full_content = String::new();
        let mut full_reasoning = String::new();
        let mut tool_call_accumulator: BTreeMap<i64, Value> = BTreeMap::new();
        let mut input_token: Option<i64> = None;
        let mut output_token: Option<i64> = None;
        let mut cached_input_token: Option<i64> = None;
        let mut finish_reason: Option<String> = None;
        // 响应 chunk 的 model 字段：自动选型时为网关路由到的实际模型编码
        let mut actual_model: Option<String> = None;
        let mut message_started = false;
        let mut reasoning_started = false;

        let conversation_id_owned = conversation_id.to_string();
        let message_id_clone = message_id.clone();

        // 克隆事件监听器，供流式回调闭包内派发增量事件
        let event_listeners = self.base.event_dispatcher.clone_listeners();
        let dispatch = |event: ChatModelEvent| {
            for listener in &event_listeners {
                listener(&event);
            }
        };

        // 通过回调处理 SSE 数据块
        let result = client
            .create_stream(
                &context,
                &raw_json,
                self.quality_type,
                Some(conversation_id),
                |data: &str| -> crab_serverapi::Result<()> {
                    let chunk_json: Value = match serde_json::from_str(data) {
                        Ok(v) => v,
                        Err(_) => {
                            let preview: String = data.chars().take(200).collect();
                            tracing::warn!(
                                "[send_to_ai_stream/ServerRemote] 忽略无法解析的 SSE 数据块: {}",
                                preview
                            );
                            return Ok(());
                        }
                    };

                    // 网关会以 HTTP 200 + SSE data 块下发业务错误（如 invalid_parameter_error），
                    // 不含 choices/delta，必须显式识别，否则错误被静默吞掉、表现为"成功但空响应"
                    if let Some(err) = chunk_json.get("error") {
                        let error_msg = format!("远程网关流式返回错误块: {}", err);
                        tracing::error!("[send_to_ai_stream/ServerRemote] {}", error_msg);
                        return Err(crab_serverapi::ServerApiError::Other(error_msg));
                    }

                    // 提取 usage
                    if let Some(usage) = chunk_json.get("usage").filter(|v| !v.is_null()) {
                        input_token = usage.get("prompt_tokens").and_then(|v| v.as_i64());
                        output_token = usage.get("completion_tokens").and_then(|v| v.as_i64());
                        cached_input_token = usage
                            .get("prompt_tokens_details")
                            .and_then(|d| d.get("cached_tokens"))
                            .or_else(|| {
                                usage
                                    .get("input_tokens_details")
                                    .and_then(|d| d.get("cached_tokens"))
                            })
                            .and_then(|v| v.as_i64());
                    }

                    // 提取实际模型编码（OpenAI 兼容 chunk 的标准 model 字段）
                    if let Some(m) = chunk_json.get("model").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                        actual_model = Some(m.to_string());
                    }

                    if let Some(reason) = chunk_json["choices"][0].get("finish_reason").and_then(|v| v.as_str()) {
                        finish_reason = Some(reason.to_string());
                    }

                    let delta = &chunk_json["choices"][0]["delta"];

                    // 推理内容
                    let reasoning_delta = ["reasoning_content", "reasoning", "thinking"]
                        .iter()
                        .find_map(|field| delta.get(*field).and_then(|v| v.as_str()))
                        .filter(|s| !s.is_empty());

                    if let Some(reasoning_text) = reasoning_delta {
                        if !reasoning_started {
                            reasoning_started = true;
                            dispatch(ChatModelEvent::ReasoningStarted {
                                conversation_id: conversation_id_owned.clone(),
                                message_id: message_id_clone.clone(),
                                timestamp: Utc::now(),
                            });
                        }
                        full_reasoning.push_str(reasoning_text);
                        dispatch(ChatModelEvent::ReasoningDelta {
                            conversation_id: conversation_id_owned.clone(),
                            message_id: message_id_clone.clone(),
                            delta: reasoning_text.to_string(),
                            timestamp: Utc::now(),
                        });
                    }

                    // 正文内容
                    if let Some(content) = delta.get("content").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                        if !message_started {
                            message_started = true;
                            dispatch(ChatModelEvent::MessageStarted {
                                conversation_id: conversation_id_owned.clone(),
                                message_id: message_id_clone.clone(),
                                timestamp: Utc::now(),
                            });
                        }
                        full_content.push_str(content);
                        dispatch(ChatModelEvent::MessageDelta {
                            conversation_id: conversation_id_owned.clone(),
                            message_id: message_id_clone.clone(),
                            delta: content.to_string(),
                            timestamp: Utc::now(),
                        });
                    }

                    // 工具调用
                    if let Some(tool_calls) = delta.get("tool_calls") {
                        ChatModelBase::merge_delta_tool_calls(tool_calls, &mut tool_call_accumulator);
                    }

                    Ok(())
                },
            )
            .await;

        if let Err(e) = result {
            let error_msg = e.to_string();
            self.base.dispatch_event(&ChatModelEvent::RunError {
                conversation_id: conversation_id.to_string(),
                message_id: message_id.clone(),
                code: Self::remote_error_code(&e),
                message: error_msg.clone(),
                timestamp: Utc::now(),
            });
            self.base.write_chat_log(conversation_id, &body, None, Some(&error_msg), (None, None, None)).await;
            return Err(ChatModelError::Remote(error_msg));
        }

        // 流正常结束但没有任何有效输出（无内容/推理/工具调用/usage），
        // 属于网关侧异常断流，必须视为失败而非"成功的空回答"
        if full_content.is_empty()
            && full_reasoning.is_empty()
            && tool_call_accumulator.is_empty()
            && input_token.is_none()
            && output_token.is_none()
        {
            let error_msg = "远程网关返回空流：未收到任何内容、推理、工具调用或 usage 数据块".to_string();
            tracing::error!("[send_to_ai_stream/ServerRemote] {}", error_msg);
            self.base.dispatch_event(&ChatModelEvent::RunError {
                conversation_id: conversation_id.to_string(),
                message_id: message_id.clone(),
                code: 500,
                message: error_msg.clone(),
                timestamp: Utc::now(),
            });
            self.base.write_chat_log(conversation_id, &body, None, Some(&error_msg), (None, None, None)).await;
            return Err(ChatModelError::Remote(error_msg));
        }

        // 分发完成事件
        if message_started {
            self.base.dispatch_event(&ChatModelEvent::MessageCompleted {
                conversation_id: conversation_id_owned.clone(),
                message_id: message_id_clone.clone(),
                content: full_content.clone(),
                timestamp: Utc::now(),
            });
        }

        if reasoning_started {
            self.base.dispatch_event(&ChatModelEvent::ReasoningCompleted {
                conversation_id: conversation_id_owned.clone(),
                message_id: message_id_clone.clone(),
                content: full_reasoning.clone(),
                input_token,
                output_token,
                cached_input_token,
                timestamp: Utc::now(),
            });
        }

        // 构建 AiAnswer
        let reasoning_content = if full_reasoning.is_empty() {
            None
        } else {
            Some(full_reasoning)
        };

        let tool_calls = ChatModelBase::build_merged_tool_calls(&tool_call_accumulator);

        let log_response = serde_json::json!({
            "content": full_content,
            "tool_calls": tool_calls,
            "input_token": input_token,
            "output_token": output_token,
            "cached_input_token": cached_input_token,
        });

        let answer = if !tool_calls.is_empty() {
            AiAnswer::Tools(AiToolsAnswer {
                content: full_content,
                reasoning_content,
                tool_calls,
                input_token,
                output_token,
                cached_input_token,
                finish_reason,
                model: actual_model,
            })
        } else {
            AiAnswer::Text(AiTextAnswer {
                content: full_content,
                reasoning_content,
                input_token,
                output_token,
                cached_input_token,
                finish_reason,
                model: actual_model,
            })
        };

        self.base.dispatch_event(&ChatModelEvent::RunFinished {
            conversation_id: conversation_id_owned,
            message_id: message_id_clone,
            result: answer.clone(),
            timestamp: Utc::now(),
        });

        self.base.write_chat_log(conversation_id, &body, Some(&log_response), None, (input_token, output_token, cached_input_token)).await;

        Ok(answer)
    }
}

// ─── 单元测试 ──────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn build_chat(llm_code: &str) -> ServerRemoteChat {
        ServerRemoteChat::new(
            None,
            "http://localhost",
            llm_code,
            "test-agent",
            "token",
            "client-id",
            "public-key",
            ChatContextManager::new(),
        )
    }

    /// 自动选型（占位编码 "default"）时，请求体必须剔除 model 字段，
    /// 由网关按 quality_type 质量档位路由
    #[tokio::test]
    async fn test_strips_placeholder_model_in_auto_mode() {
        let chat = build_chat(AUTO_MODEL_PLACEHOLDER);
        let body = chat.build_gateway_request_body(false).await;
        assert!(body.get("model").is_none(), "占位编码应从请求体剔除: {}", body);
    }

    /// 显式选择真实模型编码时，model 字段原样携带
    #[tokio::test]
    async fn test_keeps_explicit_model_code() {
        let chat = build_chat("gpt-4o-mini");
        let body = chat.build_gateway_request_body(false).await;
        assert_eq!(body.get("model").and_then(|v| v.as_str()), Some("gpt-4o-mini"));
    }

    /// 空编码同样视为自动选型，剔除 model 字段
    #[tokio::test]
    async fn test_strips_blank_model_code() {
        let chat = build_chat(" ");
        let body = chat.build_gateway_request_body(true).await;
        assert!(body.get("model").is_none(), "空编码应从请求体剔除: {}", body);
    }

    /// 授权上下文必须携带产品编码（服务端据此在用量记录中标注调用来源）
    #[test]
    fn test_context_carries_product_code() {
        let chat = build_chat(AUTO_MODEL_PLACEHOLDER);
        let ctx = chat.build_context();
        assert_eq!(ctx.product_code.as_deref(), Some(PRODUCT_CODE));
    }
}
