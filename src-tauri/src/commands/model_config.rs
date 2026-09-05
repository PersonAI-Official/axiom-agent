//! 本地高档对话模型列表（可配置多条高质量模型）的读写与掩码
//!
//! 落库形态：`system_config` 的 `localModelHighList` 键，值为 JSON 数组，
//! 每项 `{ name, url, apiKey, multimodal, contextLength }`（apiKey 为明文）。
//! 中/低档任务与嵌入模型均走远程网关，本模块只关心高档本地模型。
//! `get_config_list` 对外返回时需经 [`mask_local_high_list`] 掩码密钥。

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crab_storage::SystemConfigMapper;

/// 本地高档模型列表中存储的配置键
pub const LOCAL_HIGH_LIST_KEY: &str = "localModelHighList";

/// 本地高档模型配置项（落库形态，api_key 为明文）
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LocalHighModelItem {
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default = "default_true")]
    pub multimodal: bool,
    #[serde(default)]
    pub context_length: i32,
}

fn default_true() -> bool {
    true
}

/// 读取本地高档模型列表；`localModelHighList` 缺失或为空时回退旧单键配置
/// （`localModelHigh{Name,Url,ApiKey,Multimodal,ContextLength}`，再回退旧共享键
/// `localModelUrl` / `localModelApiKey`），保证老数据无缝迁移。
pub async fn read_local_high_models(
    mapper: &Arc<dyn SystemConfigMapper>,
) -> Vec<LocalHighModelItem> {
    if let Some(raw) = get_config_value(mapper, LOCAL_HIGH_LIST_KEY).await {
        if let Ok(list) = serde_json::from_str::<Vec<LocalHighModelItem>>(&raw) {
            if !list.is_empty() {
                return list;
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
    let legacy_url = get_config_value(mapper, "localModelUrl").await.unwrap_or_default();
    let legacy_key = get_config_value(mapper, "localModelApiKey").await.unwrap_or_default();
    let high_url = get_config_value(mapper, "localModelHighUrl").await.unwrap_or_default();
    let high_key = get_config_value(mapper, "localModelHighApiKey").await.unwrap_or_default();
    let multimodal = get_config_value(mapper, "localModelHighMultimodal")
        .await
        .map(|v| v.eq_ignore_ascii_case("true"))
        .unwrap_or(true);
    let context_length = get_config_value(mapper, "localModelHighContextLength")
        .await
        .and_then(|v| v.parse::<i32>().ok())
        .unwrap_or(0);
    vec![LocalHighModelItem {
        name: legacy_name.trim().to_string(),
        url: if high_url.is_empty() { legacy_url } else { high_url },
        api_key: if high_key.is_empty() { legacy_key } else { high_key },
        multimodal,
        context_length,
    }]
}

/// 持久化本地高档模型列表（整体覆盖，api_key 明文落库）
pub async fn save_local_high_models(
    mapper: &Arc<dyn SystemConfigMapper>,
    items: &[LocalHighModelItem],
) -> Result<(), String> {
    let raw = serde_json::to_string(items).map_err(|e| format!("本地模型列表序列化失败: {e}"))?;
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    if let Some(mut po) = mapper.select_by_key(LOCAL_HIGH_LIST_KEY).await.map_err(|e| e.to_string())? {
        po.config_value = Some(raw);
        po.update_time = Some(now);
        mapper.update(&po).await.map_err(|e| e.to_string())?;
    } else {
        let po = crab_storage::SystemConfigPo {
            id: uuid::Uuid::new_v4().to_string(),
            config_key: LOCAL_HIGH_LIST_KEY.to_string(),
            config_value: Some(raw),
            config_desc: Some("本地高档对话模型列表（JSON）".to_string()),
            create_time: Some(now.clone()),
            update_time: Some(now),
        };
        mapper.insert(&po).await.map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 对外展示掩码：列表每项 apiKey 抹空，并附加 `apiKeySet` 标记（密钥是否已配置）
pub fn mask_local_high_list(raw: &str) -> String {
    match serde_json::from_str::<Vec<LocalHighModelItem>>(raw) {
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
        Err(_) => raw.to_string(),
    }
}

async fn get_config_value(mapper: &Arc<dyn SystemConfigMapper>, key: &str) -> Option<String> {
    mapper
        .select_by_key(key)
        .await
        .ok()
        .flatten()
        .and_then(|po| po.config_value)
}