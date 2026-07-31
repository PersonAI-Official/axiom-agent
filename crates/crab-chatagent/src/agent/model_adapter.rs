use std::collections::HashMap;
use std::future::Future;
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

/// 在同步 trait 方法中等待异步锁。
///
/// `ReactModel` trait 的 setter/getter 是同步签名，但底层模型由 `tokio::sync::RwLock` 保护。
/// 不能直接用 `blocking_read` / `blocking_write`：它们内部是 `block_on`，在 runtime
/// worker 线程上无条件 panic（"Cannot block the current thread from within a runtime"），
/// 曾导致智能体运行任务在构建 ReAct 模型时静默 panic（tokio 吞掉 panic，无事件无日志）。
/// 这里改用 `block_in_place + Handle::block_on`（与 src-tauri handler_context 的
/// `block_on_async` 同一模式），仅支持 multi-thread runtime；本应用始终运行于 multi-thread。
fn block_on<T>(fut: impl Future<Output = T>) -> T {
    tokio::task::block_in_place(|| tokio::runtime::Handle::current().block_on(fut))
}

/// ChatAiModel -> ReactModel 适配器
///
/// 对应 Java: `ReactModelAdapter` (Java 中通过抽象类直接实现)
///
/// 使用 `tokio::sync::RwLock` 提供内部可变性；
/// 同步 setter/getter 通过 [`block_on`] 等待异步锁，避免 runtime 内 panic。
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
    fn set_system(&self, system: String) {
        match self {
            Self::OpenAi(lock) => {
                block_on(lock.write()).base_mut().system = Some(system);
            }
            Self::ServerRemote(lock) => {
                block_on(lock.write()).base_mut().system = Some(system);
            }
        }
    }

    fn set_event_dispatcher(&self, dispatcher: ChatModelEventDispatcher) {
        match self {
            Self::OpenAi(lock) => {
                block_on(lock.write()).base_mut().event_dispatcher = dispatcher;
            }
            Self::ServerRemote(lock) => {
                block_on(lock.write()).base_mut().event_dispatcher = dispatcher;
            }
        }
    }

    fn set_enable_function_call(&self, enable: bool) {
        match self {
            Self::OpenAi(lock) => {
                block_on(lock.write()).base_mut().enable_function_call = enable;
            }
            Self::ServerRemote(lock) => {
                block_on(lock.write()).base_mut().enable_function_call = enable;
            }
        }
    }

    fn set_enable_thinking(&self, enable: bool) {
        match self {
            Self::OpenAi(lock) => {
                block_on(lock.write()).base_mut().enable_thinking = enable;
            }
            Self::ServerRemote(lock) => {
                block_on(lock.write()).base_mut().enable_thinking = enable;
            }
        }
    }

    fn set_enable_json_return(&self, enable: bool) {
        match self {
            Self::OpenAi(lock) => {
                block_on(lock.write()).base_mut().enable_json_return = enable;
            }
            Self::ServerRemote(lock) => {
                block_on(lock.write()).base_mut().enable_json_return = enable;
            }
        }
    }

    fn set_function_tools(&self, tools: Vec<Arc<dyn FunctionTool>>) {
        match self {
            Self::OpenAi(lock) => {
                block_on(lock.write()).base_mut().function_tools = tools;
            }
            Self::ServerRemote(lock) => {
                block_on(lock.write()).base_mut().function_tools = tools;
            }
        }
    }

    fn get_tmp_function_tools(&self) -> Vec<Arc<dyn FunctionTool>> {
        match self {
            Self::OpenAi(lock) => {
                block_on(lock.read()).base().tmp_function_tools.clone()
            }
            Self::ServerRemote(lock) => {
                block_on(lock.read()).base().tmp_function_tools.clone()
            }
        }
    }

    fn set_tmp_function_tools(&self, tools: Vec<Arc<dyn FunctionTool>>) {
        match self {
            Self::OpenAi(lock) => {
                block_on(lock.write()).base_mut().tmp_function_tools = tools;
            }
            Self::ServerRemote(lock) => {
                block_on(lock.write()).base_mut().tmp_function_tools = tools;
            }
        }
    }

    fn tmp_tools_merge_lock(&self) -> Arc<tokio::sync::Mutex<()>> {
        match self {
            Self::OpenAi(lock) => {
                block_on(lock.read()).base().tmp_tools_merge_lock.clone()
            }
            Self::ServerRemote(lock) => {
                block_on(lock.read()).base().tmp_tools_merge_lock.clone()
            }
        }
    }

    fn context_manager(&self) -> Arc<TokioRwLock<ChatContextManager>> {
        match self {
            Self::OpenAi(lock) => {
                block_on(lock.read()).base().context_manager.clone()
            }
            Self::ServerRemote(lock) => {
                block_on(lock.read()).base().context_manager.clone()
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

    fn get_request_body(&self) -> String {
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
        self.map.get(tool_name).cloned()
    }
}
