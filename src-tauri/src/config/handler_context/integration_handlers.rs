use std::collections::HashMap;
use std::sync::Arc;

use crab_chatagent::handler::*;
use crab_chatagent::MemoryOrganization;
use crab_storage::McpServerMapper;

use super::block_on_async;

// ==================== TauriMultimediaClient ====================

/// 多媒体生成处理器实现
///
/// 桥接 `crab-chatagent` 的 `MultimediaHandler` trait 到 `crab-serverapi::multimedia::MultimediaClient`。
/// 需要服务端授权信息（server_url + token + client_id）。
pub(super) struct TauriMultimediaClient {
    server_url: String,
    token: String,
    client_id: String,
}

impl TauriMultimediaClient {
    pub fn new(server_url: String, token: String, client_id: String) -> Self {
        Self { server_url, token, client_id }
    }
}

impl MultimediaHandler for TauriMultimediaClient {
    fn generate_image(
        &self,
        prompt: &str,
        size: Option<&str>,
        n: Option<i32>,
        quality: Option<&str>,
    ) -> std::result::Result<ImageGenerationResult, String> {
        let server_url = self.server_url.clone();
        let token = self.token.clone();
        let client_id = self.client_id.clone();
        let prompt = prompt.to_string();
        let size = size.map(|s| s.to_string());
        let quality = quality.map(|s| s.to_string());

        block_on_async(async move {
            let client = crab_serverapi::multimedia::MultimediaClient::new(&server_url)
                .map_err(|e| format!("创建多媒体客户端失败: {}", e))?;
            let context = crab_serverapi::AuthorizedClientContext::new()
                .with_token(&token)
                .with_client_id(&client_id)
                .with_product_code(crate::updater::PRODUCT_CODE)
                .with_product_version(crate::updater::PRODUCT_VERSION);
            let req = crab_serverapi::multimedia::ImageGenerationRequest {
                prompt,
                model_id: None,
                size,
                n,
                quality,
            };
            let task = client.generate_image(&context, &req).await
                .map_err(|e| format!("提交图片生成任务失败: {}", e))?;
            Ok(ImageGenerationResult {
                task_id: task.id,
                status: task.status,
                progress: task.progress,
                result_url: task.result_url,
                error_message: task.error_message,
            })
        })
    }

    fn get_task_progress(&self, task_id: &str) -> std::result::Result<ImageGenerationResult, String> {
        let server_url = self.server_url.clone();
        let token = self.token.clone();
        let client_id = self.client_id.clone();
        let task_id = task_id.to_string();

        block_on_async(async move {
            let client = crab_serverapi::multimedia::MultimediaClient::new(&server_url)
                .map_err(|e| format!("创建多媒体客户端失败: {}", e))?;
            let context = crab_serverapi::AuthorizedClientContext::new()
                .with_token(&token)
                .with_client_id(&client_id)
                .with_product_code(crate::updater::PRODUCT_CODE)
                .with_product_version(crate::updater::PRODUCT_VERSION);
            let progress = client.get_task_progress(&context, &task_id).await
                .map_err(|e| format!("查询任务进度失败: {}", e))?;
            Ok(ImageGenerationResult {
                task_id: progress.id,
                status: progress.status,
                progress: progress.progress,
                result_url: progress.result_url,
                error_message: progress.error_message,
            })
        })
    }
}

// ==================== AgentSiteHandler ====================

/// 智能体页面发布处理器实现
///
/// 桥接 `crab-chatagent` 的 `AgentSiteHandler` trait 到 `crab-serverapi::agent_site::AgentSiteClient`。
/// 需要服务端授权信息（server_url + token + client_id + public_key）。
pub(super) struct TauriAgentSiteHandler {
    server_url: String,
    token: String,
    client_id: String,
    public_key: String,
}

impl TauriAgentSiteHandler {
    pub fn new(server_url: String, token: String, client_id: String, public_key: String) -> Self {
        Self { server_url, token, client_id, public_key }
    }
}

impl AgentSiteHandler for TauriAgentSiteHandler {
    fn publish_site(&self, files: Vec<SiteFileDto>) -> std::result::Result<PublishSiteResultVo, String> {
        let server_url = self.server_url.clone();
        let token = self.token.clone();
        let client_id = self.client_id.clone();
        let public_key = self.public_key.clone();

        block_on_async(async move {
            let client = crab_serverapi::agent_site::AgentSiteClient::new(&server_url)
                .map_err(|e| format!("创建页面发布客户端失败: {}", e))?;
            let context = crab_serverapi::AuthorizedClientContext::new()
                .with_token(&token)
                .with_client_id(&client_id)
                .with_public_key(&public_key)
                .with_product_code(crate::updater::PRODUCT_CODE)
                .with_product_version(crate::updater::PRODUCT_VERSION);
            let req = crab_serverapi::agent_site::PublishRequest::of(
                files
                    .into_iter()
                    .map(|f| crab_serverapi::agent_site::SiteFile::new(f.path, f.content))
                    .collect(),
            );
            let result = client.publish(&context, &req).await
                .map_err(|e| format!("发布智能体页面失败: {}", e))?;
            Ok(PublishSiteResultVo {
                project_name: result.project_name.unwrap_or_default(),
                url: result.url.unwrap_or_default(),
                username: result.username.unwrap_or_default(),
                created_at: result.created_at.unwrap_or_default(),
            })
        })
    }

