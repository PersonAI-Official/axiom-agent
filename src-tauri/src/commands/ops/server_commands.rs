use super::*;
use tauri::State;

use crate::config::credential_crypto;
use crate::config::ops_metric_collector::OpsRefreshResult;
use crate::config::ssh_connection_pool::TestConnectionResult;
use crate::config::AppState;
use crate::error::{AppError, Res};

const ONLINE_BUCKET_SECONDS: i64 = 300; // 5min
const ONLINE_BUCKET_COUNT: i64 = 12;
const EVENT_BUCKET_SECONDS: i64 = 7200; // 2h
const EVENT_BUCKET_COUNT: i64 = 12;

/// 将数据库返回的时间桶 (bucket_index, count) 补齐为定长序列
fn fill_buckets(raw: Vec<(String, i64)>, start_bucket: i64, count: usize) -> Vec<i64> {
    let map: std::collections::HashMap<i64, i64> = raw
        .into_iter()
        .filter_map(|(k, v)| k.parse::<i64>().ok().map(|b| (b, v)))
        .collect();
    (0..count)
        .map(|i| map.get(&(start_bucket + i as i64)).copied().unwrap_or(0))
        .collect()
}

fn align_utc_bucket(dt: chrono::DateTime<chrono::Utc>, bucket_secs: i64) -> chrono::DateTime<chrono::Utc> {
    let ts = dt.timestamp();
    let aligned = (ts / bucket_secs) * bucket_secs;
    chrono::DateTime::from_timestamp(aligned, 0).unwrap_or(dt)
}

fn fmt_utc(dt: chrono::DateTime<chrono::Utc>) -> String {
    dt.format("%Y-%m-%d %H:%M:%S").to_string()
}

#[tauri::command(rename_all = "camelCase")]
pub async fn ops_server_list(
    state: State<'_, AppState>,
    keyword: Option<String>,
) -> Result<Res<Vec<crab_storage::OpsServerPo>>, AppError> {
    let mut servers = match keyword {
        Some(kw) if !kw.trim().is_empty() => {
            state.ops_server_mapper.select_by_keyword(kw.trim()).await?
        }
        _ => state.ops_server_mapper.select_all().await?,
    };
    // 凭证加密存储于 ops_server.credential，返回前统一脱敏置空
    for po in servers.iter_mut() {
        po.credential = None;
    }
    Ok(Res::ok(servers))
}

/// 导出服务器资产（含 SSH 凭证明文），仅供前端导出 JSON 使用。
/// 与 ops_server_list 不同：刻意不做凭证脱敏，调用方需自行处理安全边界。
/// 凭证在导出前统一解密为明文，供备份/迁移使用。
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_server_export(
    state: State<'_, AppState>,
) -> Result<Res<Vec<crab_storage::OpsServerPo>>, AppError> {
    let mut servers = state.ops_server_mapper.select_all().await?;
    for po in servers.iter_mut() {
        if let Some(encrypted) = po.credential.take() {
            po.credential = Some(
                credential_crypto::decrypt_server_credential(&state.data_dir, &encrypted)
                    .map_err(AppError::Internal)?,
            );
        }
    }
    Ok(Res::ok(servers))
}

/// 将请求落库为新服务器资产，并触发后台连接测试 + 危险扫描任务接入。
/// 返回新生成的服务端 ID。
async fn insert_server(
    state: &State<'_, AppState>,
    req: AddOpsServerRequest,
    now: &str,
) -> Result<String, AppError> {
    let server_id = uuid::Uuid::new_v4().to_string();

    // 凭证加密后入库（与数据源凭证共用 AES-256-GCM + secret.key 主密钥）
    // 主机名选填：为空时保留空串，连接测试成功后由命令探测结果回填
    let credential_encrypted = if req.credential.is_empty() {
        None
    } else {
        Some(credential_crypto::encrypt_server_credential(&state.data_dir, &req.credential)
            .map_err(AppError::Internal)?)
    };
    let auth_type = helpers::normalize_auth_type(&req.auth_type);
    // 端口缺省：plugin 为 gRPC 插件默认端口，其余按 SSH 22
    let port = req.port.unwrap_or(if auth_type == "plugin" {
        crate::config::plugin_connection_pool::DEFAULT_PLUGIN_PORT as i64
    } else {
        22
    });
    let po = crab_storage::OpsServerPo {
        id: server_id.clone(),
        name: req.name.trim().to_string(),
        host: req.host.trim().to_string(),
        port,
        username: req.username,
        auth_type,
        credential: credential_encrypted,
        distro: String::new(),
        tags: req.tags.unwrap_or_default().join(","),
        location: req.location.unwrap_or_default(),
        status: "offline".to_string(),
        last_connected_at: None,
        create_time: Some(now.to_string()),
        update_time: Some(now.to_string()),
        notify_channel_ids: String::new(),
        group_id: String::new(),
        // 已废弃：外部指标源不再参与服务器采集（仅用于 agent 工具/看板查询），
        // 这两列仅为兼容保留列、不参与任何逻辑；但 OpsServerPo 是外部 crate 的结构体，
        // 字面量必须给出字段值，故写中性空值（crates/** 不在本次写入范围）
        metric_source: String::new(),
        metric_instance: String::new(),
    };
    state.ops_server_mapper.insert(&po).await?;

    // 后台自动连接测试并回写 distro/status
    let pool = state.ssh_connection_pool.clone();
    let mapper = state.ops_server_mapper.clone();
    let sid = server_id.clone();
    tokio::spawn(async move {
        match pool.test_connection(&sid).await {
            Ok(result) => helpers::write_back_test_result(&mapper, &sid, &result).await,
            Err(e) => tracing::warn!(server_id = sid, error = %e, "[ops] 自动连接测试失败"),
        }
    });

    // 新服务器接入：确保默认三级危险扫描任务存在，并在 5 分钟后触发一次全量危险扫描
    state.ops_scan_engine.on_server_added(server_id.clone());

    Ok(server_id)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn ops_server_add(
    state: State<'_, AppState>,
    req: AddOpsServerRequest,
) -> Result<Res<crab_storage::OpsServerPo>, AppError> {
    let now = super::helpers::now_string();
    let server_id = insert_server(&state, req, &now).await?;

    let mut po = state
        .ops_server_mapper
        .get_by_id(&server_id)
        .await?
        .ok_or_else(|| AppError::Internal("服务器写入失败".into()))?;
    // 返回前脱敏：凭证不下发前端
    po.credential = None;
    Ok(Res::ok(po))
}

/// 批量导入服务器（JSON 导出文件重新导入 / 一次性增加批量资产）。
/// 逐条跳过缺失必填项（host / username / credential）的记录，返回成功导入数量。
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_server_import(
    state: State<'_, AppState>,
    items: Vec<AddOpsServerRequest>,
) -> Result<Res<usize>, AppError> {
    if items.is_empty() {
        return Err(AppError::Validation("导入列表为空".into()));
    }
    let now = super::helpers::now_string();
    let mut count = 0usize;
    for req in items {
        if req.host.trim().is_empty() || req.username.trim().is_empty() || req.credential.trim().is_empty() {
            continue;
        }
        insert_server(&state, req, &now).await?;
        count += 1;
    }
    Ok(Res::ok(count))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn ops_server_update(
    state: State<'_, AppState>,
    req: UpdateOpsServerRequest,
) -> Result<Res<crab_storage::OpsServerPo>, AppError> {
    let mut po = state
        .ops_server_mapper
        .get_by_id(&req.id)
        .await?
        .ok_or_else(|| AppError::NotFound("服务器不存在".into()))?;

    if let Some(name) = req.name {
        po.name = name;
    }
    if let Some(host) = req.host {
        po.host = host;
    }
    if let Some(port) = req.port {
        po.port = port;
    }
    if let Some(username) = req.username {
        po.username = username;
    }
    if let Some(auth_type) = req.auth_type {
        po.auth_type = super::helpers::normalize_auth_type(&auth_type);
        // 切换为 plugin 且本次未指定端口、原端口仍是 SSH 默认/未配置时，回落到插件默认端口
        if po.auth_type == "plugin" && req.port.is_none() && (po.port <= 0 || po.port == 22) {
            po.port = crate::config::plugin_connection_pool::DEFAULT_PLUGIN_PORT as i64;
        }
    }
    if let Some(tags) = req.tags {
        po.tags = tags.join(",");
    }
    if let Some(location) = req.location {
        po.location = location;
    }

    // 凭证变更：非空时加密替换；空字符串/未传表示保留原密文
    if let Some(credential) = req.credential {
        if !credential.is_empty() {
            po.credential = Some(
                credential_crypto::encrypt_server_credential(&state.data_dir, &credential)
                    .map_err(AppError::Internal)?,
            );
        }
    }

    state.ops_server_mapper.update(&po).await?;
    // 连接信息可能已变更，断开缓存会话强制重连
    state.ssh_connection_pool.disconnect(&req.id).await;
    // 返回前脱敏：凭证不下发前端
    po.credential = None;
    Ok(Res::ok(po))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn ops_server_delete(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<bool>, AppError> {
    if state.ops_server_mapper.get_by_id(&id).await?.is_none() {
        return Err(AppError::NotFound("服务器不存在".into()));
    }

    state.ssh_connection_pool.disconnect(&id).await;
    state.ops_server_mapper.delete(&id).await?;
    // 凭证随 ops_server 行一并删除；关联指标、告警、服务基线清理（审计日志保留）
    state.ops_server_metric_mapper.delete_by_server(&id).await?;
    state.ops_alert_mapper.delete_by_server(&id).await?;
    state.ops_server_service_mapper.delete_by_server(&id).await?;
    Ok(Res::ok(true))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn ops_server_test_connection(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<TestConnectionResult>, AppError> {
    state
        .ops_server_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::NotFound("服务器不存在".into()))?;

    // 强制新建连接做测试
    state.ssh_connection_pool.disconnect(&id).await;
    let result = match state.ssh_connection_pool.test_connection(&id).await {
        Ok(result) => result,
        Err(error) => {
            // 连接层直接报错（非 ok=false）：同样置离线，避免状态停留在旧值
            helpers::write_back_test_error(&state.ops_server_mapper, &id).await;
            return Err(error.into());
        }
    };
    helpers::write_back_test_result(&state.ops_server_mapper, &id, &result).await;
    Ok(Res::ok(result))
}

/// 手动触发单台（id 提供时）或全部服务器立即采集一次
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_server_refresh(
    state: State<'_, AppState>,
    id: Option<String>,
) -> Result<Res<Vec<OpsRefreshResult>>, AppError> {
    let results = state.ops_metric_collector.refresh(id).await?;
    Ok(Res::ok(results))
}

/// 指定服务器近 N 分钟指标序列（默认 60 分钟，升序）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_metric_series(
    state: State<'_, AppState>,
    server_id: String,
    minutes: Option<i64>,
) -> Result<Res<Vec<crab_storage::OpsServerMetricPo>>, AppError> {
    let minutes = minutes.unwrap_or(60).clamp(1, 1440);
    let end = chrono::Utc::now();
    let start = end - chrono::Duration::minutes(minutes);
    let fmt = "%Y-%m-%d %H:%M:%S";
    let rows = state
        .ops_server_metric_mapper
        .select_by_server_time_range(
            &server_id,
            &start.format(fmt).to_string(),
            &end.format(fmt).to_string(),
        )
        .await?;
    Ok(Res::ok(rows))
}

/// 每台服务器最新一条采样（供列表页水位展示）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_metric_latest(
    state: State<'_, AppState>,
) -> Result<Res<Vec<crab_storage::OpsServerMetricPo>>, AppError> {
    let rows = state.ops_server_metric_mapper.select_latest_all().await?;
    Ok(Res::ok(rows))
}

/// 告警列表：未恢复优先（按时间倒序），includeResolved 时追加最近 50 条已恢复；
/// limit 指定时对未恢复查询执行 SQL LIMIT（供仪表盘「最近告警」取前 N 条）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_alert_list(
    state: State<'_, AppState>,
    server_id: Option<String>,
    include_resolved: Option<bool>,
    limit: Option<i64>,
) -> Result<Res<Vec<crab_storage::OpsAlertPo>>, AppError> {
    let mut alerts = state
        .ops_alert_mapper
        .select_unresolved_limited(server_id.as_deref(), limit)
        .await?;
    if include_resolved.unwrap_or(false) {
        let mut resolved = state
            .ops_alert_mapper
            .select_resolved(server_id.as_deref(), 50)
            .await?;
        alerts.append(&mut resolved);
        // 同时指定 limit 时限制最终返回条数（未恢复在前，超限截断）
        if let Some(lim) = limit {
            alerts.truncate(lim as usize);
        }
    }
    Ok(Res::ok(alerts))
}

/// 重新触发排查失败的告警（典型场景：排查被应用重启中断）：
/// 原排查 quest 仍在且有历史记忆 → 重建上下文续跑（发送「继续」）；
/// 否则按单条告警重走完整排查流程。异步执行，状态流转经 ops_alert_analyzed 事件回推
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_alert_retry_analysis(
    state: State<'_, AppState>,
    alert_id: String,
) -> Result<Res<bool>, AppError> {
    state
        .ops_alert_analyzer
        .retry_analyze(&alert_id)
        .await
        .map_err(AppError::Business)?;
    Ok(Res::ok(true))
}

/// 告警统计（未恢复）：总数 + 已排查(done)数，供仪表盘统计卡（避免全量拉取）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_alert_stats(
    state: State<'_, AppState>,
    server_id: Option<String>,
) -> Result<Res<OpsAlertStatsVo>, AppError> {
    let counts = state
        .ops_alert_mapper
        .count_unresolved_by_status(server_id.as_deref())
        .await?;
    let total: i64 = counts.iter().map(|(_, c)| c).sum();
    let done = counts
        .iter()
        .find(|(s, _)| s == "done")
        .map(|(_, c)| *c)
        .unwrap_or(0);
    Ok(Res::ok(OpsAlertStatsVo { total, done }))
}

/// 服务/容器状态基线列表（采集器周期刷新；installType 区分 direct 直接安装 / docker / podman）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_service_list(
    state: State<'_, AppState>,
    server_id: String,
) -> Result<Res<Vec<crab_storage::OpsServerServicePo>>, AppError> {
    let rows = state.ops_server_service_mapper.select_by_server(&server_id).await?;
    Ok(Res::ok(rows))
}

