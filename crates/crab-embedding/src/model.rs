//! 嵌入模型核心服务
//!
//! 对应 Java: `EmbeddingModel.java`
//!
//! 支持两种模式:
//! - 直连模式: 直接调用 OpenAI 标准嵌入 API（设置页「自定义」）
//! - 远程服务模式: 通过 crab-serverapi 的 EmbeddingsClient 加密中转（设置页「远程」，默认）

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::config::EmbeddingConfig;
use crate::vendor::EmbeddingVendor;

/// 单次请求最大批量大小
const MAX_BATCH_SIZE: usize = 10;

/// 默认向量维度
const DEFAULT_DIMENSION: i32 = 1024;

/// 远程网关自动选型占位编码（与对话侧 `crab_chatmodel::AUTO_MODEL_PLACEHOLDER` 同义）
///
/// 该值不是真实模型编码：服务端嵌入路由会把它当作「显式指定的模型」在启用模型里查找，
/// 命中不到即返回 400 `Embedding model is not active: default`（历史版本忽略该字段，故旧库能用）。
/// 远程模式下因此省略 `model` 字段，交由服务端在启用中的嵌入模型间随机路由
/// （服务端契约：客户端无需指定，见 person-ai-index `docs/design/client-api-design/gateway.md` 5.2.5）。
const AUTO_MODEL_PLACEHOLDER: &str = "default";

/// 产品编码（可选，随网关请求头 `X-Product-Code` 上报，服务端据此在用量记录中标注调用来源产品）
const PRODUCT_CODE: &str = "axiom-agent";

/// 产品版本号（可选，与产品编码搭配，随网关请求头 `X-Product-Version` 上报，服务端据此在用量记录中标注调用来源产品；
/// 取 Cargo 包版本（与工作区版本同源），避免手写常量与服务端最低版本校验脱节）
const PRODUCT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// 嵌入模型服务
pub struct EmbeddingModel {
    config: EmbeddingConfig,
    http_client: reqwest::Client,
}

static SHARED_HTTP_CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();

fn shared_http_client() -> reqwest::Client {
    SHARED_HTTP_CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .danger_accept_invalid_certs(true)
                .connect_timeout(Duration::from_secs(30))
                .build()
                .unwrap_or_default()
        })
        .clone()
}

/// OpenAI 标准嵌入响应
#[derive(Debug, Deserialize)]
struct EmbeddingResponse {
    data: Option<Vec<EmbeddingData>>,
}

#[derive(Debug, Deserialize)]
struct EmbeddingData {
    embedding: Option<Vec<f32>>,
}

/// 嵌入请求体
#[derive(Debug, Serialize)]
struct EmbeddingRequest {
    /// 模型编码：直连模式必填；远程模式下占位值/空值省略，由服务端在启用模型中路由
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    input: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dimensions: Option<i32>,
}

impl EmbeddingModel {
    /// 创建嵌入模型实例
    pub fn new(config: EmbeddingConfig) -> Self {
        Self {
            config,
            http_client: shared_http_client(),
        }
    }

    /// 嵌入单个文本（容错路径：失败返回 None，仅记日志）
    pub async fn embed(&self, text: &str) -> Option<Vec<f32>> {
        self.embed_checked(text).await.ok()
    }

    /// 嵌入单个文本（严格路径：失败返回可展示的错误原文）
    ///
    /// 供设置页「测试连接」与诊断使用：错误文本含网关/上游返回的业务消息
    /// （如 `远程嵌入请求失败: 网关错误(400): Embedding model is not active: default`）。
    pub async fn embed_checked(&self, text: &str) -> Result<Vec<f32>, String> {
        if text.is_empty() {
            return Err("嵌入文本为空".to_string());
        }
        self.embed_batch_checked(&[text.to_string()])
            .await?
            .into_iter()
            .next()
            .flatten()
            .ok_or_else(|| "嵌入响应未返回向量数据".to_string())
    }

    /// 批量嵌入文本
    ///
    /// 自动按 `MAX_BATCH_SIZE` (10) 分块，失败块用 `None` 占位保持索引对齐；
    /// 失败只记日志、不中断调用方（图谱/技能向量生成走此容错路径）。
    pub async fn embed_batch(&self, texts: &[String]) -> Vec<Option<Vec<f32>>> {
        if texts.is_empty() {
            return vec![];
        }
        if !self.is_available() {
            tracing::debug!("嵌入模型不可用，跳过");
            return vec![];
        }

        let mut all_results: Vec<Option<Vec<f32>>> = Vec::with_capacity(texts.len());
        for chunk in texts.chunks(MAX_BATCH_SIZE) {
            match self.embed_batch_single_checked(chunk).await {
                Ok(results) if results.len() == chunk.len() => all_results.extend(results),
                Ok(_) => {
                    tracing::error!("嵌入响应条数与输入不匹配，跳过该批");
                    all_results.extend(std::iter::repeat_with(|| None).take(chunk.len()));
                }
                Err(e) => {
                    tracing::error!("{e}");
                    all_results.extend(std::iter::repeat_with(|| None).take(chunk.len()));
                }
            }
        }
        all_results
    }