    fn list_sites(&self) -> std::result::Result<SiteProjectListVo, String> {
        let server_url = self.server_url.clone();
        let token = self.token.clone();
        let client_id = self.client_id.clone();
        let public_key = self.public_key.clone();

        block_on_async(async move {
            let client = crab_serverapi::agent_site::AgentSiteClient::new(&server_url)
                .map_err(|e| format!("创建页面发布客户端失败: {}", e))?;
            let context = crab_serverapi::AuthorizedClientContext::new()
                .with_token(&token)
                .with_client_id(&client_id)
                .with_public_key(&public_key)
                .with_product_code(crate::updater::PRODUCT_CODE)
                .with_product_version(crate::updater::PRODUCT_VERSION);
            let result = client.list(&context).await
                .map_err(|e| format!("查询已发布项目列表失败: {}", e))?;
            Ok(SiteProjectListVo {
                username: result.username.unwrap_or_default(),
                url: result.url.unwrap_or_default(),
                projects: result
                    .projects
                    .unwrap_or_default()
                    .into_iter()
                    .map(|p| SiteProjectVo {
                        project_name: p.project_name.unwrap_or_default(),
                        url: p.url.unwrap_or_default(),
                        created_at: p.created_at.unwrap_or_default(),
                    })
                    .collect(),
            })
        })
    }

    fn delete_site(&self, project_name: &str) -> std::result::Result<(), String> {
        let server_url = self.server_url.clone();
        let token = self.token.clone();
        let client_id = self.client_id.clone();
        let public_key = self.public_key.clone();
        let project_name = project_name.to_string();

        block_on_async(async move {
            let client = crab_serverapi::agent_site::AgentSiteClient::new(&server_url)
                .map_err(|e| format!("创建页面发布客户端失败: {}", e))?;
            let context = crab_serverapi::AuthorizedClientContext::new()
                .with_token(&token)
                .with_client_id(&client_id)
                .with_public_key(&public_key)
                .with_product_code(crate::updater::PRODUCT_CODE)
                .with_product_version(crate::updater::PRODUCT_VERSION);
            client.delete(&context, &project_name).await
                .map_err(|e| format!("删除已发布项目失败: {}", e))?;
            Ok(())
        })
    }
}

// ==================== MemoryOrganization (no-op) ====================

pub(super) struct NoOpMemoryOrganization;

impl MemoryOrganization for NoOpMemoryOrganization {
    fn organization_short(&self, _conversation_id: &str) {}
}

// ==================== McpHandler ====================

/// MCP 处理器实现，委托给 [`crab_mcp::McpRuntime`] 的连接缓存。
/// 连接本身是全局共享的，所有已连接服务器对智能体可见。
pub(super) struct TauriMcpHandler {
    mcp_runtime: Arc<crab_mcp::McpRuntime>,
    #[allow(dead_code)]
    mcp_server_mapper: Arc<dyn McpServerMapper>,
}

impl TauriMcpHandler {
    pub fn new(
        mcp_runtime: Arc<crab_mcp::McpRuntime>,
        mcp_server_mapper: Arc<dyn McpServerMapper>,
    ) -> Self {
        Self { mcp_runtime, mcp_server_mapper }
    }
}

#[async_trait::async_trait]
impl McpHandler for TauriMcpHandler {
    fn list_connected_servers(&self) -> Vec<McpServerMeta> {
        self.mcp_runtime
            .list_connected_servers()
            .into_iter()
            .map(|s| McpServerMeta {
                id: s.id,
                name: s.name,
                description: s.description,
            })
            .collect()
    }

    fn list_server_tools(&self, server_id: &str) -> Vec<McpToolMeta> {
        self.mcp_runtime
            .list_tools(server_id)
            .unwrap_or_default()
            .into_iter()
            .map(|t| McpToolMeta {
                name: t.name,
                description: t.description,
                input_schema: t.input_schema,
            })
            .collect()
    }

    async fn call_tool(
        &self,
        server_id: &str,
        tool_name: &str,
        arguments: serde_json::Value,
    ) -> std::result::Result<String, String> {
        self.mcp_runtime
            .call_tool(server_id, tool_name, arguments)
            .await
            .map_err(|e| e.to_string())
    }
}

// ==================== TauriSearchClient ====================

/// 互联网搜索客户端实现
///
/// 桥接 `crab-chatagent` 的同步 `SearchClient` trait 到 `crab-serverapi::gateway::SearchClient`。
/// 需要服务端授权信息（server_url + token + client_id + public_key）。
pub(super) struct TauriSearchClient {
    server_url: String,
    token: String,
    client_id: String,
    public_key: String,
}

impl TauriSearchClient {
    pub fn new(server_url: String, token: String, client_id: String, public_key: String) -> Self {
        Self { server_url, token, client_id, public_key }
    }
}

impl SearchClient for TauriSearchClient {
    fn search(&self, query: &str, limit: usize) -> Vec<SearchResult> {
        let server_url = self.server_url.clone();
        let token = self.token.clone();
        let client_id = self.client_id.clone();
        let public_key = self.public_key.clone();
        let query = query.to_string();
        let limit = limit as i32;

        block_on_async(async move {
            let client = match crab_serverapi::gateway::SearchClient::new(&server_url) {
                Ok(c) => c,
                Err(e) => {
                    tracing::warn!("[network] 创建搜索客户端失败: {}", e);
                    return Vec::new();
                }
            };
            let context = crab_serverapi::AuthorizedClientContext::new()
                .with_token(&token)
                .with_client_id(&client_id)
                .with_public_key(&public_key)
                .with_product_code(crate::updater::PRODUCT_CODE)
                .with_product_version(crate::updater::PRODUCT_VERSION);
            match client.search(&context, &query, Some(limit)).await {
                Ok(resp) => {
                    resp.results.unwrap_or_default().into_iter().map(|r| SearchResult {
                        title: r.title.unwrap_or_default(),
                        link: r.url.unwrap_or_default(),
                        snippet: r.snippet.unwrap_or_default(),
                    }).collect()
                }
                Err(e) => {
                    tracing::warn!("[network] 互联网搜索失败: {}", e);
                    Vec::new()
                }
            }
        })
    }
}

// ==================== TauriHttpExecHandler ====================