/// 绑定/解绑服务（容器）的 URL 探测地址（probeUrl 为 None 或空串 = 解绑；
/// 绑定时仅允许 http:// / https:// 开头，采集器周期探测可访问性并告警）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_service_set_probe_url(
    state: State<'_, AppState>,
    id: String,
    probe_url: Option<String>,
) -> Result<Res<()>, AppError> {
    let probe_url = probe_url.and_then(|u| {
        let u = u.trim().to_string();
        if u.is_empty() { None } else { Some(u) }
    });
    if let Some(u) = &probe_url {
        if !u.starts_with("http://") && !u.starts_with("https://") {
            return Err(AppError::Business(
                "探测 URL 必须以 http:// 或 https:// 开头".into(),
            ));
        }
    }
    state
        .ops_server_service_mapper
        .update_probe_url(&id, probe_url.as_deref())
        .await?;
    Ok(Res::ok(()))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn ops_gateway_status(
    state: State<'_, AppState>,
) -> Result<Res<OpsGatewayStatusVo>, AppError> {
    let counts = state.ops_server_mapper.count_group_by_status().await?;
    let total_servers = counts.iter().map(|(_, c)| *c).sum();
    let online_servers = counts
        .iter()
        .filter(|(s, _)| s == "online" || s == "warning")
        .map(|(_, c)| *c)
        .sum();
    let latest = state
        .ops_server_metric_mapper
        .select_latest_all()
        .await
        .unwrap_or_default();
    let last_sample_time = latest.iter().filter_map(|m| m.create_time.clone()).max();
    Ok(Res::ok(OpsGatewayStatusVo {
        online_servers,
        total_servers,
        last_sample_time,
    }))
}

/// 运维仪表盘统计卡趋势：在线数/数据源 60min/5min + 告警/报告/隐患 24h/2h
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_overview_trends(
    state: State<'_, AppState>,
) -> Result<Res<OpsOverviewTrendsVo>, AppError> {
    let now = chrono::Utc::now();

    // 在线类：60min / 5min ×12
    let online_end = align_utc_bucket(now, ONLINE_BUCKET_SECONDS);
    let online_start = align_utc_bucket(
        online_end - chrono::Duration::seconds(ONLINE_BUCKET_SECONDS * ONLINE_BUCKET_COUNT),
        ONLINE_BUCKET_SECONDS,
    );
    let online_from_str = fmt_utc(online_start);
    let online_to_str = fmt_utc(online_end);
    let online_start_bucket = online_start.timestamp() / ONLINE_BUCKET_SECONDS;

    let servers_raw = state
        .ops_server_metric_mapper
        .count_distinct_servers_bucketed(&online_from_str, &online_to_str, ONLINE_BUCKET_SECONDS)
        .await?;
    let datasources_raw = state
        .ops_datasource_metric_mapper
        .count_distinct_datasources_bucketed(&online_from_str, &online_to_str, ONLINE_BUCKET_SECONDS)
        .await?;

    // 事件类：24h / 2h ×12
    let event_end = align_utc_bucket(now, EVENT_BUCKET_SECONDS);
    let event_start = align_utc_bucket(
        event_end - chrono::Duration::seconds(EVENT_BUCKET_SECONDS * EVENT_BUCKET_COUNT),
        EVENT_BUCKET_SECONDS,
    );
    let event_from_str = fmt_utc(event_start);
    let event_to_str = fmt_utc(event_end);
    let event_start_bucket = event_start.timestamp() / EVENT_BUCKET_SECONDS;

    let alerts_raw = state
        .ops_alert_mapper
        .count_bucketed(&event_from_str, &event_to_str, EVENT_BUCKET_SECONDS)
        .await?;
    let reports_raw = state
        .ops_report_mapper
        .count_bucketed(&event_from_str, &event_to_str, EVENT_BUCKET_SECONDS)
        .await?;
    let findings_raw = state
        .ops_finding_mapper
        .count_bucketed(&event_from_str, &event_to_str, EVENT_BUCKET_SECONDS)
        .await?;

    Ok(Res::ok(OpsOverviewTrendsVo {
        servers: fill_buckets(servers_raw, online_start_bucket, ONLINE_BUCKET_COUNT as usize),
        datasources: fill_buckets(datasources_raw, online_start_bucket, ONLINE_BUCKET_COUNT as usize),
        alerts: fill_buckets(alerts_raw, event_start_bucket, EVENT_BUCKET_COUNT as usize),
        reports: fill_buckets(reports_raw, event_start_bucket, EVENT_BUCKET_COUNT as usize),
        findings: fill_buckets(findings_raw, event_start_bucket, EVENT_BUCKET_COUNT as usize),
        online_bucket_seconds: ONLINE_BUCKET_SECONDS,
        event_bucket_seconds: EVENT_BUCKET_SECONDS,
    }))
}

/// 批量连通性测试项：kind = metrics（指标）/ tracing（链路），其余字段为表单当前值。
/// Token 留空沿用对应类型的已保存配置；内网访问为默认行为
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObsSourceTestItem {
    /// 来源类型：metrics / tracing
    pub kind: String,
    /// 可选：已保存源的 id（Token 留空时沿用该源的 token；缺省沿用该类型默认源）
    pub id: Option<i64>,
    pub url: String,
    pub token: Option<String>,
    pub allowlist: String,
    /// metrics/tracing 专用：prometheus|jaeger（原生）/ custom（业务封装）；缺省回原生
    pub api_type: Option<String>,
    /// metrics 专用（业务封装）：鉴权方式 none / bearer；缺省 bearer
    pub auth_scheme: Option<String>,
    /// metrics 专用（业务封装）：映射路径（序列数组点路径）；空 = 缺省 data
    pub series_path: Option<String>,
    /// 「允许访问内网地址」草稿值（可选）：缺省时沿用已保存源的同名配置
    pub allow_intranet: Option<bool>,
}

/// 批量连通性测试单项结果（逐项独立，单项失败不中断批量）
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObsSourceTestItemResult {
    pub index: usize,
    /// metrics / tracing
    pub kind: String,
    /// 测试是否通过（tracing 以 2xx 为通过）
    pub ok: bool,
    /// 成功摘要或失败原因
    pub message: String,
    /// 测试耗时（毫秒）
    pub elapsed_ms: u64,
    /// tracing 的 HTTP 状态码（metrics 成功时恒 200，失败时 0）
    pub status_code: u16,
    /// metrics 类型返回的序列数
    pub series_count: Option<usize>,
    /// tracing 实际鉴权 scheme：""（无鉴权）/ Bearer / Token
    pub auth_scheme: String,
}

/// 按 key 读取系统配置原始值（纯 mapper 版本；命令与可观测 handler 共用）
pub(crate) async fn read_system_config(
    mapper: &dyn crab_storage::SystemConfigMapper,
    key: &str,
) -> Option<String> {
    mapper
        .select_by_key(key)
        .await
        .ok()
        .flatten()
        .and_then(|po| po.config_value)
}

/// 按 key upsert 系统配置（纯 mapper 版本；命令与可观测 handler 共用）
pub(crate) async fn write_system_config(
    mapper: &dyn crab_storage::SystemConfigMapper,
    key: &str,
    value: &str,
) -> Result<(), AppError> {
    if let Some(mut po) = mapper.select_by_key(key).await? {
        po.config_value = Some(value.to_string());
        mapper.update(&po).await?;
    } else {
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        let po = crab_storage::SystemConfigPo {
            id: uuid::Uuid::new_v4().to_string(),
            config_key: key.to_string(),
            config_value: Some(value.to_string()),
            config_desc: None,
            create_time: Some(now.clone()),
            update_time: Some(now),
        };
        mapper.insert(&po).await?;
    }
    Ok(())
}

pub(crate) async fn require_advanced(state: &State<'_, AppState>) -> Result<(), AppError> {
    use crate::config::usage_level;
    if !usage_level::read_usage_level(&state.system_config_mapper)
        .await
        .at_least(crab_chatagent::UsageLevel::Advanced)
    {
        return Err(AppError::Validation("该功能仅高级使用等级可用".into()));
    }
    Ok(())
}

/// 批量测试可观测来源连通性（高级）：逐项独立执行，单项失败不中断其余项。
/// metrics 跑 promql=up 返回序列数；tracing 做连通性探测（Bearer→Token 401/403 重试）。
/// 单个测试即批量工具的单项调用（前端「测试连接」传单项）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_obs_source_test_batch(
    state: State<'_, AppState>,
    items: Vec<ObsSourceTestItem>,
) -> Result<Res<Vec<ObsSourceTestItemResult>>, AppError> {
    require_advanced(&state).await?;
    let mut results = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let mut result = run_obs_item_test(&state, item).await;
        result.index = index;
        results.push(result);
    }
    Ok(Res::ok(results))
}

/// 批量单项测试：错误捕获为 ok=false，不中断批量
pub(crate) async fn run_obs_item_test(
    state: &State<'_, AppState>,
    item: &ObsSourceTestItem,
) -> ObsSourceTestItemResult {
    let kind = item.kind.as_str();
    let mut result = ObsSourceTestItemResult {
        index: 0,
        kind: item.kind.clone(),
        ok: false,
        message: String::new(),
        elapsed_ms: 0,
        status_code: 0,
        series_count: None,
        auth_scheme: String::new(),
    };
    let trimmed_url = item.url.trim();
    if trimmed_url.is_empty() {
        result.message = "请先填写 API 地址".into();
        return result;
    }
    if let Err(e) = url::Url::parse(trimmed_url) {
        result.message = format!("API 地址非法: {e}");
        return result;
    }
    if !matches!(kind, "metrics" | "tracing") {
        result.message = format!("kind 仅支持 metrics/tracing，收到: {kind}");
        return result;
    }
    // 已保存源（`id` 指定源；缺省取该类型默认源）：Token 留空时沿用其 token（与保存语义一致）；
    // 出网开关未随草稿下发时也以它为准——否则探测结果会与真实查询口径不一致（见 task-63）
    let kind_key = if kind == "metrics" {
        OBS_SOURCE_KIND_METRIC
    } else {
        OBS_SOURCE_KIND_TRACE
    };
    let saved_po = if item.token.as_deref().map(str::trim).map_or(true, |t| t.is_empty())
        || item.allow_intranet.is_none()
    {
        match item.id {
            Some(id) => state
                .obs_source_mapper
                .get_by_id(id)
                .await
                .ok()
                .flatten()
                .filter(|po| po.kind == kind_key),
            None => resolve_obs_source(&*state.obs_source_mapper, kind_key, "")
                .await
                .ok(),
        }
    } else {
        None
    };
    // 「允许访问内网地址」口径：草稿显式带值优先 → 沿用已保存源 → 历史缺省（放行）。
    // 不再硬编码 `true`：那会让设置页开关对探测与真实查询都形同虚设。
    let probe_allow_intranet = item
        .allow_intranet
        .or(saved_po.as_ref().map(|po| po.allow_intranet))
        .unwrap_or(true);
    let token = match item.token.as_deref().map(str::trim) {
        Some(t) if !t.is_empty() => t.to_string(),
        _ => match &saved_po {
            Some(po) if !po.token.trim().is_empty() => {
                credential_crypto::decrypt(&state.data_dir, &po.token).unwrap_or_default()
            }
            _ => String::new(),
        },
    };
    let started = std::time::Instant::now();
    if kind == "metrics" {
        let provider = crate::config::prometheus_metric_provider::PrometheusMetricProvider::new(
            trimmed_url.to_string(),
            if token.is_empty() { None } else { Some(token) },
            crate::config::http_egress::parse_allowlist(&item.allowlist),
            probe_allow_intranet,
            crate::config::prometheus_metric_provider::QueryApi::from_config(
                item.api_type.as_deref().unwrap_or(""),
            ),
            crate::config::prometheus_metric_provider::AuthScheme::from_config(
                item.auth_scheme.as_deref().unwrap_or("bearer"),
            ),
            Some(item.series_path.clone().unwrap_or_default()),
        );
        match provider.test_connection().await {
            Ok(report) => {
                result.ok = true;
                result.elapsed_ms = report.elapsed_ms;
                result.status_code = 200;
                result.series_count = Some(report.series_count);
                result.auth_scheme = report.auth_scheme.clone();
                let scheme = if report.auth_scheme.is_empty() {
                    String::new()
                } else {
                    format!("（{}）", report.auth_scheme)
                };
                result.message = format!(
                    "查询成功：耗时 {}ms，返回 {} 条序列{scheme}",
                    report.elapsed_ms, report.series_count
                );
            }
            Err(message) => {
                result.message = message;
            }
        }
    } else {
        let allowlist = crate::config::http_egress::parse_allowlist(&item.allowlist);
        // 需求 4：链路源只保留标准 Jaeger HTTP API。探测端点用标准服务列表 `/api/services`：
        // 真例根地址 `/` 也返回 200（SPA 首页 text/html），只看 2xx 会把任意 HTTP 站点判成「连通正常」
        let probe_url = trace_probe_url(trimmed_url);
        let fetch_result = trace_fetch(&probe_url, &allowlist, probe_allow_intranet, &token).await;
        match fetch_result {
            Ok((status, body, scheme)) => {
                result.elapsed_ms = started.elapsed().as_millis() as u64;
                result.status_code = status;
                result.auth_scheme = scheme;
                if (200..300).contains(&status) {
                    result.ok = true;
                    result.message =
                        format!("连通正常：HTTP {}，耗时 {}ms", status, result.elapsed_ms);
                } else {
                    // 展示端点自己的错误信息（业务封装的参数约束常在响应体里）
                    let excerpt: String = body.chars().take(160).collect();
                    result.message = format!(
                        "已连通但返回 HTTP {}，耗时 {}ms，响应片段: {excerpt}",
                        status, result.elapsed_ms
                    );
                }
            }
            Err(e) => {
                result.message = format!("{e}");
            }
        }
    }
    result
}

/// 链路查询请求公共助手：先 Bearer，401/403 换 Token scheme 重试
/// （业务网关鉴权 scheme 未定稿前的兼容策略）；无 Token 时不带鉴权头。
/// 返回 (HTTP 状态码, 响应体, 实际鉴权 scheme："", "Bearer" / "Token")
async fn trace_fetch(
    url: &str,
    allowlist: &[String],
    allow_intranet: bool,
    token: &str,
) -> Result<(u16, String, String), AppError> {
    if token.is_empty() {
        let (status, body) = crate::config::http_egress::fetch_text(
            url,
            allowlist,
            allow_intranet,
            None,
            Some(crate::config::http_egress::HTTP_MAX_QUERY_RESPONSE_BYTES),
        )
        .await?;
        Ok((status, body, String::new()))
    } else {
        let (first, body) = crate::config::http_egress::fetch_text(
            url,
            allowlist,
            allow_intranet,
            Some(("Bearer", token)),
            Some(crate::config::http_egress::HTTP_MAX_QUERY_RESPONSE_BYTES),
        )
        .await?;
        if first == 401 || first == 403 {
            let (retry, body) = crate::config::http_egress::fetch_text(
                url,
                allowlist,
                allow_intranet,
                Some(("Token", token)),
                Some(crate::config::http_egress::HTTP_MAX_QUERY_RESPONSE_BYTES),
            )
            .await?;
            Ok((retry, body, "Token".to_string()))
        } else {
            Ok((first, body, "Bearer".to_string()))
        }
    }
}

