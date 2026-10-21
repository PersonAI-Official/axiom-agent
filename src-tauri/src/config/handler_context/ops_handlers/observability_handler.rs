//! 可观测 handler（运维模式 · 高级可观测工具分类的数据依赖）
//!
//! 实现 crab-chatagent `handler::ops::OpsObservabilityHandler`：
//! - `list_sources`     指标源 / 链路源清单（**不含 token**，供 listMetricSources / listTraceSources）
//! - `query_metrics`    PromQL 指标查询（按 `source_code` 指定源，复用 `ops_metric_query` 同一套 Provider）
//! - `query_traces`     链路查询（按 `source_code` 指定源；标准 Jaeger HTTP API：TraceID 精确查询 / 条件 + 时间范围过滤）。
//!   既无 `service` 也无 `traceId` 时**不是死胡同**：拒绝的同时尽力查该源 `{base}/api/services`
//!   并把**真实可用服务清单**写进错误（查不到则给出明确失败原因，两者必给其一）
//! - `list_metric_tags` 指定指标源标签深钻（缓存按源编码分开存且带 30 分钟 TTL，命中新鲜缓存直接返回，
//!   过期/缺失时触发一次刷新；原生 Prometheus 走标准 labels 接口，业务封装（custom）源从一次真实查询
//!   响应的序列标签聚合，两条路径共用同一缓存）
//!
//! 数据源为「系统配置 → 运维配置」中保存的可观测源清单（多源，按编码指定）；全部只读，
//! 未配置/编码不存在/查询失败时返回 `Err`，由工具层转为 failure 供智能体解释原因。
//! **不做默认源静默回退**：编码为空一律拒绝（工具层已做可用编码校验）。
//! 同步签名经 [`super::block_on_async`] 桥接异步 HTTP 查询。

use std::sync::Arc;

use crab_chatagent::handler::ops::{OpsObsSourceSaveDto, OpsObsSourceVo};
use crab_chatagent::handler::{OpsObservabilityHandler, OpsTraceQueryReq};
use serde_json::Value;

use super::block_on_async;
use super::shared::OpsSharedDeps;
use crate::commands::ops::{
    query_metric_series, query_traces_json, read_metric_tags_cache, read_obs_source_runtime,
    refresh_metric_tags, resolve_obs_source, save_obs_source_core, OpsTraceSearchParams,
    SaveObsSourceRequest, OBS_SOURCE_KIND_METRIC, OBS_SOURCE_KIND_TRACE,
};

/// queryMetrics 缺省返回序列数上限（智能体上下文友好）
const DEFAULT_SERIES_LIMIT: usize = 20;
/// queryMetrics 序列数上限（工具层契约：实现方按 100 截断）
const MAX_SERIES_LIMIT: usize = 100;

/// 链路查询缺服务名 / TraceID 时的提示头部（Jaeger `/api/traces` 必须带 `service`）
const TRACE_SCOPE_HEAD: &str = "标准 Jaeger 查询需要服务名（service）或 traceId";
/// 缺服务名提示的收尾指引（清单拿到了、拿不到都带这句，给下一步动作）
const TRACE_SCOPE_TAIL: &str =
    "（可先用 listTraceSources 确认源编码，或在 设置 → 运维配置 → 采集 里测试该链路源）";
/// 可用服务清单最多列出多少个：超出写「等 N 个」，避免巨量服务名把错误消息撑爆
const MAX_LISTED_SERVICES: usize = 50;
/// 错误消息里响应片段最大字符数（超出加「…（已截断）」）
const EXCERPT_MAX_CHARS: usize = 200;

// ─── 链路查询缺 service 的可执行错误（尽力列出该源真实可用服务）───────

/// 响应片段：≤200 字符，超出加截断标记（避免巨量响应撑爆错误消息）
fn excerpt_of(body: &str) -> String {
    if body.chars().count() > EXCERPT_MAX_CHARS {
        format!(
            "{}…（已截断）",
            body.chars().take(EXCERPT_MAX_CHARS).collect::<String>()
        )
    } else {
        body.to_string()
    }
}

/// 错误串脱敏：网关/实例可能把 token 回显在响应里 → 复用看板那套
/// [`crate::commands::widget::redact_secrets_in_text`]（同 crate，口径一致），
/// 把本次实际使用的 token 真值替换回 `${token}`。**不自己写简化版**，token 绝不明文入错误串。
fn redact_token(msg: &str, token: &str) -> String {
    if token.is_empty() {
        return msg.to_string();
    }
    let mut secrets = std::collections::HashMap::new();
    secrets.insert("token".to_string(), token.to_string());
    crate::commands::widget::redact_secrets_in_text(msg, &secrets)
}

/// 链路查询是否既没给 `service` 也没给 `traceId`（两端都好用 = 无从下手，需拒绝）
/// —— 只要给了其中一个（哪怕只给 `operation` / 时间范围）就**不走**富化分支，行为完全不变
fn lacks_trace_scope(req: &OpsTraceQueryReq) -> bool {
    fn blank(v: Option<&String>) -> bool {
        v.map(|s| s.trim().is_empty()).unwrap_or(true)
    }
    blank(req.service.as_ref()) && blank(req.trace_id.as_ref())
}

/// 服务清单摘要：去空 / 去重 / 排序，最多列 [`MAX_LISTED_SERVICES`] 个，超出写「等 N 个」
fn format_service_list(services: &[String]) -> String {
    let mut list: Vec<String> = services
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    list.sort();
    list.dedup();
    if list.len() > MAX_LISTED_SERVICES {
        format!(
            "{} 等 {} 个",
            list[..MAX_LISTED_SERVICES].join("、"),
            list.len()
        )
    } else {
        list.join("、")
    }
}

/// 解析 `{base}/api/services` 响应（Jaeger 标准形状 `{"data":["svc",…]}`）：
/// JSON 非法 / 缺 `data` 数组 / 元素非字符串 → 都作为「清单获取失败」的明确原因返回
fn parse_service_list(body: &str) -> Result<Vec<String>, String> {
    let v: serde_json::Value = serde_json::from_str(body)
        .map_err(|e| format!("服务清单不是合法 JSON: {e}；响应片段: {}", excerpt_of(body)))?;
    let arr = v
        .get("data")
        .and_then(|d| d.as_array())
        .ok_or_else(|| {
            format!(
                "服务清单响应缺少 data 数组；响应片段: {}",
                excerpt_of(body)
            )
        })?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        match item.as_str() {
            Some(name) => out.push(name.to_string()),
            None => {
                return Err(format!(
                    "服务清单 data 数组里有非字符串元素；响应片段: {}",
                    excerpt_of(body)
                ))
            }
        }
    }
    Ok(out)
}

