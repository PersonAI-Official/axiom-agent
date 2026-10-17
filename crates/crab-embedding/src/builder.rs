//! 嵌入模型构建器
//!
//! 对应 Java: `EmbeddingModelBuilder.java`

use crate::config::EmbeddingConfig;
use crate::model::EmbeddingModel;

/// 嵌入模型构建器
pub struct EmbeddingModelBuilder {
    vendor: Option<String>,
    model_code: Option<String>,
    api_key: Option<String>,
    dimension: Option<i32>,
    custom_url: Option<String>,
    remote_server_api_key: Option<String>,
    client_id: Option<String>,
    public_key: Option<String>,
}

impl EmbeddingModelBuilder {
    pub fn new() -> Self {
        Self {
            vendor: None,
            model_code: None,
            api_key: None,
            dimension: None,
            custom_url: None,
            remote_server_api_key: None,
            client_id: None,
            public_key: None,
        }
    }

    pub fn vendor(mut self, vendor: impl Into<String>) -> Self {
        self.vendor = Some(vendor.into());
        self
    }

    pub fn model_code(mut self, model_code: impl Into<String>) -> Self {
        self.model_code = Some(model_code.into());
        self
    }

    pub fn api_key(mut self, api_key: impl Into<String>) -> Self {
        self.api_key = Some(api_key.into());
        self
    }

    pub fn dimension(mut self, dimension: i32) -> Self {
        self.dimension = Some(dimension);
        self
    }

    pub fn custom_url(mut self, custom_url: impl Into<String>) -> Self {
        self.custom_url = Some(custom_url.into());
        self
    }

    pub fn remote_server_api_key(mut self, key: impl Into<String>) -> Self {
        self.remote_server_api_key = Some(key.into());
        self
    }

    pub fn client_id(mut self, client_id: impl Into<String>) -> Self {
        self.client_id = Some(client_id.into());
        self
    }

    pub fn public_key(mut self, public_key: impl Into<String>) -> Self {
        self.public_key = Some(public_key.into());
        self
    }

    /// 校验并构建嵌入模型
    pub fn build(self) -> Result<EmbeddingModel, String> {
        // customUrl 和 vendor 不能同时为空
        if self.custom_url.is_none() && self.vendor.is_none() {
            return Err("customUrl 和 vendor 不能同时为空".into());
        }

        let is_server_remote = self
            .vendor
            .as_deref()
            .map(|v| v.eq_ignore_ascii_case("server_remote"))
            .unwrap_or(false);

        // 远程模式下模型编码可留空：请求会省略 `model` 字段，由服务端在启用中的嵌入模型间路由
        // （历史遗留的占位值 `default` 同样按“未指定”处理，见 model.rs AUTO_MODEL_PLACEHOLDER）。
        // 直连模式必须显式指定模型编码。
        if !is_server_remote && self.model_code.is_none() {
            return Err("直连模式下 modelCode 不能为空".into());
        }

        // 直连模式的 apiKey 允许为空（本地/内网的 OpenAI 兼容嵌入服务通常不鉴权）；
        // 远程模式不使用该字段，鉴权走 remote_server_api_key。
        // dimension 若非空必须 > 0
        if let Some(dim) = self.dimension {
            if dim <= 0 {
                return Err("dimension 必须大于 0".into());
            }
        }

        let config = EmbeddingConfig {
            vendor: self.vendor,
            model_code: self.model_code.clone(),
            api_key: self.api_key,
            dimension: self.dimension,
            custom_url: self.custom_url,
            remote_server_api_key: self.remote_server_api_key,
            client_id: self.client_id,
            public_key: self.public_key,
        };

        Ok(EmbeddingModel::new(config))
    }

    /// 校验模型配置是否可用 (发送测试嵌入请求)
    pub async fn check_embedding_model_config(&self) -> bool {
        let config = EmbeddingConfig {
            vendor: self.vendor.clone(),
            model_code: self.model_code.clone(),
            api_key: self.api_key.clone(),
            dimension: self.dimension,
            custom_url: self.custom_url.clone(),
            remote_server_api_key: self.remote_server_api_key.clone(),
            client_id: self.client_id.clone(),
            public_key: self.public_key.clone(),
        };

        let model = EmbeddingModel::new(config);
        model.embed("你是谁").await.is_some()
    }
}

impl Default for EmbeddingModelBuilder {
    fn default() -> Self {
        Self::new()
    }
}