// ─── 链路结构化搜索（标准/业务封装自适应） ─────────────────────────

/// 结构化链路查询参数（自然语言由智能体填充；高级表单手填同一结构）
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsTraceSearchParams {
    /// 服务名（可空：不填查全部服务）
    pub service: Option<String>,
    /// 操作/接口名（可选）
    pub operation: Option<String>,
    /// 结果状态过滤："all" | "error" | "success"
    pub state: Option<String>,
    /// 最小耗时（毫秒，可选）
    pub min_duration_ms: Option<u64>,
    /// 返回条数（可选，默认 15，上限 100）
    pub limit: Option<u32>,
    /// 回看窗口（分钟，可选，默认 30）；`start_ms`/`end_ms` 齐备时不生效
    pub lookback_minutes: Option<u64>,
    /// 精确 traceId（可选，优先于其他条件）
    pub trace_id: Option<String>,
    /// 时间范围起点（Unix 毫秒，可选；与 `end_ms` 齐备时优先于 `lookback_minutes`）
    pub start_ms: Option<u64>,
    /// 时间范围终点（Unix 毫秒，可选；与 `start_ms` 齐备时优先于 `lookback_minutes`）
    pub end_ms: Option<u64>,
}

/// 链路查询回看窗口上限（分钟，1 天）：防 LLM 传入巨值导致换算溢出
pub const MAX_TRACE_LOOKBACK_MINUTES: u64 = 1440;
/// 链路查询 minDurationMs 上限（1 天）：毫秒→微秒换算前的限幅
pub const MAX_TRACE_MIN_DURATION_MS: u64 = 86_400_000;

/// 链路源连通性探测地址：标准 Jaeger 的**服务列表**端点 `GET {base}/api/services`。
///
/// 不用根地址 `/`：真例的根地址返回 200 + `text/html`（SPA 首页 4490B），只按 2xx 判定
/// 会把任意 HTTP 站点（甚至 Prometheus 端口）判成「链路源连通正常」。`/api/services`
/// 是标准 Jaeger HTTP API，非 Jaeger 服务会以非 2xx 或非 JSON 响应暴露出来。
fn trace_probe_url(base: &str) -> String {
    format!("{}/api/services", base.trim().trim_end_matches('/'))
}

/// 按标准 Jaeger HTTP API 约定把结构化参数转为实际请求（需求 4：链路源只保留标准协议）：
/// service/operation/start/end(微秒)/minDuration(**Go duration 字符串**，如 `1500ms`)/
/// `tags={"error":"true"}`（仅 state=error 时）/limit；
/// `trace_id` 有值时按 `GET {base}/api/traces/{traceId}` 精确查询（**复数**端点），不要求 service。
/// 时间范围：`start_ms`/`end_ms` 齐备（且 end > start）时优先于 `lookback_minutes`。
/// `state`：大小写/空白归一后 `error` → 只看失败；`all`/缺省/未知值 → 不过滤；
/// **`success` → Validation 拒绝**（Jaeger 的 tags 只能正向过滤「存在该标签且值相等」，
/// 无法表达「非 error」；正常链路不打 error 标签，`error=false` 只会返回空列表 = 假成功）。
///
/// 单位与端点口径以本地真例（Jaeger all-in-one，`:16686`）curl 复核：
/// ① `minDuration` 发裸数字被拒（400 `time: missing unit in duration "1000"`），必须带 Go 单位；
/// ② 单数 `/api/trace/{id}` 返回 **200 + text/html**（SPA 首页 4490B）而非 JSON，会在状态码检查处被放行；
/// ③ `tags={"error":"false"}` 对 `otel.status_code=OK`（未打 error 标签）的种子 span 返回 0 条；
/// 单测见本文件 `protocol_url_tests`。
///
/// 输入健壮性：LLM/表单可能传入任意大的数值（debug 下算术溢出会 panic），
/// 故所有换算走 `saturating_mul`，并对 lookback（≤1440 分钟）与 minDuration（≤1 天）限幅；
/// `trace_id` 仅允许 `[A-Za-z0-9_-]`（非法即 Validation 错误），拼 URL 前再做一次编码。
/// 返回 (url, method, 额外头, POST body)
#[allow(clippy::type_complexity)]
pub fn build_trace_request(
    base: &str,
    q: &OpsTraceSearchParams,
) -> Result<(String, String, Vec<(String, String)>, Option<String>), AppError> {
    let base = base.trim_end_matches('/');
    let (start_us, end_us) = match (q.start_ms, q.end_ms) {
        (Some(start), Some(end)) if end > start => {
            (start.saturating_mul(1000), end.saturating_mul(1000))
        }
        _ => {
            // lookbackMinutes 限幅 ≤1440（1 天），避免巨值换算溢出
            let lookback_minutes = q
                .lookback_minutes
                .unwrap_or(30)
                .clamp(1, MAX_TRACE_LOOKBACK_MINUTES);
            let now_s = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            (
                now_s
                    .saturating_sub(lookback_minutes.saturating_mul(60))
                    .saturating_mul(1_000_000),
                now_s.saturating_mul(1_000_000),
            )
        }
    };
    let limit = q.limit.unwrap_or(15).clamp(1, 100);
    // state 归一：大小写不敏感、去首尾空白（` Success ` 与 `success` 同判）
    let state = q.state.as_deref().unwrap_or("all").trim().to_ascii_lowercase();
    // state=success **显式拒绝**，不透传也不静默忽略：Jaeger 的 `tags` 只能按标签**正向**过滤
    // （「存在该标签且值相等」），没有服务端「非 error」语义；正常链路通常根本不打 `error`
    // 标签，发 `tags={"error":"false"}` 只会得到空列表（真例 v1.76.0 实测：`otel.status_code=OK`
    // 的种子 span 用 error=false 查不到），那等于「假装能按成功过滤」。
    if state == "success" {
        return Err(AppError::Validation(
            "状态过滤 state=success 不受支持：Jaeger 只能按标签正向过滤，无法筛选「未标记失败」的链路；\
             正常链路通常不带 error 标签，发 tags={\"error\":\"false\"} 只会返回空列表。\
             请改用 state=error 只看失败，或省略 state 查全部。"
                .into(),
        ));
    }
    if let Some(tid) = q.trace_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        // TraceID 白名单校验：非法字符既可能破坏 URL 结构，也可能是注入尝试
        if !tid
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(AppError::Validation(
                "traceId 仅允许字母、数字、连字符与下划线".into(),
            ));
        }
        return Ok((
            // 复数端点：单数 `/api/trace/{id}` 在真例上返回 200 + text/html（SPA 首页），
            // 会被上层的 `status != 200` 检查放行，最终变成 JSON 解析失败
            format!("{base}/api/traces/{}", urlencoding_encode(tid)),
            "get".to_string(),
            Vec::new(),
            None,
        ));
    }
    let service = q.service.as_deref().unwrap_or("").trim();
    if service.is_empty() {
        return Err(AppError::Validation(
            "标准 Jaeger 查询需要服务名（service）".into(),
        ));
    }
    let mut qs = vec![format!("service={}", urlencoding_encode(service))];
    if let Some(op) = q.operation.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        qs.push(format!("operation={}", urlencoding_encode(op)));
    }
    qs.push(format!("start={start_us}"));
    qs.push(format!("end={end_us}"));
    // minDurationMs 限幅 ≤1 天。Jaeger 的 minDuration 是 Go duration 字符串
    // （真例实测裸数字 → 400 `time: missing unit in duration "1000"`），故发 `{ms}ms`；
    // 毫秒与 Go 的 ms 单位一一对应，不做微秒换算（本站不接受微秒裸值）
    if let Some(ms) = q.min_duration_ms.filter(|ms| *ms > 0) {
        let ms = ms.min(MAX_TRACE_MIN_DURATION_MS);
        qs.push(format!("minDuration={ms}ms"));
    }
    // state=error → 只看失败；all/缺省/未知值不过滤（success 已在上方显式拒绝，不做透传）
    if state == "error" {
        qs.push(format!("tags={}", urlencoding_encode(r#"{"error":"true"}"#)));
    }
    qs.push(format!("limit={limit}"));
    let url = format!("{base}/api/traces?{}", qs.join("&"));
    Ok((url, "get".to_string(), Vec::new(), None))
}

/// 最小 URL 编码（保留字母数字与 -_.~）
fn urlencoding_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// 链路搜索返回：原始响应（前端按 Jaeger/业务封装形状自适应解析）
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsTraceSearchVo {
    pub raw: String,
    pub truncated: bool,
    pub elapsed_ms: u64,
    pub auth_scheme: String,
    /// 实际请求的 URL/参数说明（调试用）
    pub request_url: String,
}

/// 链路结构化搜索（高级）：标准 Jaeger / 业务封装端点自适应；鉴权 Bearer→Token 兼容
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_trace_search(
    state: State<'_, AppState>,
    req: OpsTraceSearchParams,
    // 源编码（可选）：缺省/空串 = 默认链路源；传不存在的编码直接报错列出可用编码
    code: Option<String>,
) -> Result<Res<OpsTraceSearchVo>, AppError> {
    require_advanced(&state).await?;
    let rt = read_obs_source_runtime(
        &*state.obs_source_mapper,
        &state.data_dir,
        &state.secret_key_mapper,
        OBS_SOURCE_KIND_TRACE,
        code.as_deref().unwrap_or(""),
    )
    .await
    .map_err(AppError::Validation)?;
    let base = rt.po.base_url.trim().trim_end_matches('/').to_string();
    // 「允许访问内网地址」取**源自身配置**（与指标源同口径）；不再硬编码 true
    let allow_intranet = rt.po.allow_intranet;
    let token = rt.token;
    let allowlist = rt.allowlist;
    let (url, method, extra_headers, body) = build_trace_request(&base, &req)?;
    let raw_headers: Vec<(&str, &str)> =
        extra_headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let body_ref = body.as_deref();
    let (status, resp, scheme) = trace_fetch_with(
        &url,
        method.as_str(),
        &raw_headers,
        body_ref,
        &allowlist,
        allow_intranet,
        &token,
    )
    .await?;
    if status != 200 {
        let excerpt: String = resp.chars().take(200).collect();
        return Err(AppError::Business(format!(
            "链路查询返回 HTTP {status}，响应片段: {excerpt}"
        )));
    }
    let truncated = resp.len() > 400_000;
    let raw: String = if truncated {
        resp.chars().take(400_000).collect()
    } else {
        resp
    };
    Ok(Res::ok(OpsTraceSearchVo {
        raw,
        truncated,
        elapsed_ms: 0,
        auth_scheme: scheme,
        request_url: if url.len() > 300 {
            url.chars().take(300).collect()
        } else {
            url
        },
    }))
}

/// 链路服务列表返回
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsTraceServicesVo {
    /// 服务名列表
    pub services: Vec<String>,
    /// 数据源是否提供服务列表接口：标准 Jaeger 恒为 true（需求 4 收敛后无业务封装分支）
    pub supported: bool,
    /// 耗时（毫秒）
    pub elapsed_ms: u64,
    /// 实际鉴权 scheme："Bearer" / "Token" / ""（无鉴权）
    pub auth_scheme: String,
    /// 实际请求 URL（截断 300）
    pub request_url: String,
}

/// 链路服务列表（高级）：标准 Jaeger → GET {base}/api/services
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_trace_services(
    state: State<'_, AppState>,
    // 源编码（可选）：缺省/空串 = 默认链路源；传不存在的编码直接报错列出可用编码
    code: Option<String>,
) -> Result<Res<OpsTraceServicesVo>, AppError> {
    require_advanced(&state).await?;
    let rt = read_obs_source_runtime(
        &*state.obs_source_mapper,
        &state.data_dir,
        &state.secret_key_mapper,
        OBS_SOURCE_KIND_TRACE,
        code.as_deref().unwrap_or(""),
    )
    .await
    .map_err(AppError::Validation)?;
    let base = rt.po.base_url.trim().trim_end_matches('/').to_string();
    // 「允许访问内网地址」取**源自身配置**（与指标源同口径）；不再硬编码 true
    let allow_intranet = rt.po.allow_intranet;
    let token = rt.token;
    let allowlist = rt.allowlist;
    let url = format!("{base}/api/services");
    let t0 = std::time::Instant::now();
    let (status, resp, scheme) =
        trace_fetch_with(&url, "get", &[], None, &allowlist, allow_intranet, &token).await?;
    let elapsed = t0.elapsed().as_millis() as u64;
    if status != 200 {
        let excerpt: String = resp.chars().take(200).collect();
        return Err(AppError::Business(format!(
            "服务列表接口返回 HTTP {status}，响应片段: {excerpt}"
        )));
    }
    let services = parse_trace_services(&resp);
    Ok(Res::ok(OpsTraceServicesVo {
        services,
        supported: true,
        elapsed_ms: elapsed,
        auth_scheme: scheme,
        request_url: if url.len() > 300 {
            url.chars().take(300).collect()
        } else {
            url
        },
    }))
}

/// 服务列表解析：兼容 {"data":["svc",..]} / 顶层数组 / {"data":[{"serviceName"|"name":..}]}
fn parse_trace_services(resp: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(resp) else {
        return vec![];
    };
    let arr = v
        .get("data")
        .and_then(|d| d.as_array())
        .or_else(|| v.as_array());
    let mut out: Vec<String> = arr
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    if let Some(s) = x.as_str() {
                        Some(s.to_string())
                    } else {
                        x.get("serviceName")
                            .or_else(|| x.get("name"))
                            .and_then(|s| s.as_str())
                            .map(str::to_string)
                    }
                })
                .filter(|s| !s.trim().is_empty())
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out.dedup();
    out
}

/// 带「模板自定义头 + 请求体」的链路请求：先 Bearer，401/403 换 Token scheme 重试。
/// `allow_intranet` 由**调用方传入该链路源自身的配置**（不再硬编码 true：那会让
/// 设置页的「允许访问内网地址」开关对链路查询/服务清单形同虚设）。
async fn trace_fetch_with(
    url: &str,
    method: &str,
    extra_headers: &[(&str, &str)],
    body: Option<&str>,
    allowlist: &[String],
    allow_intranet: bool,
    token: &str,
) -> Result<(u16, String, String), AppError> {
    use crate::config::http_egress::HTTP_MAX_QUERY_RESPONSE_BYTES;
    let is_post = method == "post_json";
    async fn one_fetch(
        scheme: Option<(&str, &str)>,
        url: &str,
        extra_headers: &[(&str, &str)],
        body: Option<&str>,
        is_post: bool,
        allowlist: &[String],
        allow_intranet: bool,
    ) -> Result<(u16, String), AppError> {
        crate::config::http_egress::fetch_json_request(
            url,
            extra_headers,
            if is_post { body } else { None },
            allowlist,
            allow_intranet,
            scheme,
            Some(HTTP_MAX_QUERY_RESPONSE_BYTES),
        )
        .await
    }
    if token.is_empty() {
        let (status, resp) = one_fetch(None, url, extra_headers, body, is_post, allowlist, allow_intranet).await?;
        Ok((status, resp, String::new()))
    } else {
        let (first, resp) = one_fetch(
            Some(("Bearer", token)),
            url,
            extra_headers,
            body,
            is_post,
            allowlist,
            allow_intranet,
        )
        .await?;
        if first == 401 || first == 403 {
            let (retry, resp) = one_fetch(
                Some(("Token", token)),
                url,
                extra_headers,
                body,
                is_post,
                allowlist,
                allow_intranet,
            )
            .await?;
            Ok((retry, resp, "Token".to_string()))
        } else {
            Ok((first, resp, "Bearer".to_string()))
        }
    }
}

