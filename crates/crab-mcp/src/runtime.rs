use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use rmcp::model::{
    CallToolRequestParams, ClientCapabilities, ClientInfo, ContentBlock, Implementation,
    ResourceContents,
};
use rmcp::service::{NotificationContext, RoleClient, RunningService, ServiceError, ServiceExt};
use rmcp::transport::auth::{
    AuthClient, AuthError, AuthorizationManager, AuthorizationSession, CredentialStore,
    StoredCredentials,
};
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::transport::{StreamableHttpClientTransport, TokioChildProcess};
use rmcp::ClientHandler;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;

use crate::config::{McpServerConfig, McpTransportConfig};
use crate::error::McpError;

const OAUTH_CALLBACK_TIMEOUT_SECS: u64 = 300;

/// MCP Server 提供的工具信息
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpToolInfo {
    pub name: String,
    pub description: Option<String>,
    pub input_schema: serde_json::Value,
}

/// 已连接的 MCP Server 元信息
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpConnectedServerMeta {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
}

/// 运行时可选配置
#[derive(Debug, Clone, Default)]
pub struct McpRuntimeConfig {
    /// OAuth 凭据持久化目录
    pub oauth_credential_dir: Option<PathBuf>,
    /// 工具结果中二进制内容的落盘目录
    pub tool_content_dir: Option<PathBuf>,
    /// bundled 运行时资源目录（node/python），子进程启动时注入 PATH
    pub runtime_dir: Option<PathBuf>,
}

/// 运行时事件回调
pub trait McpEventHandler: Send + Sync {
    /// OAuth 授权链接已生成，等待用户在浏览器完成授权
    fn on_oauth_authorize_url(&self, server_id: &str, url: &str);
    /// 远端工具列表已变化并重新拉取
    fn on_tools_changed(&self, server_id: &str);
}

fn read_lock<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(|e| e.into_inner())
}

fn write_lock<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(|e| e.into_inner())
}

fn mutex_lock<T>(lock: &StdMutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(|e| e.into_inner())
}

fn client_info() -> ClientInfo {
    ClientInfo::new(
        ClientCapabilities::default(),
        Implementation::new("axiom-agent", env!("CARGO_PKG_VERSION")),
    )
}

type McpService = RunningService<RoleClient, CrabMcpClientHandler>;

struct McpConnection {
    service: McpService,
    name: String,
    description: Option<String>,
    tools: Vec<McpToolInfo>,
    timeout_secs: u64,
    ref_count: usize,
}

/// 客户端处理器，接收服务端的工具列表变更通知
struct CrabMcpClientHandler {
    client_info: ClientInfo,
    server_id: String,
    tools_changed_tx: mpsc::UnboundedSender<String>,
}

impl ClientHandler for CrabMcpClientHandler {
    fn get_info(&self) -> ClientInfo {
        self.client_info.clone()
    }

    fn on_tool_list_changed(
        &self,
        _context: NotificationContext<RoleClient>,
    ) -> impl std::future::Future<Output = ()> + rmcp::service::MaybeSendFuture + '_ {
        let _ = self.tools_changed_tx.send(self.server_id.clone());
        std::future::ready(())
    }
}

/// 基于文件的 OAuth 凭据存储，持久化为 JSON
struct FileCredentialStore {
    path: PathBuf,
}

impl FileCredentialStore {
    fn new(path: PathBuf) -> Self {
        Self { path }
    }
}

#[async_trait::async_trait]
impl CredentialStore for FileCredentialStore {
    async fn load(&self) -> Result<Option<StoredCredentials>, AuthError> {
        match tokio::fs::read(&self.path).await {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| AuthError::InternalError(format!("凭据文件解析失败: {e}"))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(AuthError::InternalError(format!("凭据文件读取失败: {e}"))),
        }
    }

    async fn save(&self, credentials: StoredCredentials) -> Result<(), AuthError> {
        if let Some(parent) = self.path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| AuthError::InternalError(format!("凭据目录创建失败: {e}")))?;
        }
        let json = serde_json::to_vec_pretty(&credentials)
            .map_err(|e| AuthError::InternalError(format!("凭据序列化失败: {e}")))?;
        tokio::fs::write(&self.path, json)
            .await
            .map_err(|e| AuthError::InternalError(format!("凭据文件写入失败: {e}")))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            tokio::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o600))
                .await
                .map_err(|e| AuthError::InternalError(format!("凭据文件权限设置失败: {e}")))?;
        }
        Ok(())
    }

    async fn clear(&self) -> Result<(), AuthError> {
        match tokio::fs::remove_file(&self.path).await {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(AuthError::InternalError(format!("凭据文件删除失败: {e}"))),
        }
    }
}

/// MCP 客户端运行时，维护 配置hash -> 连接 的连接池，行 id 经 id_to_hash 映射到共享连接
pub struct McpRuntime {
    connections: Arc<RwLock<HashMap<String, McpConnection>>>,
    id_to_hash: Arc<RwLock<HashMap<String, String>>>,
    connect_locks: StdMutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    authorize_tokens: StdMutex<HashMap<String, tokio_util::sync::CancellationToken>>,
    config: McpRuntimeConfig,
    event_handler: Arc<RwLock<Option<Arc<dyn McpEventHandler>>>>,
    tools_changed_tx: mpsc::UnboundedSender<String>,
    tools_changed_rx: tokio::sync::Mutex<Option<mpsc::UnboundedReceiver<String>>>,
    dispatcher_started: AtomicBool,
}

impl McpRuntime {
    pub fn new() -> Self {
        Self::with_config(McpRuntimeConfig::default())
    }

    pub fn with_config(config: McpRuntimeConfig) -> Self {
        let (tools_changed_tx, tools_changed_rx) = mpsc::unbounded_channel();
        Self {
            connections: Arc::new(RwLock::new(HashMap::new())),
            id_to_hash: Arc::new(RwLock::new(HashMap::new())),
            connect_locks: StdMutex::new(HashMap::new()),
            authorize_tokens: StdMutex::new(HashMap::new()),
            config,
            event_handler: Arc::new(RwLock::new(None)),
            tools_changed_tx,
            tools_changed_rx: tokio::sync::Mutex::new(Some(tools_changed_rx)),
            dispatcher_started: AtomicBool::new(false),
        }
    }

