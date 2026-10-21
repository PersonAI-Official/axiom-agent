//! 可观测数据源（指标源 / 链路源）清单命令 — Phase 2 多源改造
//!
//! 用户可配置多个源（开发 / 测试 / 正式等），每个源有唯一编码 `code`（各 `kind` 内唯一，
//! 大小写不敏感去空格）。智能体工具与看板按 `code` 指定从哪个源查询；
//! **不参与服务器指标采集**（运维页面采集恒 SSH，见 `config/ops_metric_collector.rs`）。
//!
//! 表结构与存量单条配置迁移见 `migrations/V1_1_7_20261021__ops_obs_source.sql`。

use tauri::State;

use crate::config::AppState;
use crate::error::{AppError, Res};

use crate::config::credential_crypto;
use super::server_commands::{
    metric_tag_cache_key, obs_kind_label, refresh_metric_tags, require_advanced,
    run_obs_item_test, ObsSourceTestItem, OpsMetricTagsVo, OBS_SOURCE_KIND_METRIC,
    OBS_SOURCE_KIND_TRACE,
};

/// 源清单返回（**绝不返回 token 明文**，仅回显是否已设置）
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObsSourceVo {
    pub id: i64,
    /// 唯一编码（工具/看板按它指定源）
    pub code: String,
    /// metric（指标源）/ trace（链路源）
    pub kind: String,
    pub name: String,
    /// 标签（与服务器资产 tags 同风格）
    pub tags: Vec<String>,
    /// metric: prometheus（原生）/ custom（业务封装）；trace: jaeger
    pub api_type: String,
    pub base_url: String,
    /// 业务封装信封路径（如 data；空 = 缺省）
    pub series_path: String,
    /// none / bearer
    pub auth_scheme: String,
    /// 是否已设置 token（明文不下发）
    pub has_token: bool,
    /// 出网白名单（每行一条）
    pub allowlist: String,
    /// 标签发现查询（一行一个 PromQL；空 = 内置默认 `up`）
    pub tag_queries: String,
    pub allow_intranet: bool,
    pub remark: String,
    pub create_time: Option<String>,
    pub updated_at: Option<String>,
}

/// 新增 / 更新源请求
///
/// - 更新时 `token` 缺省或为空串 = **保持原 token 不变**（不得用空串覆盖）
/// - `id` 缺省 = 新增；`code` 在各自 kind 内唯一（大小写不敏感去空格）
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveObsSourceRequest {
    pub id: Option<i64>,
    pub code: String,
    pub kind: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// metric: prometheus / custom；trace: jaeger；缺省按 kind 取默认
    pub api_type: Option<String>,
    #[serde(default)]
    pub base_url: String,
    pub series_path: Option<String>,
    pub auth_scheme: Option<String>,
    pub tag_queries: Option<String>,
    /// 明文 token；留空表示不修改（新增时留空 = 无鉴权）
    pub token: Option<String>,
    pub allowlist: Option<String>,
    pub allow_intranet: Option<bool>,
    pub remark: Option<String>,
}

/// 连通性测试返回
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObsSourceTestVo {
    pub ok: bool,
    pub message: String,
    pub latency_ms: u64,
    pub status_code: u16,
    pub series_count: Option<usize>,
    pub auth_scheme: String,
}

fn po_to_vo(po: &crab_storage::ObsSourcePo) -> ObsSourceVo {
    ObsSourceVo {
        id: po.id,
        code: po.code.clone(),
        kind: po.kind.clone(),
        name: po.name.clone(),
        tags: po
            .tags
            .split(',')
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect(),
        api_type: po.api_type.clone(),
        base_url: po.base_url.clone(),
        series_path: po.series_path.clone(),
        auth_scheme: po.auth_scheme.clone(),
        has_token: !po.token.trim().is_empty(),
        allowlist: po.allowlist.clone(),
        tag_queries: po.tag_queries.clone(),
        allow_intranet: po.allow_intranet,
        remark: po.remark.clone(),
        create_time: po.create_time.clone(),
        updated_at: po.update_time.clone().or_else(|| po.create_time.clone()),
    }
}

/// 归一 kind：metric / trace（兼容历史 metrics / tracing）
fn normalize_kind(raw: &str) -> Result<&'static str, AppError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "metric" | "metrics" => Ok(OBS_SOURCE_KIND_METRIC),
        "trace" | "tracing" => Ok(OBS_SOURCE_KIND_TRACE),
        other => Err(AppError::Validation(format!(
            "kind 仅支持 metric/trace，收到: {other}"
        ))),
    }
}

/// 归一 + 校验编码：非空、≤64 字符、无空白与控制字符（大小写不敏感去空格后在各 kind 内唯一）
fn normalize_code(raw: &str) -> Result<String, AppError> {
    let code = raw.trim();
    if code.is_empty() {
        return Err(AppError::Validation("请填写唯一编码".into()));
    }
    if code.chars().count() > 64 {
        return Err(AppError::Validation("编码最长 64 个字符".into()));
    }
    if code.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(AppError::Validation(
            "编码不允许包含空格或控制字符".into(),
        ));
    }
    // 与前端弹窗 `^[A-Za-z0-9_-]{1,64}$` 完全一致（前后端同一字符集，避免"前端拦住后端接受"）
    if !code
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(AppError::Validation(
            "编码仅允许字母、数字、下划线和短横线（1-64 个字符）".into(),
        ));
    }
    Ok(code.to_string())
}