/// 链路查询原始响应最大字符数（超出截断并标注）
pub(crate) const TRACE_RESPONSE_MAX_CHARS: usize = 400_000;

/// 链路查询（可观测 handler 的 queryTraces 共用实现）：
/// 读全局链路源配置 → 标准 Jaeger 请求 → 解析为 JSON。
pub(crate) async fn query_traces_json(
    mapper: &dyn crab_storage::ObsSourceMapper,
    data_dir: &std::path::Path,
    secret_mapper: &Arc<dyn crab_storage::SecretKeyMapper>,
    source_code: &str,
    params: &OpsTraceSearchParams,
) -> Result<serde_json::Value, String> {
    // `source_code` 空 = 默认链路源（编码 default，缺省取最早创建的源）
    let rt = read_obs_source_runtime(mapper, data_dir, secret_mapper, OBS_SOURCE_KIND_TRACE, source_code)
        .await?;
    let base = rt.po.base_url.trim().trim_end_matches('/').to_string();
    // 「允许访问内网地址」取**源自身配置**（与指标源同口径）；不再硬编码 true
    let allow_intranet = rt.po.allow_intranet;
    let token = rt.token;
    let allowlist = rt.allowlist;
    let (url, method, extra_headers, body) =
        build_trace_request(&base, params).map_err(|e| e.to_string())?;
    let raw_headers: Vec<(&str, &str)> = extra_headers
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let (status, resp, _scheme) = trace_fetch_with(
        &url,
        method.as_str(),
        &raw_headers,
        body.as_deref(),
        &allowlist,
        allow_intranet,
        &token,
    )
    .await
    .map_err(|e| e.to_string())?;
    if status != 200 {
        let excerpt: String = resp.chars().take(200).collect();
        return Err(format!("链路查询返回 HTTP {status}，响应片段: {excerpt}"));
    }
    Ok(parse_trace_query_response(&resp))
}

/// 解析链路查询响应：识别出 traces 数组（`data` 数组或顶层数组）→ 包装为
/// `{count, truncated, traces}`；JSON 但结构无法识别 → `{truncated, raw}`；
/// 非 JSON → `{truncated, rawText}`。
pub fn parse_trace_query_response(body: &str) -> serde_json::Value {
    let truncated = body.chars().count() > TRACE_RESPONSE_MAX_CHARS;
    let text: String = if truncated {
        body.chars().take(TRACE_RESPONSE_MAX_CHARS).collect()
    } else {
        body.to_string()
    };
    match serde_json::from_str::<serde_json::Value>(&text) {
        Ok(v) => {
            let traces = v
                .get("data")
                .and_then(|d| d.as_array())
                .cloned()
                .or_else(|| v.as_array().cloned());
            match traces {
                Some(arr) => serde_json::json!({
                    "count": arr.len(),
                    "truncated": truncated,
                    "traces": arr,
                }),
                None => serde_json::json!({ "truncated": truncated, "raw": v }),
            }
        }
        Err(_) => serde_json::json!({ "truncated": truncated, "rawText": text }),
    }
}

/// 指标源探测返回（可观测管理「调用一次」）
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsMetricProbeVo {
    /// HTTP 状态码
    pub status_code: u16,
    /// 耗时（毫秒）
    pub elapsed_ms: u64,
    /// 实际鉴权 scheme："Bearer" / "Token" / ""（无鉴权）
    pub auth_scheme: String,
    /// 响应体（截断 20000 字符）
    pub body: String,
    /// 是否被截断
    pub truncated: bool,
}

/// 指标源探测（高级）：按表单当前值（Token 留空沿用已保存，与批量测试一致）
/// GET 一次最小查询（缺省 vector(1)，可自定义），返回真实响应（截断），
/// 供用户在 JSON 树上点选「序列数组路径」完成映射 —— 无需先保存配置
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_metric_probe(
    state: State<'_, AppState>,
    item: ObsSourceTestItem,
    query: Option<String>,
    // 源编码（可选）：`item.token` 未填时按它取已保存源的 token；缺省/空串 = 默认源
    code: Option<String>,
) -> Result<Res<OpsMetricProbeVo>, AppError> {
    require_advanced(&state).await?;
    use crate::config::prometheus_metric_provider::{AuthScheme, QueryApi};
    let url = item.url.trim().to_string();
    if url.is_empty() {
        return Err(AppError::Validation("请先填写来源地址".into()));
    }
    url::Url::parse(&url).map_err(|e| AppError::Validation(format!("API 地址非法: {e}")))?;
    // 已保存指标源：`item.id` 优先，其次顶层 `code`，最后默认源。
    // Token 留空沿用它的 token（与批量测试一致）；出网开关未随草稿下发时也以它为准。
    let saved_po = if item.token.as_deref().map(str::trim).map_or(true, |t| t.is_empty())
        || item.allow_intranet.is_none()
    {
        match item.id {
            Some(id) => state
                .obs_source_mapper
                .get_by_id(id)
                .await
                .ok()
                .flatten()
                .filter(|po| po.kind == OBS_SOURCE_KIND_METRIC),
            None => resolve_obs_source(
                &*state.obs_source_mapper,
                OBS_SOURCE_KIND_METRIC,
                code.as_deref().unwrap_or(""),
            )
            .await
            .ok(),
        }
    } else {
        None
    };
    // 「允许访问内网地址」：草稿显式带值 → 已保存源 → 历史缺省（放行）
    let probe_allow_intranet = item
        .allow_intranet
        .or(saved_po.as_ref().map(|po| po.allow_intranet))
        .unwrap_or(true);
    let token = match item.token.as_deref() {
        Some(t) if !t.is_empty() => t.to_string(),
        _ => match &saved_po {
            Some(po) if !po.token.trim().is_empty() => {
                credential_crypto::decrypt(&state.data_dir, &po.token).unwrap_or_default()
            }
            _ => String::new(),
        },
    };
    let api = QueryApi::from_config(item.api_type.as_deref().unwrap_or(""));
    let auth_scheme_cfg = item.auth_scheme.as_deref().unwrap_or("bearer");
    let promql = query
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .unwrap_or("vector(1)");
    let encoded: String = url::form_urlencoded::byte_serialize(promql.as_bytes()).collect();
    let base = url.trim_end_matches('/').to_string();
    let target = match api {
        QueryApi::Native => format!("{base}/api/v1/query?query={encoded}"),
        QueryApi::Custom => {
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            format!(
                "{}{}promql={encoded}&start={}&end={}&step=60",
                base,
                if base.contains('?') { "&" } else { "?" },
                now_ms.saturating_sub(5 * 60 * 1000),
                now_ms
            )
        }
    };
    // 鉴权：Bearer（按配置）/ 无（历史值 token 已并入 Bearer）
    let auth: Option<(&str, &str)> =
        if token.is_empty()
            || api == QueryApi::Custom && AuthScheme::from_config(auth_scheme_cfg) == AuthScheme::None
        {
            None
        } else {
            Some(("Bearer", token.as_str()))
        };
    let allow = crate::config::http_egress::parse_allowlist(&item.allowlist);
    let started = std::time::Instant::now();
    let (mut status, mut body) = crate::config::http_egress::fetch_text(
        &target,
        &allow,
        probe_allow_intranet,
        auth,
        Some(crate::config::http_egress::HTTP_MAX_QUERY_RESPONSE_BYTES),
    )
    .await?;
    let mut scheme = if auth.is_some() { "Bearer".to_string() } else { String::new() };
    // 业务网关鉴权 scheme 兼容：401/403 自动换 Token scheme 重试（与链路查询一致）
    if matches!(status, 401 | 403) && !token.is_empty() {
        let (retry_status, retry_body) = crate::config::http_egress::fetch_text(
            &target,
            &allow,
            probe_allow_intranet,
            Some(("Token", token.as_str())),
            Some(crate::config::http_egress::HTTP_MAX_QUERY_RESPONSE_BYTES),
        )
        .await?;
        status = retry_status;
        body = retry_body;
        scheme = "Token".to_string();
    }
    let elapsed_ms = started.elapsed().as_millis() as u64;
    let truncated = body.chars().count() > 20_000;
    let body: String = body.chars().take(20_000).collect();
    Ok(Res::ok(OpsMetricProbeVo {
        status_code: status,
        elapsed_ms,
        auth_scheme: scheme,
        body,
        truncated,
    }))
}

// ─── 查询控制台（可观测管理「实用页面」） ───────────────────────────

/// Ad-hoc 指标查询（高级）：按已保存的全局指标源执行 PromQL。
/// 原生：rangeMinutes 缺省走 /api/v1/query 即时查询，传入则走 query_range；
/// 业务封装：统一走 query_range（缺省近 5 分钟）。limit 限制序列数（默认 20，上限 100）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_metric_query(
    state: State<'_, AppState>,
    query: String,
    range_minutes: Option<u64>,
    step_secs: Option<u64>,
    limit: Option<usize>,
    // 源编码（可选）：缺省/空串 = 默认源；传不存在的编码直接报错列出可用编码
    code: Option<String>,
) -> Result<Res<Vec<crate::config::prometheus_metric_provider::MetricSeries>>, AppError> {
    require_advanced(&state).await?;
    let series = query_metric_series(
        &*state.obs_source_mapper,
        &state.data_dir,
        &state.secret_key_mapper,
        // 控制台缺省查默认源；看板按 code 指定多源之一
        code.as_deref().unwrap_or(""),
        query.trim(),
        range_minutes,
        step_secs,
        // limit 0 = 不限制（控制台全量展示，前端滚动渲染；响应体有 16MB 出网上限兜底）
        Some(limit.unwrap_or(0)),
    )
    .await
    .map_err(AppError::Business)?;
    Ok(Res::ok(series))
}

/// 外部指标源配置快照（命令与可观测 handler 共用）
#[derive(Debug, Clone)]
pub(crate) struct MetricSourceConfig {
    /// 数据源根地址（原生 Prometheus 为 base；业务封装为完整 query 端点）
    pub base_url: String,
    /// 解密后的 Token（未配置为空串）
    pub token: String,
    /// 出网白名单原始串
    pub allowlist: String,
    /// 查询 API 形态：prometheus（原生）/ custom（业务封装）
    pub api_type: String,
    /// 鉴权方式：none / bearer
    pub auth_scheme: String,
    /// 业务封装序列数组映射路径（空 = 缺省 data）
    pub series_path: String,
    /// 标签发现查询原始串（一行一个 PromQL；空 = 内置默认 `up`）
    pub tag_queries: String,
    /// 「允许访问内网地址」（源配置）：出网开关随快照传递，构建 Provider 时直接读它，
    /// 不得在 Provider 构造处写死（task-63：「配置假装生效」）
    pub allow_intranet: bool,
}

// ─── 可观测数据源（指标源 / 链路源）配置解析 ─────────────────────
//
// 配置真相源为 `ops_obs_source` 表（多源清单，见 `crate::commands::ops::obs_source_commands`），
// 旧单条 `system_config[opsMetricSource*]` / `[opsTraceSource*]` 仅由迁移一次性搬到表里（保留兜底，不再读写）。

/// 默认源编码（存量配置迁移生成的记录编码）：未显式指定 code 时用它
pub(crate) const DEFAULT_OBS_SOURCE_CODE: &str = "default";
/// 源类型：指标源
pub(crate) const OBS_SOURCE_KIND_METRIC: &str = "metric";
/// 源类型：链路源
pub(crate) const OBS_SOURCE_KIND_TRACE: &str = "trace";

/// 源类型中文名（错误信息用）
pub(crate) fn obs_kind_label(kind: &str) -> &'static str {
    if kind == OBS_SOURCE_KIND_TRACE {
        "链路源"
    } else {
        "指标源"
    }
}

/// 可观测源运行时配置：行记录 + 解密 token + 解析后的出网白名单
pub(crate) struct ObsSourceRuntime {
    pub po: crab_storage::ObsSourcePo,
    pub token: String,
    pub allowlist: Vec<String>,
}

/// 按编码解析源记录：
/// - `code` 空 → 默认源（编码 `default`；该编码不存在时取该类型最早创建的一条）
/// - `code` 非空 → 精确匹配（大小写不敏感）；不存在直接报错
///
/// 返回的源地址为空时同样报错（未配置完成的源不可用于查询）。
pub(crate) async fn resolve_obs_source(
    mapper: &dyn crab_storage::ObsSourceMapper,
    kind: &str,
    code: &str,
) -> Result<crab_storage::ObsSourcePo, String> {
    let label = obs_kind_label(kind);
    let code = code.trim();
    let po = if code.is_empty() {
        match mapper
            .select_by_code(kind, DEFAULT_OBS_SOURCE_CODE)
            .await
            .map_err(|e| e.to_string())?
        {
            Some(po) => Some(po),
            None => mapper
                .select_first_by_kind(kind)
                .await
                .map_err(|e| e.to_string())?,
        }
        .ok_or_else(|| {
            format!("未配置{label}：请先在「系统配置 → 运维配置 → 采集」中添加并保存")
        })?
    } else {
        match mapper
            .select_by_code(kind, code)
            .await
            .map_err(|e| e.to_string())?
        {
            Some(po) => po,
            None => {
                // 明确报错并列出可用编码：绝不静默回退默认源（工具/看板按 code 指定源）
                let mut codes: Vec<String> = mapper
                    .select_all(Some(kind))
                    .await
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .map(|po| po.code)
                    .collect();
                codes.sort();
                let available = if codes.is_empty() {
                    "（该类型暂无可用编码）".to_string()
                } else {
                    codes.join(", ")
                };
                return Err(format!(
                    "未找到编码为 {code} 的{label}；可用编码：{available}"
                ));
            }
        }
    };
    if po.base_url.trim().is_empty() {
        return Err(format!("{label} {} 未填写地址，请先保存配置", po.code));
    }
    Ok(po)
}

