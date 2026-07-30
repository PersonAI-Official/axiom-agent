//! JSON-RPC 2.0 基础类型
//!
//! 对应 A2A 协议的传输层格式

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// JSON-RPC 2.0 请求
#[derive(Debug, Clone, Deserialize)]
pub struct JsonRpcRequest {
    pub jsonrpc: String,
    #[serde(default)]
    pub id: Option<Value>,
    pub method: String,
    #[serde(default)]
    pub params: Option<Value>,
}

/// JSON-RPC 2.0 成功响应
#[derive(Debug, Clone, Serialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<Value>,
    pub result: Value,
}

/// JSON-RPC 2.0 错误响应
#[derive(Debug, Clone, Serialize)]
pub struct JsonRpcError {
    pub jsonrpc: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<Value>,
    pub error: RpcError,
}

/// JSON-RPC 错误对象
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i32,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl JsonRpcResponse {
    pub fn new(id: Option<Value>, result: Value) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            id,
            result,
        }
    }
}

impl JsonRpcError {
    pub fn new(id: Option<Value>, error: RpcError) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            id,
            error,
        }
    }

    pub fn invalid_request(id: Option<Value>, msg: impl Into<String>) -> Self {
        Self::new(id, RpcError { code: -32600, message: msg.into(), data: None })
    }

    pub fn method_not_found(id: Option<Value>) -> Self {
        Self::new(id, RpcError { code: -32601, message: "Method not found".into(), data: None })
    }

    pub fn invalid_params(id: Option<Value>, msg: impl Into<String>) -> Self {
        Self::new(id, RpcError { code: -32602, message: msg.into(), data: None })
    }

    pub fn internal_error(id: Option<Value>, msg: impl Into<String>) -> Self {
        Self::new(id, RpcError { code: -32603, message: msg.into(), data: None })
    }

    pub fn task_not_found(id: Option<Value>, task_id: &str) -> Self {
        Self::new(id, RpcError { code: -32001, message: format!("Task not found: {task_id}"), data: None })
    }

    pub fn task_not_cancelable(id: Option<Value>, task_id: &str) -> Self {
        Self::new(id, RpcError { code: -32002, message: format!("Task not cancelable: {task_id}"), data: None })
    }

    pub fn unauthorized(id: Option<Value>) -> Self {
        Self::new(id, RpcError { code: -32000, message: "Unauthorized".into(), data: None })
    }
}

/// JSON-RPC 响应 (成功或错误)
#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum JsonRpcResult {
    Ok(JsonRpcResponse),
    Err(JsonRpcError),
}