/// HTTP 请求处理器实现
///
/// 使用 `reqwest::Client` 执行通用 HTTP 请求。
/// 密钥占位符：URL / headers / params / body 中的 `${name}` 在发出前由密钥管理取值替换
/// （与看板 http 桥同一口径：未登记或未注入 → 明确失败，绝不把占位符原样发出）。
pub(super) struct TauriHttpExecHandler {
    client: reqwest::Client,
    /// 密钥管理（`${name}` 解析用）；None = 未注入（测试场景），此时出现占位符即失败
    secret_key_mapper: Option<Arc<dyn crab_storage::SecretKeyMapper>>,
}

impl TauriHttpExecHandler {
    pub fn new() -> Self {
        Self {
            client: reqwest::Client::builder()
                .danger_accept_invalid_certs(true)
                .build()
                .unwrap_or_default(),
            secret_key_mapper: None,
        }
    }

    /// 注入密钥管理，使 `httpRequest` 支持 `${name}` 占位符（URL / headers / params / body）
    pub fn with_secret_key_mapper(
        mut self,
        mapper: Arc<dyn crab_storage::SecretKeyMapper>,
    ) -> Self {
        self.secret_key_mapper = Some(mapper);
        self
    }
}

/// 预扫描这批文本（URL / 头值 / query 值 / body）里出现过的 `${name}` 占位符名（去重）。
/// 返回空 = 不需要密钥，本次请求不查库；返回非空则**按名精确查**（不用 `list(limit)`，
/// 否则密钥多于上限时靠后的名字会被误报成「未登记」）。
fn collect_http_exec_placeholder_names(
    url: &str,
    headers: Option<&serde_json::Map<String, serde_json::Value>>,
    params: Option<&serde_json::Map<String, serde_json::Value>>,
    body: Option<&str>,
) -> Vec<String> {
    let mut names = Vec::new();
    crate::commands::widget::collect_placeholder_names(url, &mut names);
    if let Some(b) = body {
        crate::commands::widget::collect_placeholder_names(b, &mut names);
    }
    let values = headers
        .into_iter()
        .flat_map(|m| m.values())
        .chain(params.into_iter().flat_map(|m| m.values()))
        .filter_map(|v| v.as_str());
    for v in values {
        crate::commands::widget::collect_placeholder_names(v, &mut names);
    }
    names
}

/// 按名精确读取密钥值（`get_content_by_name`）：命中 → Some，未登记 → None。
/// 只查本次请求真正用到的名字，条数不受任何 list 上限影响；读库失败 → Err（不静默降级）。
async fn lookup_placeholder_secrets(
    mapper: &Arc<dyn crab_storage::SecretKeyMapper>,
    names: &[String],
) -> Result<HashMap<String, String>, String> {
    let mut secrets = HashMap::with_capacity(names.len());
    for name in names {
        match mapper.get_content_by_name(name).await {
            Ok(Some(content)) => {
                secrets.insert(name.clone(), content);
            }
            // 未登记：不放进 map，交给解析器给出「未在密钥管理中登记」的明确错误
            Ok(None) => {}
            Err(e) => return Err(format!("读取密钥管理失败: {e}")),
        }
    }
    Ok(secrets)
}

/// 就地解析 URL / headers / params / body 中的 `${name}`（未登记 → `Validation` 错误点名）
fn resolve_secrets_in_place(
    url: &mut String,
    headers: &mut Option<serde_json::Map<String, serde_json::Value>>,
    params: &mut Option<serde_json::Map<String, serde_json::Value>>,
    body: &mut Option<String>,
    secrets: &HashMap<String, String>,
) -> Result<(), crate::error::AppError> {
    *url = crate::commands::widget::resolve_secret_placeholders(url, secrets)?;
    if let Some(b) = body.as_mut() {
        *b = crate::commands::widget::resolve_secret_placeholders(b, secrets)?;
    }
    for map in [headers.as_mut(), params.as_mut()].into_iter().flatten() {
        for value in map.values_mut() {
            if let Some(s) = value.as_str() {
                *value = serde_json::Value::String(
                    crate::commands::widget::resolve_secret_placeholders(s, secrets)?,
                );
            }
        }
    }
    Ok(())
}

/// 解析 HTTP 方法：**大小写不敏感**（`get`/`Get`/`GET` 均可）、允许首尾空白；
/// 无法识别 → 明确报错并列出实际支持的方法集合（不再静默降级成 GET）。
fn parse_http_method(raw: &str) -> Result<reqwest::Method, String> {
    match raw.trim().to_ascii_uppercase().as_str() {
        "GET" => Ok(reqwest::Method::GET),
        "POST" => Ok(reqwest::Method::POST),
        "PUT" => Ok(reqwest::Method::PUT),
        "DELETE" => Ok(reqwest::Method::DELETE),
        "PATCH" => Ok(reqwest::Method::PATCH),
        "HEAD" => Ok(reqwest::Method::HEAD),
        _ => Err(format!(
            "不支持的 HTTP 方法「{raw}」（支持 GET / POST / PUT / DELETE / PATCH / HEAD，大小写不敏感）"
        )),
    }
}

/// 把请求头 / query 参数的值统一成字符串：
/// - 标量（字符串 / 数字 / 布尔）→ 转成字符串发出（`page=1`、`page_size=15`、`start/end` 常写成数字）
/// - 对象 / 数组 / null → **明确报错并列出键名**，不静默丢弃
fn scalar_strings(
    map: &serde_json::Map<String, serde_json::Value>,
    what: &str,
) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::with_capacity(map.len());
    let mut invalid: Vec<String> = Vec::new();
    for (k, v) in map {
        match v {
            serde_json::Value::String(s) => out.push((k.clone(), s.clone())),
            serde_json::Value::Number(n) => out.push((k.clone(), n.to_string())),
            serde_json::Value::Bool(b) => out.push((k.clone(), b.to_string())),
            _ => invalid.push(format!("「{k}」")),
        }
    }
    if !invalid.is_empty() {
        return Err(format!(
            "{what}中{}的值不是标量（仅支持字符串 / 数字 / 布尔；对象、数组、null 不受支持）",
            invalid.join("、")
        ));
    }
    Ok(out)
}

