//! OpenAI 标准对话模型实现
//!
//! 对应 Java: `instance/OpenChatAIChat.java`
//!
//! 所有厂商子类 (DoubaoChat, GLMChat, KimiChat, DeepSeekChat, QwenChat,
//! MiniMaxChat, OpenRouterChat) 均继承此类，无需单独实现。

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use futures_util::StreamExt;
use serde_json::Value;
use tokio::sync::{Mutex, RwLock};

use crate::context::ChatContextManager;
use crate::entity::{AiAnswer, AiTextAnswer, AiToolsAnswer};
use crate::event::ChatModelEvent;
use crate::model::{ChatAiModel, ChatModelBase, ChatModelError, ChatResult};
use crate::tool::FunctionTool;

/// OpenAI 标准对话模型
///
/// 对应 Java: `OpenChatAIChat`
pub struct OpenChatAiChat {
    base: ChatModelBase,
    http_client: reqwest::Client,
}

impl OpenChatAiChat {
    /// 创建实例
    ///
    /// 对应 Java 构造函数: `(ChatContextManager contextManager)` / `(List<AiMessage> messages)`
    pub fn new(
        system: Option<String>,
        llm_url: impl Into<String>,
        llm_code: impl Into<String>,
        api_key: impl Into<String>,
        agent_name: impl Into<String>,
        context_manager: ChatContextManager,
    ) -> Self {
        let http_client = crate::vendors::common::shared_http_client();

        let llm_url: String = llm_url.into();
        let llm_url = crate::vendors::common::normalize_chat_completions_url(&llm_url);

        Self {
            base: ChatModelBase {
                system,
                llm_url,
                llm_code: llm_code.into(),
                api_key: api_key.into(),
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
            http_client,
        }
    }

    /// 引用共享状态 (内部使用)
    pub fn base(&self) -> &ChatModelBase {
        &self.base
    }

    /// 可变引用共享状态 (内部使用)
    pub fn base_mut(&mut self) -> &mut ChatModelBase {
        &mut self.base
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
}

#[async_trait::async_trait]
impl ChatAiModel for OpenChatAiChat {
    /// 同步请求
    ///
    /// 对应 Java: `OpenChatAIChat.sendToAi()`
    async fn send_to_ai(&self, conversation_id: &str) -> ChatResult<AiAnswer> {
        let message_id = uuid::Uuid::new_v4().to_string();

        // 1. 分发 RunStarted 事件
        self.base.dispatch_event(&ChatModelEvent::RunStarted {
            conversation_id: conversation_id.to_string(),
            message_id: message_id.clone(),
            timestamp: Utc::now(),
        });

        // 2. 构建请求体
        let body = self.base.build_base_request_body(false).await;
        let body_str = serde_json::to_string(&body).unwrap_or_default();

        // 3. 发送 POST 请求（带自动重试：429 限流 / 5xx / 网络错误最多重试 8 次，
        //    质数递增等待合计 372 秒；401/403/400 等业务性错误不重试）
        let response = crate::vendors::retry::send_with_retry(
            || {
                let request = self
                    .http_client
                    .post(&self.base.llm_url)
                    .header("Content-Type", "application/json")
                    .header("Authorization", format!("Bearer {}", self.base.api_key))
                    .body(body_str.clone())
                    .timeout(Duration::from_secs(120));
                async move {
                    match request.send().await {
                        Ok(resp) if resp.status().is_success() => Ok(resp),
                        Ok(resp) => {
                            let status = resp.status();
                            let error_body = resp.text().await.unwrap_or_default();
                            let error_msg = format!("HTTP {status}: {error_body}");
                            let code = status.as_u16() as i32;
                            if crate::vendors::retry::is_retryable_status(status.as_u16()) {
                                Err(crate::vendors::retry::AttemptError::Retryable { code, message: error_msg })
                            } else {
                                Err(crate::vendors::retry::AttemptError::Fatal { code, message: error_msg })
                            }
                        }
                        Err(e) => Err(crate::vendors::retry::AttemptError::Retryable {
                            code: 0,
                            message: format!("网络请求失败: {}", crate::core::model::format_error_chain(&e)),
                        }),
                    }
                }
            },
            |attempt, delay_secs, reason| {
                self.base.dispatch_event(&ChatModelEvent::ModelRetry {
                    conversation_id: conversation_id.to_string(),
                    message_id: message_id.clone(),
                    attempt,
                    max_attempts: crate::vendors::retry::MAX_RETRIES,
                    delay_secs,
                    reason: reason.to_string(),
                    timestamp: Utc::now(),
                });
            },
        )
        .await;

        let response = match response {
            Ok(resp) => resp,
            Err((code, error_msg)) => {
                // 重试耗尽或不可重试错误：分发 RunError 并写日志
                self.base.dispatch_event(&ChatModelEvent::RunError {
                    conversation_id: conversation_id.to_string(),
                    message_id: message_id.clone(),
                    code,
                    message: error_msg.clone(),
                    timestamp: Utc::now(),
                });
                self.base.write_chat_log(conversation_id, &body, None, Some(&error_msg), (None, None, None)).await;
                return Err(ChatModelError::Model(error_msg));
            }
        };

        // 4. 解析响应
        let response_body_str = response.text().await?;
        let response_json: Value = serde_json::from_str(&response_body_str)
            .map_err(|e| ChatModelError::Remote(format!("响应体解析失败: {} (原始响应体: {})", e, &response_body_str)))?;
        let answer = self.base.build_ai_answer_from_response(&response_json, &body_str);
        let (input_token, output_token, cached_input_token) = ChatModelBase::extract_tokens(&response_json);

        // 5. 分发 RunFinished 事件
        self.base.dispatch_event(&ChatModelEvent::RunFinished {
            conversation_id: conversation_id.to_string(),
            message_id,
            result: answer.clone(),
            timestamp: Utc::now(),
        });

        self.base.write_chat_log(conversation_id, &body, Some(&response_json), None, (input_token, output_token, cached_input_token)).await;
        Ok(answer)
    }

    /// SSE 流式请求
    ///
    /// 对应 Java: `OpenChatAIChat.sendToAiStream()`
    async fn send_to_ai_stream(&self, conversation_id: &str) -> ChatResult<AiAnswer> {
        let message_id = uuid::Uuid::new_v4().to_string();

        // 1. 分发 RunStarted 事件
        self.base.dispatch_event(&ChatModelEvent::RunStarted {
            conversation_id: conversation_id.to_string(),
            message_id: message_id.clone(),
            timestamp: Utc::now(),
        });

        // 2. 构建流式请求体
        let body = self.base.build_base_request_body(true).await;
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
                "[send_to_ai_stream] 请求体 tools 包含 {} 个工具: {:?}",
                tool_names.len(),
                tool_names,
            );
        } else {
            tracing::warn!("[send_to_ai_stream] 请求体中没有 tools 参数!");
        }
        let body_str = serde_json::to_string(&body).unwrap_or_default();

        // 3. 发送 POST 请求（带自动重试：仅在开始消费 SSE 流之前重试——
        //    429 限流 / 5xx / 网络错误最多重试 8 次，质数递增等待合计 372 秒；
        //    流式读取一旦开始，正文增量已派发给前端，不再重试）
        let response = crate::vendors::retry::send_with_retry(
            || {
                let request = self
                    .http_client
                    .post(&self.base.llm_url)
                    .header("Content-Type", "application/json")
                    .header("Authorization", format!("Bearer {}", self.base.api_key))
                    .header("Accept", "text/event-stream")
                    .body(body_str.clone());
                async move {
                    match request.send().await {
                        Ok(resp) if resp.status().is_success() => Ok(resp),
                        Ok(resp) => {
                            let status = resp.status();
                            let error_body = resp.text().await.unwrap_or_default();
                            let error_msg = format!("HTTP {status}: {error_body}");
                            let code = status.as_u16() as i32;
                            if crate::vendors::retry::is_retryable_status(status.as_u16()) {
                                Err(crate::vendors::retry::AttemptError::Retryable { code, message: error_msg })
                            } else {
                                Err(crate::vendors::retry::AttemptError::Fatal { code, message: error_msg })
                            }
                        }
                        Err(e) => Err(crate::vendors::retry::AttemptError::Retryable {
                            code: 0,
                            message: format!("网络请求失败: {}", crate::core::model::format_error_chain(&e)),
                        }),
                    }
                }
            },
            |attempt, delay_secs, reason| {
                self.base.dispatch_event(&ChatModelEvent::ModelRetry {
                    conversation_id: conversation_id.to_string(),
                    message_id: message_id.clone(),
                    attempt,
                    max_attempts: crate::vendors::retry::MAX_RETRIES,
                    delay_secs,
                    reason: reason.to_string(),
                    timestamp: Utc::now(),
                });
            },
        )
        .await;

        let response = match response {
            Ok(resp) => resp,
            Err((code, error_msg)) => {
                // 重试耗尽或不可重试错误：分发 RunError 并写日志
                self.base.dispatch_event(&ChatModelEvent::RunError {
                    conversation_id: conversation_id.to_string(),
                    message_id: message_id.clone(),
                    code,
                    message: error_msg.clone(),
                    timestamp: Utc::now(),
                });
                self.base.write_chat_log(conversation_id, &body, None, Some(&error_msg), (None, None, None)).await;
                return Err(ChatModelError::Model(error_msg));
            }
        };

        // 4. 解析 SSE 流
        let mut full_content = String::new();
        let mut full_reasoning = String::new();
        let mut tool_call_accumulator: BTreeMap<i64, Value> = BTreeMap::new();
        let mut input_token: Option<i64> = None;
        let mut output_token: Option<i64> = None;
        let mut cached_input_token: Option<i64> = None;
        let mut finish_reason: Option<String> = None;
        // 响应 chunk 的 model 字段：实际上游模型编码
        let mut actual_model: Option<String> = None;

        let mut message_started = false;
        let mut reasoning_started = false;

        let mut stream = response.bytes_stream();
        // 按字节缓冲，仅在遇到 '\n'（ASCII，必落在 UTF-8 字符边界）后整行解码，
        // 避免 chunk 边界切断多字节字符产生 U+FFFD 乱码
        let mut buffer: Vec<u8> = Vec::new();

        // 不设总超时（长生成会超过固定上限），仅限制单次读取的空闲等待
        const SSE_IDLE_TIMEOUT: Duration = Duration::from_secs(300);
        loop {
            let chunk = match tokio::time::timeout(SSE_IDLE_TIMEOUT, stream.next()).await {
                Ok(Some(Ok(chunk))) => chunk,
                Ok(Some(Err(e))) => {
                    return Err(ChatModelError::Remote(format!(
                        "流式响应读取失败: {}",
                        crate::core::model::format_error_chain(&e)
                    )));
                }
                Ok(None) => break,
                Err(_) => {
                    return Err(ChatModelError::Remote(format!(
                        "流式响应读取超时（{} 秒无数据）",
                        SSE_IDLE_TIMEOUT.as_secs()
                    )));
                }
            };
            buffer.extend_from_slice(&chunk);

            // 按行解析 SSE 事件
            while let Some(pos) = buffer.iter().position(|&b| b == b'\n') {
                let line_bytes: Vec<u8> = buffer.drain(..pos + 1).collect();
                let line = String::from_utf8_lossy(&line_bytes);
                let line = line.trim();

                if line.is_empty() {
                    continue;
                }

                // 去除 data: 前缀
                let data = if line.starts_with("data: ") {
                    &line[6..]
                } else if line.starts_with("data:") {
                    &line[5..]
                } else {
                    continue;
                };

                let data = data.trim();
                if data == "[DONE]" {
                    break;
                }

                // 解析 JSON
                let chunk_json: Value = match serde_json::from_str(data) {
                    Ok(v) => v,
                    Err(_) => continue,
                };

                // 提取 usage (可能出现在最后一个 chunk)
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
                if let Some(m) = chunk_json
                    .get("model")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                {
                    actual_model = Some(m.to_string());
                }

                if let Some(reason) = chunk_json["choices"][0].get("finish_reason").and_then(|v| v.as_str()) {
                    finish_reason = Some(reason.to_string());
                }

                let delta = &chunk_json["choices"][0]["delta"];

                // 推理内容 (reasoning_content / reasoning / thinking)
                let reasoning_delta = ["reasoning_content", "reasoning", "thinking"]
                    .iter()
                    .find_map(|field| {
                        delta.get(*field).and_then(|v| v.as_str())
                    })
                    .filter(|s| !s.is_empty());

                if let Some(reasoning_text) = reasoning_delta {
                    if !reasoning_started {
                        reasoning_started = true;
                        self.base.dispatch_event(&ChatModelEvent::ReasoningStarted {
                            conversation_id: conversation_id.to_string(),
                            message_id: message_id.clone(),
                            timestamp: Utc::now(),
                        });
                    }

                    full_reasoning.push_str(reasoning_text);
                    self.base.dispatch_event(&ChatModelEvent::ReasoningDelta {
                        conversation_id: conversation_id.to_string(),
                        message_id: message_id.clone(),
                        delta: reasoning_text.to_string(),
                        timestamp: Utc::now(),
                    });
                }

                // 正文内容
                if let Some(content) = delta.get("content").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                    if !message_started {
                        message_started = true;
                        self.base.dispatch_event(&ChatModelEvent::MessageStarted {
                            conversation_id: conversation_id.to_string(),
                            message_id: message_id.clone(),
                            timestamp: Utc::now(),
                        });
                    }

                    full_content.push_str(content);
                    self.base.dispatch_event(&ChatModelEvent::MessageDelta {
                        conversation_id: conversation_id.to_string(),
                        message_id: message_id.clone(),
                        delta: content.to_string(),
                        timestamp: Utc::now(),
                    });
                }

                // 工具调用 (增量合并)
                if let Some(tool_calls) = delta.get("tool_calls") {
                    ChatModelBase::merge_delta_tool_calls(tool_calls, &mut tool_call_accumulator);
                }
            }
        }

        // 5. 分发完成事件
        if message_started {
            self.base.dispatch_event(&ChatModelEvent::MessageCompleted {
                conversation_id: conversation_id.to_string(),
                message_id: message_id.clone(),
                content: full_content.clone(),
                timestamp: Utc::now(),
            });
        }

        if reasoning_started {
            self.base.dispatch_event(&ChatModelEvent::ReasoningCompleted {
                conversation_id: conversation_id.to_string(),
                message_id: message_id.clone(),
                content: full_reasoning.clone(),
                input_token,
                output_token,
                cached_input_token,
                timestamp: Utc::now(),
            });
        }

        // 6. 构建 AiAnswer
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

        // 7. 分发 RunFinished 事件
        self.base.dispatch_event(&ChatModelEvent::RunFinished {
            conversation_id: conversation_id.to_string(),
            message_id,
            result: answer.clone(),
            timestamp: Utc::now(),
        });

        self.base.write_chat_log(conversation_id, &body, Some(&log_response), None, (input_token, output_token, cached_input_token)).await;

        Ok(answer)
    }
}
