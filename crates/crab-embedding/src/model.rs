//! 嵌入模型核心服务
//!
//! 对应 Java: `EmbeddingModel.java`
//!
//! 支持两种模式:
//! - 直连模式: 直接调用 OpenAI 标准嵌入 API
//! - 远程服务模式: 通过 crab-serverapi 的 EmbeddingsClient 加密中转

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::config::EmbeddingConfig;
use crate::vendor::EmbeddingVendor;

/// 单次请求最大批量大小
const MAX_BATCH_SIZE: usize = 10;

/// 默认向量维度
const DEFAULT_DIMENSION: i32 = 1024;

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
    model: String,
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

    /// 嵌入单个文本
    pub async fn embed(&self, text: &str) -> Option<Vec<f32>> {
        if text.is_empty() {
            return None;
        }
        let results = self.embed_batch(&[text.to_string()]).await;
        results.into_iter().next().flatten()
    }

    /// 批量嵌入文本
    ///
    /// 自动按 `MAX_BATCH_SIZE` (10) 分块，失败块用 `None` 占位保持索引对齐
    pub async fn embed_batch(&self, texts: &[String]) -> Vec<Option<Vec<f32>>> {
        if texts.is_empty() {
            return vec![];
        }
        if !self.is_available() {
            tracing::debug!("嵌入模型不可用，跳过");
            return vec![];
        }

        if texts.len() <= MAX_BATCH_SIZE {
            return self.embed_batch_single(texts).await;
        }

        // 分块处理
        let mut all_results: Vec<Option<Vec<f32>>> = Vec::with_capacity(texts.len());
        for chunk in texts.chunks(MAX_BATCH_SIZE) {
            let chunk_results = self.embed_batch_single(chunk).await;
            // 若结果数量与输入不匹配，填充 None 占位
            if chunk_results.len() == chunk.len() {
                all_results.extend(chunk_results);
            } else {
                for _ in 0..chunk.len() {
                    all_results.push(None);
                }
            }
        }
        all_results
    }

    /// 检查配置是否可用
    pub fn is_available(&self) -> bool {
        if self.is_server_remote() {
            // SERVER_REMOTE 模式: 需 customUrl, remoteServerApiKey, modelCode, clientId, publicKey
            self.config.custom_url.is_some()
                && self.config.remote_server_api_key.is_some()
                && self.config.model_code.is_some()
                && self.config.client_id.is_some()
                && self.config.public_key.is_some()
        } else {
            // 直连模式: 需 embeddingUrl, apiKey, modelCode
            self.get_embedding_url().is_some()
                && self.config.api_key.is_some()
                && self.config.model_code.is_some()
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

    /// 获取嵌入 API 地址
    fn get_embedding_url(&self) -> Option<String> {
        if let Some(ref url) = self.config.custom_url {
            return Some(url.clone());
        }
        self.config
            .vendor
            .as_deref()
            .and_then(EmbeddingVendor::get_by_code)
            .and_then(|v| v.embedding_url().map(|s| s.to_string()))
    }

    /// 单批嵌入 (不超过 MAX_BATCH_SIZE)
    async fn embed_batch_single(&self, texts: &[String]) -> Vec<Option<Vec<f32>>> {
        if self.is_server_remote() {
            self.embed_batch_via_server_remote(texts).await
        } else {
            self.embed_batch_directly(texts).await
        }
    }

    /// 直连模式: 直接调用 OpenAI 标准嵌入 API
    async fn embed_batch_directly(&self, texts: &[String]) -> Vec<Option<Vec<f32>>> {
        let url = match self.get_embedding_url() {
            Some(u) => u,
            None => return vec![],
        };
        let api_key = match &self.config.api_key {
            Some(k) => k.clone(),
            None => return vec![],
        };
        let model_code = match &self.config.model_code {
            Some(m) => m.clone(),
            None => return vec![],
        };

        let request_body = EmbeddingRequest {
            model: model_code,
            input: texts.to_vec(),
            dimensions: self.config.dimension.filter(|&d| d > 0),
        };

        let response = self
            .http_client
            .post(&url)
            .header("Authorization", format!("Bearer {api_key}"))
            .header("Content-Type", "application/json; charset=UTF-8")
            .json(&request_body)
            .timeout(Duration::from_secs(60))
            .send()
            .await;

        match response {
            Ok(resp) if resp.status().is_success() => {
                let body = resp.text().await.unwrap_or_default();
                Self::parse_embedding_response(&body)
            }
            Ok(resp) => {
                tracing::error!("嵌入请求失败: HTTP {}", resp.status());
                vec![]
            }
            Err(e) => {
                tracing::error!("嵌入请求异常: {e}");
                vec![]
            }
        }
    }

    /// 远程服务模式: 通过 crab-serverapi 的 EmbeddingsClient 加密中转
    async fn embed_batch_via_server_remote(&self, texts: &[String]) -> Vec<Option<Vec<f32>>> {
        use crab_serverapi::gateway::EmbeddingsClient;

        let server_url = match &self.config.custom_url {
            Some(u) => u.clone(),
            None => return vec![],
        };
        let token = match &self.config.remote_server_api_key {
            Some(t) => t.clone(),
            None => return vec![],
        };
        let client_id = match &self.config.client_id {
            Some(c) => c.clone(),
            None => return vec![],
        };
        let public_key = match &self.config.public_key {
            Some(p) => p.clone(),
            None => return vec![],
        };
        let model_code = match &self.config.model_code {
            Some(m) => m.clone(),
            None => return vec![],
        };

        let context = crab_serverapi::AuthorizedClientContext::new()
            .with_token(token)
            .with_client_id(client_id)
            .with_public_key(public_key)
            .with_product_code(PRODUCT_CODE)
            .with_product_version(PRODUCT_VERSION);

        let client = match EmbeddingsClient::new(&server_url) {
            Ok(c) => c,
            Err(e) => {
                tracing::error!("创建 EmbeddingsClient 失败: {e}");
                return vec![];
            }
        };

        let request_body = EmbeddingRequest {
            model: model_code,
            input: texts.to_vec(),
            dimensions: self.config.dimension.filter(|&d| d > 0),
        };
        let raw_json = match serde_json::to_string(&request_body) {
            Ok(s) => s,
            Err(e) => {
                tracing::error!("序列化嵌入请求失败: {e}");
                return vec![];
            }
        };

        match client.create(&context, &raw_json).await {
            Ok(response_json) => {
                let body = serde_json::to_string(&response_json).unwrap_or_default();
                Self::parse_embedding_response(&body)
            }
            Err(e) => {
                tracing::error!("远程嵌入请求失败: {e}");
                vec![]
            }
        }
    }

    /// 解析 OpenAI 标准嵌入响应
    fn parse_embedding_response(response_body: &str) -> Vec<Option<Vec<f32>>> {
        let response: EmbeddingResponse = match serde_json::from_str(response_body) {
            Ok(r) => r,
            Err(e) => {
                tracing::error!("解析嵌入响应失败: {e}");
                return vec![];
            }
        };

        match response.data {
            Some(data) if !data.is_empty() => {
                data.into_iter()
                    .map(|d| d.embedding)
                    .collect()
            }
            _ => vec![],
        }
    }
}
