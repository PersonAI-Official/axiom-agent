mod common;

use std::sync::Arc;
use crab_chatagent::tools::*;
use crab_chatmodel::FunctionTool;
use common::*;
use serde_json::json;

// ─── httpRequest ──────────────────────────────────────────────

#[tokio::test]
async fn test_http_request_missing_url() {
    let tool = HttpRequestTool::new(Arc::new(MockHttpExecHandler));
    let result = tool.execute(json!({"method": "GET"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_http_request_success() {
    let tool = HttpRequestTool::new(Arc::new(MockHttpExecHandler));
    let result = tool.execute(json!({"method": "GET", "url": "https://example.com"})).await;
    assert!(result.success);
    assert!(result.result.contains("200"));
}

// ─── fetchWebPage ─────────────────────────────────────────────

#[tokio::test]
async fn test_fetch_web_page_missing_url() {
    let tool = FetchWebPageTool::new(Arc::new(MockWebFetchHandler));
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_fetch_web_page_success() {
    let tool = FetchWebPageTool::new(Arc::new(MockWebFetchHandler));
    let result = tool.execute(json!({"url": "https://example.com"})).await;
    assert!(result.success);
    assert!(result.result.contains("mock page content"));
}

// ─── searchWeb ────────────────────────────────────────────────

#[tokio::test]
async fn test_search_web_missing_query() {
    let tool = SearchWebTool::new(Arc::new(MockSearchClient));
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_search_web_success() {
    let tool = SearchWebTool::new(Arc::new(MockSearchClient));
    let result = tool.execute(json!({"query": "rust programming"})).await;
    assert!(result.success);
    assert!(result.result.contains("mock result"));
}

// ─── httpRequest 的模型可读说明（凭据占位符契约） ─────────────
//
// 说明必须与 src-tauri 侧实现逐字一致（`integration_handlers.rs:440-467` 解析
// url/headers/params/body 四处 `${密钥名}`；失败时返回 `HttpResponse{status_code:0}`
// 而非 Err；本机当前**没有**主机白名单），否则 skill 写不出来、模型只会带明文凭据。

#[test]
fn http_request_description_documents_secret_placeholders() {
    let tool = HttpRequestTool::new(Arc::new(MockHttpExecHandler));
    assert_eq!(tool.name(), "httpRequest", "工具名不得改");

    let desc = tool.description();

    // (a) 占位符 + 「模型绝不输出明文凭据」
    assert!(desc.contains("${"), "description 必须写明 ${{密钥名}} 占位符：{desc}");
    assert!(desc.contains("密钥表"), "须说明由应用密钥表解析：{desc}");
    assert!(desc.contains("绝不输出明文凭据"), "须禁止模型输出明文凭据：{desc}");
    assert!(desc.contains("未登记"), "须说明未登记密钥名的后果：{desc}");

    // (b) 失败语义：handler 返回 HttpResponse 而非 Err → 不得写成异常/failure
    assert!(desc.contains("不抛异常"), "须写明不抛异常：{desc}");
    assert!(desc.contains("statusCode=0"), "须写明 statusCode=0：{desc}");
    assert!(desc.contains("原样"), "须写明后端文案原样返回：{desc}");
    assert!(
        desc.contains("请求失败") || desc.contains("未发起请求"),
        "须给出后端文案示例：{desc}"
    );

    // (c) 事实口径：今天没有主机白名单 → 只能如实写「不限制」，不得声称已限制
    assert!(
        desc.contains("不对目标主机做白名单限制"),
        "须如实写明当前不做主机白名单限制：{desc}"
    );
    assert!(
        !desc.contains("须在白名单内") && !desc.contains("在应用出网"),
        "不得声称已做主机白名单限制（今天不成立）：{desc}"
    );
}

#[test]
fn http_request_parameters_document_placeholder_support() {
    let tool = HttpRequestTool::new(Arc::new(MockHttpExecHandler));
    let params = tool.parameters();

    // 工具名/参数名与顺序保持现状
    assert_eq!(
        params.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
        vec!["method", "url", "headers", "params", "body"],
        "参数名与顺序不得改"
    );
    // 必填性：method/url 必填；headers/params/body 可选（headers 可选是硬要求）
    assert_eq!(params[0].required, Some(true), "method 必填");
    assert_eq!(params[1].required, Some(true), "url 必填");
    assert_eq!(params[2].required, Some(false), "headers 必须可选");
    assert_eq!(params[3].required, Some(false), "params 可选");
    assert_eq!(params[4].required, Some(false), "body 可选");

    // headers 说明尤其重要：占位符 + 值须为字符串
    let headers = &params[2];
    assert!(headers.description.contains("${"), "headers 说明须含占位符：{}", headers.description);
    assert!(headers.description.contains("密钥"), "{}", headers.description);
    assert!(
        headers.description.contains("须为字符串"),
        "headers 说明须注明值须为字符串（非字符串会被丢弃）：{}",
        headers.description
    );

    // url / params / body 三处也都写清支持 ${密钥名}（实现确实覆盖四处）
    for param in [&params[1], &params[3], &params[4]] {
        assert!(
            param.description.contains("${") && param.description.contains("密钥"),
            "{} 说明须写清支持占位符：{}",
            param.name,
            param.description
        );
    }
    // params 同样注明值须为字符串；method 如实说明未知值按 GET 发出
    assert!(params[3].description.contains("须为字符串"), "{}", params[3].description);
    assert!(
        params[0].description.contains("GET"),
        "method 说明须保留取值：{}",
        params[0].description
    );
}

#[tokio::test]
async fn test_http_request_still_passes_arguments_through() {
    // 说明文案改动不得影响执行路径：占位符原样交给 handler（解析在应用侧）
    let tool = HttpRequestTool::new(Arc::new(MockHttpExecHandler));
    let result = tool
        .execute(json!({
            "method": "POST",
            "url": "https://example.com/api",
            "headers": { "Authorization": "Bearer ${secretName}" },
            "params": { "q": "${secretParam}" },
            "body": "{\"token\": \"${secretName}\"}"
        }))
        .await;
    assert!(result.success, "{}", result.result);
    assert!(result.result.contains("200"), "{}", result.result);
}