    pub fn set_event_handler(&self, handler: Arc<dyn McpEventHandler>) {
        *write_lock(&self.event_handler) = Some(handler);
    }

    fn new_client_handler(&self, server_id: &str) -> CrabMcpClientHandler {
        CrabMcpClientHandler {
            client_info: client_info(),
            server_id: server_id.to_string(),
            tools_changed_tx: self.tools_changed_tx.clone(),
        }
    }

    fn connect_lock(&self, hash: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = mutex_lock(&self.connect_locks);
        Arc::clone(
            locks
                .entry(hash.to_string())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
        )
    }

    fn resolve_hash(&self, server_id: &str) -> Option<String> {
        if let Some(hash) = read_lock(&self.id_to_hash).get(server_id) {
            return Some(hash.clone());
        }
        if read_lock(&self.connections).contains_key(server_id) {
            return Some(server_id.to_string());
        }
        None
    }

    pub fn cancel_authorize(&self, server_id: &str) -> bool {
        let key = self
            .resolve_hash(server_id)
            .unwrap_or_else(|| server_id.to_string());
        let token = mutex_lock(&self.authorize_tokens).get(&key).cloned();
        match token {
            Some(token) => {
                token.cancel();
                true
            }
            None => false,
        }
    }

    /// 懒启动工具列表变更分发任务（需在 tokio 运行时内首次连接时调用）
    async fn ensure_tools_dispatcher(&self) {
        if self.dispatcher_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let mut rx_slot = self.tools_changed_rx.lock().await;
        let Some(mut rx) = rx_slot.take() else {
            return;
        };
        let connections = Arc::clone(&self.connections);
        let id_to_hash = Arc::clone(&self.id_to_hash);
        let event_handler = Arc::clone(&self.event_handler);
        tokio::spawn(async move {
            while let Some(hash) = rx.recv().await {
                let peer = read_lock(&connections)
                    .get(&hash)
                    .map(|conn| conn.service.peer().clone());
                let Some(peer) = peer else {
                    continue;
                };
                match peer.list_all_tools().await {
                    Ok(tools) => {
                        let tools = tools.iter().map(tool_info).collect();
                        if let Some(conn) = write_lock(&connections).get_mut(&hash) {
                            conn.tools = tools;
                        }
                        if let Some(handler) = read_lock(&event_handler).clone() {
                            let mut ids: Vec<String> = read_lock(&id_to_hash)
                                .iter()
                                .filter(|(_, h)| **h == hash)
                                .map(|(id, _)| id.clone())
                                .collect();
                            if ids.is_empty() {
                                ids.push(hash.clone());
                            }
                            for id in ids {
                                handler.on_tools_changed(&id);
                            }
                        }
                    }
                    Err(e) => {
                        tracing::warn!(server_id = %hash, error = %e, "MCP 工具列表刷新失败");
                    }
                }
            }
        });
    }

    pub fn is_connected(&self, server_id: &str) -> bool {
        self.resolve_hash(server_id).is_some()
    }

    pub fn connected_server_ids(&self) -> Vec<String> {
        read_lock(&self.id_to_hash).keys().cloned().collect()
    }

    /// 列出当前已连接的 MCP Server 元信息（每个行 id 一条，name/description 取共享连接上首连配置的值）
    pub fn list_connected_servers(&self) -> Vec<McpConnectedServerMeta> {
        let connections = read_lock(&self.connections);
        read_lock(&self.id_to_hash)
            .iter()
            .filter_map(|(id, hash)| {
                connections.get(hash).map(|conn| McpConnectedServerMeta {
                    id: id.clone(),
                    name: conn.name.clone(),
                    description: conn.description.clone(),
                })
            })
            .collect()
    }

    /// 读取缓存的工具列表（连接时拉取并缓存）
    pub fn list_tools(&self, server_id: &str) -> Option<Vec<McpToolInfo>> {
        let hash = self.resolve_hash(server_id)?;
        read_lock(&self.connections)
            .get(&hash)
            .map(|conn| conn.tools.clone())
    }

    /// 建立连接并拉取工具列表；已连接时先断开旧连接。
    /// 非交互模式：OAuth 服务器无有效凭据时返回 AuthorizationRequired，不触发授权流程
    pub async fn connect(&self, config: &McpServerConfig) -> Result<Vec<McpToolInfo>, McpError> {
        self.connect_inner(config, false).await
    }

    /// 交互模式连接：OAuth 服务器无有效凭据时走完整授权流程
    pub async fn connect_interactive(
        &self,
        config: &McpServerConfig,
    ) -> Result<Vec<McpToolInfo>, McpError> {
        self.connect_inner(config, true).await
    }

    async fn connect_inner(
        &self,
        config: &McpServerConfig,
        interactive: bool,
    ) -> Result<Vec<McpToolInfo>, McpError> {
        let hash = config.config_hash();
        let _connect_guard = self.connect_lock(&hash).lock_owned().await;
        self.disconnect(&config.id).await;
        self.ensure_tools_dispatcher().await;

        {
            let mut connections = write_lock(&self.connections);
            if let Some(conn) = connections.get_mut(&hash) {
                conn.ref_count += 1;
                let tools = conn.tools.clone();
                write_lock(&self.id_to_hash).insert(config.id.clone(), hash);
                return Ok(tools);
            }
        }

        let timeout = Duration::from_secs(config.timeout_secs.max(1));
        let service = tokio::time::timeout(timeout, self.serve(config, &hash, interactive))
            .await
            .map_err(|_| McpError::Timeout(config.timeout_secs))??;

        let tools = tokio::time::timeout(timeout, Self::fetch_all_tools(&service))
            .await
            .map_err(|_| McpError::Timeout(config.timeout_secs))??;

        write_lock(&self.connections).insert(
            hash.clone(),
            McpConnection {
                service,
                name: config.name.clone(),
                description: config.description.clone(),
                tools: tools.clone(),
                timeout_secs: config.timeout_secs,
                ref_count: 1,
            },
        );
        write_lock(&self.id_to_hash).insert(config.id.clone(), hash);
        Ok(tools)
    }