/// 归一 API 形态（按 kind 白名单；历史值 poseidon 归一到 custom）
fn normalize_api_type(kind: &str, raw: Option<&str>) -> Result<String, AppError> {
    let value = raw.map(str::trim).unwrap_or("").to_ascii_lowercase();
    if kind == OBS_SOURCE_KIND_TRACE {
        return match value.as_str() {
            "" | "jaeger" => Ok("jaeger".to_string()),
            other => Err(AppError::Validation(format!(
                "链路源 apiType 仅支持 jaeger，收到: {other}"
            ))),
        };
    }
    match value.as_str() {
        "" | "prometheus" | "native" => Ok("prometheus".to_string()),
        "custom" | "poseidon" => Ok("custom".to_string()),
        other => Err(AppError::Validation(format!(
            "指标源 apiType 仅支持 prometheus/custom，收到: {other}"
        ))),
    }
}

/// 归一鉴权方式（历史值 token 并入 bearer）
fn normalize_auth_scheme(raw: Option<&str>) -> String {
    match raw
        .unwrap_or("bearer")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "none" | "no" => "none".to_string(),
        _ => "bearer".to_string(),
    }
}

/// 归一标签：去空、去重（保持首次出现顺序），逗号分隔落库
fn normalize_tags(tags: &[String]) -> String {
    let mut out: Vec<String> = Vec::new();
    for tag in tags {
        let t = tag.trim();
        if t.is_empty() || out.iter().any(|x| x == t) {
            continue;
        }
        out.push(t.to_string());
    }
    out.join(",")
}

/// 地址校验（非空时必须为合法 URL）
fn validate_base_url(raw: &str) -> Result<String, AppError> {
    let url = raw.trim();
    if !url.is_empty() {
        url::Url::parse(url)
            .map_err(|e| AppError::Validation(format!("地址非法: {e}")))?;
    }
    Ok(url.to_string())
}

/// 归一后的保存入参（不含 id 与 token）
#[derive(Debug)]
struct NormalizedSource {
    kind: &'static str,
    code: String,
    name: String,
    tags: String,
    api_type: String,
    base_url: String,
    series_path: String,
    tag_queries: String,
    auth_scheme: String,
    allowlist: String,
    allow_intranet: bool,
    remark: String,
}

/// 校验 + 归一保存入参（kind / code / apiType / 地址 / 鉴权 / 标签 / 文本字段）
fn normalize_save_request(req: &SaveObsSourceRequest) -> Result<NormalizedSource, AppError> {
    let kind = normalize_kind(&req.kind)?;
    Ok(NormalizedSource {
        kind,
        code: normalize_code(&req.code)?,
        name: req.name.trim().to_string(),
        tags: normalize_tags(&req.tags),
        api_type: normalize_api_type(kind, req.api_type.as_deref())?,
        base_url: validate_base_url(&req.base_url)?,
        series_path: req.series_path.as_deref().unwrap_or("").trim().to_string(),
        tag_queries: req.tag_queries.as_deref().unwrap_or("").trim().to_string(),
        auth_scheme: normalize_auth_scheme(req.auth_scheme.as_deref()),
        allowlist: req.allowlist.as_deref().unwrap_or("").trim().to_string(),
        allow_intranet: req.allow_intranet.unwrap_or(true),
        remark: req.remark.as_deref().unwrap_or("").trim().to_string(),
    })
}

/// token 语义：`Some(非空)` → 加密后覆盖；`None` / 空串 → **保持原值不变**（不得用空串清空）
fn apply_token(
    po: &mut crab_storage::ObsSourcePo,
    new_token: Option<&str>,
    data_dir: &std::path::Path,
) -> Result<(), AppError> {
    match new_token.map(str::trim).filter(|t| !t.is_empty()) {
        Some(token) => {
            po.token = credential_crypto::encrypt(data_dir, token).map_err(AppError::Internal)?;
        }
        None => {}
    }
    Ok(())
}

