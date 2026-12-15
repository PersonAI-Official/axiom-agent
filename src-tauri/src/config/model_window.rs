//! 模型上下文窗口缓存与解析器
//!
//! 缓存远程网关 / 本地供应商模型的上下文窗口（`context_length`），
//! 供短期记忆压缩按「真实窗口 × 触发占比」计算预算（trait 注入引擎层）。
//! 缓存无数据时解析返回 None，由引擎回退保守默认窗口
//! （`crab_chatagent::util::FALLBACK_MODEL_CONTEXT_WINDOW`）。

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use crab_chatagent::util::ModelContextWindowResolver;
use crab_storage::SystemConfigMapper;

use crate::commands::model_config;

/// 模型上下文窗口缓存（模型编码小写 → 窗口 token 数）
#[derive(Debug, Default)]
pub struct ModelContextWindowCache {
    /// 远程网关高档模型（get_chat_models 成功 / 启动刷新成功后整体替换）
    pub remote: BTreeMap<String, usize>,
    /// 本地供应商模型（本地模型配置变更 / 启动时重建）
    pub local: BTreeMap<String, usize>,
}

/// 共享缓存句柄（AppState / AgentRunData / 解析器共持同一份）
pub type SharedModelContextWindowCache = Arc<RwLock<ModelContextWindowCache>>;

/// 基于共享缓存的窗口解析器
///
/// - 指定模型编码：远程优先、其次本地，精确匹配（编码忽略大小写）；
/// - 自动选型（None）：取远程候选最小窗口（保守覆盖全部候选），远程为空再看本地；
/// - 无法解析返回 None（引擎回退默认窗口）。
#[derive(Debug, Clone)]
pub struct CachedModelContextWindowResolver {
    cache: SharedModelContextWindowCache,
}

impl CachedModelContextWindowResolver {
    pub fn new(cache: SharedModelContextWindowCache) -> Self {
        Self { cache }
    }
}

impl ModelContextWindowResolver for CachedModelContextWindowResolver {
    fn resolve(&self, model_code: Option<&str>) -> Option<usize> {
        let cache = self.cache.read().ok()?;
        match model_code {
            Some(code) => {
                let key = code.trim().to_lowercase();
                if key.is_empty() {
                    return None;
                }
                cache
                    .remote
                    .get(&key)
                    .or_else(|| cache.local.get(&key))
                    .copied()
            }
            None => cache
                .remote
                .values()
                .min()
                .copied()
                .or_else(|| cache.local.values().min().copied()),
        }
    }
}

/// 用本地供应商模型配置重建缓存的 local 部分（含 context_length > 0 的条目）
pub async fn refresh_local_context_windows(
    system_config_mapper: &Arc<dyn SystemConfigMapper>,
    cache: &SharedModelContextWindowCache,
) {
    let models = model_config::read_local_models(system_config_mapper).await;
    let local: BTreeMap<String, usize> = models
        .into_iter()
        .filter(|m| m.context_length > 0 && !m.code.trim().is_empty())
        .map(|m| (m.code.trim().to_lowercase(), m.context_length as usize))
        .collect();
    if let Ok(mut guard) = cache.write() {
        guard.local = local;
    }
}

/// 从远程模型列表原始 JSON 提取窗口并整体替换缓存的 remote 部分
/// （item 结构见 `get_chat_models`：`model_code` / `provider_code` / `context_length`）。
/// 裸编码与 `provider_code/model_code` 限定编码各登记一次：显式选型可能按厂商限定编码
/// 发起请求（见 `get_chat_models` 的 `providerCode`），压缩预算按请求编码解析窗口时
/// 两种形式都要能命中，否则会回退保守默认窗口、提前触发压缩。
pub fn update_remote_context_windows(
    cache: &SharedModelContextWindowCache,
    items: &[serde_json::Value],
) {
    let mut remote: BTreeMap<String, usize> = BTreeMap::new();
    for item in items {
        let (Some(code), Some(length)) = (
            item.get("model_code").and_then(|v| v.as_str()).map(str::trim),
            item.get("context_length").and_then(|v| v.as_i64()),
        ) else {
            continue;
        };
        if code.is_empty() || length <= 0 {
            continue;
        }
        let code = code.to_lowercase();
        remote.insert(code.clone(), length as usize);
        let provider = item
            .get("provider_code")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|v| !v.is_empty());
        if let Some(provider) = provider {
            remote.insert(format!("{}/{}", provider.to_lowercase(), code), length as usize);
        }
    }
    if let Ok(mut guard) = cache.write() {
        guard.remote = remote;
    }
}

