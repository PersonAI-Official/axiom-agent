use std::collections::HashMap;
use std::sync::Arc;

use tokio::sync::RwLock as TokioRwLock;

use crab_chatmodel::{
    ChatAiModel, ChatContextManager, ChatModelError, EventDispatcher as ChatModelEventDispatcher,
    FunctionTool,
};
use crab_chatmodel::openai::OpenChatAiChat;
use crab_chatmodel::server_remote::ServerRemoteChat;
use crab_reactmodel::{ReactModel, ToolPermissionChecker, ToolPermissionType};

// ─── ReactModel 适配器 ───────────────────────────────────────

/// ChatAiModel -> ReactModel 适配器
///
/// 对应 Java: `ReactModelAdapter` (Java 中通过抽象类直接实现)
///
/// 使用 `tokio::sync::RwLock` 提供内部可变性，
/// setter/getter 与 `send_to_ai_stream` 均为异步方法，按需获取写/读锁。
pub enum ReactModelAdapter {
    /// OpenAI 标准接口模式
    OpenAi(TokioRwLock<OpenChatAiChat>),
    /// 远程服务接口模式
    ServerRemote(TokioRwLock<ServerRemoteChat>),
}

impl ReactModelAdapter {
    /// 从 OpenChatAiChat 创建
    pub fn from_openai(model: OpenChatAiChat) -> Self {
        Self::OpenAi(TokioRwLock::new(model))
    }

    /// 从 ServerRemoteChat 创建
    pub fn from_server_remote(model: ServerRemoteChat) -> Self {
        Self::ServerRemote(TokioRwLock::new(model))
    }
}

#[async_trait::async_trait]
impl ReactModel for ReactModelAdapter {
    async fn set_system(&self, system: String) {
        match self {
            Self::OpenAi(lock) => {
                lock.write().await.base_mut().system = Some(system);
            }
            Self::ServerRemote(lock) => {
                lock.write().await.base_mut().system = Some(system);
            }
        }
    }

    async fn set_event_dispatcher(&self, dispatcher: ChatModelEventDispatcher) {
        match self {
            Self::OpenAi(lock) => {
                lock.write().await.base_mut().event_dispatcher = dispatcher;
            }
            Self::ServerRemote(lock) => {
                lock.write().await.base_mut().event_dispatcher = dispatcher;
            }
        }
    }

    async fn set_enable_function_call(&self, enable: bool) {
        match self {
            Self::OpenAi(lock) => {
                lock.write().await.base_mut().enable_function_call = enable;
            }
            Self::ServerRemote(lock) => {
                lock.write().await.base_mut().enable_function_call = enable;
            }
        }
    }

    async fn set_enable_thinking(&self, enable: bool) {
        match self {
            Self::OpenAi(lock) => {
                lock.write().await.base_mut().enable_thinking = enable;
            }
            Self::ServerRemote(lock) => {
                lock.write().await.base_mut().enable_thinking = enable;
            }
        }
    }

    async fn set_enable_json_return(&self, enable: bool) {
        match self {
            Self::OpenAi(lock) => {
                lock.write().await.base_mut().enable_json_return = enable;
            }
            Self::ServerRemote(lock) => {
                lock.write().await.base_mut().enable_json_return = enable;
            }
        }
    }

    async fn set_function_tools(&self, tools: Vec<Arc<dyn FunctionTool>>) {
        match self {
            Self::OpenAi(lock) => {
                lock.write().await.base_mut().function_tools = tools;
            }
            Self::ServerRemote(lock) => {
                lock.write().await.base_mut().function_tools = tools;
            }
        }
    }

    async fn get_tmp_function_tools(&self) -> Vec<Arc<dyn FunctionTool>> {
        match self {
            Self::OpenAi(lock) => {
                lock.read().await.base().tmp_function_tools.clone()
            }
            Self::ServerRemote(lock) => {
                lock.read().await.base().tmp_function_tools.clone()
            }
        }
    }