/// 组合错误消息：**必定**给出可用服务集合或明确的失败原因（两者都不给是不允许的）
fn compose_trace_scope_error(listed: Result<Vec<String>, String>) -> String {
    let head = TRACE_SCOPE_HEAD;
    let tail = TRACE_SCOPE_TAIL;
    match listed {
        Ok(services) if services.is_empty() => {
            format!("{head}；当前源可用服务：无（该源尚未上报任何服务）{tail}")
        }
        Ok(services) => format!(
            "{head}；当前源可用服务：{}{tail}",
            format_service_list(&services)
        ),
        Err(reason) => format!("{head}；可用服务获取失败：{reason}{tail}"),
    }
}

/// 取 `{base}/api/services` 的原始响应（本文件内的小工具，**复用链路查询同一套出网层**
/// [`crate::config::http_egress::fetch_json_request`]）：token 非空先 Bearer、401/403 再换
/// Token scheme 重试——与 `server_commands.rs` 内私有的 `trace_fetch_with` 口径一致（那里
/// 不可从本文件调用，故在同一出网层上补一份，不改他人文件）。
///
/// `allow_intranet` **读源上的配置**（`ObsSourcePo::allow_intranet`，与指标源 Provider 同一口径）：
/// 源关闭「允许访问内网地址」时，服务清单探测在出网层就被 SSRF 门禁拦下（连连接都不建立），
/// 与链路查询自身的内网开关口径一致——同一个开关不应在真实路径上出现两个答案。
async fn fetch_service_list(
    url: &str,
    token: &str,
    allowlist: &[String],
    allow_intranet: bool,
) -> Result<String, String> {
    use crate::config::http_egress::{fetch_json_request, HTTP_MAX_QUERY_RESPONSE_BYTES};
    async fn one(
        scheme: Option<(&str, &str)>,
        url: &str,
        allowlist: &[String],
        allow_intranet: bool,
    ) -> Result<(u16, String), String> {
        fetch_json_request(
            url,
            &[],
            None,
            allowlist,
            allow_intranet,
            scheme,
            Some(HTTP_MAX_QUERY_RESPONSE_BYTES),
        )
        .await
        .map_err(|e| e.to_string())
    }
    let (status, body) = if token.is_empty() {
        one(None, url, allowlist, allow_intranet).await?
    } else {
        let (first, body) = one(Some(("Bearer", token)), url, allowlist, allow_intranet).await?;
        if first == 401 || first == 403 {
            one(Some(("Token", token)), url, allowlist, allow_intranet).await?
        } else {
            (first, body)
        }
    };
    if status != 200 {
        return Err(format!(
            "服务清单接口返回 HTTP {status}，响应片段: {}",
            excerpt_of(&body)
        ));
    }
    Ok(body)
}

// ─── 可观测 handler ──────────────────────────────────────────

pub struct TauriOpsObservabilityHandler {
    deps: Arc<OpsSharedDeps>,
}

impl TauriOpsObservabilityHandler {
    pub fn new(deps: Arc<OpsSharedDeps>) -> Self {
        Self { deps }
    }

    /// 缺 `service` 且缺 `traceId` 时的可执行错误：**尽力**查出该源真实可用服务清单写进错误，
    /// 查不到就给出明确失败原因（`compose_trace_scope_error` 保证两者必给其一）。
    ///
    /// 约束：只读 best-effort（任何失败只降级为「可用服务获取失败: 原因」，不改变"拒绝"这个结论）；
    /// 服务名做上限；token 只进请求头，且响应里回显的 token 真值经 [`redact_token`] 脱敏。
    fn missing_trace_scope_error(&self, source_code: &str) -> String {
        let mapper = self.deps.obs_source_mapper.clone();
        let data_dir = self.deps.data_dir.clone();
        let secret_mapper = self.deps.secret_key_mapper.clone();
        let code = source_code.to_string();
        let listed = block_on_async(async move {
            let rt = read_obs_source_runtime(
                &*mapper,
                &data_dir,
                &secret_mapper,
                OBS_SOURCE_KIND_TRACE,
                &code,
            )
            .await?;
            let base = rt.po.base_url.trim().trim_end_matches('/').to_string();
            let url = format!("{base}/api/services");
            let body = fetch_service_list(&url, &rt.token, &rt.allowlist, rt.po.allow_intranet)
                .await
                .map_err(|e| redact_token(&e, &rt.token))?;
            parse_service_list(&body).map_err(|e| redact_token(&e, &rt.token))
        });
        compose_trace_scope_error(listed)
    }
}

/// 归一源类型：metric / trace（兼容历史 metrics / tracing）
fn normalize_source_kind(kind: &str) -> Result<&'static str, String> {
    match kind.trim().to_ascii_lowercase().as_str() {
        OBS_SOURCE_KIND_METRIC | "metrics" => Ok(OBS_SOURCE_KIND_METRIC),
        OBS_SOURCE_KIND_TRACE | "tracing" => Ok(OBS_SOURCE_KIND_TRACE),
        other => Err(format!(
            "不支持的源类型：{other}（仅支持 metric / trace）"
        )),
    }
}

/// handler 侧兜底：编码为空一律拒绝，**不静默回退默认源**（工具层已校验并提示可用编码）
fn require_source_code(raw: &str, label: &str, list_tool: &str) -> Result<String, String> {
    let code = raw.trim();
    if code.is_empty() {
        return Err(format!(
            "未指定{label}编码（sourceCode 必填，不回退默认源）：请先调用 {list_tool} 获取可用编码"
        ));
    }
    Ok(code.to_string())
}

/// 源记录 → 清单简要 VO（**不含 token/凭据**：仅编码 / 类型 / 名称 / 标签 / API 形态 / 地址 / 备注）
fn po_to_brief(po: &crab_storage::ObsSourcePo) -> OpsObsSourceVo {
    OpsObsSourceVo {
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
        remark: po.remark.clone(),
    }
}

impl OpsObservabilityHandler for TauriOpsObservabilityHandler {
    fn list_sources(&self, kind: &str) -> Result<Vec<OpsObsSourceVo>, String> {
        let mapper = self.deps.obs_source_mapper.clone();
        let kind = normalize_source_kind(kind)?;
        let rows = block_on_async(async move {
            mapper
                .select_all(Some(kind))
                .await
                .map_err(|e| e.to_string())
        })?;
        Ok(rows.iter().map(po_to_brief).collect())
    }