/// 解析源并解密 token / 白名单（`code` 空 = 默认源）
pub(crate) async fn read_obs_source_runtime(
    mapper: &dyn crab_storage::ObsSourceMapper,
    data_dir: &std::path::Path,
    secret_mapper: &Arc<dyn crab_storage::SecretKeyMapper>,
    kind: &str,
    code: &str,
) -> Result<ObsSourceRuntime, String> {
    let po = resolve_obs_source(mapper, kind, code).await?;
    let token = if po.token.trim().is_empty() {
        String::new()
    } else {
        let decrypted = credential_crypto::decrypt(data_dir, &po.token).unwrap_or_default();
        // just-in-time：token 里若存的是 `${name}` 占位符，在此刻解析成真实密钥，
        // 只用于本次查询；明文 token 命中快速路径（不查密钥库），老路径行为不变。
        crate::config::secret_placeholders::resolve(secret_mapper, &decrypted).await?
    };
    let allowlist = crate::config::http_egress::parse_allowlist(&po.allowlist);
    Ok(ObsSourceRuntime {
        po,
        token,
        allowlist,
    })
}

/// 指标源配置（Provider 构建用；`code` 空 = 默认源）。
/// 返回 (源记录, Provider 配置快照) —— 源记录供上层回显编码/名称。
pub(crate) async fn read_metric_source_config(
    mapper: &dyn crab_storage::ObsSourceMapper,
    data_dir: &std::path::Path,
    secret_mapper: &Arc<dyn crab_storage::SecretKeyMapper>,
    code: &str,
) -> Result<(crab_storage::ObsSourcePo, MetricSourceConfig), String> {
    let rt = read_obs_source_runtime(mapper, data_dir, secret_mapper, OBS_SOURCE_KIND_METRIC, code)
        .await?;
    let cfg = MetricSourceConfig {
        base_url: rt.po.base_url.trim().to_string(),
        token: rt.token,
        allowlist: rt.po.allowlist.clone(),
        api_type: rt.po.api_type.trim().to_ascii_lowercase(),
        auth_scheme: rt.po.auth_scheme.trim().to_ascii_lowercase(),
        series_path: rt.po.series_path.clone(),
        tag_queries: rt.po.tag_queries.clone(),
        allow_intranet: rt.po.allow_intranet,
    };
    Ok((rt.po, cfg))
}

/// 按配置快照构建 Provider（命令与可观测 handler 共用）。
///
/// 快照里的 `allow_intranet` 就是源上的「允许访问内网地址」：此前 Provider 构造处把它
/// 硬编码成 `true`，导致设置页开关对指标查询/探测/标签深钻都不生效（"配置假装生效"，task-63）。
/// 现与链路路径同口径：一律读源配置。
pub(crate) fn build_metric_provider(
    cfg: &MetricSourceConfig,
) -> crate::config::prometheus_metric_provider::PrometheusMetricProvider {
    use crate::config::prometheus_metric_provider::{AuthScheme, PrometheusMetricProvider, QueryApi};
    PrometheusMetricProvider::new(
        cfg.base_url.trim().to_string(),
        if cfg.token.is_empty() {
            None
        } else {
            Some(cfg.token.clone())
        },
        crate::config::http_egress::parse_allowlist(&cfg.allowlist),
        cfg.allow_intranet,
        QueryApi::from_config(&cfg.api_type),
        AuthScheme::from_config(&cfg.auth_scheme),
        Some(cfg.series_path.trim().to_string()),
    )
}

/// PromQL 查询（外部指标源）：`limit` 为 `None` 时不限制（控制台全量展示）。
/// 命令 `ops_metric_query` 与可观测 handler 的 queryMetrics 共用同一实现。
pub(crate) async fn query_metric_series(
    mapper: &dyn crab_storage::ObsSourceMapper,
    data_dir: &std::path::Path,
    secret_mapper: &Arc<dyn crab_storage::SecretKeyMapper>,
    source_code: &str,
    promql: &str,
    range_minutes: Option<u64>,
    step_secs: Option<u64>,
    limit: Option<usize>,
) -> Result<Vec<crate::config::prometheus_metric_provider::MetricSeries>, String> {
    if promql.trim().is_empty() {
        return Err("请输入 PromQL 查询".into());
    }
    // `source_code` 空 = 默认指标源（编码 default，缺省取最早创建的源）
    let (_po, cfg) = read_metric_source_config(mapper, data_dir, secret_mapper, source_code).await?;
    // 出网开关随配置快照传入（此前 Provider 构造处硬编码 true → 指标查询忽略设置页开关）
    let provider = build_metric_provider(&cfg);
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let (start_ms, end_ms, step) = match range_minutes {
        Some(mins) => {
            let step = step_secs.unwrap_or(if mins <= 5 {
                15
            } else if mins <= 60 {
                60
            } else {
                300
            });
            (
                Some(now_ms.saturating_sub(mins.saturating_mul(60 * 1000))),
                Some(now_ms),
                step,
            )
        }
        None => (None, None, 60),
    };
    // provider 契约：`query_series(start, end, ...)` 的入参按**毫秒**解释（业务封装端点直接用毫秒），
    // 但原生 Prometheus 的 `/api/v1/query_range` 只接受 **Unix 秒**（或 RFC3339）；
    // 发毫秒会被判 bad_data（本地真例 Prometheus 3.15 实测：`exceeded maximum resolution of
    // 11,000 points per timeseries`）。故按协议分派单位：原生 → 秒，业务封装 → 保持毫秒。
    let (start_arg, end_arg) = match crate::config::prometheus_metric_provider::QueryApi::from_config(
        &cfg.api_type,
    ) {
        crate::config::prometheus_metric_provider::QueryApi::Native => {
            (start_ms.map(|v| v / 1000), end_ms.map(|v| v / 1000))
        }
        crate::config::prometheus_metric_provider::QueryApi::Custom => (start_ms, end_ms),
    };
    provider
        .query_series(promql, start_arg, end_arg, step, limit.unwrap_or(0))
        .await
}

// ─── 标签深钻（需求 3：采集指标源已有 tag 信息） ─────────────────────

/// 标签缓存 system_config key（JSON：`OpsMetricTagsVo`）
pub(crate) const METRIC_TAG_CACHE_KEY: &str = "opsMetricTagCache";

/// 指定源的标签缓存键：默认源沿用历史键 `opsMetricTagCache`（兼容既有缓存），
/// 其余源按编码区分 `opsMetricTagCache:<code>`，避免多源互相覆盖。
pub(crate) fn metric_tag_cache_key(code: &str) -> String {
    let code = code.trim().to_ascii_lowercase();
    if code.is_empty() || code == DEFAULT_OBS_SOURCE_CODE {
        METRIC_TAG_CACHE_KEY.to_string()
    } else {
        format!("{METRIC_TAG_CACHE_KEY}:{code}")
    }
}
/// 标签发现默认查询（通用 Prometheus 指标，不含任何业务专有指标名）
pub(crate) const TAG_DISCOVERY_DEFAULT_QUERY: &str = "up";
/// 最后兜底宽选择器：仅在全部配置查询都拿不到标签时才尝试（大源上可能 400，属预期）
pub(crate) const TAG_DISCOVERY_WIDE_QUERY: &str = r#"{__name__=~".+"}"#;

/// 解析标签发现查询配置：一行一个，兼容逗号分隔；去空、去重（**不设条数上限**）
pub fn parse_tag_queries(raw: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in raw.split(['\n', '\r', ',']) {
        let q = item.trim();
        if q.is_empty() || out.iter().any(|x| x == q) {
            continue;
        }
        out.push(q.to_string());
    }
    out
}

/// 有效发现查询列表：内置默认 `up` 前置 + 用户配置项（去重；用户列表为空时即默认列表）
pub fn effective_tag_queries(raw: &str) -> Vec<String> {
    let mut out = vec![TAG_DISCOVERY_DEFAULT_QUERY.to_string()];
    for q in parse_tag_queries(raw) {
        if !out.contains(&q) {
            out.push(q);
        }
    }
    out
}

/// 指标标签视图（标签名 + **全部**取值）
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsMetricLabelVo {
    /// 标签名（如 instance / job / env）
    pub name: String,
    /// 该标签的**全部**取值（无上限、去重后按字典序）
    pub values: Vec<String>,
    /// 该标签取值总数（additive：恒等于 `values.len()`，深钻不做任何截断）
    #[serde(default)]
    pub total_values: usize,
}

/// 指标标签深钻结果（缓存进 system_config）
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsMetricTagsVo {
    /// 刷新时间（本地时间，展示用）
    pub refreshed_at: String,
    /// 标签清单（全量）
    pub labels: Vec<OpsMetricLabelVo>,
    /// 标签名总数（additive：恒等于 `labels.len()`，深钻不做任何截断）
    #[serde(default)]
    pub total_labels: usize,
}

/// 解析 `GET {base}/api/v1/labels` 响应 → 标签名列表（容忍 `data` 数组/顶层数组/对象数组）
pub fn parse_metric_label_names(body: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let arr = v
        .get("data")
        .and_then(|d| d.as_array())
        .or_else(|| v.as_array());
    let mut out: Vec<String> = arr
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    x.as_str().map(str::to_string).or_else(|| {
                        x.get("name")
                            .or_else(|| x.get("label"))
                            .and_then(|s| s.as_str())
                            .map(str::to_string)
                    })
                })
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out.dedup();
    out
}