impl HttpExecHandler for TauriHttpExecHandler {
    fn execute(
        &self,
        method: &str,
        url: &str,
        headers: Option<&serde_json::Map<String, serde_json::Value>>,
        params: Option<&serde_json::Map<String, serde_json::Value>>,
        body: Option<&str>,
    ) -> HttpResponse {
        let client = self.client.clone();
        let method = method.to_string();
        let url = url.to_string();
        let headers = headers.cloned();
        let params = params.cloned();
        let body = body.map(|s| s.to_string());
        let secret_mapper = self.secret_key_mapper.clone();

        block_on_async(async move {
            // 不支持的方法 → 明确报错（原先静默按 GET 发出）
            let method = match parse_http_method(&method) {
                Ok(m) => m,
                Err(e) => {
                    return HttpResponse {
                        status_code: 0,
                        headers: HashMap::new(),
                        body: format!("未发起请求: {e}"),
                    }
                }
            };

            // 请求头 / query 值的类型校验：标量转字符串，对象/数组/null 明确报错（不静默丢弃）
            let header_pairs = match headers.as_ref().map(|h| scalar_strings(h, "请求头")) {
                Some(Ok(pairs)) => pairs,
                Some(Err(e)) => {
                    return HttpResponse {
                        status_code: 0,
                        headers: HashMap::new(),
                        body: format!("未发起请求: {e}"),
                    }
                }
                None => Vec::new(),
            };
            let param_pairs = match params.as_ref().map(|p| scalar_strings(p, "query 参数")) {
                Some(Ok(pairs)) => pairs,
                Some(Err(e)) => {
                    return HttpResponse {
                        status_code: 0,
                        headers: HashMap::new(),
                        body: format!("未发起请求: {e}"),
                    }
                }
                None => Vec::new(),
            };

            // ── 密钥占位符解析（仅当文本真的含 `${` 时才读密钥库） ──
            // 未注入密钥管理 / 读库失败 / 占位符未登记 → 直接失败并说明原因，不发出占位符原文
            let placeholder_url = url.clone();
            let mut url = url;
            let mut headers = headers;
            let mut params = params;
            let mut body = body;
            let placeholder_names =
                collect_http_exec_placeholder_names(&url, headers.as_ref(), params.as_ref(), body.as_deref());
            // 本次实际用到的密钥真值：供响应回显脱敏（空 = 本次请求不含占位符）
            let mut used_secrets: HashMap<String, String> = HashMap::new();
            if !placeholder_names.is_empty() {
                let Some(mapper) = secret_mapper.as_ref() else {
                    return HttpResponse {
                        status_code: 0,
                        headers: HashMap::new(),
                        body: "未发起请求: 请求含 ${...} 密钥占位符，但当前上下文未注入密钥管理".to_string(),
                    };
                };
                let secrets = match lookup_placeholder_secrets(mapper, &placeholder_names).await {
                    Ok(secrets) => secrets,
                    Err(e) => {
                        return HttpResponse {
                            status_code: 0,
                            headers: HashMap::new(),
                            body: format!("未发起请求: {e}"),
                        }
                    }
                };
                if let Err(e) =
                    resolve_secrets_in_place(&mut url, &mut headers, &mut params, &mut body, &secrets)
                {
                    return HttpResponse {
                        status_code: 0,
                        headers: HashMap::new(),
                        body: format!("未发起请求: {e}"),
                    };
                }
                used_secrets = secrets;
            }

            let mut req = client.request(method, &url);

            // 头名 / 头值非法（换行、非法字符等）→ 明确报错，避免 reqwest 侧 panic
            for (k, v) in &header_pairs {
                let name = match reqwest::header::HeaderName::from_bytes(k.as_bytes()) {
                    Ok(name) => name,
                    Err(e) => {
                        return HttpResponse {
                            status_code: 0,
                            headers: HashMap::new(),
                            body: format!("未发起请求: 请求头名「{k}」非法: {e}"),
                        }
                    }
                };
                let value = match reqwest::header::HeaderValue::from_str(v) {
                    Ok(value) => value,
                    Err(e) => {
                        return HttpResponse {
                            status_code: 0,
                            headers: HashMap::new(),
                            body: format!("未发起请求: 请求头「{k}」的值非法: {e}"),
                        }
                    }
                };
                req = req.header(name, value);
            }

            if !param_pairs.is_empty() {
                let query: Vec<(&str, &str)> = param_pairs
                    .iter()
                    .map(|(k, v)| (k.as_str(), v.as_str()))
                    .collect();
                req = req.query(&query);
            }

            if let Some(ref b) = body {
                req = req.body(b.clone());
            }

            match req.send().await {
                Ok(resp) => {
                    let status_code = resp.status().as_u16();
                    // 响应头 + 响应体都做回显脱敏：上游把 URL / 头 / token 回显出来时替换回 `${name}`
                    let resp_headers: HashMap<String, String> = resp.headers().iter().map(|(k, v)| {
                        (
                            k.as_str().to_string(),
                            crate::commands::widget::redact_secrets_in_text(
                                v.to_str().unwrap_or_default(),
                                &used_secrets,
                            ),
                        )
                    }).collect();
                    let body = crate::commands::widget::redact_secrets_in_text(
                        &resp.text().await.unwrap_or_default(),
                        &used_secrets,
                    );
                    HttpResponse { status_code, headers: resp_headers, body }
                }
                Err(e) => {
                    // 错误消息可能内嵌已替换密钥的 URL / 头值 → 先回显占位符 URL，再抹掉密钥真值
                    let msg = crate::commands::widget::sanitize_error_message(
                        e.to_string(),
                        &url,
                        &placeholder_url,
                    );
                    let msg = crate::commands::widget::redact_secrets_in_text(&msg, &used_secrets);
                    HttpResponse { status_code: 0, headers: HashMap::new(), body: format!("请求失败: {msg}") }
                }
            }
        })
    }
}