    pub async fn disconnect(&self, server_id: &str) {
        let hash = write_lock(&self.id_to_hash).remove(server_id);
        let Some(hash) = hash else {
            let connection = write_lock(&self.connections).remove(server_id);
            if let Some(connection) = connection {
                if let Err(e) = connection.service.cancel().await {
                    tracing::warn!(server_id = %server_id, error = %e, "MCP 连接关闭异常");
                }
            }
            return;
        };
        let connection = {
            let mut connections = write_lock(&self.connections);
            match connections.get_mut(&hash) {
                Some(conn) => {
                    conn.ref_count = conn.ref_count.saturating_sub(1);
                    if conn.ref_count == 0 {
                        connections.remove(&hash)
                    } else {
                        None
                    }
                }
                None => None,
            }
        };
        if let Some(connection) = connection {
            if let Err(e) = connection.service.cancel().await {
                tracing::warn!(server_id = %server_id, error = %e, "MCP 连接关闭异常");
            }
        }
    }

    /// 调用远端工具，结果内容渲染为文本返回
    pub async fn call_tool(
        &self,
        server_id: &str,
        tool_name: &str,
        arguments: serde_json::Value,
    ) -> Result<String, McpError> {
        let (peer, timeout_secs, hash) = {
            let hash = self
                .resolve_hash(server_id)
                .ok_or_else(|| McpError::NotConnected(server_id.to_string()))?;
            let connections = read_lock(&self.connections);
            let connection = connections
                .get(&hash)
                .ok_or_else(|| McpError::NotConnected(server_id.to_string()))?;
            (connection.service.peer().clone(), connection.timeout_secs, hash)
        };

        let mut params = CallToolRequestParams::new(tool_name.to_string());
        if let Some(args) = arguments.as_object() {
            params = params.with_arguments(args.clone());
        }
        let result = match tokio::time::timeout(
            Duration::from_secs(timeout_secs.max(1)),
            peer.call_tool(params),
        )
        .await
        {
            Err(_) => return Err(McpError::Timeout(timeout_secs)),
            Ok(result) => result,
        };
        let result = match result {
            Ok(result) => result,
            Err(e) => {
                let fatal = peer.is_transport_closed()
                    || matches!(
                        e,
                        ServiceError::TransportSend(_) | ServiceError::TransportClosed
                    );
                if fatal {
                    self.remove_dead_connection(&hash).await;
                }
                return Err(McpError::CallTool(e.to_string()));
            }
        };

        self.render_tool_result(server_id, &result.content).await
    }

    /// 移除传输层已断开的死连接并通知上层刷新工具列表
    async fn remove_dead_connection(&self, hash: &str) {
        let connection = write_lock(&self.connections).remove(hash);
        let Some(connection) = connection else {
            return;
        };
        tracing::warn!(server_id = %hash, "MCP 连接传输层断开，已移除");
        if let Err(e) = connection.service.cancel().await {
            tracing::warn!(server_id = %hash, error = %e, "MCP 死连接关闭异常");
        }
        let mut affected: Vec<String> = {
            let mut mapping = write_lock(&self.id_to_hash);
            let ids = mapping
                .iter()
                .filter(|(_, h)| *h == hash)
                .map(|(id, _)| id.clone())
                .collect();
            mapping.retain(|_, h| h != hash);
            ids
        };
        if let Some(handler) = read_lock(&self.event_handler).clone() {
            if affected.is_empty() {
                affected.push(hash.to_string());
            }
            for id in affected {
                handler.on_tools_changed(&id);
            }
        }
    }

    /// 渲染工具结果：纯文本直接拼接，混合内容逐 block 渲染
    async fn render_tool_result(
        &self,
        server_id: &str,
        content: &[ContentBlock],
    ) -> Result<String, McpError> {
        if content
            .iter()
            .all(|c| matches!(c, ContentBlock::Text(_)))
        {
            let text = content
                .iter()
                .filter_map(|c| c.as_text().map(|t| t.text.clone()))
                .collect::<Vec<_>>()
                .join("\n");
            if !text.is_empty() {
                return Ok(text);
            }
            return serde_json::to_string_pretty(content)
                .map_err(|e| McpError::CallTool(format!("结果序列化失败: {e}")));
        }

        let mut lines = Vec::with_capacity(content.len());
        for block in content {
            match block {
                ContentBlock::Text(t) => lines.push(t.text.clone()),
                ContentBlock::Image(image) => {
                    lines.push(
                        self.render_binary(server_id, "图片", &image.data, &image.mime_type)
                            .await?,
                    );
                }
                ContentBlock::Audio(audio) => {
                    lines.push(
                        self.render_binary(server_id, "音频", &audio.data, &audio.mime_type)
                            .await?,
                    );
                }
                ContentBlock::Resource(resource) => match &resource.resource {
                    ResourceContents::TextResourceContents { text, .. } => {
                        lines.push(text.clone());
                    }
                    ResourceContents::BlobResourceContents {
                        blob, mime_type, ..
                    } => {
                        lines.push(
                            self.render_binary(
                                server_id,
                                "资源",
                                blob,
                                mime_type.as_deref().unwrap_or("application/octet-stream"),
                            )
                            .await?,
                        );
                    }
                    other => lines.push(
                        serde_json::to_string(other).unwrap_or_else(|_| "[未知资源内容]".into()),
                    ),
                },
                ContentBlock::ResourceLink(link) => {
                    lines.push(format!("[资源链接: {} {}]", link.name, link.uri));
                }
                other => lines.push(
                    serde_json::to_string(other).unwrap_or_else(|_| "[未知内容]".into()),
                ),
            }
        }
        Ok(lines.join("\n"))
    }

