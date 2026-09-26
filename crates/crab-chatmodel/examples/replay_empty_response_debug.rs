//! 诊断示例：回放 chatLog 中"返回为空"的请求，打印每个原始 SSE 数据块
//!
//! 用法：
//!   cargo run --example replay_empty_response_debug -p crab-chatmodel -- <chatLog.json路径>
//!
//! 流程：
//! 1. testuser/test1234 登录获取授权上下文
//! 2. 从日志 JSON 中提取 request 字段作为原始请求体
//! 3. 调用远程网关流式接口，逐块打印原始 data，统计块数与内容

use crab_serverapi::auth::{LoginClient, PasswordLoginRequest};
use crab_serverapi::base::AuthorizedClientContext;
use crab_serverapi::gateway::{ChatCompletionsClient, QualityType};

async fn login(server_url: &str) -> Result<AuthorizedClientContext, Box<dyn std::error::Error>> {
    let login_client = LoginClient::new(server_url)?;
    let req = PasswordLoginRequest {
        account: "testuser".to_string(),
        password: "test1234".to_string(),
        client_name: "replay-empty-response-debug".to_string(),
        os_type: Some(LoginClient::detect_os_type().to_string()),
        computer_name: Some(LoginClient::detect_computer_name()),
        device_id: Some(crab_serverapi::device::detect_device_id()),
    };
    let result = login_client.password_login(&req).await?;
    println!("登录成功: client_id={}", result.client_id);
    Ok(AuthorizedClientContext::default()
        .with_token(result.token)
        .with_refresh_token(result.refresh_token)
        .with_client_id(result.client_id)
        .with_public_key(result.public_key))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let log_path = std::env::args().nth(1).expect("请传入 chatLog JSON 文件路径");
    let server_url = std::env::var("CRAB_SAMPLE_SERVER_URL")
        .unwrap_or_else(|_| "https://personai.chat/person-ai-index".to_string());

    let log_text = std::fs::read_to_string(&log_path)?;
    let log_json: serde_json::Value = serde_json::from_str(&log_text)?;
    let request_body = log_json
        .get("request")
        .cloned()
        .expect("日志中没有 request 字段");

    let messages = request_body["messages"].as_array().cloned().unwrap_or_default();
    println!("=== 请求概况 ===");
    println!("消息条数: {}", messages.len());
    for (i, m) in messages.iter().enumerate() {
        let role = m["role"].as_str().unwrap_or("?");
        let len = m["content"].as_str().map(|s| s.chars().count()).unwrap_or(0);
        let has_tool_calls = m.get("tool_calls").is_some();
        println!(
            "  [{}] role={} content_len={} tool_calls={}",
            i, role, len, has_tool_calls
        );
    }
    let raw_json = serde_json::to_string(&request_body)?;
    println!("请求体字节数: {}", raw_json.len());

    let context = login(&server_url).await?;
    let client = ChatCompletionsClient::new(&server_url)?;

    println!("\n=== 开始流式请求，逐块打印原始 data ===");
    // 可选第二参数：
    // - json_object：覆盖 response_format 复现示例程序的空响应
    // - sample：忽略日志内容，构造与 chat_ai_model_server_remote_sample 完全一致的请求
    let mut request_body = request_body;
    let mode = std::env::args().nth(2).unwrap_or_default();
    if mode == "json_object" {
        request_body["response_format"] = serde_json::json!({ "type": "json_object" });
        println!("!! 已覆盖 response_format 为 json_object");
    } else if mode == "sample" {
        request_body = serde_json::json!({
            "enable_thinking": true,
            "max_tokens": 8192,
            "messages": [
                {"role": "system", "content": "你是一个严谨的计算助手。\n用户的问题如果是单个加减乘除计算，你必须只调用一次最合适的工具，不能心算。\n已经拿到工具执行结果后，请直接给出中文最终答案，不要再次调用工具。"},
                {"role": "user", "content": "计算 48 / 6，并给出最终结果。"}
            ],
            "model": "default",
            "parallel_tool_calls": true,
            "response_format": { "type": "json_object" },
            "stream": true,
            "stream_options": { "include_usage": true },
            "tool_choice": "auto",
            "tools": [
                {"type": "function", "function": {"name": "add_numbers", "description": "计算两个数字的和", "parameters": {"type": "object", "properties": {"left": {"type": "number", "description": "左操作数"}, "right": {"type": "number", "description": "右操作数"}}, "required": ["left", "right"]}}},
                {"type": "function", "function": {"name": "subtract_numbers", "description": "计算两个数字的差", "parameters": {"type": "object", "properties": {"left": {"type": "number", "description": "左操作数"}, "right": {"type": "number", "description": "右操作数"}}, "required": ["left", "right"]}}},
                {"type": "function", "function": {"name": "multiply_numbers", "description": "计算两个数字的积", "parameters": {"type": "object", "properties": {"left": {"type": "number", "description": "左操作数"}, "right": {"type": "number", "description": "右操作数"}}, "required": ["left", "right"]}}},
                {"type": "function", "function": {"name": "divide_numbers", "description": "计算两个数字相除的结果", "parameters": {"type": "object", "properties": {"left": {"type": "number", "description": "左操作数"}, "right": {"type": "number", "description": "右操作数"}}, "required": ["left", "right"]}}}
            ]
        });
        println!("!! 已切换为 sample 模式（最小请求 + 4 个计算工具 + json_object）");
    }
    let raw_json = serde_json::to_string(&request_body)?;

    let mut chunk_count: usize = 0;
    let mut content_len: usize = 0;
    let mut reasoning_len: usize = 0;
    let mut saw_usage = false;
    let mut saw_tool_calls = false;

    let result = client
        .create_stream(
            &context,
            &raw_json,
            QualityType::High,
            Some("replay-empty-response-debug"),
            |data: &str| {
                chunk_count += 1;
                let preview: String = data.chars().take(300).collect();
                println!("[chunk {}] {}", chunk_count, preview);

                if let Ok(json) = serde_json::from_str::<serde_json::Value>(data) {
                    if json.get("usage").map(|u| !u.is_null()).unwrap_or(false) {
                        saw_usage = true;
                        println!("  ^^ 含 usage: {}", json["usage"]);
                    }
                    if json.get("error").is_some() {
                        println!("  ^^ 含 error 字段!");
                    }
                    let delta = &json["choices"][0]["delta"];
                    if let Some(c) = delta.get("content").and_then(|v| v.as_str()) {
                        content_len += c.len();
                    }
                    if let Some(r) = delta
                        .get("reasoning_content")
                        .and_then(|v| v.as_str())
                        .or_else(|| delta.get("reasoning").and_then(|v| v.as_str()))
                    {
                        reasoning_len += r.len();
                    }
                    if delta.get("tool_calls").is_some() {
                        saw_tool_calls = true;
                    }
                } else {
                    println!("  ^^ 非 JSON 数据块!");
                }
                Ok(())
            },
        )
        .await;

    println!("\n=== 结果汇总 ===");
    match result {
        Ok(()) => println!("流式调用结束：无错误"),
        Err(e) => println!("流式调用报错: {}", e),
    }
    println!("收到数据块总数: {}", chunk_count);
    println!("累计 content 字节数: {}", content_len);
    println!("累计 reasoning 字节数: {}", reasoning_len);
    println!("是否收到 usage 块: {}", saw_usage);
    println!("是否收到 tool_calls: {}", saw_tool_calls);

    Ok(())
}
