//! 本地对话模型供应商（provider）配置的读写、档位解析与掩码
//!
//! 落库形态：`system_config` 的 `localModelProviders` 键，值为 JSON 数组：
//! `{ id, name, url, apiKey, protocol, models: [{ code, name, tier, multimodal, contextLength }] }`
//! （apiKey 为明文，读取对外时经 [`mask_local_providers`] 掩码）。
//!
//! 档位（tier）语义：`high` / `middle` / `low` 三档，由用户在模型目录里标注；
//! 主对话用高档，摘要/标题/风险判定等轻量任务用低档，中等复杂度任务用中档。
//! 某档未配置时按「最近档位（同距离优先更高档）」回退，保证纯本地模式下始终有模型可用。
//!
//! 历史数据：旧版 `localModelHighList`（以及更旧的单键 `localModelHigh*` /
//! `localModelUrl` / `localModelApiKey`）在 `localModelProviders` 缺失时才读取，
//! 并自动折算为「每个地址一个供应商、模型档位为 high」的形态，保证老配置无缝升级。

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crab_storage::SystemConfigMapper;

/// 供应商列表配置键（新形态）
pub const LOCAL_PROVIDERS_KEY: &str = "localModelProviders";

/// 历史本地高档模型列表键（仅用于迁移兜底；新保存不再写入，原值保留）
pub const LEGACY_LOCAL_HIGH_LIST_KEY: &str = "localModelHighList";

/// 高档位标识
pub const TIER_HIGH: &str = "high";
/// 中档位标识
pub const TIER_MIDDLE: &str = "middle";
/// 低档位标识
pub const TIER_LOW: &str = "low";

/// 供应商下的单个模型（落库形态，apiKey 归属供应商）
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LocalProviderModel {
    /// 模型编码（投递到 OpenAI 兼容接口 `model` 字段的值）
    pub code: String,
    /// 展示名称（空则回退模型编码）
    #[serde(default)]
    pub name: String,
    /// 档位：high / middle / low（历史数据折算为 high）
    #[serde(default = "default_tier")]
    pub tier: String,
    /// 是否支持多模态（图片识别/读取）
    #[serde(default = "default_true")]
    pub multimodal: bool,
    /// 上下文窗口（Token），0 表示未设置
    #[serde(default)]
    pub context_length: i32,
}

/// 本地模型供应商（落库形态，apiKey 为明文）
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LocalProvider {
    /// 稳定标识：前端生成（uuid），用于编辑/删除与密钥沿用匹配
    #[serde(default)]
    pub id: String,
    /// 内置供应商目录 id（如 `volcengine`、`openrouter`）；空 = 自定义供应商
    #[serde(default)]
    pub builtin_id: String,
    /// 显示名称（如「火山」「本地部署」）
    #[serde(default)]
    pub name: String,
    /// OpenAI 兼容接入地址（base 或完整 chat/completions 地址）
    pub url: String,
    /// API Key（明文落库；为空表示未配置，运行时尝试环境变量）
    #[serde(default)]
    pub api_key: String,
    /// 内置目录声明的环境变量名（如 `ARK_API_KEY`）；apiKey 为空时用作回退
    #[serde(default)]
    pub env_key: String,
    /// 接口协议：当前仅支持 openai（Chat Completions）
    #[serde(default = "default_protocol")]
    pub protocol: String,
    /// 模型目录
    #[serde(default)]
    pub models: Vec<LocalProviderModel>,
}

/// 扁平化后的本地模型条目（运行时选型使用：供应商 + 模型 + 档位）
#[derive(Debug, Clone, PartialEq)]
pub struct LocalModelItem {
    pub provider_id: String,
    pub provider_name: String,
    pub url: String,
    pub api_key: String,
    pub code: String,
    pub name: String,
    pub tier: String,
    pub multimodal: bool,
    pub context_length: i32,
}