    async fn set_tmp_function_tools(&self, tools: Vec<Arc<dyn FunctionTool>>) {
        let names: Vec<String> = tools.iter().map(|t| t.name().to_string()).collect();
        tracing::debug!(
            "[set_tmp_function_tools] 设置 tmp_function_tools, 工具数={}, 工具列表={:?}",
            tools.len(),
            names,
        );
        match self {
            Self::OpenAi(lock) => {
                lock.write().await.base_mut().tmp_function_tools = tools;
            }
            Self::ServerRemote(lock) => {
                lock.write().await.base_mut().tmp_function_tools = tools;
            }
        }
    }

    async fn tmp_tools_merge_lock(&self) -> Arc<tokio::sync::Mutex<()>> {
        match self {
            Self::OpenAi(lock) => {
                lock.read().await.base().tmp_tools_merge_lock.clone()
            }
            Self::ServerRemote(lock) => {
                lock.read().await.base().tmp_tools_merge_lock.clone()
            }
        }
    }

    async fn context_manager(&self) -> Arc<TokioRwLock<ChatContextManager>> {
        match self {
            Self::OpenAi(lock) => {
                lock.read().await.base().context_manager.clone()
            }
            Self::ServerRemote(lock) => {
                lock.read().await.base().context_manager.clone()
            }
        }
    }

    async fn send_to_ai_stream(&self, conversation_id: &str) -> Result<crab_chatmodel::AiAnswer, ChatModelError> {
        match self {
            Self::OpenAi(lock) => {
                let guard = lock.read().await;
                guard.send_to_ai_stream(conversation_id).await
            }
            Self::ServerRemote(lock) => {
                let guard = lock.read().await;
                guard.send_to_ai_stream(conversation_id).await
            }
        }
    }

    async fn get_request_body(&self) -> String {
        String::new()
    }
}

// ─── 工具权限检查器 ──────────────────────────────────────────

/// 基于 HashMap 的工具权限检查器
///
/// 对应 Java: `ChatAgentRuntime` 中的 lambda 权限检查器
///
/// 除权限 map 外还携带 ops 内部确认工具的 confirmLevel 门槛 map（key=工具名，
/// value 为 src-tauri 构建期已展开回退后的最终门槛级别），用于在引擎分组时
/// 按「预评估风险等级 ≥ 门槛」把 Ask 动态降级为 Run。
pub(crate) struct HashMapPermissionChecker {
    pub(crate) map: HashMap<String, ToolPermissionType>,
    pub(crate) confirm_levels: HashMap<String, String>,
}

/// 五级风险 rank（safe0/low1/medium2/high3/critical4）。
///
/// 与 src-tauri `ops/shared.rs` 的等级定义保持一致（本 crate 内复制以保持 crate 解耦）；
/// `auto` 与非法值返回 None，调用方按「不需要确认」处理。
fn risk_rank(level: &str) -> Option<u8> {
    match level {
        "safe" => Some(0),
        "low" => Some(1),
        "medium" => Some(2),
        "high" => Some(3),
        "critical" => Some(4),
        _ => None,
    }
}

impl ToolPermissionChecker for HashMapPermissionChecker {
    fn get_permission(&self, tool_name: &str) -> Option<ToolPermissionType> {
        self.map.get(tool_name).cloned().or_else(|| {
            if crate::tools::mcp_server::DEFAULT_ASK_TOOLS.contains(&tool_name) {
                Some(ToolPermissionType::Ask)
            } else {
                None
            }
        })
    }

    fn decide_with_params(&self, tool_name: &str, params: &serde_json::Value) -> Option<ToolPermissionType> {
        let permission = self.get_permission(tool_name)?;
        if permission != ToolPermissionType::Ask {
            return Some(permission);
        }
        // 非门槛工具（不在 confirm_levels 中）保持 Ask
        let Some(confirm_level) = self.confirm_levels.get(tool_name) else {
            return Some(ToolPermissionType::Ask);
        };
        // 门槛为 auto / 非法值：不需要确认，直接执行
        let Some(threshold) = risk_rank(confirm_level) else {
            return Some(ToolPermissionType::Run);
        };
        // 预评估缺失或失败：保守保持 Ask
        let Some(risk) = params
            .get("riskLevel")
            .and_then(|v| v.as_str())
            .and_then(risk_rank)
        else {
            return Some(ToolPermissionType::Ask);
        };
        Some(if risk >= threshold {
            ToolPermissionType::Ask
        } else {
            ToolPermissionType::Run
        })
    }
}
