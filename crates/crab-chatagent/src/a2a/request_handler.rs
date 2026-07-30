//! A2A JSON-RPC 请求处理器
//!
//! 对应 Java: `A2aManager` 中的 handle() / stream() 方法
//! 路由 JSON-RPC 方法到对应处理器，包含 API Key 认证

use std::sync::Arc;

use tokio::sync::broadcast;

use super::agent_executor::A2aAgentExecutor;
use super::jsonrpc::*;
use super::queue_manager::A2aQueueManager;
use super::task_store::BoundedTaskStore;
use super::types::*;

/// A2A 请求处理器
pub struct A2aRequestHandler {
    executor: Arc<A2aAgentExecutor>,
    task_store: Arc<BoundedTaskStore>,
    queue_manager: Arc<A2aQueueManager>,
}

impl A2aRequestHandler {
    pub fn new(
        executor: Arc<A2aAgentExecutor>,
        task_store: Arc<BoundedTaskStore>,
        queue_manager: Arc<A2aQueueManager>,
    ) -> Self {
        Self { executor, task_store, queue_manager }
    }

    /// 处理同步 JSON-RPC 请求
    pub async fn handle_sync(
        &self,
        request: &JsonRpcRequest,
        agent: &crate::ChatAgent,
    ) -> JsonRpcResult {
        let id = request.id.clone();

        match request.method.as_str() {
            "message/send" => self.handle_message_send(request, agent).await,
            "tasks/get" => self.handle_tasks_get(request).await,
            "tasks/cancel" => self.handle_tasks_cancel(request).await,
            _ => JsonRpcResult::Err(JsonRpcError::method_not_found(id)),
        }
    }

    /// 处理流式 JSON-RPC 请求，返回事件接收器
    pub async fn handle_stream(
        &self,
        request: &JsonRpcRequest,
        _agent: &crate::ChatAgent,
    ) -> JsonRpcResult {
        let id = request.id.clone();

        if request.method.as_str() != "message/stream" {
            return JsonRpcResult::Err(JsonRpcError::method_not_found(id));
        }

        let params = match &request.params {
            Some(p) => match serde_json::from_value::<MessageSendParams>(p.clone()) {
                Ok(v) => v,
                Err(e) => return JsonRpcResult::Err(JsonRpcError::invalid_params(id, e.to_string())),
            },
            None => return JsonRpcResult::Err(JsonRpcError::invalid_params(id, "params is required")),
        };

        let task_id = uuid::Uuid::new_v4().to_string();

        // 提交新任务
        let submitted_task = A2aTask {
            id: task_id.clone(),
            context_id: None,
            status: A2aTaskStatus {
                state: TaskState::Submitted,
                message: Some(params.message.clone()),
                timestamp: Some(chrono::Utc::now().to_rfc3339()),
            },
            artifacts: Vec::new(),
            history: vec![params.message.clone()],
            metadata: None,
        };
        self.task_store.save(submitted_task).await;

        // 获取流式事件接收器
        let _rx = self.queue_manager.get_or_create(&task_id).await;

        // 标记任务为 working 状态
        if let Some(mut task) = self.task_store.get(&task_id).await {
            task.status.state = TaskState::Working;
            self.task_store.save(task).await;
        }

        // 返回已提交的任务
        match self.task_store.get(&task_id).await {
            Some(task) => JsonRpcResult::Ok(JsonRpcResponse::new(id, serde_json::to_value(task).unwrap_or_default())),
            None => JsonRpcResult::Err(JsonRpcError::internal_error(id, "Failed to create task")),
        }
    }

    /// 获取流式事件接收器 (供 HTTP SSE 端点使用)
    pub async fn subscribe_stream(&self, task_id: &str) -> broadcast::Receiver<StreamingEventKind> {
        self.queue_manager.get_or_create(task_id).await
    }