    fn query_metrics(
        &self,
        source_code: &str,
        promql: &str,
        range_minutes: Option<u64>,
        step_secs: Option<u64>,
        limit: Option<usize>,
    ) -> Result<Value, String> {
        let source_code = require_source_code(source_code, "指标源", "listMetricSources")?;
        let mapper = self.deps.obs_source_mapper.clone();
        let data_dir = self.deps.data_dir.clone();
        let secret_mapper = self.deps.secret_key_mapper.clone();
        let promql = promql.trim().to_string();
        // 工具层默认值 20、上限 100（控制台直连查询仍走 ops_metric_query 的「不限制」语义）
        let limit = Some(limit.unwrap_or(DEFAULT_SERIES_LIMIT).clamp(1, MAX_SERIES_LIMIT));
        // 按 sourceCode 精确取源查询（编码不存在时由底层报错，不回退默认源）
        let series = block_on_async(async move {
            query_metric_series(
                &*mapper,
                &data_dir,
                &secret_mapper,
                &source_code,
                &promql,
                range_minutes,
                step_secs,
                limit,
            )
            .await
        })?;
        serde_json::to_value(&series).map_err(|e| format!("指标结果序列化失败: {e}"))
    }

    fn query_traces(
        &self,
        source_code: &str,
        req: &OpsTraceQueryReq,
    ) -> Result<Value, String> {
        let source_code = require_source_code(source_code, "链路源", "listTraceSources")?;
        // 既无 service 也无 traceId：Jaeger `/api/traces` 确实无从下手，拒绝是对的——但不能是死胡同。
        // 先尽力查该源真实服务清单写进错误，让调用方能自己挑一个服务名继续查（见该方法文档）。
        if lacks_trace_scope(req) {
            return Err(self.missing_trace_scope_error(&source_code));
        }
        let mapper = self.deps.obs_source_mapper.clone();
        let data_dir = self.deps.data_dir.clone();
        let secret_mapper = self.deps.secret_key_mapper.clone();
        let params = OpsTraceSearchParams {
            service: req.service.clone(),
            operation: req.operation.clone(),
            state: req.state.clone(),
            min_duration_ms: req.min_duration_ms,
            limit: req.limit,
            lookback_minutes: req.lookback_minutes,
            trace_id: req.trace_id.clone(),
            start_ms: req.start_ms,
            end_ms: req.end_ms,
        };
        // 按 sourceCode 精确取源查询（编码不存在时由底层报错，不回退默认源）
        block_on_async(async move {
            query_traces_json(&*mapper, &data_dir, &secret_mapper, &source_code, &params).await
        })
    }

    fn list_metric_tags(&self, source_code: &str) -> Result<Value, String> {
        let source_code = require_source_code(source_code, "指标源", "listMetricSources")?;
        let obs_mapper = self.deps.obs_source_mapper.clone();
        let cache_mapper = self.deps.system_config_mapper.clone();
        let data_dir = self.deps.data_dir.clone();
        let secret_mapper = self.deps.secret_key_mapper.clone();
        // 缓存带 TTL（METRIC_TAG_CACHE_TTL_SECS，30 分钟）且按源编码分开存：read_metric_tags_cache
        // 对过期/缺失缓存返回 None → 此处按同一编码主动刷新，智能体不会长期读到陈旧标签
        let vo = block_on_async(async move {
            match read_metric_tags_cache(&*cache_mapper, &source_code).await {
                Some(cached) => Ok(cached),
                None => {
                    refresh_metric_tags(&*obs_mapper, &*cache_mapper, &data_dir, &secret_mapper, &source_code)
                        .await
                }
            }
        })?;
        serde_json::to_value(&vo).map_err(|e| format!("标签结果序列化失败: {e}"))
    }

    /// 新建 / 更新可观测源：**委托设置页同一条保存核心**（`save_obs_source_core`，
    /// `src-tauri/src/commands/ops/obs_source_commands.rs`），不新写第二套落库逻辑。
    ///
    /// - 修改（`update = true`）：按 `code` 复用 `resolve_obs_source` 取既有 PO
    ///   （不存在 → 报错并列出该 kind 可用编码）；**只覆盖已提供（`Some`）的字段**，
    ///   未提供字段保持原值——`OpsObsSourceVo` 不含 `series_path` / `tag_queries` /
    ///   `auth_scheme` / `allowlist` / `allow_intranet` / `id`，工具层无法自行读出这些
    ///   现值，故合并必须在此处（后端唯一能拿到完整 PO 的地方）完成。
    /// - 新建：`code` 重复由保存核心拒绝（`编码已存在：…`，不覆盖）。
    /// - `token` 缺省/空串 → `apply_token` 语义「保持原 token」；返回值不含 token。
    fn save_source(&self, kind: &str, req: OpsObsSourceSaveDto) -> Result<OpsObsSourceVo, String> {
        let kind = normalize_source_kind(kind)?;
        let code = req.code.trim().to_string();
        if code.is_empty() {
            return Err("源编码（code）必填，不能为空".to_string());
        }
        let update = req.update;
        let mapper = self.deps.obs_source_mapper.clone();
        let data_dir = self.deps.data_dir.clone();
        // 占位符校验**不在这一层**：统一由共用的 `save_obs_source_core` 在落库前判定
        // （设置页命令与本工具路径同一套规则、同一文案），避免两处判定漂移。
        let secret_mapper = self.deps.secret_key_mapper.clone();
        let vo = block_on_async(async move {
            // 修改：先按 code 精确取既有 PO（复用查询侧同一解析；不存在即给出可用编码清单）
            let existing = if update {
                Some(resolve_obs_source(&*mapper, kind, &code).await?)
            } else {
                None
            };
            let ex = existing.as_ref();
            let save_req = SaveObsSourceRequest {
                id: ex.map(|po| po.id),
                code,
                kind: kind.to_string(),
                // 只覆盖已提供字段：未提供的沿用既有值（新建时既有值为空）
                name: req
                    .name
                    .clone()
                    .or_else(|| ex.map(|po| po.name.clone()))
                    .unwrap_or_default(),
                tags: req
                    .tags
                    .clone()
                    .or_else(|| {
                        ex.map(|po| {
                            po.tags
                                .split(',')
                                .map(|t| t.trim().to_string())
                                .filter(|t| !t.is_empty())
                                .collect::<Vec<String>>()
                        })
                    })
                    .unwrap_or_default(),
                api_type: req
                    .api_type
                    .clone()
                    .or_else(|| ex.map(|po| po.api_type.clone())),
                base_url: req
                    .base_url
                    .clone()
                    .or_else(|| ex.map(|po| po.base_url.clone()))
                    .unwrap_or_default(),
                series_path: req
                    .series_path
                    .clone()
                    .or_else(|| ex.map(|po| po.series_path.clone())),
                tag_queries: req
                    .tag_queries
                    .clone()
                    .or_else(|| ex.map(|po| po.tag_queries.clone())),
                auth_scheme: req
                    .auth_scheme
                    .clone()
                    .or_else(|| ex.map(|po| po.auth_scheme.clone())),
                // token：None/空串 → 保存核心保持原值（绝不用空串清空）
                token: req.token.clone(),
                allowlist: req
                    .allowlist
                    .clone()
                    .or_else(|| ex.map(|po| po.allowlist.clone())),
                allow_intranet: req
                    .allow_intranet
                    .or_else(|| ex.map(|po| po.allow_intranet)),
                remark: req
                    .remark
                    .clone()
                    .or_else(|| ex.map(|po| po.remark.clone())),
            };
            save_obs_source_core(&*mapper, &data_dir, &secret_mapper, save_req)
                .await
                .map_err(|e| match e {
                    // 校验/业务类错误只取正文：工具面向模型的文案不带 "参数校验失败: " 前缀
                    crate::error::AppError::Validation(msg)
                    | crate::error::AppError::Business(msg) => msg,
                    other => other.to_string(),
                })
        })?;
        Ok(OpsObsSourceVo {
            code: vo.code,
            kind: vo.kind,
            name: vo.name,
            tags: vo.tags,
            api_type: vo.api_type,
            base_url: vo.base_url,
            remark: vo.remark,
        })
    }
}

