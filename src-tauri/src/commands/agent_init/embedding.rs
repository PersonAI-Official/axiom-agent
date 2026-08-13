//! Embedding 相关：构建 EmbeddingModel + 批量生成固定节点向量 + embedder 身份契约

use std::sync::Arc;

use crab_chatagent::handler::EmbeddingProvider;
use crab_embedding::{EmbeddingConfig, EmbeddingModel};
use crab_storage::{AppMetadataMapper, SystemConfigMapper};

const EMBEDDER_IDENTITY_KEY: &str = "embedding_model_identity";

/// 从系统配置构建 EmbeddingModel（复用对话模型的 vendor/apiKey/modelUrl）
pub async fn build_embedding_model(
    system_config_mapper: &Arc<dyn SystemConfigMapper>,
) -> Option<EmbeddingModel> {
    let vendor = get_config_value(system_config_mapper, "modelVendor").await.unwrap_or_default();
    let model_url = get_config_value(system_config_mapper, "modelUrl").await.unwrap_or_default();
    let api_key = get_config_value(system_config_mapper, "apiKey").await.unwrap_or_default();

    if vendor.is_empty() && model_url.is_empty() {
        return None;
    }

    // server_remote 模式与对话模型配置口径对齐（build_chat_ai_model_config）：
    // 网关地址回退 serverurl，密钥回退 serverAuthToken
    let is_server_remote = vendor.eq_ignore_ascii_case("server_remote");
    let model_url = if is_server_remote && model_url.is_empty() {
        get_config_value(system_config_mapper, "serverurl").await.unwrap_or_default()
    } else {
        model_url
    };
    let remote_server_api_key = match get_config_value(system_config_mapper, "serverAuthRemoteKey").await {
        Some(v) if !v.is_empty() => Some(v),
        _ => get_config_value(system_config_mapper, "serverAuthToken")
            .await
            .filter(|v| !v.is_empty()),
    };

    let config = EmbeddingConfig {
        vendor: Some(if vendor.is_empty() { "openai".to_string() } else { vendor }),
        model_code: get_config_value(system_config_mapper, "embeddingModelCode").await,
        api_key: if api_key.is_empty() { None } else { Some(api_key) },
        dimension: get_config_value(system_config_mapper, "embeddingDimension").await
            .and_then(|d| d.parse().ok()),
        custom_url: if model_url.is_empty() { None } else { Some(model_url) },
        remote_server_api_key,
        client_id: get_config_value(system_config_mapper, "serverAuthClientId").await,
        public_key: get_config_value(system_config_mapper, "serverAuthPublicKey").await,
    };

    let model = EmbeddingModel::new(config);
    if model.is_available() {
        Some(model)
    } else {
        tracing::debug!("[init] EmbeddingModel 不可用，跳过向量生成");
        None
    }
}

/// 批量生成固定节点的 embedding 向量
///
/// 对应 Java: `GraphInit.generateFixedEmbeddingsBatch()`
pub async fn generate_fixed_node_embeddings(
    nodes: &[(&str, &str, &str, &str, Option<String>)],
    embedding_model: Option<&EmbeddingModel>,
) -> Vec<Option<Vec<f32>>> {
    let model = match embedding_model {
        Some(m) if m.is_available() => m,
        _ => return vec![None; nodes.len()],
    };

    let texts: Vec<String> = nodes
        .iter()
        .map(|(_, label, _, desc, _)| {
            let mut text = String::new();
            if !label.is_empty() {
                text.push_str(label);
            }
            if !desc.is_empty() {
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(desc);
            }
            text
        })
        .collect();

    model.embed_batch(&texts).await
}

/// embedder 身份契约：库中已有记录与当前模型不一致时返回明确错误，首次写入时落记录
pub async fn ensure_embedder_identity(
    app_metadata_mapper: &Arc<dyn AppMetadataMapper>,
    model: &EmbeddingModel,
) -> Result<(), String> {
    let identity = model.identity();
    match app_metadata_mapper.get_value(EMBEDDER_IDENTITY_KEY).await {
        Ok(Some(existing)) if existing == identity => Ok(()),
        Ok(Some(existing)) => Err(format!(
            "embedding 模型已变更（库中记录: {}，当前配置: {}），继续写入会造成向量维度/语义不一致，请先重建向量索引",
            existing, identity
        )),
        Ok(None) => app_metadata_mapper
            .set_value(EMBEDDER_IDENTITY_KEY, &identity)
            .await
            .map_err(|e| format!("记录 embedding 模型身份失败: {}", e)),
        Err(e) => Err(format!("读取 embedding 模型身份失败: {}", e)),
    }
}

/// EmbeddingProvider 实现：包装 EmbeddingModel 供图谱工具生成查询向量
pub struct TauriEmbeddingProvider {
    model: Arc<EmbeddingModel>,
}

impl TauriEmbeddingProvider {
    pub fn new(model: Arc<EmbeddingModel>) -> Self {
        Self { model }
    }
}

#[async_trait::async_trait]
impl EmbeddingProvider for TauriEmbeddingProvider {
    async fn embed(&self, text: &str) -> Result<Vec<f32>, String> {
        self.model
            .embed(text)
            .await
            .ok_or_else(|| "embedding 生成失败".to_string())
    }
}

async fn get_config_value(
    mapper: &Arc<dyn SystemConfigMapper>,
    key: &str,
) -> Option<String> {
    mapper.select_by_key(key).await.ok().flatten()
        .and_then(|po| po.config_value)
}
