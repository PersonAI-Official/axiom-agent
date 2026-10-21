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

use crab_chatagent::handler::ops::OpsObsSourceVo;
use crab_chatagent::handler::{OpsObservabilityHandler, OpsTraceQueryReq};
use serde_json::Value;

use super::block_on_async;
use super::shared::OpsSharedDeps;
use crate::commands::ops::{
    query_metric_series, query_traces_json, read_metric_tags_cache, read_obs_source_runtime,
    refresh_metric_tags, OpsTraceSearchParams, OBS_SOURCE_KIND_METRIC, OBS_SOURCE_KIND_TRACE,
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
        let code = source_code.to_string();
        let listed = block_on_async(async move {
            let rt = read_obs_source_runtime(&*mapper, &data_dir, OBS_SOURCE_KIND_TRACE, &code).await?;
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
        let promql = promql.trim().to_string();
        // 工具层默认值 20、上限 100（控制台直连查询仍走 ops_metric_query 的「不限制」语义）
        let limit = Some(limit.unwrap_or(DEFAULT_SERIES_LIMIT).clamp(1, MAX_SERIES_LIMIT));
        // 按 sourceCode 精确取源查询（编码不存在时由底层报错，不回退默认源）
        let series = block_on_async(async move {
            query_metric_series(
                &*mapper,
                &data_dir,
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
            query_traces_json(&*mapper, &data_dir, &source_code, &params).await
        })
    }

    fn list_metric_tags(&self, source_code: &str) -> Result<Value, String> {
        let source_code = require_source_code(source_code, "指标源", "listMetricSources")?;
        let obs_mapper = self.deps.obs_source_mapper.clone();
        let cache_mapper = self.deps.system_config_mapper.clone();
        let data_dir = self.deps.data_dir.clone();
        // 缓存带 TTL（METRIC_TAG_CACHE_TTL_SECS，30 分钟）且按源编码分开存：read_metric_tags_cache
        // 对过期/缺失缓存返回 None → 此处按同一编码主动刷新，智能体不会长期读到陈旧标签
        let vo = block_on_async(async move {
            match read_metric_tags_cache(&*cache_mapper, &source_code).await {
                Some(cached) => Ok(cached),
                None => {
                    refresh_metric_tags(&*obs_mapper, &*cache_mapper, &data_dir, &source_code).await
                }
            }
        })?;
        serde_json::to_value(&vo).map_err(|e| format!("标签结果序列化失败: {e}"))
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
            conn.execute_batch(OBS_SOURCE_DDL)?;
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
}
