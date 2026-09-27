//! 模型上下文窗口缓存与解析器
//!
//! 缓存远程网关 / 本地配置的高档模型上下文窗口（`context_length`），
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
    /// 本地配置高档模型（本地模型配置变更 / 启动时重建）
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

/// 用本地高档模型配置重建缓存的 local 部分（含 context_length > 0 的条目）
pub async fn refresh_local_context_windows(
    system_config_mapper: &Arc<dyn SystemConfigMapper>,
    cache: &SharedModelContextWindowCache,
) {
    let models = model_config::read_local_high_models(system_config_mapper).await;
    let local: BTreeMap<String, usize> = models
        .into_iter()
        .filter(|m| m.context_length > 0 && !m.name.trim().is_empty())
        .map(|m| (m.name.trim().to_lowercase(), m.context_length as usize))
        .collect();
    if let Ok(mut guard) = cache.write() {
        guard.local = local;
    }
}

/// 从远程模型列表原始 JSON 提取窗口并整体替换缓存的 remote 部分
/// （item 结构见 `get_chat_models`：`model_code` / `context_length`）
pub fn update_remote_context_windows(
    cache: &SharedModelContextWindowCache,
    items: &[serde_json::Value],
) {
    let remote: BTreeMap<String, usize> = items
        .iter()
        .filter_map(|item| {
            let code = item.get("model_code")?.as_str()?.trim().to_lowercase();
            let length = item.get("context_length")?.as_i64()?;
            (length > 0 && !code.is_empty()).then_some((code, length as usize))
        })
        .collect();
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

    let server_url = read_config_value(system_config_mapper, "serverurl")
        .await
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_default();
    let mut token = read_config_value(system_config_mapper, "serverAuthRemoteKey").await;
    if token.is_none() {
        token = read_config_value(system_config_mapper, "serverAuthToken").await;
    }
    let token = token.unwrap_or_default();
    if server_url.is_empty() || token.is_empty() {
        return;
    }

    let url = format!(
        "{}/api/v1/chat/models",
        server_url.trim().trim_end_matches('/')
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
        .bearer_auth(&token)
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

/// 直读配置值（跳过 AppState 缓存，供启动早期的后台刷新任务使用）
async fn read_config_value(mapper: &Arc<dyn SystemConfigMapper>, key: &str) -> Option<String> {
    mapper
        .select_by_key(key)
        .await
        .ok()
        .flatten()
        .and_then(|po| po.config_value)
        .filter(|v| !v.is_empty())
}