impl LocalModelItem {
    /// 展示名：优先显示名称，缺失回退模型编码
    pub fn display_name(&self) -> &str {
        if self.name.trim().is_empty() {
            self.code.as_str()
        } else {
            self.name.as_str()
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_tier() -> String {
    TIER_HIGH.to_string()
}

fn default_protocol() -> String {
    "openai".to_string()
}

/// 档位归一化：兼容中文、大小写与 medium/mid 写法，非法值回退高档
pub fn normalize_tier(raw: &str) -> String {
    match raw.trim().to_lowercase().as_str() {
        "low" | "l" | "低" | "低档" => TIER_LOW.to_string(),
        "middle" | "medium" | "mid" | "m" | "中" | "中档" => TIER_MIDDLE.to_string(),
        "high" | "h" | "高" | "高档" => TIER_HIGH.to_string(),
        _ => TIER_HIGH.to_string(),
    }
}

/// 档位回退顺序：未配置目标档位时，按「距离最近、同距离优先更高档」回退
fn tier_priority(tier: &str) -> [&'static str; 3] {
    match normalize_tier(tier).as_str() {
        TIER_LOW => [TIER_LOW, TIER_MIDDLE, TIER_HIGH],
        TIER_MIDDLE => [TIER_MIDDLE, TIER_HIGH, TIER_LOW],
        _ => [TIER_HIGH, TIER_MIDDLE, TIER_LOW],
    }
}

/// 从模型列表中挑选指定档位（空档位回退见 [`tier_priority`]）
pub fn pick_tier_model(models: &[LocalModelItem], tier: &str) -> Option<LocalModelItem> {
    for candidate in tier_priority(tier) {
        if let Some(hit) = models.iter().find(|m| m.tier == candidate) {
            return Some(hit.clone());
        }
    }
    None
}

/// 读取本地模型供应商列表。
///
/// - `localModelProviders` 存在（含空数组/空串）即以其为准，不再回退旧键：
///   这样用户清空供应商后不会被历史配置「复活」；
/// - 缺失或解析失败时回退旧 `localModelHighList` / 单键配置，折算为高档模型供应商。
pub async fn read_local_providers(mapper: &Arc<dyn SystemConfigMapper>) -> Vec<LocalProvider> {
    if let Some(raw) = get_config_value(mapper, LOCAL_PROVIDERS_KEY).await {
        if raw.trim().is_empty() {
            return Vec::new();
        }
        match serde_json::from_str::<Vec<LocalProvider>>(&raw) {
            Ok(list) => return normalize_providers(list),
            Err(e) => {
                tracing::warn!("[model_config] localModelProviders 解析失败，回退历史配置: {e}");
            }
        }
    }
    legacy_providers(mapper).await
}

/// 读取扁平化的本地模型列表（所有供应商 × 所有模型）
pub async fn read_local_models(mapper: &Arc<dyn SystemConfigMapper>) -> Vec<LocalModelItem> {
    let mut items = Vec::new();
    for provider in read_local_providers(mapper).await {
        // 密钥优先级：明文 apiKey > 内置供应商声明的环境变量（便于本机/CI 统一配置）
        let api_key = if !provider.api_key.trim().is_empty() {
            provider.api_key.clone()
        } else if !provider.env_key.trim().is_empty() {
            std::env::var(provider.env_key.trim()).unwrap_or_default()
        } else {
            String::new()
        };
        for model in provider.models {
            let code = model.code.trim();
            if code.is_empty() {
                continue;
            }
            items.push(LocalModelItem {
                provider_id: provider.id.clone(),
                provider_name: provider.name.clone(),
                url: provider.url.clone(),
                api_key: api_key.clone(),
                code: code.to_string(),
                name: model.name.trim().to_string(),
                tier: normalize_tier(&model.tier),
                multimodal: model.multimodal,
                context_length: model.context_length,
            });
        }
    }
    items
}

/// 持久化供应商列表（整体覆盖，api_key 明文落库）
pub async fn save_local_providers(
    mapper: &Arc<dyn SystemConfigMapper>,
    providers: &[LocalProvider],
) -> Result<(), String> {
    let raw =
        serde_json::to_string(providers).map_err(|e| format!("本地模型供应商序列化失败: {e}"))?;
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    if let Some(mut po) = mapper
        .select_by_key(LOCAL_PROVIDERS_KEY)
        .await
        .map_err(|e| e.to_string())?
    {
        po.config_value = Some(raw);
        po.update_time = Some(now);
        mapper.update(&po).await.map_err(|e| e.to_string())?;
    } else {
        let po = crab_storage::SystemConfigPo {
            id: uuid::Uuid::new_v4().to_string(),
            config_key: LOCAL_PROVIDERS_KEY.to_string(),
            config_value: Some(raw),
            config_desc: Some("本地对话模型供应商列表（JSON）".to_string()),
            create_time: Some(now.clone()),
            update_time: Some(now),
        };
        mapper.insert(&po).await.map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 对外展示掩码：每个供应商 apiKey 抹空，并附加 `apiKeySet` 标记（密钥是否已配置）
pub fn mask_local_providers(raw: &str) -> String {
    match serde_json::from_str::<Vec<LocalProvider>>(raw) {
        Ok(list) => {
            let arr: Vec<serde_json::Value> = list
                .into_iter()
                .map(|mut it| {
                    let api_key_set = !it.api_key.is_empty();
                    it.api_key.clear();
                    let mut obj = serde_json::to_value(&it).unwrap_or(serde_json::Value::Null);
                    obj["apiKeySet"] = serde_json::json!(api_key_set);
                    obj
                })
                .collect();
            serde_json::to_string(&arr).unwrap_or_else(|_| "[]".to_string())
        }
        // 解析失败时不回传原文（原文含明文密钥）
        Err(_) => "[]".to_string(),
    }
}

/// 历史 `localModelHighList` 的对外掩码：每项 apiKey 抹空并附加 `apiKeySet` 标记
pub fn mask_legacy_high_list(raw: &str) -> String {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct LegacyItem {
        name: String,
        url: String,
        #[serde(default)]
        api_key: String,
        #[serde(default = "default_true")]
        multimodal: bool,
        #[serde(default)]
        context_length: i32,
    }
    match serde_json::from_str::<Vec<LegacyItem>>(raw) {
        Ok(list) => {
            let arr: Vec<serde_json::Value> = list
                .into_iter()
                .map(|it| {
                    serde_json::json!({
                        "name": it.name,
                        "url": it.url,
                        "apiKey": "",
                        "apiKeySet": !it.api_key.is_empty(),
                        "multimodal": it.multimodal,
                        "contextLength": it.context_length,
                    })
                })
                .collect();
            serde_json::to_string(&arr).unwrap_or_else(|_| "[]".to_string())
        }
        // 解析失败时不回传原文（原文含明文密钥）
        Err(_) => "[]".to_string(),
    }
}

/// 沿用旧密钥：新供应商未填写 apiKey 时，按「id → 名称+地址 → 地址+模型编码」
/// 从旧列表中找回明文密钥，避免前端掩码回显导致保存后密钥丢失。
/// 地址变更时不跨地址沿用（避免把旧厂商的密钥带到新地址）。
pub fn inherit_provider_keys(old: &[LocalProvider], providers: &mut [LocalProvider]) {
    for provider in providers.iter_mut() {
        inherit_provider_key(old, provider);
    }
}

/// 单个供应商的密钥沿用（仅当调用方确认「此前已配置且本次未输入新密钥」）
pub fn inherit_provider_key(old: &[LocalProvider], provider: &mut LocalProvider) {
    if !provider.api_key.trim().is_empty() {
        return;
    }
    let by_id = if provider.id.is_empty() {
        None
    } else {
        old.iter().find(|o| !o.id.is_empty() && o.id == provider.id)
    };
    let matched = by_id
        .or_else(|| {
            old.iter().find(|o| {
                o.name == provider.name && o.url.trim().eq_ignore_ascii_case(provider.url.trim())
            })
        })
        .or_else(|| {
            old.iter().find(|o| {
                o.url.trim().eq_ignore_ascii_case(provider.url.trim())
                    && o.models.iter().any(|om| {
                        provider
                            .models
                            .iter()
                            .any(|m| m.code.trim() == om.code.trim())
                    })
            })
        });
    if let Some(hit) = matched {
        provider.api_key = hit.api_key.clone();
    }
}

/// 由接入地址推导供应商显示名（无法识别时回退 host，本机/内网识别为「本地部署」）
pub fn derive_provider_name(url: &str) -> String {
    const KEYWORDS: &[(&str, &str)] = &[
        ("deepseek", "DeepSeek"),
        ("dashscope", "通义千问"),
        ("aliyuncs", "通义千问"),
        ("bigmodel", "智谱GLM"),
        ("moonshot", "Kimi"),
        ("minimax", "MiniMax"),
        ("volces", "火山"),
        ("volcengine", "火山"),
        ("openrouter", "OpenRouter"),
        ("openai", "OpenAI"),
        ("baidubce", "百度千帆"),
        ("qianfan", "百度千帆"),
    ];
    let lower = url.trim().to_lowercase();
    if let Some((_, name)) = KEYWORDS.iter().find(|(kw, _)| lower.contains(kw)) {
        return (*name).to_string();
    }
    let authority = lower.split("://").nth(1).unwrap_or(lower.as_str());
    let host = if let Some(rest) = authority.strip_prefix('[') {
        rest.split(']').next().unwrap_or_default().to_string()
    } else {
        authority
            .split(['/', '?'])
            .next()
            .unwrap_or_default()
            .to_string()
    };
    let hostname = host.split(':').next().unwrap_or_default().to_string();
    if hostname.is_empty() {
        return "自定义供应商".to_string();
    }
    let dotted = hostname.split('.').collect::<Vec<_>>();
    let octets: Vec<u16> = dotted
        .iter()
        .filter_map(|s| s.parse::<u16>().ok())
        .collect();
    let is_private_ip = dotted.len() == 4
        && octets.len() == 4
        && (octets[0] == 127
            || octets[0] == 10
            || octets[0] == 0
            || (octets[0] == 192 && octets[1] == 168)
            || (octets[0] == 172 && (16..=31).contains(&octets[1])));
    let is_local = hostname == "localhost"
        || hostname.ends_with(".local")
        || hostname == "0.0.0.0"
        || is_private_ip;
    if is_local {
        "本地部署".to_string()
    } else {
        hostname
    }
}

/// 规整供应商列表：去掉空模型编码、规范档位、补默认协议/名称
fn normalize_providers(providers: Vec<LocalProvider>) -> Vec<LocalProvider> {
    providers
        .into_iter()
        .filter_map(|mut provider| {
            let url = provider.url.trim().to_string();
            if url.is_empty() {
                return None;
            }
            if provider.name.trim().is_empty() {
                provider.name = derive_provider_name(&url);
            } else {
                provider.name = provider.name.trim().to_string();
            }
            if provider.protocol.trim().is_empty() {
                provider.protocol = default_protocol();
            }
            provider.builtin_id = provider.builtin_id.trim().to_string();
            provider.env_key = provider.env_key.trim().to_string();
            provider.url = url;
            provider.models.retain(|m| !m.code.trim().is_empty());
            for model in provider.models.iter_mut() {
                model.code = model.code.trim().to_string();
                model.name = model.name.trim().to_string();
                model.tier = normalize_tier(&model.tier);
            }
            Some(provider)
        })
        .collect()
}

/// 历史模型条目（迁移读取用，保留地址与密钥以分组）
struct LegacyModelItem {
    code: String,
    url: String,
    api_key: String,
    multimodal: bool,
    context_length: i32,
}

/// 旧配置折算：按接入地址分组的供应商（档位 high）。
///
/// 同一地址的多条历史模型合并到一个供应商，模型编码保持不变；
/// 密钥取该组首个非空值，名称按地址推导。
async fn legacy_providers(mapper: &Arc<dyn SystemConfigMapper>) -> Vec<LocalProvider> {
    let mut providers: Vec<LocalProvider> = Vec::new();
    for item in read_legacy_items(mapper).await {
        let url = item.url.trim().to_string();
        if url.is_empty() || item.code.trim().is_empty() {
            continue;
        }
        let index = match providers
            .iter()
            .position(|p| p.url.eq_ignore_ascii_case(&url))
        {
            Some(i) => i,
            None => {
                providers.push(LocalProvider {
                    id: format!("legacy-{}", providers.len()),
                    builtin_id: String::new(),
                    name: derive_provider_name(&url),
                    url: url.clone(),
                    api_key: item.api_key.clone(),
                    env_key: String::new(),
                    protocol: default_protocol(),
                    models: Vec::new(),
                });
                providers.len() - 1
            }
        };
        let provider = &mut providers[index];
        if provider.api_key.is_empty() && !item.api_key.is_empty() {
            provider.api_key = item.api_key.clone();
        }
        provider.models.push(LocalProviderModel {
            code: item.code.trim().to_string(),
            name: item.code.trim().to_string(),
            tier: TIER_HIGH.to_string(),
            multimodal: item.multimodal,
            context_length: item.context_length,
        });
    }
    providers
}

/// 读取历史本地高档模型列表；列表缺失或为空时回退旧单键
/// （`localModelHigh{Name,Url,ApiKey,Multimodal,ContextLength}`，
/// 再回退更旧的共享键 `localModelUrl` / `localModelApiKey`）。
async fn read_legacy_items(mapper: &Arc<dyn SystemConfigMapper>) -> Vec<LegacyModelItem> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct LegacyItem {
        name: String,
        url: String,
        #[serde(default)]
        api_key: String,
        #[serde(default = "default_true")]
        multimodal: bool,
        #[serde(default)]
        context_length: i32,
    }

    if let Some(raw) = get_config_value(mapper, LEGACY_LOCAL_HIGH_LIST_KEY).await {
        if let Ok(list) = serde_json::from_str::<Vec<LegacyItem>>(&raw) {
            let items: Vec<LegacyModelItem> = list
                .into_iter()
                .filter(|it| !it.name.trim().is_empty() && !it.url.trim().is_empty())
                .map(|it| LegacyModelItem {
                    code: it.name,
                    url: it.url,
                    api_key: it.api_key,
                    multimodal: it.multimodal,
                    context_length: it.context_length,
                })
                .collect();
            if !items.is_empty() {
                return items;
            }
        }
        // 兼容极端旧数据：localModelHighList 里存的是单条对象而非数组
        if let Ok(single) = serde_json::from_str::<LegacyItem>(&raw) {
            if !single.name.trim().is_empty() && !single.url.trim().is_empty() {
                return vec![LegacyModelItem {
                    code: single.name,
                    url: single.url,
                    api_key: single.api_key,
                    multimodal: single.multimodal,
                    context_length: single.context_length,
                }];
            }
        }
    }

    // 旧单键回退
    let legacy_name = get_config_value(mapper, "localModelHighName")
        .await
        .unwrap_or_default();
    if legacy_name.trim().is_empty() {
        return Vec::new();
    }
    let legacy_url = get_config_value(mapper, "localModelUrl")
        .await
        .unwrap_or_default();
    let legacy_key = get_config_value(mapper, "localModelApiKey")
        .await
        .unwrap_or_default();
    let high_url = get_config_value(mapper, "localModelHighUrl")
        .await
        .unwrap_or_default();
    let high_key = get_config_value(mapper, "localModelHighApiKey")
        .await
        .unwrap_or_default();
    let multimodal = get_config_value(mapper, "localModelHighMultimodal")
        .await
        .map(|v| v.eq_ignore_ascii_case("true"))
        .unwrap_or(true);
    let context_length = get_config_value(mapper, "localModelHighContextLength")
        .await
        .and_then(|v| v.parse::<i32>().ok())
        .unwrap_or(0);
    vec![LegacyModelItem {
        code: legacy_name.trim().to_string(),
        url: if high_url.trim().is_empty() {
            legacy_url
        } else {
            high_url
        },
        api_key: if high_key.trim().is_empty() {
            legacy_key
        } else {
            high_key
        },
        multimodal,
        context_length,
    }]
}

async fn get_config_value(mapper: &Arc<dyn SystemConfigMapper>, key: &str) -> Option<String> {
    match mapper.select_by_key(key).await {
        Ok(Some(po)) => po.config_value,
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(code: &str, tier: &str) -> LocalModelItem {
        LocalModelItem {
            provider_id: "p".into(),
            provider_name: "P".into(),
            url: "http://localhost:11434/v1".into(),
            api_key: String::new(),
            code: code.into(),
            name: code.into(),
            tier: tier.into(),
            multimodal: true,
            context_length: 0,
        }
    }

    #[test]
    fn normalize_tier_accepts_chinese_and_english() {
        assert_eq!(normalize_tier("低"), TIER_LOW);
        assert_eq!(normalize_tier("Medium"), TIER_MIDDLE);
        assert_eq!(normalize_tier("HIGH"), TIER_HIGH);
        assert_eq!(normalize_tier("bogus"), TIER_HIGH);
    }

    #[test]
    fn pick_tier_prefers_exact_then_nearest() {
        let models = vec![item("a", TIER_HIGH), item("b", TIER_LOW)];
        assert_eq!(pick_tier_model(&models, TIER_HIGH).unwrap().code, "a");
        assert_eq!(pick_tier_model(&models, TIER_LOW).unwrap().code, "b");
        // 中档缺失：同距离优先更高档
        assert_eq!(pick_tier_model(&models, TIER_MIDDLE).unwrap().code, "a");
    }

    #[test]
    fn pick_tier_returns_none_when_empty() {
        assert!(pick_tier_model(&[], TIER_HIGH).is_none());
    }

    #[test]
    fn derive_name_from_url() {
        assert_eq!(
            derive_provider_name("http://localhost:11434/v1"),
            "本地部署"
        );
        assert_eq!(
            derive_provider_name("https://ark.cn-beijing.volces.com/api/v3"),
            "火山"
        );
        assert_eq!(
            derive_provider_name("http://192.168.1.8:8000/v1"),
            "本地部署"
        );
    }

    #[test]
    fn inherit_keys_by_id_and_model_code() {
        let old = vec![LocalProvider {
            id: "p1".into(),
            name: "火山".into(),
            url: "https://a/v1".into(),
            api_key: "sk-old".into(),
            protocol: "openai".into(),
            models: vec![LocalProviderModel {
                code: "m1".into(),
                ..Default::default()
            }],
            ..Default::default()
        }];
        let mut next = vec![LocalProvider {
            id: "p1".into(),
            name: "火山".into(),
            url: "https://a/v1".into(),
            api_key: String::new(),
            protocol: "openai".into(),
            models: vec![LocalProviderModel {
                code: "m1".into(),
                ..Default::default()
            }],
            ..Default::default()
        }];
        inherit_provider_keys(&old, &mut next);
        assert_eq!(next[0].api_key, "sk-old");
    }
}