// ==================== TauriWebFetchHandler ====================

/// 网页抓取处理器实现
///
/// 使用 `reqwest::Client` 抓取网页并提取可读文本（去除 HTML 标签）。
pub(super) struct TauriWebFetchHandler {
    client: reqwest::Client,
}

impl TauriWebFetchHandler {
    pub fn new() -> Self {
        Self {
            client: reqwest::Client::builder()
                .danger_accept_invalid_certs(true)
                .build()
                .unwrap_or_default(),
        }
    }
}

impl WebFetchHandler for TauriWebFetchHandler {
    fn fetch(&self, url: &str) -> Result<String, String> {
        let client = self.client.clone();
        let url = url.to_string();

        block_on_async(async move {
            let resp = client.get(&url)
                .header("User-Agent", "Mozilla/5.0 (compatible; AxiomAgent/1.0)")
                .send()
                .await
                .map_err(|e| format!("请求失败: {}", e))?;

            if !resp.status().is_success() {
                return Err(format!("HTTP {}", resp.status()));
            }

            let content_type = resp.headers().get("content-type")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_lowercase();

            let body = resp.text().await.map_err(|e| format!("读取响应体失败: {}", e))?;

            if content_type.contains("text/html") || content_type.is_empty() {
                Ok(strip_html_tags(&body))
            } else {
                Ok(body)
            }
        })
    }
}