/// 保存核心：**设置页命令（`ops_obs_source_save`）与智能体工具（`save_source`）共用同一条
/// 写入/校验路径**，避免第二套落库逻辑。
///
/// 不含「高级模式」校验——那由 Tauri 命令侧 `require_advanced` 承担（工具分类本身也只在
/// 高级模式注册，见 `build_tool_categories`）。
pub(crate) async fn save_obs_source_core(
    mapper: &dyn crab_storage::ObsSourceMapper,
    data_dir: &std::path::Path,
    secret_mapper: &std::sync::Arc<dyn crab_storage::SecretKeyMapper>,
    req: SaveObsSourceRequest,
) -> Result<ObsSourceVo, AppError> {
    let n = normalize_save_request(&req)?;

    // 编码唯一（大小写不敏感去空格；各 kind 独立）—— 数据库唯一索引兜底并发写入
    if mapper
        .code_exists(n.kind, &n.code, req.id)
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?
    {
        return Err(AppError::Business(format!("编码已存在：{}", n.code)));
    }

    // 写前占位符校验：**设置页命令与工具路径共用的唯一判定入口**。
    // token 里若写了 `${name}`，形态必须合法、引用的密钥必须已在密钥管理登记；
    // 未登记 ⇒ 点名占位符、不落库（文案与工具路径逐字一致）。
    // 留空/缺省 = 保持原 token（update 语义）⇒ 不校验、不清空；无 `${` 的明文 token 不额外查库。
    if let Some(token) = req.token.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        crate::config::secret_placeholders::ensure_registered(secret_mapper, token)
            .await
            .map_err(AppError::Validation)?;
    }

    let saved_id = match req.id {
        Some(id) => {
            let mut po = mapper
                .get_by_id(id)
                .await
                .map_err(|e| AppError::Internal(e.to_string()))?
                .ok_or_else(|| AppError::NotFound("可观测数据源不存在".into()))?;
            po.code = n.code;
            po.kind = n.kind.to_string();
            po.name = n.name;
            po.tags = n.tags;
            po.api_type = n.api_type;
            po.base_url = n.base_url;
            po.series_path = n.series_path;
            po.tag_queries = n.tag_queries;
            po.auth_scheme = n.auth_scheme;
            po.allowlist = n.allowlist;
            po.allow_intranet = n.allow_intranet;
            po.remark = n.remark;
            // token 留空 = 保持原 token
            apply_token(&mut po, req.token.as_deref(), data_dir)?;
            mapper
                .update(&po)
                .await
                .map_err(|e| AppError::Internal(e.to_string()))?;
            id
        }
        None => {
            let mut po = crab_storage::ObsSourcePo {
                id: 0,
                code: n.code,
                kind: n.kind.to_string(),
                name: n.name,
                tags: n.tags,
                api_type: n.api_type,
                base_url: n.base_url,
                series_path: n.series_path,
                tag_queries: n.tag_queries,
                auth_scheme: n.auth_scheme,
                token: String::new(),
                allowlist: n.allowlist,
                allow_intranet: n.allow_intranet,
                remark: n.remark,
                create_time: None,
                update_time: None,
            };
            apply_token(&mut po, req.token.as_deref(), data_dir)?;
            mapper
                .insert(&po)
                .await
                .map_err(|e| AppError::Internal(e.to_string()))?
        }
    };

    let po = mapper
        .get_by_id(saved_id)
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?
        .ok_or_else(|| AppError::Internal("保存后可观测数据源读取失败".into()))?;
    Ok(po_to_vo(&po))
}

/// 新增 / 保存可观测源（指标源 / 链路源）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_obs_source_save(
    state: State<'_, AppState>,
    req: SaveObsSourceRequest,
) -> Result<Res<ObsSourceVo>, AppError> {
    require_advanced(&state).await?;
    let vo = save_obs_source_core(
        &*state.obs_source_mapper,
        &state.data_dir,
        &state.secret_key_mapper,
        req,
    )
    .await?;
    Ok(Res::ok(vo))
}

/// 可观测源清单（`kind` 缺省 = 全部；**不含 token 明文**）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_obs_source_list(
    state: State<'_, AppState>,
    kind: Option<String>,
) -> Result<Res<Vec<ObsSourceVo>>, AppError> {
    require_advanced(&state).await?;
    let kind = kind
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(|k| normalize_kind(k))
        .transpose()?;
    let rows = state
        .obs_source_mapper
        .select_all(kind)
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;
    Ok(Res::ok(rows.iter().map(po_to_vo).collect()))
}

/// 删除可观测源（同时清理该源的标签缓存）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_obs_source_delete(
    state: State<'_, AppState>,
    id: i64,
) -> Result<Res<()>, AppError> {
    require_advanced(&state).await?;
    let po = state
        .obs_source_mapper
        .get_by_id(id)
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?
        .ok_or_else(|| AppError::NotFound("可观测数据源不存在".into()))?;
    let affected = state
        .obs_source_mapper
        .delete(id)
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?;
    if affected == 0 {
        return Err(AppError::NotFound("可观测数据源不存在".into()));
    }
    // 标签缓存随源删除（仅指标源有缓存）
    if po.kind == OBS_SOURCE_KIND_METRIC {
        let key = metric_tag_cache_key(&po.code);
        let mapper = state.system_config_mapper.clone();
        tauri::async_runtime::spawn(async move {
            if let Err(e) = mapper.delete_by_key(&key).await {
                tracing::warn!(error = %e, key = %key, "[ops] 清理指标源标签缓存失败");
            }
        });
    }
    Ok(Res::ok(()))
}