    /// 批量嵌入文本（严格路径）
    ///
    /// 与 [`Self::embed_batch`] 的差别：任一批失败立即返回错误原文，不吞错、不做 None 占位。
    pub async fn embed_batch_checked(
        &self,
        texts: &[String],
    ) -> Result<Vec<Option<Vec<f32>>>, String> {
        if texts.is_empty() {
            return Ok(vec![]);
        }
        if !self.is_available() {
            return Err("嵌入模型配置不完整，无法发起请求".to_string());
        }

        let mut all_results: Vec<Option<Vec<f32>>> = Vec::with_capacity(texts.len());
        for chunk in texts.chunks(MAX_BATCH_SIZE) {
            let results = self.embed_batch_single_checked(chunk).await?;
            if results.len() == chunk.len() {
                all_results.extend(results);
            } else {
                all_results.extend(std::iter::repeat_with(|| None).take(chunk.len()));
            }
        }
        Ok(all_results)
    }

    /// 检查配置是否可用
    pub fn is_available(&self) -> bool {
        if self.is_server_remote() {
            // SERVER_REMOTE 模式: 需 customUrl, remoteServerApiKey, clientId, publicKey
            // （modelCode 可空或为占位值：由服务端在启用模型间路由）
            self.config
                .custom_url
                .as_deref()
                .is_some_and(|v| !v.trim().is_empty())
                && self
                    .config
                    .remote_server_api_key
                    .as_deref()
                    .is_some_and(|v| !v.trim().is_empty())
                && self
                    .config
                    .client_id
                    .as_deref()
                    .is_some_and(|v| !v.trim().is_empty())
                && self
                    .config
                    .public_key
                    .as_deref()
                    .is_some_and(|v| !v.trim().is_empty())
        } else {
            // 直连模式: 需 embeddingUrl, modelCode（apiKey 可选：本地部署可无密钥）
            self.get_embedding_url().is_some()
                && self
                    .config
                    .model_code
                    .as_deref()
                    .is_some_and(|v| !v.trim().is_empty())
        }
    }

    /// 获取向量维度
    pub fn get_dimension(&self) -> i32 {
        self.config.dimension.unwrap_or(DEFAULT_DIMENSION)
    }

    /// 嵌入模型身份标识（模型名:维度），用于跨重启校验向量索引一致性
    pub fn identity(&self) -> String {
        let model_code = self
            .config
            .model_code
            .clone()
            .unwrap_or_else(|| "unknown".to_string());
        format!("{}:{}", model_code, self.get_dimension())
    }

    // ─── 内部方法 ────────────────────────────────────────────

    /// 是否为远程服务模式
    fn is_server_remote(&self) -> bool {
        self.config
            .vendor
            .as_deref()
            .map(|v| v.eq_ignore_ascii_case("server_remote"))
            .unwrap_or(false)
    }

    /// 获取嵌入 API 地址（直连模式）
    ///
    /// 兼容「完整 `/embeddings` 地址」与「base 地址」两种填法，见 [`Self::normalize_direct_url`]。
    fn get_embedding_url(&self) -> Option<String> {
        if let Some(ref url) = self.config.custom_url {
            let normalized = Self::normalize_direct_url(url);
            if !normalized.is_empty() {
                return Some(normalized);
            }
        }
        self.config
            .vendor
            .as_deref()
            .and_then(EmbeddingVendor::get_by_code)
            .and_then(|v| v.embedding_url().map(|s| s.to_string()))
    }

    /// 归一化直连嵌入地址
    ///
    /// - `…/v1/embeddings`（完整端点）原样使用；
    /// - `…/v1`（OpenAI 兼容 base）补 `/embeddings`；
    /// - 其余地址按 base 处理，补 `/v1/embeddings`。
    fn normalize_direct_url(raw: &str) -> String {
        let trimmed = raw.trim().trim_end_matches('/');
        if trimmed.is_empty() {
            return String::new();
        }
        let lower = trimmed.to_ascii_lowercase();
        if lower.ends_with("/embeddings") {
            return trimmed.to_string();
        }
        if lower.ends_with("/v1") {
            return format!("{trimmed}/embeddings");
        }
        format!("{trimmed}/v1/embeddings")
    }

    /// 远程网关请求携带的模型编码
    ///
    /// 显式真实编码（设置页下拉/自定义）原样上送；空值与占位值（`default`）省略，
    /// 交由服务端在启用中的嵌入模型间路由（对齐服务端「客户端无需指定」契约）。
    fn remote_request_model_code(&self) -> Option<String> {
        self.config
            .model_code
            .as_deref()
            .map(str::trim)
            .filter(|code| !code.is_empty() && !code.eq_ignore_ascii_case(AUTO_MODEL_PLACEHOLDER))
            .map(|code| code.to_string())
    }

