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
//
// ⚠️ 下面两个用例是**文案锁定**（wording lock）：断言把 description / 参数描述里的
// 关键措辞钉住，防止跨 crate 口径漂移（src-tauri 改行为而工具层说明没跟上）。
// 它们**不验证运行行为**——工具的实际传参行为由
// `test_http_request_passes_arguments_through_to_handler`（用 RecordingHttpExecHandler 记录入参）覆盖。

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
    // 语义：一处列全四处占位符位置（错过任何一处都会让模型漏写占位符）
    assert!(
        desc.contains("url、headers、params、body 中的 ${"),
        "须在同一句里列全 url/headers/params/body 四处占位符位置：{desc}"
    );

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

    // (d) 新行为（backend-obs 跟修后）：方法集合扩大且不再静默降级；非标量值明确报错
    assert!(
        desc.contains("GET / POST / PUT / DELETE / PATCH / HEAD"),
        "须列全 6 个支持的方法：{desc}"
    );
    assert!(desc.contains("不再降级为 GET"), "须写明方法不再降级：{desc}");
    assert!(desc.contains("对象、数组、null"), "须写明非标量值的行为：{desc}");

    // (e) 反向守卫：响应体脱敏（密钥真值替换回 ${{name}}）尚未实现 → 描述不得提前承诺
    assert!(
        !desc.contains("尽力而为") && !desc.contains("替换回"),
        "响应体脱敏未落地，描述不得提前承诺：{desc}"
    );

    // (f) 字段顶层类型不符 → 明确失败，而不是被忽略该参数
    assert!(
        desc.contains(
            "headers/params 必须是 JSON 对象、body 必须是字符串；类型不符会直接返回错误说明而不是忽略该参数"
        ),
        "须写明字段类型不符会报错而非忽略：{desc}"
    );
    for forbidden in [
        "类型不符会被忽略",
        "类型不符会忽略",
        "类型不符时忽略",
        "会被静默忽略",
        "忽略该参数",
        "非字符串会被忽略",
        "类型不符会被降级",
    ] {
        // 唯一允许出现的形态是「而不是忽略该参数」；出现正说即视为旧口径回潮
        let positive = desc.contains(forbidden) && !desc.contains(&format!("而不是{forbidden}"));
        assert!(
            !positive,
            "不得暗示类型不符会被忽略（命中「{forbidden}」）：{desc}"
        );
    }

    // (g) task-49：`method` / `url` 非字符串同样明确报错（不得退化成误导文案）
    assert!(
        desc.contains("method 与 url 必须是字符串；类型不符会直接返回错误说明。"),
        "须写明 method/url 类型要求：{desc}"
    );
    assert!(
        !desc.contains("非字符串按 GET 发出") && !desc.contains("非字符串默认"),
        "不得暗示 method 非字符串会降级：{desc}"
    );
}