/// 解析 `GET {base}/api/v1/label/<name>/values` 响应 → 取值列表（去重，保留源顺序）
pub fn parse_metric_label_values(body: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let arr = v
        .get("data")
        .and_then(|d| d.as_array())
        .or_else(|| v.as_array());
    let mut seen = std::collections::HashSet::new();
    arr.map(|a| {
        a.iter()
            .filter_map(|x| x.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .filter(|s| seen.insert(s.to_string()))
            .map(str::to_string)
            .collect()
    })
    .unwrap_or_default()
}

/// 标签缓存时效（秒，30 分钟）：过期视为未缓存，由调用方主动刷新
pub(crate) const METRIC_TAG_CACHE_TTL_SECS: u64 = 30 * 60;

/// 标签缓存落库信封（在 `OpsMetricTagsVo` 外附加写入时间，供 TTL 判定）
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpsMetricTagCacheEntry {
    /// 写入时间（Unix 毫秒）
    cached_at_ms: u64,
    /// 标签深钻结果
    tags: OpsMetricTagsVo,
}

/// 当前 Unix 毫秒（标签缓存 TTL 判定用）
pub(crate) fn now_epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// 读取标签缓存：未缓存、解析失败或**已过期**（超过 [`METRIC_TAG_CACHE_TTL_SECS`]）
/// 均返回 None，调用方据此主动刷新（避免智能体长期读到陈旧标签）。
pub(crate) async fn read_metric_tags_cache(
    mapper: &dyn crab_storage::SystemConfigMapper,
    code: &str,
) -> Option<OpsMetricTagsVo> {
    let raw = read_system_config(mapper, &metric_tag_cache_key(code)).await?;
    if raw.trim().is_empty() {
        return None;
    }
    let entry: OpsMetricTagCacheEntry = serde_json::from_str(&raw).ok()?;
    let age_ms = now_epoch_ms().saturating_sub(entry.cached_at_ms);
    if age_ms > METRIC_TAG_CACHE_TTL_SECS.saturating_mul(1000) {
        return None;
    }
    Some(entry.tags)
}

/// 标准 Prometheus 协议下深钻标签名 + **全部**取值，并写入 system_config 缓存。
///
/// - 原生（prometheus）：`GET {base}/api/v1/labels` 取全部标签名（非内部标签优先），
///   **并发**逐个 `GET {base}/api/v1/label/<name>/values` 取全部取值，401/403 走 Bearer→Token 重试
/// - 业务封装（custom）：无标准 labels 接口，改为**从真实查询响应里提取标签**
///   （与指标控制台 `queryPromql` 同一条 Provider 查询链路，见 [`refresh_metric_tags_custom`]）
/// - 两条路径都写入同一缓存信封（TTL 见 [`METRIC_TAG_CACHE_TTL_SECS`]），语义一致
/// - **无任何上限/截断**：标签名与取值全量返回；`totalLabels` / `totalValues` 即实际全量
pub(crate) async fn refresh_metric_tags(
    obs_mapper: &dyn crab_storage::ObsSourceMapper,
    cache_mapper: &dyn crab_storage::SystemConfigMapper,
    data_dir: &std::path::Path,
    secret_mapper: &Arc<dyn crab_storage::SecretKeyMapper>,
    code: &str,
) -> Result<OpsMetricTagsVo, String> {
    use crate::config::prometheus_metric_provider::QueryApi;
    // `code` 空 = 默认指标源；标签缓存按源编码分开存，多源互不覆盖
    let (po, cfg) = read_metric_source_config(obs_mapper, data_dir, secret_mapper, code).await?;
    let labels = match QueryApi::from_config(&cfg.api_type) {
        QueryApi::Custom => refresh_metric_tags_custom(&cfg).await?,
        QueryApi::Native => refresh_metric_tags_native(&cfg).await?,
    };
    cache_metric_tags_result(cache_mapper, &po.code, labels).await
}

/// 原生 Prometheus：标准 labels 接口深钻标签名 + **并发**逐个取值（无上限、无截断）
async fn refresh_metric_tags_native(cfg: &MetricSourceConfig) -> Result<Vec<OpsMetricLabelVo>, String> {
    use futures_util::StreamExt;

    let base = cfg.base_url.trim().trim_end_matches('/').to_string();
    let allow = crate::config::http_egress::parse_allowlist(&cfg.allowlist);
    let token = cfg.token.trim().to_string();
    // 出网开关取源配置（此前 prometheus_get 内部写死 true）
    let allow_intranet = cfg.allow_intranet;

    let names_body = prometheus_get(
        &format!("{base}/api/v1/labels"),
        &allow,
        allow_intranet,
        &token,
    )
    .await?;
    let mut names = parse_metric_label_names(&names_body);
    // 非内部标签（不以 "__" 开头）优先，组内字典序；标签名全量处理，不截断
    names.sort_by(|a, b| {
        a.starts_with("__")
            .cmp(&b.starts_with("__"))
            .then_with(|| a.cmp(b))
    });

    // 并发度：CPU 并行度，上限 8（避免把指标源打满）；buffer_unordered 结果顺序不稳定，
    // 收齐后按标签名重新排序，保证返回稳定
    let concurrency = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .clamp(1, MAX_LABEL_VALUES_CONCURRENCY);

    let futures = names.into_iter().map(|name| {
        let base = base.clone();
        let allow = allow.clone();
        let token = token.clone();
        async move {
            let encoded: String = url::form_urlencoded::byte_serialize(name.as_bytes()).collect();
            let res = prometheus_get(
                &format!("{base}/api/v1/label/{encoded}/values"),
                &allow,
                allow_intranet,
                &token,
            )
            .await;
            (name, res)
        }
    });
    let mut labels: Vec<OpsMetricLabelVo> = futures_util::stream::iter(futures)
        .buffer_unordered(concurrency)
        .map(|(name, res)| match res {
            // 该标签的全部取值（去重后）
            Ok(body) => {
                let values = parse_metric_label_values(&body);
                OpsMetricLabelVo {
                    total_values: values.len(),
                    name,
                    values,
                }
            }
            // 单个标签取值失败不拖垮整体（如权限受限的内部标签）
            Err(e) => {
                tracing::warn!(label = %name, error = %e, "[ops] 标签取值获取失败，跳过");
                OpsMetricLabelVo {
                    name,
                    values: Vec::new(),
                    total_values: 0,
                }
            }
        })
        .collect()
        .await;
    labels.sort_by(|a, b| {
        a.name
            .starts_with("__")
            .cmp(&b.name.starts_with("__"))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(labels)
}

/// 业务封装（custom）：复用指标控制台同一条查询链路
/// （`PrometheusMetricProvider::query_series` → 鉴权 / allowlist / 出网响应上限 /
/// `series_path` 信封解析全部一致），把所有配置查询的响应标签**并集**聚合为深钻结果。
///
/// 发现查询列表来自配置键 `opsMetricSourceTagQueries`（一行一个 PromQL，
/// [`effective_tag_queries`] 已把内置默认 `up` 前置去重）。
async fn refresh_metric_tags_custom(cfg: &MetricSourceConfig) -> Result<Vec<OpsMetricLabelVo>, String> {
    let now_ms = now_epoch_ms();
    let start_ms = now_ms.saturating_sub(
        TAG_DISCOVERY_WINDOW_MINUTES
            .saturating_mul(60)
            .saturating_mul(1000),
    );
    let cfg = cfg.clone();
    let queries = effective_tag_queries(&cfg.tag_queries);
    let merged = discover_metric_tags_with(&queries, |promql: String| {
        // 每次尝试独立构建 Provider（纯值结构，构造廉价）：避免返回的 future 借用局部变量
        let cfg = cfg.clone();
        async move {
            build_metric_provider(&cfg)
                .query_series(
                    &promql,
                    Some(start_ms),
                    Some(now_ms),
                    TAG_DISCOVERY_STEP_SECS,
                    0, // 0 = 不限量：标签深钻要处理响应里的**全部**序列
                )
                .await
        }
    })
    .await?;
    Ok(tag_labels_from_union(merged))
}

/// 标签发现查询时间窗（分钟）：近 15 分钟
pub(crate) const TAG_DISCOVERY_WINDOW_MINUTES: u64 = 15;
/// 标签发现查询 step（秒）
pub(crate) const TAG_DISCOVERY_STEP_SECS: u64 = 60;
/// 原生路径并发拉取「标签取值」的并发度上限（CPU 并行度再取 min）
const MAX_LABEL_VALUES_CONCURRENCY: usize = 8;

/// 并集 → 视图（全量，无截断）；`totalValues` 恒等于 `values.len()`
pub(crate) fn tag_labels_from_union(merged: Vec<(String, Vec<String>)>) -> Vec<OpsMetricLabelVo> {
    merged
        .into_iter()
        .map(|(name, values)| OpsMetricLabelVo {
            total_values: values.len(),
            name,
            values,
        })
        .collect()
}

/// 并发执行全部发现查询并**合并标签并集**（`join_all`；结果按输入顺序归并，保证确定性）；
/// 仅当并集仍为空时才追加最后兜底宽选择器 [`TAG_DISCOVERY_WIDE_QUERY`]。
///
/// - 部分查询失败但并集非空 ⇒ 成功返回，失败只 `tracing::warn!`
/// - 全部无果 ⇒ 聚合 Err（含上游 HTTP 状态 / 响应片段 / 已尝试查询名），绝不编造标签；
///   token 不进错误串（鉴权只走请求头）
/// - 返回**无上限**的「标签名 → 取值并集」（全量标签名与全量取值）
///
/// `run` 是查询执行器（生产走 `PrometheusMetricProvider::query_series`，单测注入 fixture JSON），
/// 便于在**不联网**的前提下覆盖「多查询并集」「宽选择器仅兜底」「部分失败不致命」三条路径。
pub(crate) async fn discover_metric_tags_with<F, Fut>(
    queries: &[String],
    run: F,
) -> Result<Vec<(String, Vec<String>)>, String>
where
    F: Fn(String) -> Fut,
    Fut: std::future::Future<
        Output = Result<Vec<crate::config::prometheus_metric_provider::MetricSeries>, String>,
    >,
{
    let mut attempts: Vec<String> = Vec::new();
    let mut failures: Vec<String> = Vec::new();
    let mut series: Vec<crate::config::prometheus_metric_provider::MetricSeries> = Vec::new();
    let mut series_seen = 0usize;

    // 并发执行全部发现查询；join_all 保序返回，归并顺序与输入一致（确定性）
    let results = futures_util::future::join_all(queries.iter().map(|q| run(q.clone()))).await;
    for (promql, res) in queries.iter().zip(results) {
        match res {
            Ok(mut s) => {
                series_seen += s.len();
                attempts.push(format!("`{promql}`：{} 条序列", s.len()));
                series.append(&mut s);
            }
            Err(e) => {
                attempts.push(format!("`{promql}`：{e}"));
                failures.push(format!("`{promql}`：{e}"));
            }
        }
    }

    let mut merged = crate::config::prometheus_metric_provider::merge_series_label_values(&series);
    if merged.is_empty() {
        // 最后兜底：宽选择器（大源上可能 400「匹配序列数超限」，仅在无果时才尝试）
        match run(TAG_DISCOVERY_WIDE_QUERY.to_string()).await {
            Ok(mut s) => {
                series_seen += s.len();
                attempts.push(format!("`{TAG_DISCOVERY_WIDE_QUERY}`：{} 条序列", s.len()));
                series.append(&mut s);
                merged = crate::config::prometheus_metric_provider::merge_series_label_values(&series);
            }
            Err(e) => {
                attempts.push(format!("`{TAG_DISCOVERY_WIDE_QUERY}`：{e}"));
                failures.push(format!("`{TAG_DISCOVERY_WIDE_QUERY}`：{e}"));
            }
        }
    }

    let detail = attempts.join("；");
    if merged.is_empty() {
        tracing::warn!(detail = %detail, "[ops] 业务封装指标源标签发现失败");
        if series_seen == 0 {
            return Err(format!(
                "业务封装指标源标签发现失败（已尝试 {} 个查询）：{detail}",
                attempts.len()
            ));
        }
        return Err(format!(
            "业务封装指标源查询成功（{detail}）但序列不含任何标签，无法深钻；\
             请确认指标源映射路径与查询窗口"
        ));
    }
    if !failures.is_empty() {
        // 部分失败不影响结果（并集已非空），只告警；宽选择器在大源上 400 属预期
        tracing::warn!(
            detail = %failures.join("；"),
            "[ops] 业务封装指标源部分发现查询失败，已返回其余查询的标签并集"
        );
    }
    Ok(merged)
}

/// 标签深钻结果落库缓存（信封带 cachedAtMs 供 TTL 判定）并回传；
/// `totalLabels` 即实际全量标签名数（深钻不做任何截断）
async fn cache_metric_tags_result(
    mapper: &dyn crab_storage::SystemConfigMapper,
    code: &str,
    labels: Vec<OpsMetricLabelVo>,
) -> Result<OpsMetricTagsVo, String> {
    let vo = OpsMetricTagsVo {
        refreshed_at: chrono::Local::now()
            .format("%Y-%m-%d %H:%M:%S")
            .to_string(),
        total_labels: labels.len(),
        labels,
    };
    // 落库信封带 cachedAtMs（TTL 判定），TTL 见 METRIC_TAG_CACHE_TTL_SECS
    let entry = OpsMetricTagCacheEntry {
        cached_at_ms: now_epoch_ms(),
        tags: vo.clone(),
    };
    if let Ok(json) = serde_json::to_string(&entry) {
        if let Err(e) = write_system_config(mapper, &metric_tag_cache_key(code), &json).await {
            tracing::warn!(error = %e, "[ops] 标签缓存写入失败");
        }
    }
    Ok(vo)
}

/// Prometheus 标准 GET（Bearer 优先，401/403 换 Token 重试）
async fn prometheus_get(
    url: &str,
    allowlist: &[String],
    allow_intranet: bool,
    token: &str,
) -> Result<String, String> {
    use crate::config::http_egress::HTTP_MAX_QUERY_RESPONSE_BYTES;
    let auth: Option<(&str, &str)> = if token.is_empty() {
        None
    } else {
        Some(("Bearer", token))
    };
    let (status, body) = crate::config::http_egress::fetch_text(
        url,
        allowlist,
        allow_intranet,
        auth,
        Some(HTTP_MAX_QUERY_RESPONSE_BYTES),
    )
    .await
    .map_err(|e| format!("请求 {url} 失败: {e}"))?;
    let (status, body) = if matches!(status, 401 | 403) && !token.is_empty() {
        crate::config::http_egress::fetch_text(
            url,
            allowlist,
            allow_intranet,
            Some(("Token", token)),
            Some(HTTP_MAX_QUERY_RESPONSE_BYTES),
        )
        .await
        .map_err(|e| format!("请求 {url} 失败: {e}"))?
    } else {
        (status, body)
    };
    if status != 200 {
        let excerpt: String = body.chars().take(200).collect();
        return Err(format!("{url} 返回 HTTP {status}，响应片段: {excerpt}"));
    }
    Ok(body)
}

/// 指标标签深钻（高级）：`refresh=false`（或缺省）且有缓存时直接回缓存，否则重新拉取并缓存
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_metric_tags(
    state: State<'_, AppState>,
    // Option：前端可省略该入参（缺省语义等同 false，命中缓存）
    refresh: Option<bool>,
    // 可选：源编码；缺省 = 默认指标源（缓存按源区分，见 [`metric_tag_cache_key`]）
    code: Option<String>,
) -> Result<Res<OpsMetricTagsVo>, AppError> {
    require_advanced(&state).await?;
    let code = code.unwrap_or_default();
    if !refresh.unwrap_or(false) {
        if let Some(cached) = read_metric_tags_cache(&*state.system_config_mapper, &code).await {
            return Ok(Res::ok(cached));
        }
    }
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

// ─── 单测：查询入口按 `code` 取源（缺省 = 默认源；未知编码报错列出可用编码） ─────

#[cfg(test)]
mod code_selection_tests {
    use super::*;
    use crab_storage::{DbPool, ObsSourceMapper, ObsSourceMapperImpl, ObsSourcePo};
    use std::sync::Arc;

    /// 测试用空密钥库：既有用例都是明文 token ⇒ 占位符解析走快速路径、不查库。
    /// 需要验证占位符解析的用例请显式调 `super::query_*` 并传入带数据的密钥 mapper。
    fn test_secret_mapper() -> Arc<dyn crab_storage::SecretKeyMapper> {
        Arc::new(crab_storage::SecretKeyMapperImpl::new(Arc::new(
            DbPool::open_in_memory().unwrap(),
        )))
    }

    /// 影子封装：保持既有测试调用形态（注入空密钥 mapper）。
    /// 生产路径**没有**这个默认值——每个调用点都必须显式给出密钥 mapper，不存在"忘记解析"的静默降级。
    async fn query_metric_series(
        mapper: &dyn ObsSourceMapper,
        data_dir: &std::path::Path,
        source_code: &str,
        promql: &str,
        range_minutes: Option<u64>,
        step_secs: Option<u64>,
        limit: Option<usize>,
    ) -> Result<Vec<crate::config::prometheus_metric_provider::MetricSeries>, String> {
        super::query_metric_series(
            mapper,
            data_dir,
            &test_secret_mapper(),
            source_code,
            promql,
            range_minutes,
            step_secs,
            limit,
        )
        .await
    }

    /// 影子封装（同 `query_metric_series`，见其上注释）
    async fn query_traces_json(
        mapper: &dyn ObsSourceMapper,
        data_dir: &std::path::Path,
        source_code: &str,
        params: &OpsTraceSearchParams,
    ) -> Result<serde_json::Value, String> {
        super::query_traces_json(mapper, data_dir, &test_secret_mapper(), source_code, params).await
    }

    const DDL: &str = r#"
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

    async fn mapper_with(sources: &[(&str, &str, &str)]) -> Arc<dyn ObsSourceMapper> {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(DDL)?;
            Ok(())
        })
        .await
        .unwrap();
        let mapper: Arc<dyn ObsSourceMapper> = Arc::new(ObsSourceMapperImpl::new(db.clone()));
        for (kind, code, base_url) in sources {
            mapper
                .insert(&ObsSourcePo {
                    id: 0,
                    code: (*code).to_string(),
                    kind: (*kind).to_string(),
                    name: format!("源 {code}"),
                    tags: String::new(),
                    api_type: if *kind == OBS_SOURCE_KIND_TRACE {
                        "jaeger".to_string()
                    } else {
                        "prometheus".to_string()
                    },
                    base_url: (*base_url).to_string(),
                    series_path: String::new(),
                    tag_queries: String::new(),
                    auth_scheme: "bearer".to_string(),
                    token: String::new(),
                    // 非空且不匹配的白名单：出网校验先于 DNS/socket，用例完全离线
                    allowlist: "only-this.example.org".to_string(),
                    allow_intranet: true,
                    remark: String::new(),
                    create_time: None,
                    update_time: None,
                })
                .await
                .unwrap();
        }
        mapper
    }

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("ops-code-{tag}-{}", uuid::Uuid::new_v4()))
    }

    /// 指标查询：传 code 走该源，缺省/空串走默认源（此处用「被白名单拒绝的地址」定位实际取到的源）
    #[tokio::test]
    async fn metric_query_code_selects_source_else_default() {
        let mapper = mapper_with(&[
            (
                OBS_SOURCE_KIND_METRIC,
                "default",
                "https://default-metric.example.com/prometheus",
            ),
            (
                OBS_SOURCE_KIND_METRIC,
                "prod",
                "https://prod-metric.example.com/prometheus",
            ),
            (
                OBS_SOURCE_KIND_TRACE,
                "default",
                "https://default-trace.example.com",
            ),
        ])
        .await;
        let dir = temp_dir("metric");

        // 指定 prod → 用 prod 的地址（错误串里出现 prod 主机、不出现 default 主机）
        let err = query_metric_series(&*mapper, &dir, "prod", "up", None, None, Some(1))
            .await
            .unwrap_err();
        assert!(err.contains("prod-metric.example.com"), "{err}");
        assert!(!err.contains("default-metric.example.com"), "{err}");

        // 缺省（空串）→ 走默认源
        let err = query_metric_series(&*mapper, &dir, "", "up", None, None, Some(1))
            .await
            .unwrap_err();
        assert!(err.contains("default-metric.example.com"), "{err}");
        assert!(!err.contains("prod-metric.example.com"), "{err}");

        // 编码大小写不敏感 + 去空格
        let err = query_metric_series(&*mapper, &dir, " PROD ", "up", None, None, Some(1))
            .await
            .unwrap_err();
        assert!(err.contains("prod-metric.example.com"), "{err}");
    }

    /// 指标查询：不存在的 code 明确报错并列出可用编码（绝不静默回退默认源）
    #[tokio::test]
    async fn metric_query_unknown_code_lists_available() {
        let mapper = mapper_with(&[
            (
                OBS_SOURCE_KIND_METRIC,
                "default",
                "https://default-metric.example.com/prometheus",
            ),
            (
                OBS_SOURCE_KIND_METRIC,
                "test",
                "https://test-metric.example.com/prometheus",
            ),
            (
                OBS_SOURCE_KIND_TRACE,
                "only-trace",
                "https://default-trace.example.com",
            ),
        ])
        .await;
        let dir = temp_dir("unknown");

        let err = query_metric_series(&*mapper, &dir, "nope", "up", None, None, Some(1))
            .await
            .unwrap_err();
        assert!(err.contains("未找到编码为 nope 的指标源"), "{err}");
        assert!(err.contains("可用编码"), "{err}");
        assert!(err.contains("default") && err.contains("test"), "{err}");
        assert!(!err.contains("only-trace"), "只列同类型编码: {err}");
        assert!(!err.contains("default-metric.example.com"), "不得回退默认源: {err}");
    }

    /// 链路查询（`query_traces_json`，`ops_trace_search` / `ops_trace_services` 共用入口）同上口径
    #[tokio::test]
    async fn trace_query_code_selects_source_else_default() {
        let mapper = mapper_with(&[
            (
                OBS_SOURCE_KIND_TRACE,
                "default",
                "https://default-trace.example.com",
            ),
            (
                OBS_SOURCE_KIND_TRACE,
                "prod",
                "https://prod-trace.example.com",
            ),
        ])
        .await;
        let dir = temp_dir("trace");
        // 带服务名才会走到出网校验（否则先在参数校验阶段返回，测不到取源结果）
        let params = OpsTraceSearchParams {
            service: Some("svc".into()),
            ..Default::default()
        };

        let err = query_traces_json(&*mapper, &dir, "prod", &params)
            .await
            .unwrap_err();
        assert!(err.contains("prod-trace.example.com"), "{err}");
        assert!(!err.contains("default-trace.example.com"), "{err}");

        let err = query_traces_json(&*mapper, &dir, "", &params)
            .await
            .unwrap_err();
        assert!(err.contains("default-trace.example.com"), "{err}");

        let err = query_traces_json(&*mapper, &dir, "nope", &params)
            .await
            .unwrap_err();
        assert!(err.contains("未找到编码为 nope 的链路源"), "{err}");
        assert!(err.contains("可用编码：default, prod"), "{err}");
    }

    /// 无任何源的场景：错误串给出「暂无可用编码」提示，而不是空列表
    #[tokio::test]
    async fn unknown_code_without_sources_reports_empty_available() {
        let mapper = mapper_with(&[]).await;
        let dir = temp_dir("empty");
        let err = query_metric_series(&*mapper, &dir, "nope", "up", None, None, Some(1))
            .await
            .unwrap_err();
        assert!(err.contains("未找到编码为 nope 的指标源"), "{err}");
        assert!(err.contains("（该类型暂无可用编码）"), "{err}");

        // 缺省源未配置时的提示保持不变
        let err = query_metric_series(&*mapper, &dir, "", "up", None, None, Some(1))
            .await
            .unwrap_err();
        assert!(err.contains("未配置指标源"), "{err}");
    }

    /// 链路源未配置 / 未填地址的提示（`ops_trace_services` 行内入口依赖）
    #[tokio::test]
    async fn trace_source_missing_and_blank_url_messages() {
        let dir = temp_dir("blank");
        let mapper = mapper_with(&[]).await;
        let err = query_traces_json(&*mapper, &dir, "", &OpsTraceSearchParams::default())
            .await
            .unwrap_err();
        assert!(err.contains("未配置链路源"), "{err}");

        let mapper = mapper_with(&[(OBS_SOURCE_KIND_TRACE, "draft", "")]).await;
        let err = query_traces_json(&*mapper, &dir, "draft", &OpsTraceSearchParams::default())
            .await
            .unwrap_err();
        assert!(err.contains("未填写地址"), "{err}");
    }
}