// ─── 测试（task-53：缺 service 时的可执行错误）────────────────────────

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crab_storage::{
        DbPool, EventRecordMapperImpl, ObsSourceMapperImpl, OpsAlertMapperImpl,
        OpsAuditLogMapperImpl, OpsServerMapperImpl, OpsServerMetricMapperImpl, SystemConfigMapperImpl,
    };

    use super::super::shared::OpsExecutorRegistry;
    use super::*;
    use crate::config::ssh_connection_pool::SshConnectionPool;

    /// 只建本用例需要的表（可观测源）；其余 mapper 构造不需要建表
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
    "#;

    /// 密钥管理表（与 `migrations/V1_1_2_20260416__init.sql` 一致）：占位符解析的真实来源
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

    /// 单次响应桩（`127.0.0.1:0`）：服务一个请求后退出，join 返回收到的**原始请求文本**
    struct StubHttp {
        port: u16,
        handle: std::thread::JoinHandle<String>,
    }

    impl StubHttp {
        fn start(response: String) -> Self {
            use std::io::{Read, Write};
            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("绑定本地端口");
            let port = listener.local_addr().expect("读取端口").port();
            let handle = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().expect("应收到连接");
                let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(3)));
                let mut buf = Vec::new();
                let mut chunk = [0u8; 2048];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
                String::from_utf8_lossy(&buf).to_string()
            });
            Self { port, handle }
        }

        fn base_url(&self) -> String {
            format!("http://127.0.0.1:{}", self.port)
        }

        fn request(self) -> String {
            self.handle.join().expect("桩线程正常退出")
        }
    }

    fn http_response(status_line: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    fn temp_data_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "axiom-obs-handler-{tag}-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("建临时目录");
        dir
    }

    /// 构造 handler + 一条 `code='local-jaeger'` 链路源（token 以密文落库，与保存路径一致）
    async fn handler_with_trace_source(
        data_dir: &std::path::Path,
        base_url: &str,
        token_plain: &str,
    ) -> TauriOpsObservabilityHandler {
        handler_with_trace_source_flags(data_dir, base_url, token_plain, true).await
    }

    /// 同上，但可指定源上的 `allow_intranet`（用于「关闭内网开关」的服务清单探测用例）
    async fn handler_with_trace_source_flags(
        data_dir: &std::path::Path,
        base_url: &str,
        token_plain: &str,
        allow_intranet: bool,
    ) -> TauriOpsObservabilityHandler {
        let db = Arc::new(DbPool::open_in_memory().expect("内存库"));
        db.query(|conn| {
            conn.execute_batch(&format!("{OBS_SOURCE_DDL}\n{SECRET_KEY_DDL}"))?;
            Ok(())
        })
        .await
        .expect("建表");
        let obs_source_mapper: Arc<dyn crab_storage::ObsSourceMapper> =
            Arc::new(ObsSourceMapperImpl::new(db.clone()));
        let token = if token_plain.is_empty() {
            String::new()
        } else {
            crate::config::credential_crypto::encrypt(data_dir, token_plain).expect("加密 token")
        };
        obs_source_mapper
            .insert(&crab_storage::ObsSourcePo {
                id: 0,
                code: "local-jaeger".to_string(),
                kind: OBS_SOURCE_KIND_TRACE.to_string(),
                name: "本地链路源".to_string(),
                tags: String::new(),
                api_type: "jaeger".to_string(),
                base_url: base_url.to_string(),
                series_path: String::new(),
                tag_queries: String::new(),
                auth_scheme: "bearer".to_string(),
                token,
                allowlist: "127.0.0.1".to_string(),
                allow_intranet,
                remark: String::new(),
                create_time: None,
                update_time: None,
            })
            .await
            .expect("写入链路源");
        let ops_server_mapper: Arc<dyn crab_storage::OpsServerMapper> =
            Arc::new(OpsServerMapperImpl::new(db.clone()));
        let deps = Arc::new(OpsSharedDeps::new(
            Arc::new(SshConnectionPool::new(
                ops_server_mapper.clone(),
                data_dir.join("known_hosts"),
                data_dir.to_path_buf(),
            )),
            ops_server_mapper,
            Arc::new(OpsServerMetricMapperImpl::new(db.clone())),
            Arc::new(OpsAlertMapperImpl::new(db.clone())),
            Arc::new(OpsAuditLogMapperImpl::new(db.clone())),
            Arc::new(SystemConfigMapperImpl::new(db.clone())),
            obs_source_mapper,
            Arc::new(crab_storage::SecretKeyMapperImpl::new(db.clone())),
            Arc::new(OpsExecutorRegistry::new()),
            data_dir.to_path_buf(),
            data_dir.to_path_buf(),
            Arc::new(EventRecordMapperImpl::new(db.clone())),
        ));
        TauriOpsObservabilityHandler::new(deps)
    }

    /// 门禁只在「既无 service 又无 traceId」时生效（③④ 的行为边界）
    #[test]
    fn trace_scope_gate_only_fires_when_both_are_missing() {
        let mk = |service: Option<&str>, trace_id: Option<&str>| OpsTraceQueryReq {
            service: service.map(|s| s.to_string()),
            trace_id: trace_id.map(|s| s.to_string()),
            ..Default::default()
        };
        assert!(lacks_trace_scope(&mk(None, None)));
        assert!(lacks_trace_scope(&mk(Some("   "), Some(""))), "全空白按缺省处理");
        assert!(!lacks_trace_scope(&mk(Some("axiom-e2e-demo"), None)), "③ 有 service");
        assert!(!lacks_trace_scope(&mk(None, Some("abc123"))), "④ 只有 traceId");
        assert!(!lacks_trace_scope(&mk(Some("svc"), Some("abc"))));
    }

    /// 清单摘要：去空 / 去重 / 排序；超上限写「等 N 个」，且只列 50 个
    #[test]
    fn service_list_summary_caps_at_fifty_and_dedups() {
        assert_eq!(
            format_service_list(&["b".into(), "a".into(), "a".into(), " ".into()]),
            "a、b"
        );
        let many: Vec<String> = (1..=55).map(|i| format!("svc-{i:02}")).collect();
        let out = format_service_list(&many);
        assert!(out.starts_with("svc-01、svc-02"), "{out}");
        assert!(out.ends_with("等 55 个"), "{out}");
        assert_eq!(out.matches("svc-").count(), MAX_LISTED_SERVICES, "只列 50 个");
    }

    /// 真例形状可解析（e2e-jaeger :16686 `/api/services` 实际返回）；坏形状 → 明确原因
    #[test]
    fn parse_service_list_accepts_real_jaeger_shape_and_rejects_bad_shapes() {
        let real = r#"{"data":["jaeger-all-in-one","axiom-e2e-demo"],"total":2,"limit":0,"offset":0,"errors":null}"#;
        assert_eq!(
            parse_service_list(real).unwrap(),
            vec!["jaeger-all-in-one".to_string(), "axiom-e2e-demo".to_string()]
        );
        let err = parse_service_list("not json").unwrap_err();
        assert!(err.contains("不是合法 JSON"), "{err}");
        let err = parse_service_list(r#"{"total":1}"#).unwrap_err();
        assert!(err.contains("缺少 data 数组"), "{err}");
        let err = parse_service_list(r#"{"data":[1,2]}"#).unwrap_err();
        assert!(err.contains("非字符串元素"), "{err}");
    }

    /// 错误消息两种形态：**必给**可用服务集合，或**必给**明确失败原因
    #[test]
    fn compose_scope_error_always_carries_services_or_reason() {
        let ok = compose_trace_scope_error(Ok(vec!["axiom-e2e-demo".into()]));
        assert!(
            ok.contains("标准 Jaeger 查询需要服务名（service）或 traceId"),
            "{ok}"
        );
        assert!(ok.contains("当前源可用服务：axiom-e2e-demo"), "{ok}");
        assert!(ok.contains("listTraceSources"), "要给下一步动作: {ok}");
        let empty = compose_trace_scope_error(Ok(vec![]));
        assert!(empty.contains("当前源可用服务：无"), "{empty}");
        let failed =
            compose_trace_scope_error(Err("服务清单接口返回 HTTP 500，响应片段: x".to_string()));
        assert!(
            failed.contains("可用服务获取失败：服务清单接口返回 HTTP 500"),
            "{failed}"
        );
    }

    /// ① 无 service / traceId 且清单可用 → 错误串里是**真实服务名**（响应体取自真例 e2e-jaeger）
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn missing_scope_error_lists_real_services_from_source() {
        let dir = temp_data_dir("list-ok");
        let real = r#"{"data":["jaeger-all-in-one","axiom-e2e-demo"],"total":2,"limit":0,"offset":0,"errors":null}"#;
        let stub = StubHttp::start(http_response("200 OK", real));
        let handler = handler_with_trace_source(&dir, &stub.base_url(), "").await;
        let err = handler
            .query_traces("local-jaeger", &Default::default())
            .unwrap_err();
        assert!(
            err.contains("当前源可用服务：axiom-e2e-demo、jaeger-all-in-one"),
            "{err}"
        );
        let req = stub.request();
        assert!(req.starts_with("GET /api/services HTTP/1.1"), "{req}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// ② 清单接口失败 → 错误串含**明确失败原因**（HTTP 状态 + 响应片段 + 下一步指引）
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn missing_scope_error_reports_service_list_failure() {
        let dir = temp_data_dir("list-fail");
        let stub = StubHttp::start(http_response(
            "503 Service Unavailable",
            r#"{"error":"upstream down"}"#,
        ));
        let handler = handler_with_trace_source(&dir, &stub.base_url(), "").await;
        let err = handler
            .query_traces("local-jaeger", &Default::default())
            .unwrap_err();
        assert!(
            err.contains("可用服务获取失败：服务清单接口返回 HTTP 503"),
            "{err}"
        );
        assert!(err.contains("upstream down"), "{err}");
        assert!(err.contains("listTraceSources"), "{err}");
        let _ = stub.request();
        std::fs::remove_dir_all(&dir).ok();
    }

    /// ③ 给了 service → 行为不变：照常走标准 Jaeger 查询，不触发清单富化
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn query_traces_with_service_is_unchanged() {
        let dir = temp_data_dir("with-service");
        let stub = StubHttp::start(http_response(
            "200 OK",
            r#"{"data":[{"traceID":"t-1","spans":[]}]}"#,
        ));
        let handler = handler_with_trace_source(&dir, &stub.base_url(), "").await;
        let req = OpsTraceQueryReq {
            service: Some("axiom-e2e-demo".to_string()),
            ..Default::default()
        };
        let out = handler
            .query_traces("local-jaeger", &req)
            .expect("有 service 应正常查询");
        assert_eq!(out["count"], 1, "{out}");
        let raw = stub.request();
        assert!(raw.starts_with("GET /api/traces?service=axiom-e2e-demo"), "{raw}");
        assert!(!raw.contains("api/services"), "不应走清单接口: {raw}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// ④ 只有 traceId（无 service）→ 走 TraceID 分支，不受本次改动影响
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn query_traces_with_trace_id_only_uses_trace_id_branch() {
        let dir = temp_data_dir("trace-id");
        let stub = StubHttp::start(http_response(
            "200 OK",
            r#"{"data":[{"traceID":"id-9","spans":[]}]}"#,
        ));
        let handler = handler_with_trace_source(&dir, &stub.base_url(), "").await;
        let req = OpsTraceQueryReq {
            trace_id: Some("id-9".to_string()),
            ..Default::default()
        };
        let out = handler
            .query_traces("local-jaeger", &req)
            .expect("traceId 分支应正常");
        assert_eq!(out["count"], 1, "{out}");
        let raw = stub.request();
        // 真实现状：TraceID 查询走 `{base}/api/traces/{id}`（本次改动不触碰该路径构造）
        assert!(raw.contains("/api/traces/id-9"), "{raw}");
        assert!(!raw.contains("api/services"), "{raw}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// （task-55 联动）迁移后的「待重新配置」占位源（`base_url=''`）：错误必须**可执行**——
    /// 给出「未填写地址 + 请先保存配置」并带上下一步指引，而不是 404 / 空结果。
    /// 真实链路：`resolve_obs_source`（`server_commands.rs:1474`）→ `{label} {code} 未填写地址，请先保存配置`
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn empty_base_url_source_gives_actionable_error() {
        let dir = temp_data_dir("empty-url");
        let handler = handler_with_trace_source(&dir, "", "").await;
        let err = handler
            .query_traces("local-jaeger", &Default::default())
            .unwrap_err();
        assert!(
            err.contains("链路源 local-jaeger 未填写地址，请先保存配置"),
            "{err}"
        );
        assert!(err.contains("可用服务获取失败"), "{err}");
        assert!(err.contains("listTraceSources"), "{err}");
        assert!(!err.contains("HTTP 404"), "{err}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 源上 `allow_intranet=false` → **服务清单探测不发请求**：出网层在 `validate_http_target` 阶段
    /// 就拦下内网/保留地址（连连接都不建立）。此处用一个**非阻塞监听**证明「确实没连过来」
    /// （`accept()` → `WouldBlock`）——不用 `StubHttp`：它的 `accept()` 会一直阻塞，没请求时 join 会挂死。
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn service_list_probe_respects_allow_intranet_false() {
        let dir = temp_data_dir("svc-intranet-off");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("绑定本地端口");
        listener.set_nonblocking(true).expect("设为非阻塞");
        let url = format!(
            "http://127.0.0.1:{}",
            listener.local_addr().expect("读取端口").port()
        );
        let handler = handler_with_trace_source_flags(&dir, &url, "", false).await;
        let err = handler
            .query_traces("local-jaeger", &Default::default())
            .unwrap_err();
        assert!(err.contains("可用服务获取失败"), "{err}");
        assert!(
            err.contains("禁止访问内网/保留地址"),
            "应由源上的内网开关拦下: {err}"
        );
        assert!(!err.contains("服务清单接口返回 HTTP"), "不应真发出去: {err}");
        match listener.accept() {
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            other => panic!("关闭内网开关后不应建立连接，实际: {other:?}"),
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// **真机**：库里真实源 `local-jaeger`（`base_url=http://127.0.0.1:16686`，dev 库实际行）指向
    /// 本地 `e2e-jaeger` 容器 → 缺 service 的错误串里给出**真实例返回的服务名**。
    /// `#[ignore]`：默认不跑（CI/无容器环境会红），用 `cargo test -p axiom-agent-desktop --lib observability_handler -- --include-ignored` 手工跑。
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "需要本地 e2e-jaeger 容器（127.0.0.1:16686）在跑"]
    async fn real_jaeger_source_lists_real_services() {
        let dir = temp_data_dir("real-jaeger");
        let handler = handler_with_trace_source(&dir, "http://127.0.0.1:16686", "").await;
        let err = handler
            .query_traces("local-jaeger", &Default::default())
            .unwrap_err();
        assert!(err.contains("axiom-e2e-demo"), "真机服务名缺失: {err}");
        assert!(err.contains("当前源可用服务："), "{err}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// token 绝不进错误串：源 token 密文落库 → 请求实际带 Bearer；网关把 token 回显在错误体 →
    /// 错误串里只剩 `${token}`（复用看板 `redact_secrets_in_text`），原始真值一个字符都不出现
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn service_list_failure_never_leaks_token() {
        let dir = temp_data_dir("token");
        let stub = StubHttp::start(http_response(
            "500 Internal Server Error",
            r#"{"error":"bad token SECRET_TOKEN_1234"}"#,
        ));
        let handler = handler_with_trace_source(&dir, &stub.base_url(), "SECRET_TOKEN_1234").await;
        let err = handler
            .query_traces("local-jaeger", &Default::default())
            .unwrap_err();
        assert!(err.contains("可用服务获取失败"), "{err}");
        assert!(err.contains("${token}"), "应脱敏成占位符: {err}");
        assert!(!err.contains("SECRET_TOKEN_1234"), "token 明文泄漏: {err}");
        let raw = stub.request().to_ascii_lowercase();
        assert!(
            raw.contains("authorization: bearer secret_token_1234"),
            "token 应真的发出去（否则本用例没有意义）: {raw}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    // ─── task-86：写入（save_source → 设置页同一条保存核心）────────────────

    /// 真实（内存）库上的 handler，不预置任何源；返回 handler、源 mapper（落库断言）
    /// 与密钥 mapper（占位符用例插密钥用）
    async fn handler_with_real_db(
        data_dir: &std::path::Path,
    ) -> (
        TauriOpsObservabilityHandler,
        Arc<dyn crab_storage::ObsSourceMapper>,
        Arc<dyn crab_storage::SecretKeyMapper>,
    ) {
        let db = Arc::new(DbPool::open_in_memory().expect("内存库"));
        db.query(|conn| {
            conn.execute_batch(&format!("{OBS_SOURCE_DDL}\n{SECRET_KEY_DDL}"))?;
            Ok(())
        })
        .await
        .expect("建表");
        let obs_source_mapper: Arc<dyn crab_storage::ObsSourceMapper> =
            Arc::new(ObsSourceMapperImpl::new(db.clone()));
        let secret_key_mapper: Arc<dyn crab_storage::SecretKeyMapper> =
            Arc::new(crab_storage::SecretKeyMapperImpl::new(db.clone()));
        let ops_server_mapper: Arc<dyn crab_storage::OpsServerMapper> =
            Arc::new(OpsServerMapperImpl::new(db.clone()));
        let deps = Arc::new(OpsSharedDeps::new(
            Arc::new(SshConnectionPool::new(
                ops_server_mapper.clone(),
                data_dir.join("known_hosts"),
                data_dir.to_path_buf(),
            )),
            ops_server_mapper,
            Arc::new(OpsServerMetricMapperImpl::new(db.clone())),
            Arc::new(OpsAlertMapperImpl::new(db.clone())),
            Arc::new(OpsAuditLogMapperImpl::new(db.clone())),
            Arc::new(SystemConfigMapperImpl::new(db.clone())),
            obs_source_mapper.clone(),
            secret_key_mapper.clone(),
            Arc::new(OpsExecutorRegistry::new()),
            data_dir.to_path_buf(),
            data_dir.to_path_buf(),
            Arc::new(EventRecordMapperImpl::new(db.clone())),
        ));
        (
            TauriOpsObservabilityHandler::new(deps),
            obs_source_mapper,
            secret_key_mapper,
        )
    }

    /// task-86 用例④（**真 DB**）：创建后 `list_sources` 读得到；重复 `code` 被拒（不覆盖）；
    /// update 只覆盖已提供字段（未提供的**含 token** 一律保持原值）；不存在的 `code` 报错并列出可用编码；
    /// token 密文落库（不含明文）。
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn save_source_persists_reads_back_and_update_keeps_untouched_fields() {
        let dir = temp_data_dir("save-source");
        let (handler, mapper, _secrets) = handler_with_real_db(&dir).await;

        let created = handler
            .save_source(
                "metric",
                OpsObsSourceSaveDto {
                    update: false,
                    code: "m-real".to_string(),
                    name: Some("真实指标源".to_string()),
                    tags: Some(vec!["prod".to_string(), "核心".to_string()]),
                    api_type: Some("prometheus".to_string()),
                    base_url: Some("http://127.0.0.1:9090".to_string()),
                    series_path: Some("data".to_string()),
                    tag_queries: Some("up".to_string()),
                    auth_scheme: Some("bearer".to_string()),
                    token: Some("sk-real-PLAINTEXT".to_string()),
                    allowlist: Some("127.0.0.1".to_string()),
                    allow_intranet: Some(false),
                    remark: Some("备注A".to_string()),
                },
            )
            .expect("创建应成功");
        assert_eq!(created.code, "m-real");
        assert_eq!(created.kind, "metric");
        assert_eq!(created.api_type, "prometheus");

        // 落库证据：token 为密文（不含明文），其余字段按入参
        let po = mapper
            .select_by_code("metric", "m-real")
            .await
            .expect("查库")
            .expect("应已落库");
        assert!(
            !po.token.is_empty() && !po.token.contains("sk-real-PLAINTEXT"),
            "token 必须密文落库，实际：{}",
            po.token
        );
        assert_eq!(po.allowlist, "127.0.0.1");
        assert!(!po.allow_intranet);
        assert_eq!(po.series_path, "data");
        assert_eq!(po.tags, "prod,核心");

        // ④ 清单（真 DB）读得到
        let listed = handler.list_sources("metric").expect("清单");
        assert!(listed.iter().any(|s| s.code == "m-real"), "{listed:?}");

        // 重复 code ⇒ 拒绝且不覆盖
        let dup = handler
            .save_source(
                "metric",
                OpsObsSourceSaveDto {
                    code: "m-real".to_string(),
                    base_url: Some("http://other:9090".to_string()),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert!(dup.contains("编码已存在"), "{dup}");
        let untouched = mapper
            .select_by_code("metric", "m-real")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            untouched.base_url, "http://127.0.0.1:9090",
            "重复创建不得覆盖既有源"
        );

        // update：只覆盖 name，其余（含 token）保持原值
        let updated = handler
            .save_source(
                "metric",
                OpsObsSourceSaveDto {
                    update: true,
                    code: "m-real".to_string(),
                    name: Some("改名B".to_string()),
                    ..Default::default()
                },
            )
            .expect("更新应成功");
        assert_eq!(updated.name, "改名B");
        let po2 = mapper
            .select_by_code("metric", "m-real")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(po2.name, "改名B");
        assert_eq!(
            po2.base_url, "http://127.0.0.1:9090",
            "未提供的 baseUrl 必须保持原值"
        );
        assert_eq!(po2.series_path, "data", "未提供的 seriesPath 不得被清空");
        assert_eq!(po2.tag_queries, "up");
        assert_eq!(po2.auth_scheme, "bearer");
        assert_eq!(po2.allowlist, "127.0.0.1");
        assert_eq!(po2.remark, "备注A");
        assert!(!po2.allow_intranet, "未提供的 allowIntranet 必须保持原值");
        assert_eq!(po2.token, po.token, "token 不传 = 保持原 token");

        // 不存在的 code ⇒ 报错并列出可用编码（绝不静默新建/回退）
        let missing = handler
            .save_source(
                "metric",
                OpsObsSourceSaveDto {
                    update: true,
                    code: "nope".to_string(),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert!(missing.contains("m-real"), "错误应列出可用编码：{missing}");

        std::fs::remove_dir_all(&dir).ok();
    }

    // ─── task-89：token 里的 `${name}` 占位符（与看板 http 桥接同一套密钥机制） ──────────

    /// 占位符用例用：链路源 PO（`token` 传密文；明文/占位符都由上层加密后写入）
    fn placeholder_source_po(
        code: &str,
        base_url: &str,
        token_cipher: &str,
    ) -> crab_storage::ObsSourcePo {
        crab_storage::ObsSourcePo {
            id: 0,
            code: code.to_string(),
            kind: OBS_SOURCE_KIND_TRACE.to_string(),
            name: "占位符测试源".to_string(),
            tags: String::new(),
            api_type: "jaeger".to_string(),
            base_url: base_url.to_string(),
            series_path: String::new(),
            tag_queries: String::new(),
            auth_scheme: "bearer".to_string(),
            token: token_cipher.to_string(),
            allowlist: "127.0.0.1".to_string(),
            allow_intranet: true,
            remark: String::new(),
            create_time: None,
            update_time: None,
        }
    }

    /// 密钥管理里的登记项（`mutil_work_secret_key`）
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

    fn svc_req() -> OpsTraceQueryReq {
        OpsTraceQueryReq {
            service: Some("svc".to_string()),
            ..Default::default()
        }
    }

    /// task-89 ①+⑤：token 存 `${name}` 时**落库的是占位符本身**（不是明文、也不是解析值）；
    /// 未登记的引用在**创建时**就点名报错且不落库；回读 VO 不含任何密钥字段。
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn save_source_validates_placeholder_existence_and_stores_placeholder() {
        const PLAIN: &str = "sk-SECRET-PLAIN-9876";
        let dir = temp_data_dir("placeholder-save");
        let (handler, obs_mapper, secret_mapper) = handler_with_real_db(&dir).await;
        secret_mapper
            .insert(&secret_po("known_one", PLAIN))
            .await
            .expect("登记密钥");

        let dto = |code: &str, token: Option<&str>| OpsObsSourceSaveDto {
            update: false,
            code: code.to_string(),
            api_type: Some("prometheus".to_string()),
            base_url: Some("http://127.0.0.1:9090".to_string()),
            token: token.map(|t| t.to_string()),
            ..Default::default()
        };

        // 未登记 → 创建时即报错、点名占位符、不落库，且不含密钥值
        let err = handler
            .save_source("metric", dto("ph-bad", Some("${nope_missing}")))
            .unwrap_err();
        assert!(
            err.contains("密钥占位符 ${nope_missing} 未在密钥管理中登记"),
            "{err}"
        );
        assert!(!err.contains(PLAIN), "错误不得含密钥值：{err}");
        assert!(
            obs_mapper
                .select_by_code("metric", "ph-bad")
                .await
                .unwrap()
                .is_none(),
            "占位符校验失败不得落库"
        );

        // 已登记 → 通过；库里存的就是占位符本身
        let vo = handler
            .save_source("metric", dto("ph-ok", Some("${known_one}")))
            .expect("创建应成功");
        assert_eq!(vo.code, "ph-ok");
        let po = obs_mapper
            .select_by_code("metric", "ph-ok")
            .await
            .unwrap()
            .expect("应落库");
        let stored = crate::config::credential_crypto::decrypt(&dir, &po.token).expect("解密");
        assert_eq!(stored, "${known_one}", "落库必须是占位符本身");
        assert!(!stored.contains(PLAIN), "绝不落库明文");
        // ⑤ 回读 VO 不含 key/token 类字段（无密钥明文、也无解析值）
        let vo_json = serde_json::to_string(&vo).unwrap();
        assert!(
            !vo_json.contains(PLAIN) && !vo_json.contains("known_one"),
            "回读结果不得含密钥/占位符：{vo_json}"
        );
    }

    /// task-89 ②④⑤：查询前**即时解析**——真实请求头里带的是解出的密钥（不是占位符字面量），
    /// 返回值不含密钥；明文 token 老路径对照不回归。
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn placeholder_token_is_resolved_into_request_header_but_never_returned() {
        const PLAIN: &str = "sk-SECRET-PLAIN-9876";
        const BODY: &str = r#"{"data":[{"traceID":"t-1","spans":[]}]}"#;
        let dir = temp_data_dir("placeholder-query");
        let (handler, obs_mapper, secret_mapper) = handler_with_real_db(&dir).await;
        secret_mapper
            .insert(&secret_po("secret_auth", PLAIN))
            .await
            .expect("登记密钥");

        let stub = StubHttp::start(http_response("200 OK", BODY));
        let cipher =
            crate::config::credential_crypto::encrypt(&dir, "${secret_auth}").expect("加密占位符");
        obs_mapper
            .insert(&placeholder_source_po("ph-jaeger", &stub.base_url(), &cipher))
            .await
            .expect("写占位符源");

        let value = handler.query_traces("ph-jaeger", &svc_req()).expect("查询应成功");
        let raw = stub.request().to_ascii_lowercase();
        // ② 请求头带的是**解出的密钥**
        assert!(
            raw.contains(&format!("authorization: bearer {}", PLAIN.to_ascii_lowercase())),
            "请求头必须带解出的密钥：{raw}"
        );
        // 占位符名/字面量绝不发出去
        assert!(
            !raw.contains("secret_auth") && !raw.contains("${"),
            "不得把占位符字面量发给上游：{raw}"
        );
        // ⑤ 返回结果里没有密钥（也没有占位符名）
        let out = serde_json::to_string(&value).unwrap();
        assert!(!out.contains(PLAIN), "返回结果不得含密钥：{out}");
        assert!(!out.contains("secret_auth"), "{out}");

        // ④ 明文 token 老路径：照旧解密后直接发（同一套请求构造，不受占位符改动影响）
        let stub_plain = StubHttp::start(http_response("200 OK", BODY));
        let plain_cipher =
            crate::config::credential_crypto::encrypt(&dir, PLAIN).expect("加密明文");
        obs_mapper
            .insert(&placeholder_source_po(
                "plain-jaeger",
                &stub_plain.base_url(),
                &plain_cipher,
            ))
            .await
            .expect("写明文源");
        handler
            .query_traces("plain-jaeger", &svc_req())
            .expect("明文路径查询应成功");
        let raw_plain = stub_plain.request().to_ascii_lowercase();
        assert!(
            raw_plain.contains(&format!("authorization: bearer {}", PLAIN.to_ascii_lowercase())),
            "明文路径必须照旧可用：{raw_plain}"
        );
    }

    /// task-89 ③：引用的密钥不存在 ⇒ 明确报错并**点名占位符**；错误里不含已登记密钥的值，
    /// 且**停在解析阶段没有发请求**（base_url 指向无人监听的端口，若先发请求会变成连接错误）。
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn missing_placeholder_reports_name_without_leaking_secret() {
        const PLAIN: &str = "sk-SECRET-PLAIN-9876";
        let dir = temp_data_dir("placeholder-missing");
        let (handler, obs_mapper, secret_mapper) = handler_with_real_db(&dir).await;
        secret_mapper
            .insert(&secret_po("known_one", PLAIN))
            .await
            .expect("登记密钥");
        // 同时引用「已登记」与「未登记」：报错只能点名未登记的那个，绝不能带出已登记密钥的值
        let cipher = crate::config::credential_crypto::encrypt(&dir, "${known_one}-${nope_missing}")
            .expect("加密");
        obs_mapper
            .insert(&placeholder_source_po(
                "mix-jaeger",
                "http://127.0.0.1:9",
                &cipher,
            ))
            .await
            .expect("写源");

        let err = handler.query_traces("mix-jaeger", &svc_req()).unwrap_err();
        assert!(
            err.starts_with("密钥占位符 ${nope_missing} 未在密钥管理中登记"),
            "必须点名占位符、且停在解析阶段（不是连接错误）：{err}"
        );
        assert!(!err.contains(PLAIN), "错误不得含已登记密钥的值：{err}");
    }

    /// task-92 ③：畸形 `${` 形态两条路径**一起收紧**——工具写前拒绝（与设置页共用同一判定）
    /// + 查询前拒绝（存量数据），错误都不回显 token 值
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn malformed_placeholder_is_rejected_on_write_and_query_paths() {
        let dir = temp_data_dir("placeholder-malformed");
        let (handler, obs_mapper, secret_mapper) = handler_with_real_db(&dir).await;
        secret_mapper
            .insert(&secret_po("known_one", "sk-whatever-1234"))
            .await
            .expect("登记密钥");

        // 工具写前拒绝（走的是与设置页共用的 save_obs_source_core），且不落库
        let err = handler
            .save_source(
                "metric",
                OpsObsSourceSaveDto {
                    update: false,
                    code: "bad-src".to_string(),
                    base_url: Some("http://127.0.0.1:9090".to_string()),
                    api_type: Some("prometheus".to_string()),
                    token: Some("${a b}".to_string()),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert!(err.contains("形态非法"), "{err}");
        assert!(!err.contains("${a b}"), "错误不得回显 token：{err}");
        assert!(
            obs_mapper
                .select_by_code("metric", "bad-src")
                .await
                .unwrap()
                .is_none(),
            "畸形形态不得落库"
        );

        // 查询前拒绝：存量（本卡收紧前写入的）畸形 token；base_url 指向无人监听端口 ⇒ 未发请求
        let cipher = crate::config::credential_crypto::encrypt(&dir, "${a b}").expect("加密");
        obs_mapper
            .insert(&placeholder_source_po(
                "legacy-bad",
                "http://127.0.0.1:9",
                &cipher,
            ))
            .await
            .expect("写存量源");
        let err = handler.query_traces("legacy-bad", &svc_req()).unwrap_err();
        assert!(
            err.starts_with("token 里的 ${...} 形态非法"),
            "必须停在解析阶段（不是连接错误）：{err}"
        );
    }
}