    async fn handle_message_send(
        &self,
        request: &JsonRpcRequest,
        agent: &crate::ChatAgent,
    ) -> JsonRpcResult {
        let id = request.id.clone();

        let params = match &request.params {
            Some(p) => match serde_json::from_value::<MessageSendParams>(p.clone()) {
                Ok(v) => v,
                Err(e) => return JsonRpcResult::Err(JsonRpcError::invalid_params(id, e.to_string())),
            },
            None => return JsonRpcResult::Err(JsonRpcError::invalid_params(id, "params is required")),
        };

        let task_id = uuid::Uuid::new_v4().to_string();
        let task = self.executor.execute(&task_id, &params.message, agent).await;

        JsonRpcResult::Ok(JsonRpcResponse::new(id, serde_json::to_value(task).unwrap_or_default()))
    }

    async fn handle_tasks_get(&self, request: &JsonRpcRequest) -> JsonRpcResult {
        let id = request.id.clone();

        let params = match &request.params {
            Some(p) => match serde_json::from_value::<TaskQueryParams>(p.clone()) {
                Ok(v) => v,
                Err(e) => return JsonRpcResult::Err(JsonRpcError::invalid_params(id, e.to_string())),
            },
            None => return JsonRpcResult::Err(JsonRpcError::invalid_params(id, "params is required")),
        };

        match self.task_store.get(&params.task_id).await {
            Some(task) => JsonRpcResult::Ok(JsonRpcResponse::new(id, serde_json::to_value(task).unwrap_or_default())),
            None => JsonRpcResult::Err(JsonRpcError::task_not_found(id, &params.task_id)),
        }
    }

    async fn handle_tasks_cancel(&self, request: &JsonRpcRequest) -> JsonRpcResult {
        let id = request.id.clone();

        let params = match &request.params {
            Some(p) => match serde_json::from_value::<TaskIdParams>(p.clone()) {
                Ok(v) => v,
                Err(e) => return JsonRpcResult::Err(JsonRpcError::invalid_params(id, e.to_string())),
            },
            None => return JsonRpcResult::Err(JsonRpcError::invalid_params(id, "params is required")),
        };

        match self.executor.cancel(&params.task_id).await {
            Ok(task) => JsonRpcResult::Ok(JsonRpcResponse::new(id, serde_json::to_value(task).unwrap_or_default())),
            Err(e) => {
                if e.contains("not found") {
                    JsonRpcResult::Err(JsonRpcError::task_not_found(id, &params.task_id))
                } else {
                    JsonRpcResult::Err(JsonRpcError::task_not_cancelable(id, &params.task_id))
                }
            }
        }
    }
}

/// API Key 认证验证
///
/// 对应 Java: `A2aManager.validateApiKey()`
/// 支持 X-API-Key 头和 Authorization: Bearer 两种方式，使用常量时间比较
pub fn validate_api_key(expected_key: &str, headers: &[(String, String)]) -> Result<(), JsonRpcError> {
    if expected_key.is_empty() {
        return Err(JsonRpcError::unauthorized(None));
    }

    let actual_key = headers.iter()
        .find_map(|(name, value)| {
            let lower = name.to_lowercase();
            if lower == "x-api-key" {
                Some(value.clone())
            } else if lower == "authorization" {
                if let Some(stripped) = value.strip_prefix("Bearer ") {
                    Some(stripped.to_string())
                } else {
                    None
                }
            } else {
                None
            }
        });

    match actual_key {
        Some(key) => {
            if constant_time_eq(&key, expected_key) {
                Ok(())
            } else {
                Err(JsonRpcError::unauthorized(None))
            }
        }
        None => Err(JsonRpcError::unauthorized(None)),
    }
}

/// 常量时间字符串比较 (防止时序攻击)
fn constant_time_eq(a: &str, b: &str) -> bool {
    let a_bytes = a.as_bytes();
    let b_bytes = b.as_bytes();
    if a_bytes.len() != b_bytes.len() {
        return false;
    }
    let mut result = 0u8;
    for (x, y) in a_bytes.iter().zip(b_bytes.iter()) {
        result |= x ^ y;
    }
    result == 0
}