    /// 单批嵌入 (不超过 MAX_BATCH_SIZE)
    async fn embed_batch_single_checked(
        &self,
        texts: &[String],
    ) -> Result<Vec<Option<Vec<f32>>>, String> {
        if self.is_server_remote() {
            self.embed_batch_via_server_remote(texts).await
        } else {
            self.embed_batch_directly(texts).await
        }
    }

    /// 直连模式: 直接调用 OpenAI 标准嵌入 API
    async fn embed_batch_directly(&self, texts: &[String]) -> Result<Vec<Option<Vec<f32>>>, String> {
        let url = self
            .get_embedding_url()
            .ok_or_else(|| "嵌入服务地址未配置".to_string())?;
        let model_code = self
            .config
            .model_code
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(|m| m.to_string())
            .ok_or_else(|| "嵌入模型编码未配置".to_string())?;
        let api_key = self.config.api_key.clone().unwrap_or_default();

        let request_body = EmbeddingRequest {
            model: Some(model_code),
            input: texts.to_vec(),
            dimensions: self.config.dimension.filter(|&d| d > 0),
        };

        let mut request = self
            .http_client
            .post(&url)
            .header("Content-Type", "application/json; charset=UTF-8")
            .json(&request_body)
            .timeout(Duration::from_secs(60));
        // 本地部署（Ollama / LM Studio 等）允许不配密钥：仅在配置了密钥时附带 Authorization
        if !api_key.trim().is_empty() {
            request = request.header("Authorization", format!("Bearer {}", api_key.trim()));
        }

        let resp = request
            .send()
            .await
            .map_err(|e| format!("嵌入请求异常: {e}"))?;
        let status = resp.status();
        let body = resp
            .text()
            .await
            .map_err(|e| format!("读取嵌入响应失败: {e}"))?;
        if !status.is_success() {
            let snippet: String = body.chars().take(300).collect();
            let detail = if snippet.trim().is_empty() {
                String::new()
            } else {
                format!("：{snippet}")
            };
            return Err(format!("嵌入请求失败: HTTP {status}{detail}"));
        }
        Self::parse_embedding_response(&body)
    }

    /// 远程服务模式: 通过 crab-serverapi 的 EmbeddingsClient 加密中转
    async fn embed_batch_via_server_remote(
        &self,
        texts: &[String],
    ) -> Result<Vec<Option<Vec<f32>>>, String> {
        use crab_serverapi::gateway::EmbeddingsClient;

        let server_url = self
            .config
            .custom_url
            .clone()
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| "远程嵌入服务地址未配置".to_string())?;
        let token = self
            .config
            .remote_server_api_key
            .clone()
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| "远程嵌入授权信息缺失，请重新登录后再试".to_string())?;
        let client_id = self
            .config
            .client_id
            .clone()
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| "远程嵌入客户端标识缺失，请重新登录后再试".to_string())?;
        let public_key = self
            .config
            .public_key
            .clone()
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| "远程嵌入授权公钥缺失，请重新登录后再试".to_string())?;

        let context = crab_serverapi::AuthorizedClientContext::new()
            .with_token(token)
            .with_client_id(client_id)
            .with_public_key(public_key)
            .with_product_code(PRODUCT_CODE)
            .with_product_version(PRODUCT_VERSION);

        let client = EmbeddingsClient::new(&server_url)
            .map_err(|e| format!("创建嵌入网关客户端失败: {e}"))?;

        let request_body = EmbeddingRequest {
            model: self.remote_request_model_code(),
            input: texts.to_vec(),
            dimensions: self.config.dimension.filter(|&d| d > 0),
        };
        let raw_json = serde_json::to_string(&request_body)
            .map_err(|e| format!("序列化嵌入请求失败: {e}"))?;

        let response_json = client
            .create(&context, &raw_json)
            .await
            .map_err(|e| format!("远程嵌入请求失败: {e}"))?;
        let body = serde_json::to_string(&response_json).unwrap_or_default();
        Self::parse_embedding_response(&body)
    }

    /// 解析 OpenAI 标准嵌入响应
    fn parse_embedding_response(response_body: &str) -> Result<Vec<Option<Vec<f32>>>, String> {
        let response: EmbeddingResponse = serde_json::from_str(response_body)
            .map_err(|e| format!("嵌入响应不是 OpenAI 标准格式: {e}"))?;

        match response.data {
            Some(data) if !data.is_empty() => Ok(data.into_iter().map(|d| d.embedding).collect()),
            _ => Err("嵌入响应缺少 data[].embedding 向量数据".to_string()),
        }
    }
}