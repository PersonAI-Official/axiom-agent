//! A2A HTTP 服务端
//!
//! 对应 Java: `A2aController`
//! 使用 axum 实现 A2A JSON-RPC HTTP 端点:
//! - GET  /api/a2a/getCardInfo - Agent Card 查询
//! - POST /api/a2a/v1 (Accept: application/json) - 同步 JSON-RPC
//! - POST /api/a2a/v1 (Accept: text/event-stream) - SSE 流式

use std::sync::Arc;

use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json,
};
use serde_json::Value;

use crab_chatagent::a2a::jsonrpc::*;
use crab_chatagent::a2a::request_handler;
use crab_storage::*;

/// A2A 服务器共享状态 (从 AppState 提取的 Arc 字段)
pub struct A2aSharedState {
    pub ai_agent_mapper: Arc<dyn AiAgentMapper>,
    pub system_config_mapper: Arc<dyn SystemConfigMapper>,
}

/// 启动 A2A HTTP 服务器
pub async fn start_a2a_server(shared: Arc<A2aSharedState>, port: u16) {
    let app = Router::new()
        .route("/api/a2a/getCardInfo", get(get_card_info))
        .route("/api/a2a/v1", post(handle_jsonrpc))
        .with_state(shared);

    let addr = format!("0.0.0.0:{port}");
    tracing::info!("A2A HTTP 服务器启动: {}", addr);

    let listener = match tokio::net::TcpListener::bind(&addr).await {
        Ok(l) => l,
        Err(e) => {
            tracing::error!("A2A HTTP 服务器绑定失败: {}", e);
            return;
        }
    };

    if let Err(e) = axum::serve(listener, app).await {
        tracing::error!("A2A HTTP 服务器运行失败: {}", e);
    }
}

/// 辅助: 从 system_config_mapper 读取配置值
async fn get_config(mapper: &Arc<dyn SystemConfigMapper>, key: &str) -> Option<String> {
    mapper.select_by_key(key).await
        .ok()
        .flatten()
        .map(|p| p.config_value.unwrap_or_default())
}

/// GET /api/a2a/getCardInfo
async fn get_card_info(
    State(state): State<Arc<A2aSharedState>>,
) -> Response {
    let agents = match state.ai_agent_mapper.select_all().await {
        Ok(a) => a,
        Err(_) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error": "DB error"}))).into_response(),
    };
    let agent = match agents.first() {
        Some(a) => a,
        None => return (StatusCode::NOT_FOUND, Json(serde_json::json!({"error": "No agent configured"}))).into_response(),
    };

    let base_url = get_config(&state.system_config_mapper, "serverurl").await.unwrap_or_default();
    let a2a_base = format!("{}/api/a2a", base_url.trim_end_matches('/'));

    let card = serde_json::json!({
        "name": agent.name,
        "description": agent.description,
        "preferredTransport": "jsonrpc",
        "url": format!("{}/v1", a2a_base),
        "version": "1.0.0",
        "capabilities": {
            "streaming": true,
            "pushNotifications": false,
            "stateTransition": false
        },
        "defaultInputModes": ["text", "text/plain", "application/json"],
        "defaultOutputModes": ["text", "application/json", "text/plain"],
        "skills": [],
        "securitySchemes": {
            "person_ai_api_key": { "type": "apiKey", "headerName": "X-API-Key" }
        },
        "security": [{"person_ai_api_key": []}],
        "protocolVersion": "0.3.0",
        "additionalInterfaces": [
            {"transportType": "JSONRPC", "url": format!("{}/v1", a2a_base)},
            {"transportType": "HTTP_JSON", "url": format!("{}/v1", a2a_base)}
        ]
    });

    (StatusCode::OK, Json(card)).into_response()
}

/// POST /api/a2a/v1
async fn handle_jsonrpc(
    State(state): State<Arc<A2aSharedState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    // 1. 解析 JSON-RPC 请求
    let request: JsonRpcRequest = match serde_json::from_value(body) {
        Ok(r) => r,
        Err(e) => {
            let err = JsonRpcError::invalid_request(None, e.to_string());
            return (StatusCode::OK, Json(serde_json::to_value(&err).unwrap_or_default())).into_response();
        }
    };

    // 2. API Key 认证
    let expected_key = get_config(&state.system_config_mapper, "a2aApiKey").await.unwrap_or_default();
    if !expected_key.is_empty() {
        let header_pairs: Vec<(String, String)> = headers.iter()
            .filter_map(|(name, value)| value.to_str().ok().map(|v| (name.to_string(), v.to_string())))
            .collect();
        if let Err(err) = request_handler::validate_api_key(&expected_key, &header_pairs) {
            return (StatusCode::UNAUTHORIZED, Json(serde_json::to_value(&err).unwrap_or_default())).into_response();
        }
    }

    // 3. 检查是否为流式请求
    let accept = headers.get("accept").and_then(|v| v.to_str().ok()).unwrap_or("");
    if accept.contains("text/event-stream") && request.method == "message/stream" {
        // SSE 流式 (框架 stub - 返回错误，完整实现需要 ChatAgent 会话)
        let err = JsonRpcError::internal_error(request.id.clone(), "SSE streaming requires active agent session. Use Tauri IPC for full chat functionality.");
        let err_json = serde_json::to_string(&err).unwrap_or_default();
        return (StatusCode::OK, axum::Json(serde_json::Value::String(err_json))).into_response();
    }

    // 4. 同步处理 (tasks/get, tasks/cancel 等)
    let result = match request.method.as_str() {
        "tasks/get" => {
            let params = match &request.params {
                Some(p) => match serde_json::from_value::<crab_chatagent::a2a::types::TaskQueryParams>(p.clone()) {
                    Ok(v) => v,
                    Err(e) => return (StatusCode::OK, Json(serde_json::to_value(&JsonRpcError::invalid_params(request.id.clone(), e.to_string())).unwrap_or_default())).into_response(),
                },
                None => return (StatusCode::OK, Json(serde_json::to_value(&JsonRpcError::invalid_params(request.id.clone(), "params required")).unwrap_or_default())).into_response(),
            };
            JsonRpcResult::Err(JsonRpcError::task_not_found(request.id.clone(), &params.task_id))
        }
        _ => JsonRpcResult::Err(JsonRpcError::internal_error(
            request.id.clone(),
            "Use Tauri IPC for full chat functionality. A2A message/send requires active agent session.",
        )),
    };

    let response_value = match result {
        JsonRpcResult::Ok(r) => serde_json::to_value(&r).unwrap_or_default(),
        JsonRpcResult::Err(e) => serde_json::to_value(&e).unwrap_or_default(),
    };

    (StatusCode::OK, Json(response_value)).into_response()
}
