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
pub(crate) struct HashMapPermissionChecker {
    pub(crate) map: HashMap<String, ToolPermissionType>,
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
}