    /// 二进制内容落盘；未配置目录时只输出摘要
    async fn render_binary(
        &self,
        server_id: &str,
        kind: &str,
        data: &str,
        mime_type: &str,
    ) -> Result<String, McpError> {
        let Some(base_dir) = &self.config.tool_content_dir else {
            return Ok(format!(
                "[{kind}内容 {mime_type}, base64 数据 {} 字节]",
                data.len()
            ));
        };
        let bytes = BASE64
            .decode(data)
            .map_err(|e| McpError::CallTool(format!("base64 解码失败: {e}")))?;
        let dir = base_dir.join(server_id);
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|e| McpError::CallTool(format!("内容目录创建失败: {e}")))?;
        let path = dir.join(format!("{}.{}", uuid::Uuid::new_v4(), mime_ext(mime_type)));
        tokio::fs::write(&path, &bytes)
            .await
            .map_err(|e| McpError::CallTool(format!("内容文件写入失败: {e}")))?;
        Ok(format!(
            "[{kind}内容 {mime_type} 已保存: {}]",
            path.display()
        ))
    }

    async fn serve(&self, config: &McpServerConfig, hash: &str, interactive: bool) -> Result<McpService, McpError> {
        match &config.transport {
            McpTransportConfig::Stdio { command, args, env } => {
                if command.trim().is_empty() {
                    return Err(McpError::InvalidConfig("stdio 命令不能为空".into()));
                }
                let (program, resolved_args) = crate::runtime_env::resolve_stdio_command(
                    command,
                    args,
                    self.config.runtime_dir.as_deref(),
                )?;
                let mut cmd = tokio::process::Command::new(program);
                cmd.args(resolved_args);
                for (k, v) in env {
                    cmd.env(k, v);
                }
                for (k, v) in crate::runtime_env::MIRROR_ENVS {
                    if !env.contains_key(k) && std::env::var_os(k).is_none() {
                        cmd.env(k, v);
                    }
                }
                // 注入 bundled 运行时（node/python）到 PATH，使 npx/node 可直接使用
                if let Some(ref runtime_dir) = self.config.runtime_dir {
                    let node_dir = runtime_dir.join("node");
                    let python_dir = runtime_dir.join("python");
                    let uv_dir = runtime_dir.join("uv");
                    let mut paths = Vec::new();
                    if node_dir.exists() {
                        paths.push(node_dir);
                    }
                    if python_dir.exists() {
                        paths.push(python_dir);
                    }
                    if uv_dir.exists() {
                        paths.push(uv_dir);
                    }
                    if !paths.is_empty() {
                        if let Some(original_path) = std::env::var_os("PATH") {
                            paths.extend(std::env::split_paths(&original_path));
                        }
                        if let Ok(new_path) = std::env::join_paths(&paths) {
                            cmd.env("PATH", new_path);
                        }
                    }
                }
                // Windows GUI 主进程无控制台可继承，CREATE_NO_WINDOW 抑制 MCP stdio 子进程弹命令行窗口
                #[cfg(windows)]
                cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
                let transport = TokioChildProcess::new(cmd)
                    .map_err(|e| McpError::Connect(format!("子进程启动失败: {e}")))?;
                self.new_client_handler(hash)
                    .serve(transport)
                    .await
                    .map_err(|e| McpError::Connect(e.to_string()))
            }
            McpTransportConfig::Http {
                url,
                headers,
                oauth,
            } => {
                if url.trim().is_empty() {
                    return Err(McpError::InvalidConfig("http 地址不能为空".into()));
                }
                let mut header_map = HashMap::new();
                for (k, v) in headers {
                    let name = http::HeaderName::try_from(k.as_str())
                        .map_err(|e| McpError::InvalidConfig(format!("请求头名无效 {k}: {e}")))?;
                    let value = http::HeaderValue::try_from(v.as_str()).map_err(|e| {
                        McpError::InvalidConfig(format!("请求头值无效 {k}: {e}"))
                    })?;
                    header_map.insert(name, value);
                }
                let transport_config = StreamableHttpClientTransportConfig::with_uri(url.as_str())
                    .custom_headers(header_map);
                if !oauth {
                    let transport = StreamableHttpClientTransport::from_config(transport_config);
                    return self
                        .new_client_handler(hash)
                        .serve(transport)
                        .await
                        .map_err(|e| McpError::Connect(e.to_string()));
                }
                let auth_manager = self
                    .build_auth_manager(&config.id, hash, url, interactive)
                    .await?;
                let reqwest_client = reqwest::Client::builder()
                    .build()
                    .map_err(|e| McpError::Connect(format!("HTTP 客户端构建失败: {e}")))?;
                let transport = StreamableHttpClientTransport::with_client(
                    AuthClient::new(reqwest_client, auth_manager),
                    transport_config,
                );
                self.new_client_handler(hash)
                    .serve(transport)
                    .await
                    .map_err(|e| McpError::Connect(e.to_string()))
            }
        }
    }

    /// 构建已认证的 AuthorizationManager；无有效凭据时按模式返回错误或走授权流程
    /// server_id 用于对外错误与事件，key（配置 hash）用于凭据文件与授权令牌
    async fn build_auth_manager(
        &self,
        server_id: &str,
        key: &str,
        url: &str,
        interactive: bool,
    ) -> Result<AuthorizationManager, McpError> {
        let credential_dir = self.config.oauth_credential_dir.clone().ok_or_else(|| {
            McpError::InvalidConfig(format!("服务器 {server_id} 启用 OAuth 但未配置凭据目录"))
        })?;
        let store = FileCredentialStore::new(credential_dir.join(format!("{key}.json")));
        let mut manager = AuthorizationManager::new(url)
            .await
            .map_err(|e| McpError::Connect(format!("OAuth 初始化失败: {e}")))?;
        manager.set_credential_store(store);
        match manager.initialize_from_store().await {
            Ok(true) => Ok(manager),
            Ok(false) if interactive => self.run_auth_flow(server_id, key, manager).await,
            Ok(false) => Err(McpError::AuthorizationRequired(server_id.to_string())),
            Err(e) => Err(McpError::Connect(format!("OAuth 凭据加载失败: {e}"))),
        }
    }

    /// 完整 OAuth 授权流程：生成授权链接、等待浏览器回调、换取令牌
    async fn run_auth_flow(
        &self,
        server_id: &str,
        key: &str,
        manager: AuthorizationManager,
    ) -> Result<AuthorizationManager, McpError> {
        let token = tokio_util::sync::CancellationToken::new();
        mutex_lock(&self.authorize_tokens).insert(key.to_string(), token.clone());
        let result = self.run_auth_flow_inner(server_id, manager, token).await;
        mutex_lock(&self.authorize_tokens).remove(key);
        result
    }

    async fn run_auth_flow_inner(
        &self,
        server_id: &str,
        mut manager: AuthorizationManager,
        token: tokio_util::sync::CancellationToken,
    ) -> Result<AuthorizationManager, McpError> {
        let metadata = manager
            .discover_metadata()
            .await
            .map_err(|e| McpError::Connect(format!("OAuth 元数据发现失败: {e}")))?;
        manager.set_metadata(metadata);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| McpError::Connect(format!("OAuth 回调监听失败: {e}")))?;
        let port = listener
            .local_addr()
            .map_err(|e| McpError::Connect(format!("OAuth 回调端口获取失败: {e}")))?
            .port();
        let redirect_uri = format!("http://127.0.0.1:{port}/callback");

        let scopes: [&str; 0] = [];
        let session =
            AuthorizationSession::new(manager, &scopes, &redirect_uri, Some("axiom运维智能体"), None)
                .await
                .map_err(|e| McpError::Connect(format!("OAuth 授权会话创建失败: {e}")))?;

        if let Some(handler) = read_lock(&self.event_handler).clone() {
            handler.on_oauth_authorize_url(server_id, session.get_authorization_url());
        } else {
            tracing::warn!(server_id = %server_id, "未设置 MCP 事件处理器，无法展示 OAuth 授权链接");
        }

        let callback_url = tokio::select! {
            _ = token.cancelled() => {
                return Err(McpError::Connect("OAuth 授权已取消".into()));
            }
            result = tokio::time::timeout(
                Duration::from_secs(OAUTH_CALLBACK_TIMEOUT_SECS),
                wait_oauth_callback(listener, port),
            ) => result.map_err(|_| McpError::Timeout(OAUTH_CALLBACK_TIMEOUT_SECS))??,
        };

        session
            .handle_callback_url(&callback_url)
            .await
            .map_err(|e| McpError::Connect(format!("OAuth 令牌交换失败: {e}")))?;
        Ok(session.auth_manager)
    }

    async fn fetch_all_tools(service: &McpService) -> Result<Vec<McpToolInfo>, McpError> {
        let tools = service
            .peer()
            .list_all_tools()
            .await
            .map_err(|e| McpError::ListTools(e.to_string()))?;
        Ok(tools.iter().map(tool_info).collect())
    }
}