/// 连通性测试（复用既有探针：指标源最小查询 vector(1)，链路源探测根地址）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_obs_source_test(
    state: State<'_, AppState>,
    id: i64,
) -> Result<Res<ObsSourceTestVo>, AppError> {
    require_advanced(&state).await?;
    let po = state
        .obs_source_mapper
        .get_by_id(id)
        .await
        .map_err(|e| AppError::Internal(e.to_string()))?
        .ok_or_else(|| AppError::NotFound("可观测数据源不存在".into()))?;
    if po.base_url.trim().is_empty() {
        return Err(AppError::Validation(format!(
            "{} {} 未填写地址",
            obs_kind_label(&po.kind),
            po.code
        )));
    }
    // 已保存源的 token 解密后直接传入探针（不再走"沿用保存配置"兜底）
    let token = if po.token.trim().is_empty() {
        None
    } else {
        Some(credential_crypto::decrypt(&state.data_dir, &po.token).unwrap_or_default())
    };
    let item = ObsSourceTestItem {
        kind: if po.kind == OBS_SOURCE_KIND_TRACE {
            "tracing".to_string()
        } else {
            "metrics".to_string()
        },
        id: Some(po.id),
        url: po.base_url.clone(),
        token,
        allowlist: po.allowlist.clone(),
        api_type: Some(po.api_type.clone()),
        auth_scheme: Some(po.auth_scheme.clone()),
        series_path: Some(po.series_path.clone()),
        // 该构造点由**已保存源**回填 ⇒ 直接把源上的出网开关带上
        // （task-63：链路/指标出网已改为读源配置，这里若写死/丢字段就会让探测与真实查询口径不一致）
        allow_intranet: Some(po.allow_intranet),
    };
    let result = run_obs_item_test(&state, &item).await;
    Ok(Res::ok(ObsSourceTestVo {
        ok: result.ok,
        message: result.message,
        latency_ms: result.elapsed_ms,
        status_code: result.status_code,
        series_count: result.series_count,
        auth_scheme: result.auth_scheme,
    }))
}

/// 按源编码刷新指标标签深钻缓存（缓存按源区分，多源互不覆盖；`code` 空 = 默认源）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_metric_tags_refresh(
    state: State<'_, AppState>,
    code: String,
) -> Result<Res<OpsMetricTagsVo>, AppError> {
    require_advanced(&state).await?;
    let vo = refresh_metric_tags(
        &*state.obs_source_mapper,
        &*state.system_config_mapper,
        &state.data_dir,
        &state.secret_key_mapper,
        &code,
    )
    .await
    .map_err(AppError::Business)?;
    Ok(Res::ok(vo))
}

// ─── 单测：清单 CRUD / 编码唯一 / token 语义 / 按 code 取源 / 明文不外泄 ─────

#[cfg(test)]
mod tests {
    use super::*;
    use crab_storage::{DbPool, ObsSourceMapper, ObsSourceMapperImpl};
    use std::sync::Arc;