/// 真机协议一致性（URL 层面）：URL 字符串断言 + 本地 loopback 桩收到的**实际请求行**断言。
///
/// 口径来自本地真例 `e2e-jaeger`(:16686) / `e2e-prom`(:9090) 的 curl 实测（task-51 审计表）：
/// Jaeger 的 `minDuration` 收 Go duration 字符串、traceId 直查用复数 `/api/traces/{id}`；
/// Prometheus 的 `query_range` 的 start/end 收 Unix **秒**。
#[cfg(test)]
mod protocol_url_tests {
    use super::*;
    use crab_storage::{DbPool, ObsSourceMapper, ObsSourceMapperImpl, ObsSourcePo};
    use std::sync::Arc;

    /// 测试用空密钥库：既有用例都是明文 token ⇒ 占位符解析走快速路径、不查库。
    /// 需要验证占位符解析的用例请显式调 `super::query_*` 并传入带数据的密钥 mapper。
    fn test_secret_mapper() -> Arc<dyn crab_storage::SecretKeyMapper> {
        Arc::new(crab_storage::SecretKeyMapperImpl::new(Arc::new(
            DbPool::open_in_memory().unwrap(),
        )))
    }

    /// 影子封装：保持既有测试调用形态（注入空密钥 mapper）。
    /// 生产路径**没有**这个默认值——每个调用点都必须显式给出密钥 mapper，不存在"忘记解析"的静默降级。
    async fn query_metric_series(
        mapper: &dyn ObsSourceMapper,
        data_dir: &std::path::Path,
        source_code: &str,
        promql: &str,
        range_minutes: Option<u64>,
        step_secs: Option<u64>,
        limit: Option<usize>,
    ) -> Result<Vec<crate::config::prometheus_metric_provider::MetricSeries>, String> {
        super::query_metric_series(
            mapper,
            data_dir,
            &test_secret_mapper(),
            source_code,
            promql,
            range_minutes,
            step_secs,
            limit,
        )
        .await
    }

    /// 影子封装（同 `query_metric_series`，见其上注释）
    async fn query_traces_json(
        mapper: &dyn ObsSourceMapper,
        data_dir: &std::path::Path,
        source_code: &str,
        params: &OpsTraceSearchParams,
    ) -> Result<serde_json::Value, String> {
        super::query_traces_json(mapper, data_dir, &test_secret_mapper(), source_code, params).await
    }

    const URL_TEST_DDL: &str = r#"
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

    /// 单行指标源（code 固定默认值），base_url 与 allowlist 由用例指定（出网开关 = 放行）
    async fn seed_metric_source(
        api_type: &str,
        base_url: &str,
        allowlist: &str,
    ) -> (Arc<dyn ObsSourceMapper>, std::path::PathBuf) {
        seed_source(OBS_SOURCE_KIND_METRIC, api_type, base_url, allowlist, true).await
    }

    /// 单行链路源（jaeger）：出网开关由用例指定（task-63 起必须逐源生效）
    async fn seed_trace_source(
        base_url: &str,
        allowlist: &str,
        allow_intranet: bool,
    ) -> (Arc<dyn ObsSourceMapper>, std::path::PathBuf) {
        seed_source(OBS_SOURCE_KIND_TRACE, "jaeger", base_url, allowlist, allow_intranet).await
    }