#[test]
fn http_request_parameters_document_placeholder_support() {
    // 文案锁定（见本节顶部说明）：锁定参数名/顺序/必填性与描述措辞，非行为验证。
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

    // headers 说明尤其重要：占位符 + 新标量口径 + 非法头名/头值
    let headers = &params[2];
    assert!(headers.description.contains("${"), "headers 说明须含占位符：{}", headers.description);
    assert!(headers.description.contains("密钥"), "{}", headers.description);
    assert!(
        headers.description.contains("字符串 / 数字 / 布尔"),
        "headers 说明须写清标量取值域（数字/布尔会转成字符串）：{}",
        headers.description
    );
    assert!(
        headers.description.contains("对象、数组、null"),
        "headers 说明须写明非标量值的行为：{}",
        headers.description
    );
    assert!(
        !headers.description.contains("须为字符串"),
        "「值须为字符串」是旧口径，已随实现作废：{}",
        headers.description
    );
    assert!(
        headers.description.contains("头名") && headers.description.contains("非法"),
        "headers 说明须提及非法头名/头值会返回说明：{}",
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
    // params 采用与 headers 相同的标量口径，且不得再出现旧的「须为字符串」
    assert!(
        params[3].description.contains("字符串 / 数字 / 布尔")
            && params[3].description.contains("对象、数组、null"),
        "params 说明须写清新标量口径：{}",
        params[3].description
    );
    assert!(
        !params[3].description.contains("须为字符串"),
        "「值须为字符串」是旧口径，已随实现作废：{}",
        params[3].description
    );
    // method 说明须与新实现一致：6 个方法、大小写不敏感、不再降级
    let method = &params[0].description;
    assert!(
        method.contains("GET / POST / PUT / DELETE / PATCH / HEAD"),
        "method 说明须列全 6 个支持的方法：{method}"
    );
    assert!(method.contains("大小写不敏感"), "method 说明须写明大小写不敏感：{method}");
    assert!(method.contains("不再降级为 GET"), "method 说明须写明不再降级：{method}");
    assert!(
        !method.contains("其他值一律按 GET 发出"),
        "「其他值一律按 GET 发出」是旧口径，已随实现作废：{method}"
    );
}

#[tokio::test]
async fn test_http_request_passes_arguments_through_to_handler() {
    // 真行为验证：用记录入参的 handler 替身，断言工具把 method/url/headers/params/body
    // 原样交给 handler（`${密钥名}` 占位符在这一层不得被工具改写或解析——解析在应用侧）。
    let handler = Arc::new(RecordingHttpExecHandler::new());
    let tool = HttpRequestTool::new(handler.clone());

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

    assert_eq!(handler.call_count(), 1, "handler 应被调用恰好一次");
    let call = handler.last_call().expect("应记录到入参");
    assert_eq!(call.method, "POST", "method 原样透传");
    assert_eq!(call.url, "https://example.com/api", "url 原样透传");
    assert_eq!(
        call.headers
            .as_ref()
            .and_then(|h| h.get("Authorization"))
            .and_then(|v| v.as_str()),
        Some("Bearer ${secretName}"),
        "headers 原样透传（占位符不被工具层解析）：{:?}",
        call.headers
    );
    assert_eq!(
        call.params
            .as_ref()
            .and_then(|p| p.get("q"))
            .and_then(|v| v.as_str()),
        Some("${secretParam}"),
        "params 原样透传：{:?}",
        call.params
    );
    assert_eq!(
        call.body.as_deref(),
        Some("{\"token\": \"${secretName}\"}"),
        "body 原样透传"
    );
}

#[tokio::test]
async fn test_http_request_omitted_optionals_reach_handler_as_none() {
    // 可选项缺席时不得伪造空对象/空串：handler 收到的是 None
    let handler = Arc::new(RecordingHttpExecHandler::new());
    let tool = HttpRequestTool::new(handler.clone());

    let result = tool
        .execute(json!({ "method": "GET", "url": "https://example.com/health" }))
        .await;
    assert!(result.success, "{}", result.result);

    let call = handler.last_call().expect("应记录到入参");
    assert_eq!(call.method, "GET");
    assert_eq!(call.url, "https://example.com/health");
    assert!(call.headers.is_none(), "未传 headers 应为 None：{:?}", call.headers);
    assert!(call.params.is_none(), "未传 params 应为 None：{:?}", call.params);
    assert!(call.body.is_none(), "未传 body 应为 None：{:?}", call.body);
    assert_eq!(
        handler.calls().len(),
        1,
        "记录应按调用顺序累计（本例只有一次）"
    );
}

// ─── 字段顶层类型不符 → 明确失败（不再静默当作未传） ─────────
//
// 与工具描述里的「headers/params 必须是 JSON 对象、body 必须是字符串；类型不符会直接
// 返回错误说明而不是忽略该参数」成对：不仅断言失败文案，还断言**请求没有发出**
// （handler 从未被调用），这才是"不再静默丢弃"的实质。

#[tokio::test]
async fn test_http_request_rejects_wrong_top_level_types() {
    // 模型两种典型错法：嵌套对象被序列化成字符串；body 写成对象/数字。
    // 全部必须显式失败，并被受测代码如实点名。
    let cases: [(&str, serde_json::Value, &str); 7] = [
        ("headers", json!("{\"a\":\"b\"}"), "请求头 headers 必须是 JSON 对象"),
        ("headers", json!(["a"]), "请求头 headers 必须是 JSON 对象"),
        ("headers", json!(1), "请求头 headers 必须是 JSON 对象"),
        ("params", json!("page=1"), "查询参数 params 必须是 JSON 对象"),
        ("params", json!([1, 2]), "查询参数 params 必须是 JSON 对象"),
        ("body", json!({ "a": 1 }), "请求体 body 必须是字符串"),
        ("body", json!(123), "请求体 body 必须是字符串"),
    ];

    for (key, value, needle) in cases {
        let handler = Arc::new(RecordingHttpExecHandler::new());
        let tool = HttpRequestTool::new(handler.clone());

        let mut args = json!({ "method": "POST", "url": "https://example.com/api" });
        args[key] = value.clone();
        let result = tool.execute(args).await;

        assert!(
            !result.success,
            "{key}={value} 类型不符必须失败，实际：{}",
            result.result
        );
        assert!(
            result.result.contains(needle),
            "{key}={value} 失败文案须点名类型要求，实际：{}",
            result.result
        );
        assert_eq!(
            handler.call_count(),
            0,
            "{key}={value} 类型不符时不得发出请求"
        );
    }
}

#[tokio::test]
async fn test_http_request_treats_explicit_null_optionals_as_omitted() {
    // 显式 null 视为"未提供"（等价于省略该字段），不误判为类型错误；
    // 但字段缺席与显式 null 都不得伪装成空对象/空串传给 handler。
    let handler = Arc::new(RecordingHttpExecHandler::new());
    let tool = HttpRequestTool::new(handler.clone());

    let result = tool
        .execute(json!({
            "method": "GET",
            "url": "https://example.com/api",
            "headers": null,
            "params": null,
            "body": null
        }))
        .await;
    assert!(result.success, "显式 null 不应失败：{}", result.result);

    let call = handler.last_call().expect("应记录到入参");
    assert!(call.headers.is_none(), "headers=null 应为 None：{:?}", call.headers);
    assert!(call.params.is_none(), "params=null 应为 None：{:?}", call.params);
    assert!(call.body.is_none(), "body=null 应为 None：{:?}", call.body);
}

#[tokio::test]
async fn test_http_request_legal_paths_still_reach_handler() {
    // 合法路径回归：对象/字符串形状照常透传；数字/布尔的 headers 值由应用侧转字符串，
    // 工具层不得先行丢弃（这里只校验工具层形状：map 内保留原 JSON 值）
    let handler = Arc::new(RecordingHttpExecHandler::new());
    let tool = HttpRequestTool::new(handler.clone());

    let result = tool
        .execute(json!({
            "method": "POST",
            "url": "https://example.com/api",
            "headers": { "x-a": "b", "x-num": 1, "x-bool": true },
            "params": { "page": 1 },
            "body": "{\"query\":\"up\"}"
        }))
        .await;
    assert!(result.success, "{}", result.result);
    assert_eq!(handler.call_count(), 1, "合法路径应发出一次请求");

    let call = handler.last_call().expect("应记录到入参");
    let headers = call.headers.expect("headers 应到达 handler");
    assert_eq!(headers.get("x-a").and_then(|v| v.as_str()), Some("b"));
    assert_eq!(headers.get("x-num").and_then(|v| v.as_i64()), Some(1));
    assert_eq!(headers.get("x-bool").and_then(|v| v.as_bool()), Some(true));
    assert_eq!(
        call.params.as_ref().and_then(|p| p.get("page")).and_then(|v| v.as_i64()),
        Some(1)
    );
    assert_eq!(call.body.as_deref(), Some("{\"query\":\"up\"}"));
}

// ─── method / url 类型不符 → 明确失败（最后一处类型静默） ─────
//
// 旧实现：`method` 非字符串 → `unwrap_or("GET")` 静默改写成 GET 并**照发请求**
// （应用侧 `parse_http_method` 永远看不到非法值）；`url` 非字符串 → 退化成
// `url 不能为空`（文案误导）。两者都必须显式失败且**不发出请求**。

#[tokio::test]
async fn test_http_request_rejects_non_string_method() {
    for value in [json!(123), json!(true), json!({ "a": 1 }), json!(["GET"])] {
        let shown = value.to_string();
        let handler = Arc::new(RecordingHttpExecHandler::new());
        let tool = HttpRequestTool::new(handler.clone());

        let mut args = json!({ "url": "https://example.com/api" });
        args["method"] = value;
        let result = tool.execute(args).await;

        assert!(!result.success, "method={shown} 必须失败：{}", result.result);
        assert!(
            result.result.contains("请求方法 method 必须是字符串"),
            "method={shown} 失败文案须点名类型：{}",
            result.result
        );
        assert_eq!(
            handler.call_count(),
            0,
            "method={shown} 类型不符时不得发出请求（旧实现会静默按 GET 发出）"
        );
    }
}

#[tokio::test]
async fn test_http_request_rejects_non_string_url() {
    for value in [json!(123), json!(["https://example.com/api"]), json!({ "u": 1 })] {
        let shown = value.to_string();
        let handler = Arc::new(RecordingHttpExecHandler::new());
        let tool = HttpRequestTool::new(handler.clone());

        let mut args = json!({ "method": "GET" });
        args["url"] = value;
        let result = tool.execute(args).await;

        assert!(!result.success, "url={shown} 必须失败：{}", result.result);
        assert!(
            result.result.contains("请求参数 url 必须是字符串"),
            "url={shown} 失败文案须点名类型：{}",
            result.result
        );
        assert!(
            !result.result.contains("url 不能为空"),
            "url={shown} 不得退化成误导性的「url 不能为空」：{}",
            result.result
        );
        assert_eq!(handler.call_count(), 0, "url={shown} 类型不符时不得发出请求");
    }
}

#[tokio::test]
async fn test_http_request_rejects_non_object_arguments() {
    // 入参整体畸形（字符串/数组/null/数字）→ 明确失败；
    // 旧实现会静默按"空参数"处理，报出误导性的 `url 不能为空`。
    let handler = Arc::new(RecordingHttpExecHandler::new());
    let tool = HttpRequestTool::new(handler.clone());

    for bad in [
        json!("https://example.com/api"),
        json!([1, 2]),
        json!(null),
        json!(42),
    ] {
        let shown = bad.to_string();
        let result = tool.execute(bad).await;
        assert!(!result.success, "{shown} 必须失败：{}", result.result);
        assert!(
            result.result.contains("工具入参必须是 JSON 对象"),
            "{shown} 应报入参畸形：{}",
            result.result
        );
    }
    assert_eq!(handler.call_count(), 0, "畸形入参不得发出请求");
}

#[tokio::test]
async fn test_http_request_absent_or_null_method_url_keep_defaults() {
    // 缺席 / 显式 null → method 默认 GET；url 缺席/null → 保持既有 `url 不能为空`
    let handler = Arc::new(RecordingHttpExecHandler::new());
    let tool = HttpRequestTool::new(handler.clone());

    // method 缺席 → GET
    let r = tool.execute(json!({ "url": "https://example.com/api" })).await;
    assert!(r.success, "{}", r.result);
    assert_eq!(handler.last_call().unwrap().method, "GET", "缺席应默认 GET");

    // method 显式 null → GET（与 headers/params/body 的 null=未提供口径一致）
    let r = tool.execute(json!({ "method": null, "url": "https://example.com/api" })).await;
    assert!(r.success, "{}", r.result);
    assert_eq!(handler.last_call().unwrap().method, "GET", "显式 null 应默认 GET");

    // url 显式 null → 走既有空串语义
    let r = tool.execute(json!({ "method": "GET", "url": null })).await;
    assert!(!r.success);
    assert!(r.result.contains("url 不能为空"), "{}", r.result);

    // url 缺席 → 同样
    let r = tool.execute(json!({ "method": "GET" })).await;
    assert!(!r.success);
    assert!(r.result.contains("url 不能为空"), "{}", r.result);
}