impl Default for McpRuntime {
    fn default() -> Self {
        Self::new()
    }
}

fn tool_info(tool: &rmcp::model::Tool) -> McpToolInfo {
    McpToolInfo {
        name: tool.name.to_string(),
        description: tool.description.as_ref().map(|d| d.to_string()),
        input_schema: serde_json::Value::Object((*tool.input_schema).clone()),
    }
}

/// 从 mime subtype 推导文件扩展名，清洗非法字符
fn mime_ext(mime_type: &str) -> String {
    let ext: String = mime_type
        .split('/')
        .nth(1)
        .unwrap_or("bin")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(16)
        .collect();
    if ext.is_empty() { "bin".into() } else { ext }
}

/// 等待一次 OAuth 浏览器回调，返回完整回调 URL
async fn wait_oauth_callback(
    listener: tokio::net::TcpListener,
    port: u16,
) -> Result<String, McpError> {
    let (mut stream, _) = listener
        .accept()
        .await
        .map_err(|e| McpError::Connect(format!("OAuth 回调接收失败: {e}")))?;

    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    let request_line_end = loop {
        let n = stream
            .read(&mut chunk)
            .await
            .map_err(|e| McpError::Connect(format!("OAuth 回调读取失败: {e}")))?;
        if n == 0 {
            return Err(McpError::Connect("OAuth 回调连接被关闭".into()));
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buf.windows(2).position(|w| w == b"\r\n") {
            break pos;
        }
        if buf.len() > 8192 {
            return Err(McpError::Connect("OAuth 回调请求过大".into()));
        }
    };
    let request_line = String::from_utf8_lossy(&buf[..request_line_end]).into_owned();
    let path = request_line.split_whitespace().nth(1).unwrap_or("/");

    let error = query_param(path, "error");
    let (status, message) = match &error {
        Some(_) => ("400 Bad Request", "授权失败，请返回应用重试"),
        None => ("200 OK", "授权成功，请关闭此页面"),
    };
    let html = format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>axiom运维智能体</title></head><body><p>{message}</p></body></html>"
    );
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
        html.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;

    if let Some(error) = error {
        return Err(McpError::Connect(format!("OAuth 授权被拒绝: {error}")));
    }
    Ok(format!("http://127.0.0.1:{port}{path}"))
}