/// 全量刷新：本地部分始终重建；远程网关授权齐备且查询成功时替换 remote 部分
/// （失败保留旧值，启动与配置变更后调用）
pub async fn refresh_model_context_window_cache(
    system_config_mapper: &Arc<dyn SystemConfigMapper>,
    cache: &SharedModelContextWindowCache,
) {
    refresh_local_context_windows(system_config_mapper, cache).await;

    let Some(connection) = crate::commands::person_ai::connection(system_config_mapper).await else {
        return;
    };

    let url = format!(
        "{}/api/v1/chat/models",
        connection.base_url.trim().trim_end_matches('/')
    );
    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(8))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!("[config] 模型窗口缓存刷新: HTTP 客户端构建失败: {}", e);
            return;
        }
    };
    let resp = match client
        .get(&url)
        .bearer_auth(&connection.token)
        .header("X-Product-Code", crate::updater::PRODUCT_CODE)
        .header("X-Product-Version", crate::updater::PRODUCT_VERSION)
        .query(&[("quality_type", "high")])
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!("[config] 模型窗口缓存刷新: 远程模型列表查询失败: {}", e);
            return;
        }
    };
    let body = match resp.json::<serde_json::Value>().await {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!("[config] 模型窗口缓存刷新: 响应解析失败: {}", e);
            return;
        }
    };
    let code = body.get("code").and_then(|v| v.as_i64()).unwrap_or(-1);
    if code != 0 && code != 200 {
        tracing::warn!("[config] 模型窗口缓存刷新: 业务错误(code={})", code);
        return;
    }
    let items = body
        .get("data")
        .and_then(|d| d.as_array())
        .cloned()
        .unwrap_or_default();
    update_remote_context_windows(cache, &items);
    tracing::info!("[config] 模型上下文窗口缓存已刷新: 远程 {} 条", items.len());
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 远程模型窗口同时按裸编码与 `provider_code/model_code` 登记：
    /// 显式选型携带厂商限定编码时压缩预算仍能命中真实窗口。
    #[test]
    fn indexes_remote_window_by_bare_and_provider_qualified_code() {
        let cache: SharedModelContextWindowCache =
            Arc::new(RwLock::new(ModelContextWindowCache::default()));
        update_remote_context_windows(
            &cache,
            &[json!({
                "model_code": "DeepSeek/DeepSeek-V4.1-Flash-1017",
                "provider_code": "Alibaba_Token_Plan",
                "context_length": 1048576
            })],
        );

        let guard = cache.read().unwrap();
        assert_eq!(
            guard.remote.get("deepseek/deepseek-v4.1-flash-1017"),
            Some(&1048576usize)
        );
        assert_eq!(
            guard
                .remote
                .get("alibaba_token_plan/deepseek/deepseek-v4.1-flash-1017"),
            Some(&1048576usize)
        );
    }

    /// 无厂商编码的条目只登记裸编码，不产生 "/" 前缀键。
    #[test]
    fn skips_qualified_key_when_provider_code_absent() {
        let cache: SharedModelContextWindowCache =
            Arc::new(RwLock::new(ModelContextWindowCache::default()));
        update_remote_context_windows(
            &cache,
            &[json!({ "model_code": "glm-5.3-flash", "context_length": 1310720 })],
        );

        let guard = cache.read().unwrap();
        assert_eq!(guard.remote.get("glm-5.3-flash"), Some(&1310720usize));
        assert_eq!(guard.remote.len(), 1);
    }

    /// 解析器按请求编码（厂商限定）精确取窗口，大小写不敏感。
    #[test]
    fn resolver_reads_qualified_remote_window() {
        let cache: SharedModelContextWindowCache =
            Arc::new(RwLock::new(ModelContextWindowCache::default()));
        update_remote_context_windows(
            &cache,
            &[json!({
                "model_code": "deepseek-v4.1-flash",
                "provider_code": "qianfan_plan",
                "context_length": 1048576
            })],
        );

        let resolver = CachedModelContextWindowResolver::new(cache);
        assert_eq!(
            resolver.resolve(Some("Qianfan_Plan/DeepSeek-V4.1-Flash")),
            Some(1048576)
        );
        assert_eq!(resolver.resolve(Some("deepseek-v4.1-flash")), Some(1048576));
    }
}