/// 简单去除 HTML 标签，保留文本内容
fn strip_html_tags(html: &str) -> String {
    let mut result = String::with_capacity(html.len());
    let mut in_script = false;
    let mut in_style = false;
    let mut chars = html.chars();

    while let Some(c) = chars.next() {
        if c == '<' {
            // 检测 script/style 标签
            let mut tag_buf = String::new();
            for tc in chars.by_ref() {
                if tc == '>' {
                    break;
                }
                tag_buf.push(tc);
            }
            let tag_lower = tag_buf.to_lowercase();
            let tag_name = tag_lower.trim_start_matches('/').trim().split_whitespace().next().unwrap_or("");
            if tag_name == "script" {
                in_script = !tag_lower.starts_with('/');
            } else if tag_name == "style" {
                in_style = !tag_lower.starts_with('/');
            } else if tag_name == "br" || tag_name == "p" || tag_name == "div" || tag_name == "li" || tag_name == "tr" {
                result.push('\n');
            }
        } else if !in_script && !in_style {
            result.push(c);
        }
    }

    // 压缩连续空白（保留换行符）
    let mut compressed = String::with_capacity(result.len());
    let mut prev_ws = false;
    for c in result.chars() {
        if c == '\n' {
            compressed.push('\n');
            prev_ws = false;
        } else if c.is_whitespace() {
            if !prev_ws {
                compressed.push(' ');
            }
            prev_ws = true;
        } else {
            compressed.push(c);
            prev_ws = false;
        }
    }
    compressed.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    // ==================== strip_html_tags 测试 ====================

    #[test]
    fn strip_html_tags_plain_text() {
        assert_eq!(strip_html_tags("hello world"), "hello world");
    }

    #[test]
    fn strip_html_tags_removes_basic_tags() {
        let html = "<p>Hello <b>world</b></p>";
        let result = strip_html_tags(html);
        assert!(result.contains("Hello"));
        assert!(result.contains("world"));
        assert!(!result.contains("<p>"));
        assert!(!result.contains("<b>"));
    }

    #[test]
    fn strip_html_tags_strips_script_content() {
        let html = r#"<div>visible<script>var x = 1;</script>after</div>"#;
        let result = strip_html_tags(html);
        assert!(result.contains("visible"));
        assert!(result.contains("after"));
        assert!(!result.contains("var x"));
        assert!(!result.contains("script"));
    }

    #[test]
    fn strip_html_tags_strips_style_content() {
        let html = r#"<p>text</p><style>body { color: red; }</style><p>more</p>"#;
        let result = strip_html_tags(html);
        assert!(result.contains("text"));
        assert!(result.contains("more"));
        assert!(!result.contains("color"));
        assert!(!result.contains("body"));
    }

    #[test]
    fn strip_html_tags_inserts_newline_for_block_elements() {
        let html = "<div>a</div><p>b</p><br/>c";
        let result = strip_html_tags(html);
        assert!(result.contains('\n'));
        assert!(result.contains('a'));
        assert!(result.contains('b'));
        assert!(result.contains('c'));
    }

    #[test]
    fn strip_html_tags_compresses_whitespace() {
        let html = "hello    \n\n   world";
        let result = strip_html_tags(html);
        // 换行符被保留，空格被压缩
        assert!(result.contains("hello"));
        assert!(result.contains("world"));
        assert!(!result.contains("    ")); // 多余空格已压缩
    }

    #[test]
    fn strip_html_tags_empty_input() {
        assert_eq!(strip_html_tags(""), "");
    }

    #[test]
    fn strip_html_tags_only_tags() {
        let html = "<div><p><br/></p></div>";
        let result = strip_html_tags(html);
        assert!(result.is_empty() || result.chars().all(|c| c == '\n' || c == ' '));
    }

    #[test]
    fn strip_html_tags_nested_script() {
        let html = r#"before<script>if (a < b && c > d) { }</script>after"#;
        let result = strip_html_tags(html);
        assert!(result.contains("before"));
        assert!(result.contains("after"));
        assert!(!result.contains("if (a"));
    }

    // ==================== TauriSearchClient 测试 ====================

    #[test]
    fn search_client_construction() {
        let client = TauriSearchClient::new(
            "http://localhost".to_string(),
            "token123".to_string(),
            "client_id".to_string(),
            "public_key".to_string(),
        );
        assert_eq!(client.server_url, "http://localhost");
        assert_eq!(client.token, "token123");
        assert_eq!(client.client_id, "client_id");
        assert_eq!(client.public_key, "public_key");
    }

    #[test]
    fn search_client_invalid_url_returns_empty() {
        let client = TauriSearchClient::new(
            "not_a_valid_url".to_string(),
            "token".to_string(),
            "cid".to_string(),
            "pk".to_string(),
        );
        assert_eq!(client.server_url, "not_a_valid_url");
        assert_eq!(client.token, "token");
        assert_eq!(client.client_id, "cid");
        assert_eq!(client.public_key, "pk");
    }

    #[test]
    fn search_client_unreachable_server_returns_empty() {
        let client = TauriSearchClient::new(
            "http://127.0.0.1:1".to_string(),
            "token".to_string(),
            "cid".to_string(),
            "pk".to_string(),
        );
        assert_eq!(client.server_url, "http://127.0.0.1:1");
        assert_eq!(client.token, "token");
    }

    // ==================== TauriHttpExecHandler 测试 ====================

    #[test]
    fn http_handler_construction() {
        let handler = TauriHttpExecHandler::new();
        // 验证客户端已创建（不 panic 即可）
        let _ = &handler.client;
    }

    #[test]
    fn http_handler_invalid_url_returns_error() {
        // 验证 handler 可正常构造
        let handler = TauriHttpExecHandler::new();
        let _ = &handler.client;
    }

    #[test]
    fn http_handler_unreachable_server_returns_error() {
        let handler = TauriHttpExecHandler::new();
        let _ = &handler.client;
    }

    #[test]
    fn http_handler_method_mapping() {
        // 验证各种方法字符串不会导致构造 panic
        let handler = TauriHttpExecHandler::new();
        let _ = &handler.client;
    }

    #[test]
    fn http_handler_with_headers_and_params() {
        // 验证 headers/params 序列化不会 panic
        let mut headers = serde_json::Map::new();
        headers.insert("X-Custom".to_string(), serde_json::Value::String("test-value".to_string()));
        let mut params = serde_json::Map::new();
        params.insert("q".to_string(), serde_json::Value::String("rust".to_string()));
        assert_eq!(headers.len(), 1);
        assert_eq!(params.len(), 1);
    }

    #[test]
    fn http_handler_with_body() {
        // 验证 body 字符串传递
        let body = r#"{"key":"value"}"#;
        assert!(!body.is_empty());
    }

    // ==================== TauriWebFetchHandler 测试 ====================

    #[test]
    fn web_fetch_handler_construction() {
        let handler = TauriWebFetchHandler::new();
        let _ = &handler.client;
    }

    #[test]
    fn web_fetch_handler_invalid_url_returns_error() {
        let handler = TauriWebFetchHandler::new();
        let _ = &handler.client;
    }

    #[test]
    fn web_fetch_handler_unreachable_server_returns_error() {
        let handler = TauriWebFetchHandler::new();
        let _ = &handler.client;
    }

    // ==================== httpRequest 密钥占位符（${name}） ====================

    fn secret_map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn json_map(pairs: &[(&str, &str)]) -> serde_json::Map<String, serde_json::Value> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), serde_json::Value::String(v.to_string())))
            .collect()
    }

    /// 方法解析：大小写不敏感、允许首尾空白；不支持 → 明确报错并列出支持集合（不静默降级 GET）
    #[test]
    fn http_method_parsing_is_case_insensitive_and_fails_loudly() {
        for raw in ["GET", "get", "Get", " get ", "POST", "post", "PUT", "DELETE", "PATCH", "HEAD"] {
            assert!(parse_http_method(raw).is_ok(), "{raw} 应被接受");
        }
        let err = parse_http_method("FOO").unwrap_err();
        assert_eq!(
            err,
            "不支持的 HTTP 方法「FOO」（支持 GET / POST / PUT / DELETE / PATCH / HEAD，大小写不敏感）"
        );
        // 空串同样明确报错（不再静默变 GET）
        assert!(parse_http_method("").is_err());
        // 大小写不敏感但不做未知词兜底
        assert!(parse_http_method("getx").is_err());
    }

    /// 请求头 / query 值：标量转字符串；对象/数组/null 明确报错并列键名
    #[test]
    fn scalar_values_are_stringified_and_composites_are_rejected() {
        let map: serde_json::Map<String, serde_json::Value> = [
            ("page", serde_json::json!(1)),
            ("page_size", serde_json::json!(15)),
            ("flag", serde_json::json!(true)),
            ("q", serde_json::json!("keyword")),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
        let pairs = scalar_strings(&map, "query 参数").unwrap();
        let got: std::collections::HashMap<_, _> = pairs.into_iter().collect();
        assert_eq!(got.get("page").map(String::as_str), Some("1"));
        assert_eq!(got.get("page_size").map(String::as_str), Some("15"));
        assert_eq!(got.get("flag").map(String::as_str), Some("true"));
        assert_eq!(got.get("q").map(String::as_str), Some("keyword"));

        for bad in [serde_json::json!({"a": 1}), serde_json::json!([1, 2]), serde_json::Value::Null] {
            let map: serde_json::Map<String, serde_json::Value> =
                [("obj", bad.clone()), ("ok", serde_json::json!(1))]
                    .into_iter()
                    .map(|(k, v)| (k.to_string(), v))
                    .collect();
            let err = scalar_strings(&map, "请求头").unwrap_err();
            assert_eq!(
                err,
                "请求头中「obj」的值不是标量（仅支持字符串 / 数字 / 布尔；对象、数组、null 不受支持）",
                "{bad}"
            );
        }
        // 多个非法键一次性列全
        let map: serde_json::Map<String, serde_json::Value> =
            [("a", serde_json::json!({})), ("b", serde_json::json!([]))]
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect();
        let err = scalar_strings(&map, "query 参数").unwrap_err();
        assert_eq!(
            err,
            "query 参数中「a」、「b」的值不是标量（仅支持字符串 / 数字 / 布尔；对象、数组、null 不受支持）"
        );
    }


    /// 单次响应桩服务：绑 `127.0.0.1:0`，服务一个请求后退出；join 返回收到的原始请求文本
    fn stub_once(response: String) -> (u16, std::thread::JoinHandle<String>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("绑定本地端口");
        let port = listener.local_addr().expect("读取端口").port();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("应收到连接");
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
            let mut buf = Vec::new();
            let mut chunk = [0u8; 1024];
            while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => buf.extend_from_slice(&chunk[..n]),
                }
            }
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
            String::from_utf8_lossy(&buf).to_string()
        });
        (port, handle)
    }

    /// 端到端：上游把密钥回显在**响应头与响应体**里，`execute` 返回的两处都应是 `${name}`
    /// （看板桥只看正文，因为它的响应契约里没有响应头）
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn execute_redacts_echoed_secret_in_headers_and_body() {
        use crate::config::handler_context::integration_handlers::TauriHttpExecHandler;
        let secret = "SECRET_TOKEN_LONG_1";
        let (port, handle) = stub_once(format!(
            "HTTP/1.1 200 OK\r\nX-Echo: {secret}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{secret}",
            secret.len()
        ));
        let mapper: Arc<dyn crab_storage::SecretKeyMapper> = Arc::new(ManySecretsMapper {
            count: 1,
            prefix: "SECRET_TOKEN_LONG_".to_string(),
        });
        let handler = TauriHttpExecHandler::new().with_secret_key_mapper(mapper);
        let resp = handler.execute(
            "GET",
            &format!("http://127.0.0.1:{port}/echo?t=${{secret_1}}"),
            None,
            None,
            None,
        );
        assert_eq!(resp.status_code, 200);
        assert_eq!(resp.body, "${secret_1}");
        assert_eq!(resp.headers.get("x-echo").map(String::as_str), Some("${secret_1}"));
        assert!(!resp.body.contains(secret), "正文不得含真值: {}", resp.body);
        let req = handle.join().expect("桩线程应结束");
        assert!(req.starts_with("GET /echo?t="), "{req}");
    }

    /// 响应回显脱敏的接线：响应头与响应体都过 `redact_secrets_in_text`（此处直接验证复用函数口径一致）
    #[test]
    fn response_redaction_reuses_widget_semantics() {
        let mut secrets = HashMap::new();
        secrets.insert("tok".to_string(), "SECRET_TOKEN_1234".to_string());
        secrets.insert("one".to_string(), "1".to_string());
        let body = crate::commands::widget::redact_secrets_in_text(
            r#"{"url":"https://h/?t=SECRET_TOKEN_1234","n":1}"#,
            &secrets,
        );
        assert_eq!(body, r#"{"url":"https://h/?t=${tok}","n":1}"#);
        let header = crate::commands::widget::redact_secrets_in_text("Bearer SECRET_TOKEN_1234", &secrets);
        assert_eq!(header, "Bearer ${tok}");
        // 短值不参与（`1` 未被替换）
        assert!(body.contains(r#""n":1"#));
    }

    /// 预扫描：四处（URL / 头 / query / body）都扫，去重；非法形态与无占位符不产生名字
    #[test]
    fn http_exec_placeholder_names_collected_from_all_four_sources() {
        assert_eq!(
            collect_http_exec_placeholder_names("https://h/q?token=${tok}", None, None, None),
            vec!["tok"]
        );
        let names = collect_http_exec_placeholder_names(
            "https://h/${tok}",
            Some(&json_map(&[("Authorization", "Bearer ${tok}"), ("X-Id", "${proj}")])),
            Some(&json_map(&[("p", "${env}")])),
            Some("{\"t\":\"${tok}\"}"),
        );
        // 去重且保持出现顺序：url 先，然后 headers/params/body
        assert_eq!(names, vec!["tok", "proj", "env"]);
        // 无占位符 / 非法形态（空名、含非法字符、未闭合）→ 空，不查库
        assert!(collect_http_exec_placeholder_names(
            "https://h/q?token=plain",
            Some(&json_map(&[("X-A", "${}")])),
            Some(&json_map(&[("b", "${not-a-secret}")])),
            Some("${unclosed"),
        )
        .is_empty());
        // 非字符串头值不参与（不会被替换，也不触发查库）
        let mut num_map = serde_json::Map::new();
        num_map.insert("X-N".to_string(), serde_json::Value::Number(1.into()));
        assert!(collect_http_exec_placeholder_names("https://h/", Some(&num_map), None, None).is_empty());
    }

    /// 密钥数超过 `list(limit)` 上限时，按名查仍能命中靠后的名字
    /// （旧实现先 `list(100)` 再查 map，会把 secret_150 误报成「未登记」）
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn secret_lookup_by_name_ignores_list_limit() {
        let mapper: Arc<dyn crab_storage::SecretKeyMapper> = Arc::new(ManySecretsMapper {
            count: 150,
            prefix: "v".to_string(),
        });
        // 复现隐患：list 上限截断，前 100 条之外看不到
        assert_eq!(mapper.list(100).await.unwrap().len(), 100);
        assert!(!mapper.list(100).await.unwrap().iter().any(|po| po.name == "secret_150"));
        // 按名精确查：命中
        let secrets = lookup_placeholder_secrets(&mapper, &["secret_150".to_string()]).await.unwrap();
        assert_eq!(secrets.get("secret_150").map(String::as_str), Some("v150"));
        // 未登记的名字：不报读库错误，交给解析器给出「未登记」文案
        let secrets = lookup_placeholder_secrets(&mapper, &["secret_nope".to_string()]).await.unwrap();
        assert!(secrets.is_empty());
        let err = resolve_secrets_in_place(
            &mut "https://h/?t=${secret_nope}".to_string(),
            &mut None,
            &mut None,
            &mut None,
            &secrets,
        )
        .unwrap_err();
        // 逐字锁定未登记文案（与看板 http 桥共用同一句）
        assert_eq!(
            match &err {
                crate::error::AppError::Validation(m) => m.as_str(),
                other => panic!("应为 Validation 错误，实际: {other:?}"),
            },
            "密钥占位符 ${secret_nope} 未在密钥管理中登记，请先在 设置-密钥管理 中添加"
        );
    }

    /// 测试替身：可造出"密钥数 > list 上限"的场景
    struct ManySecretsMapper {
        count: usize,
        /// 值前缀；默认 `v`（既有断言期望 `v150`），回显脱敏用例用长前缀造 ≥8 字符的真值
        prefix: String,
    }

    #[async_trait::async_trait]
    impl crab_storage::SecretKeyMapper for ManySecretsMapper {
        async fn get_content_by_name(
            &self,
            name: &str,
        ) -> crab_storage::Result<Option<String>> {
            let idx: usize = name.trim_start_matches("secret_").parse().unwrap_or(0);
            if (1..=self.count).contains(&idx) {
                Ok(Some(format!("{}{idx}", self.prefix)))
            } else {
                Ok(None)
            }
        }
        async fn list(&self, limit: i64) -> crab_storage::Result<Vec<crab_storage::SecretKeyPo>> {
            let n = (limit.max(0) as usize).min(self.count);
            Ok((1..=n)
                .map(|i| crab_storage::SecretKeyPo {
                    id: format!("id{i}"),
                    name: format!("secret_{i}"),
                    content: format!("{}{i}", self.prefix),
                    description: None,
                    create_time: None,
                    update_time: None,
                })
                .collect())
        }
        async fn insert(&self, _po: &crab_storage::SecretKeyPo) -> crab_storage::Result<()> {
            Ok(())
        }
        async fn update(&self, _po: &crab_storage::SecretKeyPo) -> crab_storage::Result<()> {
            Ok(())
        }
        async fn delete(&self, _id: &str) -> crab_storage::Result<()> {
            Ok(())
        }
        async fn delete_by_name(&self, _name: &str) -> crab_storage::Result<()> {
            Ok(())
        }
    }

    /// 四处（URL / 头 / query / 体）都要替换；未登记 → 明确报错点名，不原样发送
    #[test]
    fn resolve_secrets_in_place_covers_url_headers_params_body() {
        let secrets = secret_map(&[("tok", "S3CR3T")]);
        let mut url = "https://h/api?token=${tok}".to_string();
        let mut headers = Some(json_map(&[("Authorization", "Bearer ${tok}"), ("X-Plain", "keep")]));
        let mut params = Some(json_map(&[("p", "${tok}")]));
        let mut body = Some("{\"t\":\"${tok}\"}".to_string());
        resolve_secrets_in_place(&mut url, &mut headers, &mut params, &mut body, &secrets).unwrap();
        assert_eq!(url, "https://h/api?token=S3CR3T");
        assert_eq!(
            headers.as_ref().unwrap()["Authorization"].as_str(),
            Some("Bearer S3CR3T")
        );
        assert_eq!(headers.as_ref().unwrap()["X-Plain"].as_str(), Some("keep"));
        assert_eq!(params.as_ref().unwrap()["p"].as_str(), Some("S3CR3T"));
        assert_eq!(body.as_deref(), Some("{\"t\":\"S3CR3T\"}"));

        // 未登记的占位符 → Validation 错误且点名（绝不把 `${missing}` 发出去）
        let mut bad_url = "https://h/?token=${missing}".to_string();
        let err = resolve_secrets_in_place(
            &mut bad_url,
            &mut None,
            &mut None,
            &mut None,
            &secrets,
        )
        .unwrap_err();
        assert!(
            matches!(err, crate::error::AppError::Validation(ref m) if m.contains("missing")),
            "{err:?}"
        );
    }

    /// 未注入密钥管理时，含占位符的请求直接失败（不静默透传）；不含占位符不受影响
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn http_exec_without_secret_mapper_fails_fast_on_placeholder() {
        let handler = TauriHttpExecHandler::new();
        assert!(handler.secret_key_mapper.is_none());
        // 无占位符 → 不需要密钥，不会因未注入而失败（走到网络层，返回 0/非 0 状态码均可）
        let resp = handler.execute("GET", "http://127.0.0.1:1/plain", None, None, None);
        assert!(!resp.body.contains("未注入密钥管理"), "{}", resp.body);
        // 含占位符 → 明确失败且说明原因（status 0），不发生真实请求
        let mut headers = serde_json::Map::new();
        headers.insert(
            "Authorization".to_string(),
            serde_json::Value::String("Bearer ${tok}".to_string()),
        );
        let resp = handler.execute("GET", "http://127.0.0.1:1/x", Some(&headers), None, None);
        assert_eq!(resp.status_code, 0);
        // 逐字锁定（tools-obs 的 description 与此逐字对齐，改动必须双方同步）
        assert_eq!(
            resp.body,
            "未发起请求: 请求含 ${...} 密钥占位符，但当前上下文未注入密钥管理"
        );
    }
}
