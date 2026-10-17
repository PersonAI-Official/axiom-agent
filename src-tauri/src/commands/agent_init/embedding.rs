//! Embedding 相关：构建 EmbeddingModel + 批量生成固定节点向量 + embedder 身份契约

use std::sync::Arc;

use crab_chatagent::handler::EmbeddingProvider;
use crab_embedding::{EmbeddingConfig, EmbeddingModel};
use crab_storage::{AppMetadataMapper, SystemConfigMapper};

const EMBEDDER_IDENTITY_KEY: &str = "embedding_model_identity";

/// 嵌入来源：远程网关（默认，模型与密钥由服务端托管，客户端只提供网关地址与授权）
pub const EMBEDDING_VENDOR_REMOTE: &str = "server_remote";

/// 嵌入来源：自定义（OpenAI 兼容接口直连，需自填地址/密钥/模型编码）
///
/// 取值沿用 `crab_embedding::EmbeddingVendor::OpenAi`（直连即 OpenAI 协议），
/// 旧库只可能是 `server_remote`，因此「非 server_remote」一律按自定义直连处理。
pub const EMBEDDING_VENDOR_CUSTOM: &str = "openai";

/// 是否为自定义直连来源（远程网关以外的取值一律按自定义处理）
pub fn is_custom_vendor(vendor: &str) -> bool {
    !vendor.trim().eq_ignore_ascii_case(EMBEDDING_VENDOR_REMOTE)
}

/// 配置页表单覆盖值（「测试连接」使用当前填写内容，未保存也可测试）
#[derive(Debug, Clone, Default)]
pub struct EmbeddingOverrides {
    pub vendor: Option<String>,
    pub model_code: Option<String>,
    /// 自定义直连的服务地址（OpenAI 兼容 base 或完整 /embeddings 地址）
    pub model_url: Option<String>,
    /// 自定义直连的 API Key（留空时沿用库里已存密钥）
    pub api_key: Option<String>,
    pub dimension: Option<i32>,
}

/// 装配嵌入模型配置（运行时与「测试连接」共用同一口径）
///
/// - **远程网关**：地址与授权取自登录配置（`serverurl` / `serverAuthRemoteKey` 等），
///   `model_code` 为所选远程模型编码；历史遗留的占位值 `default` 在请求时会被省略，由服务端路由；
/// - **自定义**：地址/密钥/模型编码取自配置或表单覆盖值。
pub async fn resolve_embedding_config(
    system_config_mapper: &Arc<dyn SystemConfigMapper>,
    overrides: Option<EmbeddingOverrides>,
) -> Result<EmbeddingConfig, String> {
    let overrides = overrides.unwrap_or_default();

    let stored_vendor = get_config_value(system_config_mapper, "embeddingVendor")
        .await
        .unwrap_or_default();
    let vendor = overrides
        .vendor
        .clone()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or(stored_vendor);

    let model_code = overrides
        .model_code
        .clone()
        .filter(|v| !v.trim().is_empty())
        .or(get_config_value(system_config_mapper, "embeddingModelCode")
            .await
            .filter(|v| !v.trim().is_empty()))
        .ok_or_else(|| "嵌入模型编码未配置，请先在「系统设置 - 模型配置」中选择或填写".to_string())?;

    let dimension = overrides.dimension.or(
        get_config_value(system_config_mapper, "embeddingDimension")
            .await
            .and_then(|d| d.trim().parse().ok()),
    );

    if is_custom_vendor(&vendor) {
        let model_url = overrides
            .model_url
            .clone()
            .filter(|v| !v.trim().is_empty())
            .or(get_config_value(system_config_mapper, "embeddingModelUrl")
                .await
                .filter(|v| !v.trim().is_empty()))
            .ok_or_else(|| "自定义嵌入模型的服务地址不能为空".to_string())?;
        // 留空且库中已配置 → 沿用已存密钥（与 API Key 掩码回显语义一致）
        let api_key = overrides
            .api_key
            .clone()
            .filter(|v| !v.trim().is_empty())
            .or(get_config_value(system_config_mapper, "embeddingApiKey").await)
            .unwrap_or_default();

        return Ok(EmbeddingConfig {
            vendor: Some(EMBEDDING_VENDOR_CUSTOM.to_string()),
            model_code: Some(model_code),
            api_key: Some(api_key),
            dimension,
            custom_url: Some(model_url),
            remote_server_api_key: None,
            client_id: None,
            public_key: None,
        });
    }

    let server_url = get_config_value(system_config_mapper, "serverurl")
        .await
        .unwrap_or_default();
    let remote_key = match get_config_value(system_config_mapper, "serverAuthRemoteKey").await {
        Some(v) if !v.trim().is_empty() => v,
        _ => get_config_value(system_config_mapper, "serverAuthToken")
            .await
            .unwrap_or_default(),
    };
    if server_url.trim().is_empty() || remote_key.trim().is_empty() {
        return Err("远程网关未授权：请先在「系统设置」中完成服务端登录".to_string());
    }

    Ok(EmbeddingConfig {
        vendor: Some(EMBEDDING_VENDOR_REMOTE.to_string()),
        model_code: Some(model_code),
        api_key: None,
        dimension,
        custom_url: Some(server_url),
        remote_server_api_key: Some(remote_key),
        client_id: Some(
            get_config_value(system_config_mapper, "serverAuthClientId")
                .await
                .unwrap_or_default(),
        ),
        public_key: Some(
            get_config_value(system_config_mapper, "serverAuthPublicKey")
                .await
                .unwrap_or_default(),
        ),
    })
}

/// 从系统配置构建 EmbeddingModel（运行时）
///
/// 配置不完整（未授权 / 缺地址或模型编码）时返回 None 并告警，调用方跳过向量生成。
pub async fn build_embedding_model(
    system_config_mapper: &Arc<dyn SystemConfigMapper>,
) -> Option<EmbeddingModel> {
    match resolve_embedding_config(system_config_mapper, None).await {
        Ok(config) => {
            let model = EmbeddingModel::new(config);
            if model.is_available() {
                Some(model)
            } else {
                tracing::warn!("[init] 嵌入模型配置不完整，跳过向量生成");
                None
            }
        }
        Err(e) => {
            tracing::warn!("[init] 嵌入模型不可用（{e}），跳过向量生成");
            None
        }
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