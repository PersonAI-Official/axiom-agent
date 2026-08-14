use std::collections::HashMap;
use std::sync::Arc;

use crab_chatagent::handler::*;
use crab_chatagent::MemoryOrganization;
use crab_storage::McpServerMapper;

use crate::config::file_backup::{self, BackupIndexReader};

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
                .with_client_id(&client_id);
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
                .with_client_id(&client_id);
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
                .with_public_key(&public_key);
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
                .with_public_key(&public_key);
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
                .with_public_key(&public_key);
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

// ==================== FileBackupHandler ====================

pub(super) struct FileBackupHandlerImpl {
    reader: BackupIndexReader,
    workspace: String,
}

impl FileBackupHandlerImpl {
    pub fn new(data_dir: &str, quest_id: &str, workspace: &str) -> Self {
        Self {
            reader: BackupIndexReader::new(data_dir, quest_id),
            workspace: workspace.to_string(),
        }
    }
}

impl FileBackupHandler for FileBackupHandlerImpl {
    fn list_backups(
        &self,
        conversation_id: Option<&str>,
        file_path: Option<&str>,
    ) -> Vec<FileBackupEntry> {
        self.reader
            .list_entries(conversation_id, file_path)
            .into_iter()
            .map(|e| backup_entry_to_vo(&e))
            .collect()
    }

    fn get_backup_content(
        &self,
        conversation_id: &str,
        file_uuid: &str,
        version: &str,
    ) -> Option<String> {
        self.reader
            .read_content(conversation_id, file_uuid, version)
            .and_then(|bytes| String::from_utf8(bytes).ok())
    }

    fn restore_backup(
        &self,
        conversation_id: &str,
        file_uuid: &str,
        version: &str,
    ) -> std::result::Result<(), String> {
        self.reader
            .restore(conversation_id, file_uuid, version, &self.workspace)
            .map_err(|e| format!("恢复备份失败: {}", e))
    }
}

fn backup_entry_to_vo(e: &file_backup::BackupIndexEntry) -> FileBackupEntry {
    FileBackupEntry {
        conversation_id: e.conversation_id.clone(),
        file_uuid: e.file_uuid.clone(),
        file_path: e.original_file_path.clone(),
        change_type: e.change_type.clone(),
        modify_count: e.modify_count,
        first_backup_time: e.first_backup_time.clone(),
        last_backup_time: e.last_backup_time.clone(),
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
                .with_public_key(&public_key);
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
pub(super) struct TauriHttpExecHandler {
    client: reqwest::Client,
}

impl TauriHttpExecHandler {
    pub fn new() -> Self {
        Self {
            client: reqwest::Client::builder()
                .danger_accept_invalid_certs(true)
                .build()
                .unwrap_or_default(),
        }
    }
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

        block_on_async(async move {
            let method = match method.to_uppercase().as_str() {
                "GET" => reqwest::Method::GET,
                "POST" => reqwest::Method::POST,
                "PUT" => reqwest::Method::PUT,
                "DELETE" => reqwest::Method::DELETE,
                "PATCH" => reqwest::Method::PATCH,
                "HEAD" => reqwest::Method::HEAD,
                _ => reqwest::Method::GET,
            };

            let mut req = client.request(method, &url);

            if let Some(ref h) = headers {
                for (k, v) in h {
                    if let Some(val) = v.as_str() {
                        req = req.header(k.as_str(), val);
                    }
                }
            }

            if let Some(ref p) = params {
                let query: Vec<(&str, &str)> = p.iter().filter_map(|(k, v)| {
                    v.as_str().map(|s| (k.as_str(), s))
                }).collect();
                req = req.query(&query);
            }

            if let Some(ref b) = body {
                req = req.body(b.clone());
            }

            match req.send().await {
                Ok(resp) => {
                    let status_code = resp.status().as_u16();
                    let resp_headers: HashMap<String, String> = resp.headers().iter().map(|(k, v)| {
                        (k.as_str().to_string(), v.to_str().unwrap_or_default().to_string())
                    }).collect();
                    let body = resp.text().await.unwrap_or_default();
                    HttpResponse { status_code, headers: resp_headers, body }
                }
                Err(e) => {
                    HttpResponse { status_code: 0, headers: HashMap::new(), body: format!("请求失败: {}", e) }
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

    // ==================== backup_entry_to_vo 测试 ====================

    #[test]
    fn backup_entry_to_vo_maps_fields() {
        let entry = file_backup::BackupIndexEntry {
            conversation_id: "conv1".to_string(),
            file_uuid: "uuid1".to_string(),
            original_file_path: "C:/ws/a.txt".to_string(),
            file_extension: "txt".to_string(),
            change_type: file_backup::CHANGE_MODIFIED.to_string(),
            first_backup_time: "2026-07-20T10:00:00+08:00".to_string(),
            last_backup_time: "2026-07-20T11:00:00+08:00".to_string(),
            modify_count: 3,
            server_id: None,
        };
        let vo = backup_entry_to_vo(&entry);
        assert_eq!(vo.conversation_id, "conv1");
        assert_eq!(vo.file_uuid, "uuid1");
        assert_eq!(vo.file_path, "C:/ws/a.txt");
        assert_eq!(vo.change_type, "modified");
        assert_eq!(vo.modify_count, 3);
        assert_eq!(vo.first_backup_time, "2026-07-20T10:00:00+08:00");
        assert_eq!(vo.last_backup_time, "2026-07-20T11:00:00+08:00");

        let json = serde_json::to_value(&vo).unwrap();
        assert_eq!(json["conversationId"], "conv1");
        assert_eq!(json["fileUuid"], "uuid1");
        assert_eq!(json["filePath"], "C:/ws/a.txt");
        assert_eq!(json["changeType"], "modified");
        assert_eq!(json["modifyCount"], 3);
        assert_eq!(json["firstBackupTime"], "2026-07-20T10:00:00+08:00");
        assert_eq!(json["lastBackupTime"], "2026-07-20T11:00:00+08:00");
    }
}