    const OBS_SOURCE_DDL: &str = r#"
        CREATE TABLE IF NOT EXISTS `ops_obs_source` (
            `id` INTEGER PRIMARY KEY AUTOINCREMENT,
            `code` TEXT NOT NULL,
            `kind` TEXT NOT NULL,
            `name` TEXT NOT NULL DEFAULT '',
            `tags` TEXT NOT NULL DEFAULT '',
            `api_type` TEXT NOT NULL DEFAULT 'prometheus',
            `base_url` TEXT NOT NULL DEFAULT '',
            `series_path` TEXT NOT NULL DEFAULT '',
            `tag_queries` TEXT NOT NULL DEFAULT '',
            `auth_scheme` TEXT NOT NULL DEFAULT 'bearer',
            `token` TEXT NOT NULL DEFAULT '',
            `allowlist` TEXT NOT NULL DEFAULT '',
            `allow_intranet` INTEGER NOT NULL DEFAULT 1,
            `remark` TEXT NOT NULL DEFAULT '',
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE UNIQUE INDEX IF NOT EXISTS `uq_obs_source_kind_code`
            ON `ops_obs_source` (`kind`, lower(trim(`code`)));
    "#;

    /// 密钥管理表（与 `migrations/V1_1_2_20260416__init.sql` 一致）：占位符校验的真实来源
    const SECRET_KEY_DDL: &str = r#"
        CREATE TABLE IF NOT EXISTS `mutil_work_secret_key` (
            `id` VARCHAR(60) PRIMARY KEY,
            `name` VARCHAR(300) NOT NULL,
            `content` TEXT NOT NULL,
            `description` VARCHAR(500),
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            UNIQUE (`name`)
        );
    "#;

    async fn test_mapper() -> (Arc<DbPool>, Arc<dyn ObsSourceMapper>) {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(&format!("{OBS_SOURCE_DDL}\n{SECRET_KEY_DDL}"))?;
            Ok(())
        })
        .await
        .unwrap();
        let mapper: Arc<dyn ObsSourceMapper> = Arc::new(ObsSourceMapperImpl::new(db.clone()));
        (db, mapper)
    }

    fn test_secret_mapper(db: &Arc<DbPool>) -> Arc<dyn crab_storage::SecretKeyMapper> {
        Arc::new(crab_storage::SecretKeyMapperImpl::new(db.clone()))
    }

    fn secret_po(name: &str, content: &str) -> crab_storage::SecretKeyPo {
        crab_storage::SecretKeyPo {
            id: format!("sk-{name}"),
            name: name.to_string(),
            content: content.to_string(),
            description: None,
            create_time: None,
            update_time: None,
        }
    }

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "axiom-obs-src-{tag}-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 设置页保存请求（`id: None` = 新增；`token: None` = 不修改 token）
    fn save_req(code: &str, token: Option<&str>) -> SaveObsSourceRequest {
        SaveObsSourceRequest {
            id: None,
            code: code.to_string(),
            kind: OBS_SOURCE_KIND_METRIC.to_string(),
            name: format!("源 {code}"),
            tags: Vec::new(),
            api_type: Some("prometheus".to_string()),
            base_url: "http://127.0.0.1:9090".to_string(),
            series_path: None,
            auth_scheme: None,
            tag_queries: None,
            token: token.map(|t| t.to_string()),
            allowlist: None,
            allow_intranet: None,
            remark: None,
        }
    }

    fn sample_po(code: &str, kind: &str, base_url: &str, token: &str) -> crab_storage::ObsSourcePo {
        crab_storage::ObsSourcePo {
            id: 0,
            code: code.to_string(),
            kind: kind.to_string(),
            name: format!("源 {code}"),
            tags: "prod,核心".to_string(),
            api_type: if kind == OBS_SOURCE_KIND_TRACE {
                "jaeger".to_string()
            } else {
                "prometheus".to_string()
            },
            base_url: base_url.to_string(),
            series_path: String::new(),
            tag_queries: String::new(),
            auth_scheme: "bearer".to_string(),
            token: token.to_string(),
            allowlist: "example.com".to_string(),
            allow_intranet: true,
            remark: String::new(),
            create_time: None,
            update_time: None,
        }
    }

    /// 编码归一：空 / 含空白 / 超长拒绝；首尾空格裁掉
    #[test]
    fn normalize_code_rejects_invalid_input() {
        assert!(normalize_code("").is_err());
        assert!(normalize_code("   ").is_err());
        assert!(normalize_code("prod env").is_err(), "含空格应拒绝");
        assert!(normalize_code("prod\nenv").is_err(), "含控制字符应拒绝");
        assert!(normalize_code(&"a".repeat(65)).is_err(), "超 64 字符应拒绝");
        assert_eq!(normalize_code("  prod-1  ").unwrap(), "prod-1");
        assert_eq!(normalize_code("Prod_2-x").unwrap(), "Prod_2-x");
        let err = normalize_code("正式环境").unwrap_err().to_string();
        assert!(
            err.contains("编码仅允许字母、数字、下划线和短横线（1-64 个字符）"),
            "{err}"
        );
        let err = normalize_code("prod.env").unwrap_err().to_string();
        assert!(
            err.contains("编码仅允许字母、数字、下划线和短横线（1-64 个字符）"),
            "{err}"
        );
    }

    /// kind / apiType 白名单归一（兼容历史值 metrics / tracing / poseidon）
    #[test]
    fn normalize_kind_and_api_type_whitelist() {
        assert_eq!(normalize_kind("metric").unwrap(), OBS_SOURCE_KIND_METRIC);
        assert_eq!(normalize_kind("metrics").unwrap(), OBS_SOURCE_KIND_METRIC);
        assert_eq!(normalize_kind("TRACING").unwrap(), OBS_SOURCE_KIND_TRACE);
        assert!(normalize_kind("log").is_err());

        assert_eq!(
            normalize_api_type(OBS_SOURCE_KIND_METRIC, None).unwrap(),
            "prometheus"
        );
        assert_eq!(
            normalize_api_type(OBS_SOURCE_KIND_METRIC, Some("poseidon")).unwrap(),
            "custom"
        );
        assert!(normalize_api_type(OBS_SOURCE_KIND_METRIC, Some("jaeger")).is_err());
        assert_eq!(
            normalize_api_type(OBS_SOURCE_KIND_TRACE, None).unwrap(),
            "jaeger"
        );
        assert_eq!(
            normalize_api_type(OBS_SOURCE_KIND_TRACE, Some("jaeger")).unwrap(),
            "jaeger"
        );
        assert!(normalize_api_type(OBS_SOURCE_KIND_TRACE, Some("custom")).is_err());
    }

    /// 标签/鉴权/地址归一
    #[test]
    fn normalize_tags_auth_and_url() {
        let tags = normalize_tags(&[
            " prod ".into(),
            "".into(),
            "prod".into(),
            "核心".into(),
        ]);
        assert_eq!(tags, "prod,核心");
        assert_eq!(normalize_auth_scheme(None), "bearer");
        assert_eq!(normalize_auth_scheme(Some("None")), "none");
        assert_eq!(normalize_auth_scheme(Some("token")), "bearer");
        assert!(validate_base_url("not-a-url").is_err());
        assert!(validate_base_url("").unwrap().is_empty(), "空地址允许暂存");
        assert_eq!(
            validate_base_url(" http://p:9090/ ").unwrap(),
            "http://p:9090/"
        );
    }

    /// 保存入参归一：必填校验 + 缺省值
    #[test]
    fn normalize_save_request_applies_defaults_and_rejects_bad_kind() {
        let req: SaveObsSourceRequest = serde_json::from_str(
            r#"{"code":"prod","kind":"metric","baseUrl":"","tags":["a"],"allowIntranet":false}"#,
        )
        .unwrap();
        let n = normalize_save_request(&req).unwrap();
        assert_eq!(n.kind, OBS_SOURCE_KIND_METRIC);
        assert_eq!(n.code, "prod");
        assert_eq!(n.api_type, "prometheus");
        assert_eq!(n.auth_scheme, "bearer");
        assert_eq!(n.tags, "a");
        assert!(!n.allow_intranet, "显式关闭内网访问应保留");

        let bad: SaveObsSourceRequest =
            serde_json::from_str(r#"{"code":"x","kind":"log"}"#).unwrap();
        assert!(normalize_save_request(&bad).is_err());
    }

    /// token 语义：留空/缺省保持原 token，非空才加密覆盖
    #[tokio::test]
    async fn apply_token_keeps_existing_when_blank() {
        let dir = std::env::temp_dir().join(format!("obs-token-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut po = sample_po("prod", OBS_SOURCE_KIND_METRIC, "http://p:9090", "old-cipher");

        // 缺省 / 空串 / 纯空白：不得清空、不得改写
        apply_token(&mut po, None, &dir).unwrap();
        assert_eq!(po.token, "old-cipher");
        apply_token(&mut po, Some(""), &dir).unwrap();
        assert_eq!(po.token, "old-cipher");
        apply_token(&mut po, Some("   "), &dir).unwrap();
        assert_eq!(po.token, "old-cipher");

        // 非空：加密覆盖（密文 != 明文，且可解密回原值）
        apply_token(&mut po, Some("new-secret"), &dir).unwrap();
        assert_ne!(po.token, "new-secret");
        assert_eq!(
            credential_crypto::decrypt(&dir, &po.token).unwrap(),
            "new-secret"
        );
    }

    /// 清单返回绝不包含 token 明文（仅 hasToken 布尔）
    #[test]
    fn po_to_vo_never_exposes_token() {
        let mut po = sample_po("prod", OBS_SOURCE_KIND_METRIC, "http://p:9090", "v1:deadbeef");
        po.tags = "prod,核心".to_string();
        let vo = po_to_vo(&po);
        let json = serde_json::to_string(&vo).unwrap();
        assert!(!json.contains("deadbeef"), "{json}");
        assert!(!json.contains("token\":"), "不得下发 token 字段: {json}");
        assert!(vo.has_token);
        assert_eq!(vo.tags, vec!["prod".to_string(), "核心".to_string()]);
        // 无 token 的源：hasToken=false
        po.token = String::new();
        assert!(!po_to_vo(&po).has_token);
    }

    /// 清单 CRUD：新增 → 列表 → 更新 → 删除；编码大小写不敏感
    #[tokio::test]
    async fn mapper_crud_roundtrip() {
        let (_db, mapper) = test_mapper().await;
        let id = mapper
            .insert(&sample_po("Prod", OBS_SOURCE_KIND_METRIC, "http://p:9090", ""))
            .await
            .unwrap();
        assert!(id > 0);

        // 按 code 取源：大小写不敏感 + 去空格
        let found = mapper
            .select_by_code(OBS_SOURCE_KIND_METRIC, "  prod  ")
            .await
            .unwrap()
            .expect("应能按编码取到源");
        assert_eq!(found.id, id);
        // 类型不符时取不到
        assert!(mapper
            .select_by_code(OBS_SOURCE_KIND_TRACE, "prod")
            .await
            .unwrap()
            .is_none());

        assert_eq!(mapper.select_all(None).await.unwrap().len(), 1);
        assert_eq!(mapper.select_all(Some("metric")).await.unwrap().len(), 1);
        assert_eq!(mapper.select_all(Some("trace")).await.unwrap().len(), 0);
        assert_eq!(mapper.count_by_kind("metric").await.unwrap(), 1);

        // 更新
        let mut po = found.clone();
        po.name = "改名后".to_string();
        po.base_url = "http://p2:9090".to_string();
        mapper.update(&po).await.unwrap();
        let after = mapper.get_by_id(id).await.unwrap().unwrap();
        assert_eq!(after.name, "改名后");
        assert_eq!(after.base_url, "http://p2:9090");
        // 保留大小写原样落库
        assert_eq!(after.code, "Prod");

        // 删除
        assert_eq!(mapper.delete(id).await.unwrap(), 1);
        assert!(mapper.get_by_id(id).await.unwrap().is_none());
        assert_eq!(mapper.delete(id).await.unwrap(), 0);
    }

    /// 编码唯一：同类型重复拒绝（应用层校验 + 数据库唯一索引兜底），跨类型允许同名
    #[tokio::test]
    async fn code_unique_per_kind() {
        let (_db, mapper) = test_mapper().await;
        mapper
            .insert(&sample_po("prod", OBS_SOURCE_KIND_METRIC, "http://p:9090", ""))
            .await
            .unwrap();

        // 应用层校验：大小写/空格不同也算重复
        assert!(mapper
            .code_exists(OBS_SOURCE_KIND_METRIC, " PROD ", None)
            .await
            .unwrap());
        assert!(!mapper
            .code_exists(OBS_SOURCE_KIND_METRIC, "prod", Some(1))
            .await
            .unwrap(), "排除自身后不算重复");
        assert!(!mapper
            .code_exists(OBS_SOURCE_KIND_TRACE, "prod", None)
            .await
            .unwrap(), "跨类型不算重复");

        // 数据库唯一索引兜底并发写入
        assert!(mapper
            .insert(&sample_po("PROD", OBS_SOURCE_KIND_METRIC, "http://q:9090", ""))
            .await
            .is_err());
        // 跨类型同名可插入
        mapper
            .insert(&sample_po("prod", OBS_SOURCE_KIND_TRACE, "http://j:16686", ""))
            .await
            .unwrap();
        assert_eq!(mapper.count_by_kind(OBS_SOURCE_KIND_TRACE).await.unwrap(), 1);
    }

    /// 按 code 取源（工具/看板入口）：精确编码 / 默认源兜底 / 未配置与空地址报错
    #[tokio::test]
    async fn resolve_obs_source_by_code_and_default() {
        let (_db, mapper) = test_mapper().await;

        // 无任何源 → 明确提示未配置
        let err = super::super::server_commands::resolve_obs_source(
            &*mapper,
            OBS_SOURCE_KIND_METRIC,
            "",
        )
        .await
        .unwrap_err();
        assert!(err.contains("未配置指标源"), "{err}");

        // 只有非 default 编码时，空 code 取最早创建的一条
        let first = mapper
            .insert(&sample_po("dev", OBS_SOURCE_KIND_METRIC, "http://dev:9090", ""))
            .await
            .unwrap();
        let po = super::super::server_commands::resolve_obs_source(
            &*mapper,
            OBS_SOURCE_KIND_METRIC,
            "",
        )
        .await
        .unwrap();
        assert_eq!(po.id, first);

        // 默认编码存在时优先取 default
        let default_id = mapper
            .insert(&sample_po(
                "default",
                OBS_SOURCE_KIND_METRIC,
                "http://def:9090",
                "",
            ))
            .await
            .unwrap();
        let po = super::super::server_commands::resolve_obs_source(
            &*mapper,
            OBS_SOURCE_KIND_METRIC,
            "",
        )
        .await
        .unwrap();
        assert_eq!(po.id, default_id);

        // 精确编码（大小写不敏感）
        let po = super::super::server_commands::resolve_obs_source(
            &*mapper,
            OBS_SOURCE_KIND_METRIC,
            "DEV",
        )
        .await
        .unwrap();
        assert_eq!(po.code, "dev");

        // 编码不存在 → 报错；类型不符 → 报错
        let err = super::super::server_commands::resolve_obs_source(
            &*mapper,
            OBS_SOURCE_KIND_METRIC,
            "nope",
        )
        .await
        .unwrap_err();
        assert!(err.contains("未找到编码为 nope"), "{err}");
        assert!(super::super::server_commands::resolve_obs_source(
            &*mapper,
            OBS_SOURCE_KIND_TRACE,
            "dev"
        )
        .await
        .is_err());

        // 地址为空的源不可查询
        mapper
            .insert(&sample_po("empty", OBS_SOURCE_KIND_METRIC, "", ""))
            .await
            .unwrap();
        let err = super::super::server_commands::resolve_obs_source(
            &*mapper,
            OBS_SOURCE_KIND_METRIC,
            "empty",
        )
        .await
        .unwrap_err();
        assert!(err.contains("未填写地址"), "{err}");
    }

    /// 标签缓存键按源编码区分（默认源沿用历史键，多源不互相覆盖）
    #[test]
    fn tag_cache_key_is_per_source() {
        use crate::commands::ops::METRIC_TAG_CACHE_KEY;

        assert_eq!(metric_tag_cache_key(""), METRIC_TAG_CACHE_KEY);
        assert_eq!(metric_tag_cache_key("default"), METRIC_TAG_CACHE_KEY);
        assert_eq!(
            metric_tag_cache_key(" Prod "),
            format!("{METRIC_TAG_CACHE_KEY}:prod")
        );
        assert_ne!(metric_tag_cache_key("prod"), metric_tag_cache_key("test"));
    }

    // ─── task-92：设置页保存路径的 `${name}` 占位符写前校验（与工具路径同一套判定） ─────

    /// task-92 ①：未登记的占位符 ⇒ 报错**点名占位符**且**不落库**
    #[tokio::test]
    async fn save_source_core_rejects_unregistered_placeholder_without_persisting() {
        let (db, mapper) = test_mapper().await;
        let secrets = test_secret_mapper(&db);
        let dir = temp_dir("ph-reject");
        let err = save_obs_source_core(
            &*mapper,
            &dir,
            &secrets,
            save_req("ph-bad", Some("${nope_missing}")),
        )
        .await
        .unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("密钥占位符 ${nope_missing} 未在密钥管理中登记"),
            "{msg}"
        );
        assert!(
            mapper
                .select_by_code(OBS_SOURCE_KIND_METRIC, "ph-bad")
                .await
                .unwrap()
                .is_none(),
            "占位符校验失败绝不落库"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// task-92 ②③：已登记的占位符 ⇒ 保存成功且**库里存的是占位符本身**（非明文、非解析值）；
    /// 明文 token 老路径不回归
    #[tokio::test]
    async fn save_source_core_stores_placeholder_itself_and_keeps_plaintext_path() {
        const PLAIN: &str = "sk-PLAIN-1234567890";
        let (db, mapper) = test_mapper().await;
        let secrets = test_secret_mapper(&db);
        secrets
            .insert(&secret_po("known_one", PLAIN))
            .await
            .unwrap();
        let dir = temp_dir("ph-store");

        // ② 已登记占位符
        let vo = save_obs_source_core(
            &*mapper,
            &dir,
            &secrets,
            save_req("ph-ok", Some("${known_one}")),
        )
        .await
        .expect("已登记占位符应保存成功");
        assert_eq!(vo.code, "ph-ok");
        let po = mapper
            .select_by_code(OBS_SOURCE_KIND_METRIC, "ph-ok")
            .await
            .unwrap()
            .expect("应落库");
        let stored = crate::config::credential_crypto::decrypt(&dir, &po.token).expect("解密");
        assert_eq!(stored, "${known_one}", "落库必须是占位符本身");
        assert!(!stored.contains(PLAIN), "绝不落库明文");
        assert!(!vo.has_token == false, "回读 VO 只报「有没有 token」，不含值");

        // ③ 明文 token 仍可保存
        save_obs_source_core(&*mapper, &dir, &secrets, save_req("plain-src", Some(PLAIN)))
            .await
            .expect("明文 token 不得回归");
        let plain_po = mapper
            .select_by_code(OBS_SOURCE_KIND_METRIC, "plain-src")
            .await
            .unwrap()
            .expect("应落库");
        assert_eq!(
            crate::config::credential_crypto::decrypt(&dir, &plain_po.token).unwrap(),
            PLAIN
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// task-92 ④：**update 传空 token = 保持原值** —— 不得触发校验、不得清空
    /// （用「把密钥删掉」构造：若空 token 仍走校验，这里必然报「未登记」）
    #[tokio::test]
    async fn update_with_empty_token_keeps_original_and_skips_validation() {
        const PLAIN: &str = "sk-PLAIN-1234567890";
        let (db, mapper) = test_mapper().await;
        let secrets = test_secret_mapper(&db);
        secrets
            .insert(&secret_po("known_one", PLAIN))
            .await
            .unwrap();
        let dir = temp_dir("ph-update");
        let id = mapper
            .insert(&sample_po(
                "ph-keep",
                OBS_SOURCE_KIND_METRIC,
                "http://127.0.0.1:9090",
                &crate::config::credential_crypto::encrypt(&dir, "${known_one}").unwrap(),
            ))
            .await
            .unwrap();
        let before = mapper
            .select_by_code(OBS_SOURCE_KIND_METRIC, "ph-keep")
            .await
            .unwrap()
            .unwrap()
            .token
            .clone();
        // 删掉被引用的密钥：此后任何"校验存值"的行为都会报未登记
        secrets.delete_by_name("known_one").await.unwrap();

        for empty in [None, Some(""), Some("   ")] {
            let mut req = save_req("ph-keep", empty);
            req.id = Some(id);
            let vo = save_obs_source_core(&*mapper, &dir, &secrets, req)
                .await
                .expect("空 token 必须保持原值且不触发占位符校验");
            assert_eq!(vo.code, "ph-keep");
            let after = mapper
                .select_by_code(OBS_SOURCE_KIND_METRIC, "ph-keep")
                .await
                .unwrap()
                .unwrap()
                .token;
            assert_eq!(after, before, "空 token 不得清空原 token");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// task-92 ③（收紧）：畸形 `${` 形态（`${}` / `${a b}` / 未闭合 / 明文混写）在写前显式拒绝，
    /// 不再按字面量落库（否则查询时会把字面量当密钥发出去）；错误不回显 token 值
    #[tokio::test]
    async fn save_source_core_rejects_malformed_placeholder_forms() {
        let (db, mapper) = test_mapper().await;
        let secrets = test_secret_mapper(&db);
        let dir = temp_dir("ph-malformed");
        for (idx, bad) in ["${}", "${a b}", "${unclosed", "sk-x${}"].iter().enumerate() {
            let code = format!("bad-{idx}");
            let err = save_obs_source_core(&*mapper, &dir, &secrets, save_req(&code, Some(bad)))
                .await
                .unwrap_err();
            let msg = err.to_string();
            assert!(msg.contains("形态非法"), "{bad} ⇒ {msg}");
            assert!(!msg.contains(*bad), "错误不得回显 token：{bad} ⇒ {msg}");
            assert!(
                mapper
                    .select_by_code(OBS_SOURCE_KIND_METRIC, &code)
                    .await
                    .unwrap()
                    .is_none(),
                "{bad} 不得落库"
            );
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