    /// 单行数据源（code 固定默认值），kind/api_type/base_url/allowlist/allow_intranet 由用例指定
    async fn seed_source(
        kind: &str,
        api_type: &str,
        base_url: &str,
        allowlist: &str,
        allow_intranet: bool,
    ) -> (Arc<dyn ObsSourceMapper>, std::path::PathBuf) {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(URL_TEST_DDL)?;
            Ok(())
        })
        .await
        .unwrap();
        let mapper: Arc<dyn ObsSourceMapper> = Arc::new(ObsSourceMapperImpl::new(db.clone()));
        mapper
            .insert(&ObsSourcePo {
                id: 0,
                code: DEFAULT_OBS_SOURCE_CODE.to_string(),
                kind: kind.to_string(),
                name: "url-test".to_string(),
                tags: String::new(),
                api_type: api_type.to_string(),
                base_url: base_url.to_string(),
                series_path: String::new(),
                tag_queries: String::new(),
                auth_scheme: "bearer".to_string(),
                token: String::new(),
                allowlist: allowlist.to_string(),
                allow_intranet,
                remark: String::new(),
                create_time: None,
                update_time: None,
            })
            .await
            .unwrap();
        let dir = std::env::temp_dir().join(format!("ops-url-audit-{}", uuid::Uuid::new_v4()));
        (mapper, dir)
    }

    /// 单请求 HTTP 桩：记录请求原文（请求行 + 头），回一段固定 JSON
    fn spawn_http_stub(body: &'static str) -> (String, std::sync::mpsc::Receiver<String>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("绑定 loopback 端口失败");
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let Ok((mut sock, _)) = listener.accept() else {
                return;
            };
            let mut buf = vec![0u8; 16 * 1024];
            let n = sock.read(&mut buf).unwrap_or(0);
            let _ = tx.send(String::from_utf8_lossy(&buf[..n]).into_owned());
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes());
            let _ = sock.flush();
        });
        (format!("http://{addr}"), rx)
    }

    fn now_seconds() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
    }

    /// 从请求行 `GET /p?query=up&start=..&end=..&step=..` 里取数值型参数
    fn query_param(request: &str, key: &str) -> Option<u64> {
        let path = request.lines().next()?.split(' ').nth(1)?;
        let (_p, qs) = path.split_once('?')?;
        qs.split('&')
            .filter_map(|kv| kv.split_once('='))
            .find_map(|(k, v)| if k == key { v.parse::<u64>().ok() } else { None })
    }

    /// 搜索 URL：`minDuration` 必须是 Go duration 字符串，其余参数逐字锁定。
    /// 真例证据：`minDuration=1000` → 400 `time: missing unit in duration "1000"`；`1500ms` → 200。
    #[test]
    fn trace_search_url_uses_go_duration_string() {
        let q = OpsTraceSearchParams {
            service: Some("svc-a".to_string()),
            operation: Some("GET /e2e-demo".to_string()),
            state: Some("error".to_string()),
            min_duration_ms: Some(1500),
            start_ms: Some(1_700_000_000_000),
            end_ms: Some(1_700_000_060_000),
            limit: Some(15),
            ..Default::default()
        };
        let (url, method, headers, body) =
            build_trace_request("http://127.0.0.1:16686/", &q).unwrap();
        assert_eq!(method, "get");
        assert!(headers.is_empty(), "{headers:?}");
        assert!(body.is_none());
        assert_eq!(
            url,
            "http://127.0.0.1:16686/api/traces?service=svc-a&operation=GET%20%2Fe2e-demo&start=1700000000000000&end=1700000060000000&minDuration=1500ms&tags=%7B%22error%22%3A%22true%22%7D&limit=15"
        );
        // 反向守卫：不得再发裸数字（含旧实现的「毫秒×1000 裸微秒」写法）
        assert!(url.contains("minDuration=1500ms"), "{url}");
        assert!(!url.contains("minDuration=1500000"), "{url}");
    }

    /// traceId 直查必须走**复数**端点 `/api/traces/{id}`：
    /// 真例单数 `/api/trace/{id}` → 200 + `text/html`（SPA 首页 4490B），会被状态码检查放行成 JSON 解析失败。
    #[test]
    fn trace_id_query_uses_plural_endpoint() {
        let q = OpsTraceSearchParams {
            trace_id: Some("5b8efff798038103d269b633813fc60c".to_string()),
            ..Default::default()
        };
        let (url, method, _headers, body) =
            build_trace_request("http://127.0.0.1:16686", &q).unwrap();
        assert_eq!(method, "get");
        assert!(body.is_none());
        assert_eq!(
            url,
            "http://127.0.0.1:16686/api/traces/5b8efff798038103d269b633813fc60c"
        );
        assert!(!url.contains("/api/trace/"), "单数端点在真例返回 HTML：{url}");
    }

    /// 原生 range：start/end 必须发 **Unix 秒**（真例 Prometheus 3.15 收毫秒 → bad_data
    /// `exceeded maximum resolution of 11,000 points per timeseries`）；
    /// 同一用例顺带证明 allowlist=127.0.0.1 + allow_intranet 时 loopback 不会被出网校验拦住。
    #[tokio::test]
    async fn native_range_query_sends_unix_seconds_over_loopback() {
        let (base, rx) = spawn_http_stub(
            r#"{"status":"success","data":{"resultType":"matrix","result":[{"metric":{"__name__":"up","job":"p"},"values":[[1700000000,"1"]]}]}}"#,
        );
        let (mapper, dir) = seed_metric_source("prometheus", &base, "127.0.0.1").await;
        let series = query_metric_series(
            &*mapper,
            &dir,
            DEFAULT_OBS_SOURCE_CODE,
            "up",
            Some(5),
            Some(15),
            None,
        )
        .await
        .expect("原生 range 查询应成功（loopback 应被放行）");
        assert_eq!(series.len(), 1);
        let req = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("本地桩未收到请求（出网被拦？）");
        assert!(
            req.starts_with("GET /api/v1/query_range?query=up&start="),
            "range 路径或参数形状变了：{req}"
        );
        let start = query_param(&req, "start").expect("缺 start");
        let end = query_param(&req, "end").expect("缺 end");
        // 结构不变量（与机器时钟无关，避免高负载/时钟抖动下的偶发红）：
        // Native 契约要求**秒**；若退回毫秒形状，差值会是 300_000 而不是 300
        assert_eq!(
            end.checked_sub(start),
            Some(300),
            "start/end 必须保持 5 分钟窗口的**秒**差（毫秒形状是 300_000）：start={start} end={end}\n{req}"
        );
        // 量级守卫：秒级时间戳 ≈1.5e9~1e10；毫秒形状会落到 1e12+
        assert!(
            1_500_000_000 < start && end < 10_000_000_000,
            "回到毫秒形状（真例会 bad_data）：start={start} end={end}\n{req}"
        );
        // 时钟锚点用宽裕容差（60s）：只断言"锚定在当前时刻附近"，不做秒级精确比较
        let now = now_seconds();
        assert!(
            (end as i64 - now as i64).abs() <= 60,
            "end 应锚定当前 Unix 秒：end={end} now={now}\n{req}"
        );
        assert_eq!(query_param(&req, "step"), Some(15), "{req}");
    }

    /// 业务封装（custom）：端点与**毫秒**单位保持原样（网关信封约定就是毫秒，不得被上面的秒换算波及）
    #[tokio::test]
    async fn custom_range_query_keeps_milliseconds() {
        let (base, rx) = spawn_http_stub(
            r#"{"message":"success","code":0,"data":[{"metric":{"__name__":"up","job":"p"},"values":[[1700000000,"1"]]}]}"#,
        );
        let endpoint = format!("{base}/api/monitor/prometheus/query_range/");
        let (mapper, dir) = seed_metric_source("custom", &endpoint, "127.0.0.1").await;
        let series = query_metric_series(
            &*mapper,
            &dir,
            DEFAULT_OBS_SOURCE_CODE,
            "up",
            Some(5),
            Some(60),
            None,
        )
        .await
        .expect("业务封装查询应成功");
        assert_eq!(series.len(), 1);
        let req = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("本地桩未收到请求");
        assert!(
            req.starts_with("GET /api/monitor/prometheus/query_range/?promql=up&start="),
            "custom 端点形状变了（尾斜杠/参数名）：{req}"
        );
        let start = query_param(&req, "start").expect("缺 start");
        assert!(start > 10_000_000_000, "custom 端点按毫秒：start={start}\n{req}");
        assert_eq!(query_param(&req, "step"), Some(60), "{req}");
    }

    /// 出网白名单：loopback 主机同样必须命中白名单（不匹配 → 明确 Validation，绝不静默直连）
    #[tokio::test]
    async fn loopback_host_must_match_allowlist() {
        let (mapper, dir) =
            seed_metric_source("prometheus", "http://127.0.0.1:9/", "only-this.example.org")
                .await;
        let err = query_metric_series(
            &*mapper,
            &dir,
            DEFAULT_OBS_SOURCE_CODE,
            "up",
            Some(5),
            Some(15),
            None,
        )
        .await
        .unwrap_err();
        assert!(err.contains("不在 HTTP 出网白名单中"), "{err}");
        assert!(err.contains("127.0.0.1"), "错误串应点名目标主机：{err}");
    }

    /// 链路源探测端点：必须是标准服务列表 `/api/services`（根地址在真例返回 200 + HTML，
    /// 只看 2xx 会把任意 HTTP 站点判成「连通正常」）；尾斜杠需规整
    #[test]
    fn trace_probe_url_uses_services_endpoint() {
        assert_eq!(
            trace_probe_url("http://127.0.0.1:16686"),
            "http://127.0.0.1:16686/api/services"
        );
        assert_eq!(
            trace_probe_url("  http://127.0.0.1:16686/  "),
            "http://127.0.0.1:16686/api/services"
        );
        // 反向守卫：不得再探测根地址（真例 `/` → 200 text/html）
        assert!(!trace_probe_url("http://127.0.0.1:16686").ends_with("16686"));
    }

    /// state=success 必须**显式拒绝**并给出替代（大小写/空白变体同判）：
    /// Jaeger 的 tags 只能正向过滤，`error=false` 对未打标签的正常链路返回空列表 → 假成功
    #[test]
    fn trace_state_success_is_rejected_with_alternatives() {
        for raw in ["success", " Success ", "SUCCESS", "\tsuccess\n"] {
            let q = OpsTraceSearchParams {
                service: Some("svc".into()),
                state: Some(raw.to_string()),
                ..Default::default()
            };
            let err = build_trace_request("http://jaeger:16686", &q)
                .expect_err("state=success 应被拒绝（不得透传也不得静默忽略）");
            let msg = format!("{err}");
            assert!(msg.contains("不受支持"), "{raw:?}: {msg}");
            assert!(msg.contains("正向过滤"), "应说明为什么不支持: {raw:?}: {msg}");
            assert!(msg.contains("state=error"), "应给出可执行替代: {raw:?}: {msg}");
            assert!(msg.contains("省略 state"), "{raw:?}: {msg}");
        }
        // traceId 直查同样被拦：state 在 traceId 分支之前判定，避免「路径相关」的行为
        let q = OpsTraceSearchParams {
            trace_id: Some("abc123".into()),
            state: Some("success".into()),
            ..Default::default()
        };
        assert!(
            build_trace_request("http://jaeger:16686", &q).is_err(),
            "traceId + state=success 也不得静默忽略 state"
        );
    }

    /// error / all / 缺省 / 未知值行为不变；且任何合法 state 都不得再发出 `error=false`
    #[test]
    fn trace_state_error_and_all_unchanged_and_never_emit_error_false() {
        let build = |state: Option<&str>| {
            let q = OpsTraceSearchParams {
                service: Some("svc".into()),
                state: state.map(str::to_string),
                ..Default::default()
            };
            build_trace_request("http://jaeger:16686", &q).unwrap().0
        };
        // error（含大小写/空白变体）→ error=true
        for raw in ["error", " ERROR ", "Error"] {
            let url = build(Some(raw));
            assert!(
                url.contains("tags=%7B%22error%22%3A%22true%22%7D"),
                "{raw}: {url}"
            );
        }
        // all / 缺省 / 未知值 / 空串 → 不下发 tags（保持既有语义）
        for raw in [None, Some("all"), Some(" ALL "), Some("unknown"), Some("")] {
            let url = build(raw);
            assert!(!url.contains("tags="), "{raw:?}: {url}");
            assert!(!url.contains("false"), "{raw:?}: {url}");
        }
        // 反向守卫：合法 state 一律不得产生 error=false（真例上只会匹配显式打标 span → 空列表）
        for raw in ["error", "all", "unknown", ""] {
            assert!(
                !build(Some(raw)).contains("error%22%3A%22false"),
                "{raw}: 不得再发 error=false"
            );
        }
    }

    /// **真例集成（默认 `#[ignore]`，需本地真例）**：
    /// `cargo test -p axiom-agent-desktop --lib -- --ignored real_instance_protocol_roundtrip`
    ///
    /// 前置：`e2e-jaeger`(:16686, jaeger v1.76.0) + `e2e-prom`(:9090, Prometheus 3.15.0)；
    /// ① 的 traceID 需存在（task-51 用 OTLP 种入），②③ 不依赖种子数据。
    #[tokio::test]
    #[ignore = "需要本地真例（jaeger :16686 / prometheus :9090），默认不跑"]
    async fn real_instance_protocol_roundtrip() {
        let (mapper, dir) = seed_source(
            OBS_SOURCE_KIND_TRACE,
            "jaeger",
            "http://127.0.0.1:16686",
            "127.0.0.1",
            true,
        )
        .await;
        // ① 复数端点直查：单数端点在真例返回 200 + text/html（此处会解析成 rawText 而非 count）
        let params = OpsTraceSearchParams {
            trace_id: Some("5b8efff798038103d269b633813fc60c".into()),
            ..Default::default()
        };
        let v = query_traces_json(&*mapper, &dir, DEFAULT_OBS_SOURCE_CODE, &params)
            .await
            .expect("真例 traceId 直查应 200（单数端点返回 HTML 时不是这个错误）");
        assert!(
            v["count"].as_u64().unwrap_or(0) >= 1,
            "复数端点应取到 trace：{v}"
        );

        // ② minDuration 口径：确定的历史窗口（不依赖种子数据）——裸数字在真例是 400，
        //    `1500ms` 恒 200（0 条也算成功）
        let params = OpsTraceSearchParams {
            service: Some("axiom-e2e-demo".into()),
            min_duration_ms: Some(1500),
            start_ms: Some(1_700_000_000_000),
            end_ms: Some(1_700_000_060_000),
            ..Default::default()
        };
        let v = query_traces_json(&*mapper, &dir, DEFAULT_OBS_SOURCE_CODE, &params)
            .await
            .expect("minDuration=1500ms 在真例应 200（裸数字会 400）");
        assert!(v.get("count").is_some(), "应识别为 Jaeger 结构：{v}");

        // ③ 原生 range：真例 Prometheus 的 start/end 必须是秒（毫秒会 400 bad_data）
        let (mapper, dir) =
            seed_metric_source("prometheus", "http://127.0.0.1:9090", "127.0.0.1").await;
        let series = query_metric_series(
            &*mapper,
            &dir,
            DEFAULT_OBS_SOURCE_CODE,
            "up",
            Some(5),
            Some(15),
            None,
        )
        .await
        .expect("真例 range 查询应成功");
        assert!(!series.is_empty(), "真例 `up` 应至少返回一条序列");
    }

    /// task-63：链路出网必须读**源自身的** `allow_intranet`（此前在出网层硬编码 `true`，
    /// 设置页「允许访问内网地址」开关对链路查询/服务清单完全不生效）。
    ///
    /// 证据类别：真 loopback 桩抓**实际请求行** + 错误串原文；两条端点形状各一例，行为必须一致。
    /// - 关闭：请求**不得发出**（桩收到连接即算失败），错误含既有文案「内网/保留地址」+ 开关指引
    /// - 打开：请求发出且请求行逐字符合标准 Jaeger 形状
    #[tokio::test]
    async fn trace_egress_reads_source_allow_intranet_on_both_endpoints() {
        const SERVICES_BODY: &str = r#"{"data":["axiom-e2e-demo"]}"#;
        const TRACES_BODY: &str =
            r#"{"data":[{"traceID":"5b8efff798038103d269b633813fc60c","spans":[]}]}"#;
        let allow = vec!["127.0.0.1".to_string()];

        // ① 关闭开关：两条端点都不得发请求，且报既有内网指引
        for (path, body) in [
            ("/api/services", SERVICES_BODY),
            ("/api/traces?service=axiom-e2e-demo", TRACES_BODY),
        ] {
            let (base, rx) = spawn_http_stub(body);
            let url = format!("{base}{path}");
            let err = trace_fetch_with(&url, "get", &[], None, &allow, false, "")
                .await
                .expect_err("allow_intranet=false + 内网目标必须被拒");
            let msg = format!("{err}");
            assert!(msg.contains("内网/保留地址"), "{path}: {msg}");
            assert!(msg.contains("允许访问内网地址"), "{path}: 应给出开关指引: {msg}");
            assert!(
                rx.recv_timeout(std::time::Duration::from_millis(400)).is_err(),
                "{path}: 关闭内网开关时不得发出任何请求（桩收到连接）"
            );
        }

        // ② 打开开关：两条端点都必须发出请求，请求行必须是标准 Jaeger 形状
        for (path, body, line) in [
            ("/api/services", SERVICES_BODY, "GET /api/services HTTP/1.1"),
            (
                "/api/traces?service=axiom-e2e-demo",
                TRACES_BODY,
                "GET /api/traces?service=axiom-e2e-demo HTTP/1.1",
            ),
        ] {
            let (base, rx) = spawn_http_stub(body);
            let url = format!("{base}{path}");
            let (status, _resp, _scheme) = trace_fetch_with(&url, "get", &[], None, &allow, true, "")
                .await
                .expect("allow_intranet=true 时白名单内的 loopback 应放行");
            assert_eq!(status, 200, "{path}");
            let req = rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("本地桩未收到请求");
            assert!(req.starts_with(line), "{path}: 请求行不符: {req}");
        }
    }

    /// task-63 调用方回归守卫：`query_traces_json` 必须把**源上的**开关读出来传给链路请求。
    /// 若有人再把 `trace_fetch_with` 的实参写死成 `true`，第 ① 段立刻变红（桩会收到请求）。
    #[tokio::test]
    async fn trace_query_uses_source_allow_intranet_not_hardcoded_true() {
        const TRACES_BODY: &str = r#"{"data":[{"traceID":"t-1","spans":[]}]}"#;
        let params = OpsTraceSearchParams {
            service: Some("axiom-e2e-demo".into()),
            ..Default::default()
        };

        // 源上关闭开关 → 拒绝且不发请求
        let (base, rx) = spawn_http_stub(TRACES_BODY);
        let (mapper, dir) = seed_trace_source(&base, "127.0.0.1", false).await;
        let err = query_traces_json(&*mapper, &dir, DEFAULT_OBS_SOURCE_CODE, &params)
            .await
            .unwrap_err();
        assert!(err.contains("内网/保留地址"), "{err}");
        assert!(err.contains("允许访问内网地址"), "{err}");
        assert!(
            rx.recv_timeout(std::time::Duration::from_millis(400)).is_err(),
            "源上关闭开关时不得发出请求"
        );

        // 同一 URL 形状，源上打开开关 → 放行并抓到请求行
        let (base, rx) = spawn_http_stub(TRACES_BODY);
        let (mapper, dir) = seed_trace_source(&base, "127.0.0.1", true).await;
        let value = query_traces_json(&*mapper, &dir, DEFAULT_OBS_SOURCE_CODE, &params)
            .await
            .expect("源上开启开关时 loopback 应放行");
        assert_eq!(value.get("count").and_then(|c| c.as_u64()), Some(1), "{value}");
        let req = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("本地桩未收到请求");
        // 保形校验（不锁死全部参数）：真实查询会补默认时间窗与 limit，只校验端点/服务名/
        // 协议行形状；start/end/limit 是产品真实行为，断言里不得抹掉它们。
        assert!(
            req.starts_with("GET /api/traces?service=axiom-e2e-demo"),
            "端点与服务名形状不符: {req}"
        );
        assert!(
            req.contains("start=") && req.contains("end=") && req.contains("limit="),
            "真实查询应带默认时间窗与 limit: {req}"
        );
        assert!(req.contains(" HTTP/1.1"), "HTTP 请求行形状不符: {req}");
    }

    /// 反向守卫：开关**不得误拦公网地址**（两种取值都必须通过校验、进入真实出网尝试）。
    ///
    /// 测试环境对公网 IP 无路由/连通（等待即超时），故判定口径为「错误不是内网拦截」：
    /// - 立即返回的内网文案 = 误拦 → 失败
    /// - 返回传输层错误、或 500ms 内仍在连接 = 已通过校验 → 通过
    /// 公网 IP 直连端到端成功需要真实网络，违背测试自给自足，故不作成功断言。
    #[tokio::test]
    async fn public_address_is_never_blocked_by_intranet_switch() {
        const PUBLIC_IP: &str = "8.8.8.8";
        let allow = vec![PUBLIC_IP.to_string()];
        for allow_intranet in [false, true] {
            // 具名绑定：`fetch_json_request` 的 future 借用 url，不能接临时值（E0716）
            let url = format!("http://{PUBLIC_IP}/");
            let fut = crate::config::http_egress::fetch_json_request(
                &url,
                &[],
                None,
                &allow,
                allow_intranet,
                None,
                Some(1024),
            );
            match tokio::time::timeout(std::time::Duration::from_millis(500), fut).await {
                Ok(Ok(_)) | Err(_) => {}
                Ok(Err(e)) => assert!(
                    !e.to_string().contains("内网/保留地址"),
                    "allow_intranet={allow_intranet} 误拦公网地址: {e}"
                ),
            }
        }
    }
}