fn query_param(path: &str, key: &str) -> Option<String> {
    path.split('?').nth(1)?.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        if k == key { Some(v.to_string()) } else { None }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    use rmcp::model::{
        CallToolResult, ContentBlock, ListToolsResult, PaginatedRequestParams, ServerCapabilities,
        Tool,
    };
    use rmcp::service::RequestContext;
    use rmcp::transport::IntoTransport;
    use rmcp::{RoleServer, ServerHandler, serve_server};

    struct EchoServer;

    impl ServerHandler for EchoServer {
        fn get_info(&self) -> rmcp::model::ServerInfo {
            let mut info = rmcp::model::ServerInfo::new(
                ServerCapabilities::builder().enable_tools().build(),
            );
            info.server_info = Implementation::new("echo-test-server", "0.1.0");
            info
        }

        async fn list_tools(
            &self,
            _request: Option<PaginatedRequestParams>,
            _context: RequestContext<RoleServer>,
        ) -> Result<ListToolsResult, rmcp::ErrorData> {
            let schema = || {
                Arc::new(
                    serde_json::json!({
                        "type": "object",
                        "properties": {"text": {"type": "string", "description": "要回显的文本"}},
                        "required": ["text"]
                    })
                    .as_object()
                    .unwrap()
                    .clone(),
                )
            };
            Ok(ListToolsResult::with_all_items(vec![
                Tool::new("echo", "回显输入内容", schema()),
                Tool::new("mixed", "返回文本与图片", schema()),
            ]))
        }

        async fn call_tool(
            &self,
            request: CallToolRequestParams,
            _context: RequestContext<RoleServer>,
        ) -> Result<CallToolResult, rmcp::ErrorData> {
            let text = request
                .arguments
                .as_ref()
                .and_then(|a| a.get("text"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if request.name.as_ref() == "mixed" {
                return Ok(CallToolResult::success(vec![
                    ContentBlock::text(text),
                    ContentBlock::image("cG5nLWJ5dGVz", "image/png"),
                ]));
            }
            if request.name.as_ref() != "echo" {
                return Err(rmcp::ErrorData::invalid_params("未知工具", None));
            }
            Ok(CallToolResult::success(vec![ContentBlock::text(text)]))
        }
    }

    fn test_config(id: &str) -> McpServerConfig {
        McpServerConfig {
            id: id.into(),
            name: id.into(),
            description: None,
            transport: McpTransportConfig::Stdio {
                command: "echo-test".into(),
                args: vec![id.into()],
                env: HashMap::new(),
            },
            timeout_secs: 30,
        }
    }

    fn shared_config(id: &str, args: Vec<String>) -> McpServerConfig {
        McpServerConfig {
            id: id.into(),
            name: id.into(),
            description: None,
            transport: McpTransportConfig::Stdio {
                command: "shared-test".into(),
                args,
                env: HashMap::new(),
            },
            timeout_secs: 30,
        }
    }

    impl McpRuntime {
        /// 测试用：通过惰性构造的 transport 建立连接；相同配置 hash 已连接时直接复用
        async fn connect_transport<T, E, A, F>(
            &self,
            config: &McpServerConfig,
            make_transport: F,
        ) -> Result<Vec<McpToolInfo>, McpError>
        where
            T: IntoTransport<RoleClient, E, A>,
            E: std::error::Error + Send + Sync + 'static,
            F: FnOnce() -> T,
        {
            let hash = config.config_hash();
            let _connect_guard = self.connect_lock(&hash).lock_owned().await;
            self.disconnect(&config.id).await;
            self.ensure_tools_dispatcher().await;
            {
                let mut connections = write_lock(&self.connections);
                if let Some(conn) = connections.get_mut(&hash) {
                    conn.ref_count += 1;
                    let tools = conn.tools.clone();
                    write_lock(&self.id_to_hash).insert(config.id.clone(), hash);
                    return Ok(tools);
                }
            }
            let service = self
                .new_client_handler(&hash)
                .serve(make_transport())
                .await
                .map_err(|e| McpError::Connect(e.to_string()))?;
            let tools = Self::fetch_all_tools(&service).await?;
            write_lock(&self.connections).insert(
                hash.clone(),
                McpConnection {
                    service,
                    name: config.name.clone(),
                    description: config.description.clone(),
                    tools: tools.clone(),
                    timeout_secs: config.timeout_secs,
                    ref_count: 1,
                },
            );
            write_lock(&self.id_to_hash).insert(config.id.clone(), hash);
            Ok(tools)
        }
    }

    struct RecordingHandler {
        oauth_urls: Mutex<Vec<String>>,
        tools_changed: Mutex<Vec<String>>,
    }

    impl RecordingHandler {
        fn new() -> Self {
            Self {
                oauth_urls: Mutex::new(Vec::new()),
                tools_changed: Mutex::new(Vec::new()),
            }
        }
    }

    impl McpEventHandler for RecordingHandler {
        fn on_oauth_authorize_url(&self, server_id: &str, url: &str) {
            self.oauth_urls
                .lock()
                .unwrap()
                .push(format!("{server_id}:{url}"));
        }

        fn on_tools_changed(&self, server_id: &str) {
            self.tools_changed.lock().unwrap().push(server_id.to_string());
        }
    }

    #[tokio::test]
    async fn test_connect_list_and_call_tool() {
        let (client_io, server_io) = tokio::io::duplex(8192);

        let server_handle = tokio::spawn(async move { serve_server(EchoServer, server_io).await });

        let service = ().serve(client_io).await.expect("客户端连接失败");

        let tools = service.peer().list_all_tools().await.expect("工具列表获取失败");
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0].name.as_ref(), "echo");
        assert_eq!(tools[0].description.as_deref(), Some("回显输入内容"));

        let result = service
            .peer()
            .call_tool(
                CallToolRequestParams::new("echo")
                    .with_arguments(serde_json::json!({"text": "hello mcp"}).as_object().unwrap().clone()),
            )
            .await
            .expect("工具调用失败");
        let text = result.content[0].as_text().unwrap().text.clone();
        assert_eq!(text, "hello mcp");

        service.cancel().await.expect("关闭失败");
        server_handle.abort();
    }

    #[tokio::test]
    async fn test_mixed_content_saved_to_dir() {
        let (client_io, server_io) = tokio::io::duplex(8192);
        let server_handle = tokio::spawn(async move { serve_server(EchoServer, server_io).await });

        let content_dir = std::env::temp_dir().join(format!("crab-mcp-test-{}", uuid::Uuid::new_v4()));
        let runtime = McpRuntime::with_config(McpRuntimeConfig {
            oauth_credential_dir: None,
            tool_content_dir: Some(content_dir.clone()),
            runtime_dir: None,
        });
        runtime
            .connect_transport(&test_config("echo-server"), || client_io)
            .await
            .expect("连接失败");

        let output = runtime
            .call_tool("echo-server", "mixed", serde_json::json!({"text": "hello"}))
            .await
            .expect("工具调用失败");
        let mut lines = output.lines();
        assert_eq!(lines.next(), Some("hello"));
        let image_line = lines.next().expect("缺少图片行");
        assert!(image_line.starts_with("[图片内容 image/png 已保存: "), "实际输出: {image_line}");

        let saved_dir = content_dir.join("echo-server");
        let mut entries = tokio::fs::read_dir(&saved_dir).await.expect("目录不存在");
        let entry = entries.next_entry().await.expect("读取失败").expect("文件不存在");
        assert_eq!(entry.path().extension().and_then(|e| e.to_str()), Some("png"));
        let bytes = tokio::fs::read(entry.path()).await.expect("文件读取失败");
        assert_eq!(bytes, b"png-bytes");

        runtime.disconnect("echo-server").await;
        server_handle.abort();
        let _ = tokio::fs::remove_dir_all(&content_dir).await;
    }

    #[tokio::test]
    async fn test_mixed_content_without_dir() {
        let (client_io, server_io) = tokio::io::duplex(8192);
        let server_handle = tokio::spawn(async move { serve_server(EchoServer, server_io).await });

        let runtime = McpRuntime::new();
        runtime
            .connect_transport(&test_config("echo-server"), || client_io)
            .await
            .expect("连接失败");

        let output = runtime
            .call_tool("echo-server", "mixed", serde_json::json!({"text": "hi"}))
            .await
            .expect("工具调用失败");
        assert_eq!(
            output,
            "hi\n[图片内容 image/png, base64 数据 12 字节]"
        );

        runtime.disconnect("echo-server").await;
        server_handle.abort();
    }

    #[tokio::test]
    async fn test_tools_changed_notification_refreshes_cache() {
        let (client_io, server_io) = tokio::io::duplex(8192);
        let server_handle =
            tokio::spawn(async move { serve_server(EchoServer, server_io).await.unwrap() });

        let runtime = McpRuntime::new();
        let handler = Arc::new(RecordingHandler::new());
        runtime.set_event_handler(handler.clone());

        runtime
            .connect_transport(&test_config("echo-server"), || client_io)
            .await
            .expect("连接失败");
        assert_eq!(runtime.list_tools("echo-server").unwrap().len(), 2);

        let server_service = server_handle.await.expect("server 启动失败");
        server_service
            .peer()
            .notify_tool_list_changed()
            .await
            .expect("通知发送失败");

        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if !handler.tools_changed.lock().unwrap().is_empty() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("等待 tools_changed 回调超时");

        assert_eq!(handler.tools_changed.lock().unwrap().as_slice(), ["echo-server"]);
        assert_eq!(runtime.list_tools("echo-server").unwrap().len(), 2);

        runtime.disconnect("echo-server").await;
    }

    #[tokio::test]
    async fn test_oauth_without_credentials_returns_authorization_required() {
        // rustls-no-provider 变体要求进程内先装默认 crypto provider（应用由
        // src-tauri 安装，单测在此补装，否则构建 reqwest Client 会 panic）
        static CRYPTO_PROVIDER: std::sync::Once = std::sync::Once::new();
        CRYPTO_PROVIDER.call_once(|| {
            let _ = rustls::crypto::ring::default_provider().install_default();
        });
        let credential_dir =
            std::env::temp_dir().join(format!("crab-mcp-oauth-{}", uuid::Uuid::new_v4()));
        let runtime = McpRuntime::with_config(McpRuntimeConfig {
            oauth_credential_dir: Some(credential_dir),
            tool_content_dir: None,
            runtime_dir: None,
        });
        let config = McpServerConfig {
            id: "oauth-server".into(),
            name: "OAuth 服务".into(),
            description: None,
            transport: McpTransportConfig::Http {
                url: "http://127.0.0.1:9/mcp".into(),
                headers: HashMap::new(),
                oauth: true,
            },
            timeout_secs: 5,
        };
        let result = runtime.connect(&config).await;
        assert!(
            matches!(result, Err(McpError::AuthorizationRequired(ref id)) if id == "oauth-server"),
            "实际结果: {result:?}"
        );
    }

    #[tokio::test]
    async fn test_oauth_without_credential_dir_returns_invalid_config() {
        let runtime = McpRuntime::new();
        let config = McpServerConfig {
            id: "oauth-server".into(),
            name: "OAuth 服务".into(),
            description: None,
            transport: McpTransportConfig::Http {
                url: "http://127.0.0.1:9/mcp".into(),
                headers: HashMap::new(),
                oauth: true,
            },
            timeout_secs: 5,
        };
        let result = runtime.connect(&config).await;
        assert!(
            matches!(result, Err(McpError::InvalidConfig(_))),
            "实际结果: {result:?}"
        );
    }

    #[tokio::test]
    async fn test_connect_lock_shared_per_server() {
        let runtime = McpRuntime::new();
        let lock_a = runtime.connect_lock("server-a");
        let lock_a2 = runtime.connect_lock("server-a");
        let lock_b = runtime.connect_lock("server-b");
        assert!(Arc::ptr_eq(&lock_a, &lock_a2));
        assert!(!Arc::ptr_eq(&lock_a, &lock_b));

        let guard_a = lock_a.lock().await;
        let concurrent = tokio::time::timeout(Duration::from_millis(100), lock_a2.lock()).await;
        assert!(concurrent.is_err(), "同一 server 的连接锁应互斥");
        drop(guard_a);
        let _guard_a2 = lock_a2.lock().await;
    }

    #[tokio::test]
    async fn test_call_tool_removes_dead_connection() {
        let (client_io, server_io) = tokio::io::duplex(8192);
        let server_handle = tokio::spawn(async move { serve_server(EchoServer, server_io).await });

        let runtime = McpRuntime::new();
        let handler = Arc::new(RecordingHandler::new());
        runtime.set_event_handler(handler.clone());
        runtime
            .connect_transport(&test_config("echo-server"), || client_io)
            .await
            .expect("连接失败");
        assert!(runtime.is_connected("echo-server"));

        server_handle.abort();
        let _ = server_handle.await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let result = runtime
            .call_tool("echo-server", "echo", serde_json::json!({"text": "hi"}))
            .await;
        assert!(result.is_err(), "对端断开后调用应失败");
        assert!(!runtime.is_connected("echo-server"), "死连接应被移除");
        assert_eq!(handler.tools_changed.lock().unwrap().as_slice(), ["echo-server"]);
    }

    #[tokio::test]
    async fn test_cancel_authorize_without_in_progress_returns_false() {
        let runtime = McpRuntime::new();
        assert!(!runtime.cancel_authorize("no-server"));
    }

    #[tokio::test]
    async fn test_cancel_authorize_triggers_registered_token() {
        let runtime = McpRuntime::new();
        let token = tokio_util::sync::CancellationToken::new();
        mutex_lock(&runtime.authorize_tokens).insert("server-x".to_string(), token.clone());
        assert!(runtime.cancel_authorize("server-x"));
        assert!(token.is_cancelled());
    }

    #[tokio::test]
    async fn test_call_tool_protocol_error_keeps_connection() {
        let (client_io, server_io) = tokio::io::duplex(8192);
        let server_handle = tokio::spawn(async move { serve_server(EchoServer, server_io).await });

        let runtime = McpRuntime::new();
        runtime
            .connect_transport(&test_config("echo-server"), || client_io)
            .await
            .expect("连接失败");

        let result = runtime
            .call_tool("echo-server", "unknown-tool", serde_json::json!({}))
            .await;
        assert!(result.is_err(), "未知工具应返回协议错误");
        assert!(runtime.is_connected("echo-server"), "协议错误不应移除连接");

        runtime.disconnect("echo-server").await;
        server_handle.abort();
    }

    #[tokio::test]
    async fn test_same_config_shares_single_connection() {
        let (client_io, server_io) = tokio::io::duplex(8192);
        let server_handle = tokio::spawn(async move { serve_server(EchoServer, server_io).await });

        let runtime = McpRuntime::new();
        let config_a = shared_config("server-a", vec!["--mode".into(), "x".into()]);
        let config_b = shared_config("server-b", vec!["--mode".into(), "x".into()]);
        assert_eq!(config_a.config_hash(), config_b.config_hash());

        runtime
            .connect_transport(&config_a, || client_io)
            .await
            .expect("连接失败");

        let (unused_client, _unused_server) = tokio::io::duplex(8192);
        let tools_b = runtime
            .connect_transport(&config_b, || unused_client)
            .await
            .expect("复用连接失败");
        assert_eq!(tools_b.len(), 2);
        assert_eq!(
            read_lock(&runtime.connections).len(),
            1,
            "相同配置应共享单条底层连接"
        );

        let mut ids = runtime.connected_server_ids();
        ids.sort();
        assert_eq!(ids, ["server-a", "server-b"]);
        assert!(runtime.is_connected("server-a"));
        assert!(runtime.is_connected("server-b"));

        let out_a = runtime
            .call_tool("server-a", "echo", serde_json::json!({"text": "from-a"}))
            .await
            .expect("server-a 调用失败");
        assert_eq!(out_a, "from-a");
        let out_b = runtime
            .call_tool("server-b", "echo", serde_json::json!({"text": "from-b"}))
            .await
            .expect("server-b 调用失败");
        assert_eq!(out_b, "from-b");

        let metas = runtime.list_connected_servers();
        assert_eq!(metas.len(), 2);

        server_handle.abort();
        runtime.disconnect("server-a").await;
        runtime.disconnect("server-b").await;
    }

    #[tokio::test]
    async fn test_shared_connection_ref_count_lifecycle() {
        let (client_io, server_io) = tokio::io::duplex(8192);
        let server_handle = tokio::spawn(async move { serve_server(EchoServer, server_io).await });

        let runtime = McpRuntime::new();
        let config_a = shared_config("server-a", vec![]);
        let config_b = shared_config("server-b", vec![]);
        runtime
            .connect_transport(&config_a, || client_io)
            .await
            .expect("连接失败");
        let (unused_client, _unused_server) = tokio::io::duplex(8192);
        runtime
            .connect_transport(&config_b, || unused_client)
            .await
            .expect("复用连接失败");

        runtime.disconnect("server-a").await;
        assert!(!runtime.is_connected("server-a"));
        assert!(runtime.is_connected("server-b"), "引用未归零应保留连接");
        assert_eq!(read_lock(&runtime.connections).len(), 1);
        let out_b = runtime
            .call_tool("server-b", "echo", serde_json::json!({"text": "still-alive"}))
            .await
            .expect("server-b 调用失败");
        assert_eq!(out_b, "still-alive");

        runtime.disconnect("server-b").await;
        assert!(!runtime.is_connected("server-b"));
        assert!(
            read_lock(&runtime.connections).is_empty(),
            "引用归零应移除连接"
        );
        assert!(runtime.connected_server_ids().is_empty());

        server_handle.abort();
    }

    #[tokio::test]
    async fn test_different_config_uses_independent_connections() {
        let (client_io_a, server_io_a) = tokio::io::duplex(8192);
        let (client_io_b, server_io_b) = tokio::io::duplex(8192);
        let server_handle_a =
            tokio::spawn(async move { serve_server(EchoServer, server_io_a).await });
        let server_handle_b =
            tokio::spawn(async move { serve_server(EchoServer, server_io_b).await });

        let runtime = McpRuntime::new();
        let config_a = shared_config("server-a", vec!["one".into()]);
        let config_b = shared_config("server-b", vec!["two".into()]);
        assert_ne!(config_a.config_hash(), config_b.config_hash());

        runtime
            .connect_transport(&config_a, || client_io_a)
            .await
            .expect("连接失败");
        runtime
            .connect_transport(&config_b, || client_io_b)
            .await
            .expect("连接失败");
        assert_eq!(
            read_lock(&runtime.connections).len(),
            2,
            "不同配置应各自独立连接"
        );

        runtime.disconnect("server-a").await;
        assert!(!runtime.is_connected("server-a"));
        assert!(runtime.is_connected("server-b"));
        let out_b = runtime
            .call_tool("server-b", "echo", serde_json::json!({"text": "independent"}))
            .await
            .expect("server-b 调用失败");
        assert_eq!(out_b, "independent");

        runtime.disconnect("server-b").await;
        assert!(read_lock(&runtime.connections).is_empty());
        server_handle_a.abort();
        server_handle_b.abort();
    }

    #[tokio::test]
    async fn test_config_hash_ignores_identity_fields() {
        let mut config_a = shared_config("server-a", vec![]);
        config_a.description = Some("描述".into());
        let config_b = shared_config("server-b", vec![]);
        assert_eq!(config_a.config_hash(), config_b.config_hash());

        let mut config_c = config_a.clone();
        config_c.timeout_secs = 60;
        assert_ne!(config_a.config_hash(), config_c.config_hash());

        let mut env_a = HashMap::new();
        env_a.insert("K1".to_string(), "V1".to_string());
        env_a.insert("K2".to_string(), "V2".to_string());
        let mut env_b = HashMap::new();
        env_b.insert("K2".to_string(), "V2".to_string());
        env_b.insert("K1".to_string(), "V1".to_string());
        let config_d = McpServerConfig {
            transport: McpTransportConfig::Stdio {
                command: "shared-test".into(),
                args: vec![],
                env: env_a,
            },
            ..shared_config("server-d", vec![])
        };
        let config_e = McpServerConfig {
            transport: McpTransportConfig::Stdio {
                command: "shared-test".into(),
                args: vec![],
                env: env_b,
            },
            ..shared_config("server-e", vec![])
        };
        assert_eq!(
            config_d.config_hash(),
            config_e.config_hash(),
            "env 顺序不应影响 hash"
        );
    }
}
