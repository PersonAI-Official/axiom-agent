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
        metric_source: "ssh".to_string(),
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
    let result = state.ssh_connection_pool.test_connection(&id).await?;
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

/// 外部指标源全局配置（高级功能）
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetMetricSourceGlobalRequest {
    pub url: String,
    pub token: Option<String>,
    pub allowlist: String,
    /// 查询 API 形态：prometheus（原生）/ custom（业务封装自定义端点）；缺省回原生
    pub api_type: Option<String>,
    /// 业务封装鉴权方式：none / bearer；缺省 bearer
    pub auth_scheme: Option<String>,
    /// 业务封装映射路径（序列数组点路径，如 data / data.result）；空 = 缺省 data
    pub series_path: Option<String>,
}

/// 外部指标源全局配置返回（Token 不下发，仅回显是否已设置；内网访问为默认行为不回显）
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsMetricSourceGlobalVo {
    pub url: String,
    pub allowlist: String,
    pub token_set: bool,
    /// 查询 API 形态：prometheus（原生）/ custom（业务封装自定义端点）
    pub api_type: String,
    /// 业务封装鉴权方式：none / bearer（历史值 token 已并入 bearer）
    pub auth_scheme: String,
    /// 业务封装映射路径（序列数组点路径；空 = 缺省 data）
    pub series_path: String,
}

/// 批量连通性测试项：kind = metrics（指标）/ tracing（链路），其余字段为表单当前值。
/// Token 留空沿用对应类型的已保存配置；内网访问为默认行为
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObsSourceTestItem {
    /// 来源类型：metrics / tracing
    pub kind: String,
    pub url: String,
    pub token: Option<String>,
    pub allowlist: String,
    /// metrics/tracing 专用：prometheus|jaeger（原生）/ custom（业务封装）；缺省回原生
    pub api_type: Option<String>,
    /// metrics 专用（业务封装）：鉴权方式 none / bearer；缺省 bearer
    pub auth_scheme: Option<String>,
    /// metrics 专用（业务封装）：映射路径（序列数组点路径）；空 = 缺省 data
    pub series_path: Option<String>,
    /// tracing 专用（业务封装）：请求模板 JSON（含必填参数/固定参数/自定义头）
    pub request_template: Option<String>,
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

async fn get_system_config(
    state: &State<'_, AppState>,
    key: &str,
) -> Option<String> {
    state
        .system_config_mapper
        .select_by_key(key)
        .await
        .ok()
        .flatten()
        .and_then(|po| po.config_value)
}

async fn set_system_config(
    state: &State<'_, AppState>,
    key: &str,
    value: &str,
) -> Result<(), AppError> {
    if let Some(mut po) = state.system_config_mapper.select_by_key(key).await? {
        po.config_value = Some(value.to_string());
        state.system_config_mapper.update(&po).await?;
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
        state.system_config_mapper.insert(&po).await?;
    }
    Ok(())
}

async fn require_advanced(state: &State<'_, AppState>) -> Result<(), AppError> {
    use crate::config::usage_level;
    if !usage_level::read_usage_level(&state.system_config_mapper)
        .await
        .at_least(crab_chatagent::UsageLevel::Advanced)
    {
        return Err(AppError::Validation("该功能仅高级使用等级可用".into()));
    }
    Ok(())
}

/// 读取外部指标源全局配置
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_metric_source_global_get(
    state: State<'_, AppState>,
) -> Result<Res<OpsMetricSourceGlobalVo>, AppError> {
    require_advanced(&state).await?;
    let url = get_system_config(&state, "opsMetricSourceUrl").await.unwrap_or_default();
    let allowlist = get_system_config(&state, "opsMetricSourceAllowlist")
        .await
        .unwrap_or_default();
    let token_set = get_system_config(&state, "opsMetricSourceToken")
        .await
        .map(|v| !v.is_empty())
        .unwrap_or(false);
    let api_type = {
        let v = get_system_config(&state, "opsMetricSourceApiType")
            .await
            .unwrap_or_default();
        let lower = v.trim().to_ascii_lowercase();
        if lower == "custom" || lower == "poseidon" {
            "custom".to_string()
        } else {
            "prometheus".to_string()
        }
    };
    let auth_scheme = {
        let v = get_system_config(&state, "opsMetricSourceAuthScheme")
            .await
            .unwrap_or_default();
        match v.trim().to_ascii_lowercase().as_str() {
            "none" | "no" => "none".to_string(),
            _ => "bearer".to_string(),
        }
    };
    let series_path = get_system_config(&state, "opsMetricSourceSeriesPath")
        .await
        .unwrap_or_default()
        .trim()
        .to_string();
    Ok(Res::ok(OpsMetricSourceGlobalVo {
        url,
        allowlist,
        token_set,
        api_type,
        auth_scheme,
        series_path,
    }))
}

/// 保存外部指标源全局配置（Token 经 credential_crypto 加密存储）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_metric_source_global_set(
    state: State<'_, AppState>,
    req: SetMetricSourceGlobalRequest,
) -> Result<Res<()>, AppError> {
    require_advanced(&state).await?;
    use crate::config::credential_crypto;
    // URL 基础校验
    let trimmed_url = req.url.trim();
    if !trimmed_url.is_empty() {
        let _ = url::Url::parse(trimmed_url)
            .map_err(|e| AppError::Validation(format!("Prometheus 地址非法: {e}")))?;
    }
    set_system_config(&state, "opsMetricSourceUrl", trimmed_url).await?;
    set_system_config(&state, "opsMetricSourceAllowlist", req.allowlist.trim()).await?;
    // API 形态白名单校验后落库（custom / 历史值 poseidon 归一为 custom；缺省回原生 prometheus）
    let api_type = req
        .api_type
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or("prometheus");
    let api_type = match api_type.to_ascii_lowercase().as_str() {
        "custom" | "poseidon" => "custom".to_string(),
        "prometheus" => "prometheus".to_string(),
        other => {
            return Err(AppError::Validation(format!(
                "apiType 仅支持 prometheus/custom，收到: {other}"
            )))
        }
    };
    set_system_config(&state, "opsMetricSourceApiType", &api_type).await?;
    // 业务封装鉴权方式（历史值 token 并入 bearer；缺省 bearer）
    let auth_scheme = match req
        .auth_scheme
        .as_deref()
        .unwrap_or("bearer")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "none" | "no" => "none",
        _ => "bearer",
    };
    set_system_config(&state, "opsMetricSourceAuthScheme", auth_scheme).await?;
    // 业务封装映射路径（序列数组点路径；空 = 缺省 data）
    set_system_config(
        &state,
        "opsMetricSourceSeriesPath",
        req.series_path.as_deref().unwrap_or("").trim(),
    )
    .await?;
    if let Some(token) = req.token {
        if !token.is_empty() {
            let encrypted = credential_crypto::encrypt(&state.data_dir, &token)
                .map_err(AppError::Internal)?;
            set_system_config(&state, "opsMetricSourceToken", &encrypted).await?;
        }
    }
    Ok(Res::ok(()))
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
async fn run_obs_item_test(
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
    // Token 留空：沿用对应类型的已保存配置（credential_crypto 解密），与保存语义一致
    let token = match item.token.as_deref().map(str::trim) {
        Some(t) if !t.is_empty() => t.to_string(),
        _ => {
            let key = if kind == "metrics" {
                "opsMetricSourceToken"
            } else {
                "opsTraceSourceToken"
            };
            let encrypted = get_system_config(state, key).await.unwrap_or_default();
            if encrypted.is_empty() {
                String::new()
            } else {
                credential_crypto::decrypt(&state.data_dir, &encrypted).unwrap_or_default()
            }
        }
    };
    let started = std::time::Instant::now();
    if kind == "metrics" {
        let provider = crate::config::prometheus_metric_provider::PrometheusMetricProvider::new(
            trimmed_url.to_string(),
            if token.is_empty() { None } else { Some(token) },
            crate::config::http_egress::parse_allowlist(&item.allowlist),
            true,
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
        // API 类型：业务封装（custom）按请求模板发样例查询（裸 GET 常因缺必填参数 500）；
        // 标准（jaeger）探测根地址
        let api_type = item.api_type.as_deref().unwrap_or("jaeger");
        let template = item.request_template.as_deref().unwrap_or("");
        let sample = OpsTraceSearchParams {
            service: None,
            operation: None,
            state: Some("all".into()),
            min_duration_ms: None,
            limit: Some(2),
            lookback_minutes: Some(10),
            trace_id: None,
        };
        let fetch_result = if api_type == "custom" {
            match build_trace_request(trimmed_url, "custom", template, &sample) {
                Ok((url, method, headers, body)) => {
                    let raw_headers: Vec<(&str, &str)> =
                        headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
                    trace_fetch_with(&url, method.as_str(), &raw_headers, body.as_deref(), &allowlist, &token).await
                }
                Err(e) => Err(e),
            }
        } else {
            trace_fetch(trimmed_url, &allowlist, true, &token).await
        };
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

/// 更新单台服务器的指标源模式/实例（高级功能）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_server_metric_source_update(
    state: State<'_, AppState>,
    id: String,
    metric_source: String,
    metric_instance: Option<String>,
) -> Result<Res<()>, AppError> {
    require_advanced(&state).await?;
    // 指标源白名单校验（评审 M7：防止写入任意值导致采集分支不可达）
    if !matches!(metric_source.as_str(), "ssh" | "prometheus" | "mixed") {
        return Err(AppError::Validation(format!(
            "metric_source 仅支持 ssh/prometheus/mixed，收到: {metric_source}"
        )));
    }
    let mut po = state
        .ops_server_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::NotFound("服务器不存在".into()))?;
    po.metric_source = metric_source;
    if let Some(instance) = metric_instance {
        po.metric_instance = instance;
    }
    state.ops_server_mapper.update(&po).await?;
    Ok(Res::ok(()))
}

// ─── 链路查询全局配置（单源，高级） ─────────────────────────────────

/// 链路查询全局配置返回（Token 不下发，仅回显是否已设置；内网访问为默认行为不回显）
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsTraceSourceGlobalVo {
    pub url: String,
    pub allowlist: String,
    pub token_set: bool,
    /// 标准协议类型："jaeger"（标准 Jaeger HTTP API）| "custom"（业务封装端点）
    pub api_type: String,
    /// 业务封装请求模板（JSON）：method/params/headers/timeUnit；
    /// params 值支持占位符 {service} {operation} {start} {end} {minDuration} {limit} {state} {traceId}
    pub request_template: String,
}

/// 保存链路查询全局配置请求（Token 留空表示不修改）
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetTraceSourceGlobalRequest {
    pub url: String,
    pub token: Option<String>,
    pub allowlist: String,
    pub api_type: Option<String>,
    pub request_template: Option<String>,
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

/// 读取链路查询全局配置（单源，高级）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_trace_source_global_get(
    state: State<'_, AppState>,
) -> Result<Res<OpsTraceSourceGlobalVo>, AppError> {
    require_advanced(&state).await?;
    let url = get_system_config(&state, "opsTraceSourceUrl").await.unwrap_or_default();
    let allowlist = get_system_config(&state, "opsTraceSourceAllowlist")
        .await
        .unwrap_or_default();
    let token_set = get_system_config(&state, "opsTraceSourceToken")
        .await
        .map(|v| !v.is_empty())
        .unwrap_or(false);
    let api_type = get_system_config(&state, "opsTraceSourceApiType")
        .await
        .unwrap_or_else(|| "jaeger".to_string());
    let request_template = get_system_config(&state, "opsTraceSourceRequestTemplate")
        .await
        .unwrap_or_default();
    Ok(Res::ok(OpsTraceSourceGlobalVo {
        url,
        allowlist,
        token_set,
        api_type,
        request_template,
    }))
}

/// 保存链路查询全局配置（Token 经 credential_crypto 加密存储；单源，高级）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_trace_source_global_set(
    state: State<'_, AppState>,
    req: SetTraceSourceGlobalRequest,
) -> Result<Res<()>, AppError> {
    require_advanced(&state).await?;
    let trimmed_url = req.url.trim();
    if !trimmed_url.is_empty() {
        url::Url::parse(trimmed_url)
            .map_err(|e| AppError::Validation(format!("链路查询地址非法: {e}")))?;
    }
    let api_type = req.api_type.as_deref().unwrap_or("jaeger");
    if !matches!(api_type, "jaeger" | "custom") {
        return Err(AppError::Validation(format!(
            "链路 API 类型仅支持 jaeger/custom，收到: {api_type}"
        )));
    }
    if let Some(tpl) = &req.request_template {
        let tpl = tpl.trim();
        if !tpl.is_empty() {
            serde_json::from_str::<serde_json::Value>(tpl).map_err(|e| {
                AppError::Validation(format!("请求模板不是合法 JSON: {e}"))
            })?;
        }
        set_system_config(&state, "opsTraceSourceRequestTemplate", tpl).await?;
    }
    set_system_config(&state, "opsTraceSourceUrl", trimmed_url).await?;
    set_system_config(&state, "opsTraceSourceApiType", api_type).await?;
    set_system_config(&state, "opsTraceSourceAllowlist", req.allowlist.trim()).await?;
    if let Some(token) = req.token {
        if !token.is_empty() {
            let encrypted = credential_crypto::encrypt(&state.data_dir, &token)
                .map_err(AppError::Internal)?;
            set_system_config(&state, "opsTraceSourceToken", &encrypted).await?;
        }
    }
    Ok(Res::ok(()))
}

// ─── 链路结构化搜索（标准/业务封装自适应） ─────────────────────────

/// 结构化链路查询参数（自然语言由智能体填充；高级表单手填同一结构）
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsTraceSearchParams {
    /// 服务名（可空：不填查全部服务；业务封装端点是否必填依接口约定）
    pub service: Option<String>,
    /// 操作/接口名（可选）
    pub operation: Option<String>,
    /// 结果状态过滤："all" | "error" | "success"
    pub state: Option<String>,
    /// 最小耗时（毫秒，可选）
    pub min_duration_ms: Option<u64>,
    /// 返回条数（可选，默认 15，上限 100）
    pub limit: Option<u32>,
    /// 回看窗口（分钟，可选，默认 30）
    pub lookback_minutes: Option<u64>,
    /// 精确 traceId（可选，优先于其他条件）
    pub trace_id: Option<String>,
}

/// 按 API 类型把结构化参数转为实际请求：标准 Jaeger → /api/traces（微秒）；
/// 业务封装 → 请求模板 JSON（params 占位符替换 + 固定参数 + 自定义头）。
/// 返回 (url, method, 额外头, POST body)
#[allow(clippy::type_complexity)]
fn build_trace_request(
    base: &str,
    api_type: &str,
    template: &str,
    q: &OpsTraceSearchParams,
) -> Result<(String, String, Vec<(String, String)>, Option<String>), AppError> {
    let now_s = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let lookback = q.lookback_minutes.unwrap_or(30).max(1);
    let start_s = now_s.saturating_sub(lookback * 60);
    let limit = q.limit.unwrap_or(15).clamp(1, 100);
    let state = q.state.as_deref().unwrap_or("all");
    let service = q.service.as_deref().unwrap_or("").trim();
    if api_type == "custom" {
        // 业务封装：请求模板 JSON（占位符替换）
        let tpl: serde_json::Value = if template.trim().is_empty() {
            return Err(AppError::Validation(
                "业务封装链路端点需要「请求模板」：在「配置」弹窗中按接口约束填写（含 start/end 等必填参数）".into(),
            ));
        } else {
            serde_json::from_str(template.trim())
                .map_err(|e| AppError::Validation(format!("请求模板不是合法 JSON: {e}")))?
        };
        let method = tpl
            .get("method")
            .and_then(|v| v.as_str())
            .unwrap_or("get")
            .to_lowercase();
        let time_unit = tpl.get("timeUnit").and_then(|v| v.as_str()).unwrap_or("s");
        let unit_div = match time_unit {
            "ms" => 1000u64,
            "us" => 1_000_000,
            _ => 1,
        };
        // 占位符值（按 timeUnit 换算 start/end/minDuration；state 可经 stateMap 映射枚举值）
        let state_map = tpl.get("stateMap").and_then(|m| m.as_object());
        let fill = |name: &str| -> Option<String> {
            match name {
                "service" => (!service.is_empty()).then(|| service.to_string()),
                "operation" => q.operation.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string),
                "start" => Some((start_s * unit_div).to_string()),
                "end" => Some((now_s * unit_div).to_string()),
                "minDuration" => q.min_duration_ms.map(|ms| (ms * unit_div).to_string()),
                "limit" => Some(limit.to_string()),
                "state" => Some(match state_map.and_then(|m| m.get(state)).and_then(|x| x.as_str()) {
                    Some(mapped) => mapped.to_string(),
                    None => state.to_string(),
                }),
                "traceId" => q.trace_id.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string),
                _ => None,
            }
        };
        let subst = |v: &serde_json::Value| -> Option<String> {
            let s = v.as_str()?;
            let mut out = String::new();
            let mut rest = s;
            while let Some(l) = rest.find('{') {
                out.push_str(rest.get(..l)?);
                let close = rest.get(l..)?.find('}')? + l;
                let name = rest.get(l + 1..close)?;
                match fill(name.trim()) {
                    Some(val) => out.push_str(&val),
                    // 占位符无值（如未填操作名）→ 整个参数省略
                    None => return None,
                }
                rest = rest.get(close + 1..)?;
            }
            out.push_str(rest);
            Some(out)
        };
        let mut pairs: Vec<(String, String)> = Vec::new();
        if let Some(params) = tpl.get("params").and_then(|v| v.as_object()) {
            for (k, v) in params {
                let val = match v {
                    serde_json::Value::String(_) => subst(v),
                    other => Some(match other {
                        serde_json::Value::String(s) => s.clone(),
                        o => o.to_string(),
                    }),
                };
                if let Some(val) = val {
                    pairs.push((k.clone(), val));
                }
            }
        }
        let mut headers: Vec<(String, String)> = Vec::new();
        if let Some(hs) = tpl.get("headers").and_then(|v| v.as_object()) {
            for (k, v) in hs {
                if let Some(vs) = v.as_str() {
                    headers.push((k.clone(), vs.to_string()));
                }
            }
        }
        if method == "post_json" {
            let obj: serde_json::Map<String, serde_json::Value> = pairs
                .into_iter()
                .map(|(k, raw)| {
                    (
                        k,
                        serde_json::from_str::<serde_json::Value>(&raw)
                            .unwrap_or(serde_json::Value::String(raw)),
                    )
                })
                .collect();
            let body = serde_json::Value::Object(obj).to_string();
            return Ok((base.trim_end_matches('/').to_string(), "post_json".to_string(), headers, Some(body)));
        }
        let sep = if base.contains('?') { '&' } else { '?' };
        let qs: String = pairs
            .iter()
            .map(|(k, v)| format!("{}={}", urlencoding_encode(k), urlencoding_encode(v)))
            .collect::<Vec<_>>()
            .join("&");
        let url = format!("{}{sep}{qs}", base.trim_end_matches('/'));
        return Ok((url, "get".to_string(), headers, None));
    }
    // 标准 Jaeger：/api/traces，start/end 微秒
    if service.is_empty() {
        return Err(AppError::Validation(
            "标准 Jaeger 查询需要服务名（service）".into(),
        ));
    }
    let start_us = start_s * 1_000_000;
    let end_us = now_s * 1_000_000;
    if let Some(tid) = q.trace_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        return Ok((
            format!("{}/api/trace/{}", base.trim_end_matches('/'), tid),
            "get".to_string(),
            Vec::new(),
            None,
        ));
    }
    let mut qs = vec![format!("service={}", urlencoding_encode(service))];
    if let Some(op) = q.operation.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        qs.push(format!("operation={}", urlencoding_encode(op)));
    }
    qs.push(format!("start={start_us}"));
    qs.push(format!("end={end_us}"));
    if let Some(ms) = q.min_duration_ms {
        qs.push(format!("minDuration={}", ms * 1000));
    }
    if state == "error" {
        qs.push(format!("tags={}", urlencoding_encode(r#"{"error":"true"}"#)));
    }
    qs.push(format!("limit={limit}"));
    let url = format!("{}/api/traces?{}", base.trim_end_matches('/'), qs.join("&"));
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
) -> Result<Res<OpsTraceSearchVo>, AppError> {
    require_advanced(&state).await?;
    let base = get_system_config(&state, "opsTraceSourceUrl")
        .await
        .unwrap_or_default();
    let base = base.trim().trim_end_matches('/').to_string();
    if base.is_empty() {
        return Err(AppError::Validation(
            "请先在「配置」弹窗中填写链路源地址并保存".into(),
        ));
    }
    let api_type = get_system_config(&state, "opsTraceSourceApiType")
        .await
        .unwrap_or_else(|| "jaeger".to_string());
    let template = get_system_config(&state, "opsTraceSourceRequestTemplate")
        .await
        .unwrap_or_default();
    let token = {
        let encrypted = get_system_config(&state, "opsTraceSourceToken")
            .await
            .unwrap_or_default();
        if encrypted.is_empty() {
            String::new()
        } else {
            credential_crypto::decrypt(&state.data_dir, &encrypted).unwrap_or_default()
        }
    };
    let allowlist = crate::config::http_egress::parse_allowlist(
        &get_system_config(&state, "opsTraceSourceAllowlist")
            .await
            .unwrap_or_default(),
    );
    let (url, method, extra_headers, body) = build_trace_request(&base, &api_type, &template, &req)?;
    let raw_headers: Vec<(&str, &str)> =
        extra_headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let body_ref = body.as_deref();
    let (status, resp, scheme) = trace_fetch_with(&url, method.as_str(), &raw_headers, body_ref, &allowlist, &token).await?;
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
    /// 数据源是否提供服务列表接口（业务封装端点因接口而异，通常不可用）
    pub supported: bool,
    /// 耗时（毫秒）
    pub elapsed_ms: u64,
    /// 实际鉴权 scheme："Bearer" / "Token" / ""（无鉴权）
    pub auth_scheme: String,
    /// 实际请求 URL（截断 300）
    pub request_url: String,
}

/// 链路服务列表（高级）：标准 Jaeger → GET {base}/api/services；
/// 业务封装端点的服务列表接口因端点而异（无通用约定），返回 supported=false 交由用户手填
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_trace_services(state: State<'_, AppState>) -> Result<Res<OpsTraceServicesVo>, AppError> {
    require_advanced(&state).await?;
    let base = get_system_config(&state, "opsTraceSourceUrl")
        .await
        .unwrap_or_default();
    let base = base.trim().trim_end_matches('/').to_string();
    if base.is_empty() {
        return Err(AppError::Validation(
            "请先在「配置」弹窗中填写链路源地址并保存".into(),
        ));
    }
    let api_type = get_system_config(&state, "opsTraceSourceApiType")
        .await
        .unwrap_or_else(|| "jaeger".to_string());
    if api_type != "jaeger" {
        return Ok(Res::ok(OpsTraceServicesVo {
            services: vec![],
            supported: false,
            elapsed_ms: 0,
            auth_scheme: String::new(),
            request_url: String::new(),
        }));
    }
    let token = {
        let encrypted = get_system_config(&state, "opsTraceSourceToken")
            .await
            .unwrap_or_default();
        if encrypted.is_empty() {
            String::new()
        } else {
            credential_crypto::decrypt(&state.data_dir, &encrypted).unwrap_or_default()
        }
    };
    let allowlist = crate::config::http_egress::parse_allowlist(
        &get_system_config(&state, "opsTraceSourceAllowlist")
            .await
            .unwrap_or_default(),
    );
    let url = format!("{base}/api/services");
    let t0 = std::time::Instant::now();
    let (status, resp, scheme) = trace_fetch_with(&url, "get", &[], None, &allowlist, &token).await?;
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

/// 带「模板自定义头 + 请求体」的链路请求：先 Bearer，401/403 换 Token scheme 重试
async fn trace_fetch_with(
    url: &str,
    method: &str,
    extra_headers: &[(&str, &str)],
    body: Option<&str>,
    allowlist: &[String],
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
    ) -> Result<(u16, String), AppError> {
        crate::config::http_egress::fetch_json_request(
            url,
            extra_headers,
            if is_post { body } else { None },
            allowlist,
            true,
            scheme,
            Some(HTTP_MAX_QUERY_RESPONSE_BYTES),
        )
        .await
    }
    if token.is_empty() {
        let (status, resp) = one_fetch(None, url, extra_headers, body, is_post, allowlist).await?;
        Ok((status, resp, String::new()))
    } else {
        let (first, resp) =
            one_fetch(Some(("Bearer", token)), url, extra_headers, body, is_post, allowlist).await?;
        if first == 401 || first == 403 {
            let (retry, resp) =
                one_fetch(Some(("Token", token)), url, extra_headers, body, is_post, allowlist).await?;
            Ok((retry, resp, "Token".to_string()))
        } else {
            Ok((first, resp, "Bearer".to_string()))
        }
    }
}

/// 自然语言查链路返回：智能体生成的结构化参数 + 一句话解释 + 原始响应
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsTraceNlVo {
    /// 生成的结构化查询参数（前端回填表单，可改）
    pub params: OpsTraceSearchParams,
    /// 一句话解释
    pub explain: String,
    /// 查询原始响应（与 ops_trace_search 相同，前端自适应解析）
    pub raw: String,
    pub truncated: bool,
    pub auth_scheme: String,
    pub request_url: String,
}

/// 自然语言查链路（高级）：智能体（low 档快速模型）把问题转成结构化链路查询并执行。
/// 上下文：端点请求模板（业务封装的参数名/固定参数/约束）+ 标准协议惯例 + 会话内
/// 见过的服务名样例。模型未配置时报错提示。
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_trace_nl_query(
    state: State<'_, AppState>,
    question: String,
    recent: Option<serde_json::Value>,
) -> Result<Res<OpsTraceNlVo>, AppError> {
    use crate::commands::chat::stream_chat::{
        build_chat_ai_model_config, resolve_model_mode, ModelMode, ModelTier,
    };
    use crab_chatmodel::{ChatAiModel, ChatAiModelBuilder, ChatContextManager};
    require_advanced(&state).await?;
    let question = question.trim().to_string();
    if question.is_empty() {
        return Err(AppError::Validation("请描述要查询的链路".into()));
    }
    let vendor = get_system_config(&state, "modelVendor").await.unwrap_or_default();
    let name = get_system_config(&state, "modelName").await.unwrap_or_default();
    let url = get_system_config(&state, "modelUrl").await.unwrap_or_default();
    let api_key = get_system_config(&state, "apiKey").await.unwrap_or_default();
    let mode = resolve_model_mode(&state.system_config_mapper, &vendor).await;
    let configured = match mode {
        ModelMode::Remote => !vendor.is_empty(),
        ModelMode::Local => !crate::commands::model_config::read_local_high_models(&state.system_config_mapper)
            .await
            .is_empty(),
        ModelMode::Direct => !name.is_empty(),
    };
    if !configured {
        return Err(AppError::Validation("AI 模型未配置，请先在模型配置中完成设置".into()));
    }
    // 端点合同：业务封装给模板原文（参数名/固定值/约束都在里面），标准给 Jaeger 惯例
    let api_type = get_system_config(&state, "opsTraceSourceApiType")
        .await
        .unwrap_or_else(|| "jaeger".to_string());
    let template = get_system_config(&state, "opsTraceSourceRequestTemplate")
        .await
        .unwrap_or_default();
    let contract = if api_type == "custom" {
        if template.trim().is_empty() {
            return Err(AppError::Validation(
                "业务封装链路端点需要「请求模板」，请在「配置」弹窗中填写".into(),
            ));
        }
        format!(
            "本端点为业务封装查询端点，其请求模板（JSON）如下——参数名、取值范围、必填项以模板为准：\n{template}"
        )
    } else {
        "本端点为标准 Jaeger HTTP API：查询参数为 service/operation/start/end(微秒)/minDuration(微秒)/limit，\
         state=error 时以 tags={\"error\":\"true\"} 过滤。"
            .to_string()
    };
    let recent_ctx = recent
        .as_ref()
        .map(|r| serde_json::to_string(r).unwrap_or_default())
        .unwrap_or_default();
    let prompt = format!(
        "你是运维链路查询助手。把用户的自然语言问题转换成结构化链路查询参数。\n\
         {contract}\n\
         只输出一行 JSON：{{\"service\":\"\",\"operation\":\"\",\"state\":\"all|error|success\",\"minDurationMs\":0,\"limit\":15,\"lookbackMinutes\":30,\"traceId\":\"\",\"explain\":\"一句话解释\"}}\n\
         规则：\n\
         1. 不确定的字段留空或 0；service 可空——用户没指明服务名时不填（将查询全部服务，不要猜测）\n\
         2. 用户没提错误/成功过滤时 state 用 all；提到「报错/失败」用 error，「成功」用 success\n\
         3. 「最近 10 分钟」→ lookbackMinutes=10；「超过 500ms」→ minDurationMs=500\n\
         4. 用户提到的应用名原样填 service；traceId 出现时其他条件置空\n\
         5. minDurationMs/lookbackMinutes/limit 为整数，不要单位\n\
         {recent_ctx_section}\n用户问题：{question}",
        recent_ctx_section = if recent_ctx.is_empty() {
            String::new()
        } else {
            format!("本会话最近出现过的服务名样例（JSON）：{recent_ctx}\n")
        },
    );
    let mut ctx = ChatContextManager::new();
    ctx.add_user_message(&prompt);
    let config = build_chat_ai_model_config(
        &vendor,
        &name,
        &url,
        &api_key,
        &state.system_config_mapper,
        ModelTier::Low,
        None,
    )
    .await;
    let mut builder = ChatAiModelBuilder::new()
        .vendor(config.vendor.clone().unwrap_or_else(|| "openai".to_string()))
        .model_code(config.model_code.clone().unwrap_or_default())
        .context_manager(ctx)
        .quality(crab_serverapi::gateway::QualityType::Low);
    if let Some(v) = &config.api_key {
        builder = builder.api_key(v.clone());
    }
    if let Some(v) = &config.model_url {
        builder = builder.model_url(v.clone());
    }
    if let Some(v) = &config.remote_server_api_key {
        builder = builder.remote_server_api_key(v.clone());
    }
    if let Some(v) = &config.client_id {
        builder = builder.client_id(v.clone());
    }
    if let Some(v) = &config.public_key {
        builder = builder.public_key(v.clone());
    }
    let instance = builder
        .build()
        .map_err(|e| AppError::Business(format!("构建链路查询模型失败: {e}")))?;
    let answer = match instance {
        crab_chatmodel::builder::ChatModelInstance::OpenAi(m) => m.send_to_ai("ops-trace-nl").await,
        crab_chatmodel::builder::ChatModelInstance::DeepSeek(m) => m.send_to_ai("ops-trace-nl").await,
        crab_chatmodel::builder::ChatModelInstance::Doubao(m) => m.send_to_ai("ops-trace-nl").await,
        crab_chatmodel::builder::ChatModelInstance::GLM(m) => m.send_to_ai("ops-trace-nl").await,
        crab_chatmodel::builder::ChatModelInstance::Kimi(m) => m.send_to_ai("ops-trace-nl").await,
        crab_chatmodel::builder::ChatModelInstance::MiniMax(m) => m.send_to_ai("ops-trace-nl").await,
        crab_chatmodel::builder::ChatModelInstance::Qwen(m) => m.send_to_ai("ops-trace-nl").await,
        crab_chatmodel::builder::ChatModelInstance::OpenRouter(m) => m.send_to_ai("ops-trace-nl").await,
        crab_chatmodel::builder::ChatModelInstance::ServerRemote(m) => m.send_to_ai("ops-trace-nl").await,
    }
    .map_err(|e| AppError::Business(format!("智能体生成查询失败: {e}")))?;
    let answer_text = answer.text_content().trim().to_string();
    eprintln!(
        "[ops_trace_nl] answer: {}",
        answer_text.chars().take(300).collect::<String>()
    );
    let (params, explain) = parse_trace_nl(&answer_text).ok_or_else(|| {
        let excerpt: String = answer_text.chars().take(160).collect();
        AppError::Business(format!("智能体未返回有效查询参数，回答片段: {excerpt}"))
    })?;
    // 执行（复用结构化搜索）
    let base = get_system_config(&state, "opsTraceSourceUrl")
        .await
        .unwrap_or_default();
    let base = base.trim().trim_end_matches('/').to_string();
    if base.is_empty() {
        return Err(AppError::Validation("请先在「配置」弹窗中填写链路源地址".into()));
    }
    let token = {
        let encrypted = get_system_config(&state, "opsTraceSourceToken")
            .await
            .unwrap_or_default();
        if encrypted.is_empty() {
            String::new()
        } else {
            credential_crypto::decrypt(&state.data_dir, &encrypted).unwrap_or_default()
        }
    };
    let allowlist = crate::config::http_egress::parse_allowlist(
        &get_system_config(&state, "opsTraceSourceAllowlist")
            .await
            .unwrap_or_default(),
    );
    let (req_url, method, extra_headers, body) =
        build_trace_request(&base, &api_type, &template, &params)?;
    eprintln!("[ops_trace_nl] {method} {req_url}");
    let raw_headers: Vec<(&str, &str)> =
        extra_headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let body_ref = body.as_deref();
    let (status, resp, scheme) =
        trace_fetch_with(&req_url, method.as_str(), &raw_headers, body_ref, &allowlist, &token).await?;
    if status != 200 {
        let excerpt: String = resp.chars().take(200).collect();
        eprintln!("[ops_trace_nl] http {status}: {excerpt}");
        return Err(AppError::Business(format!(
            "链路查询返回 HTTP {status}，响应片段: {excerpt}"
        )));
    }
    let truncated = resp.len() > 400_000;
    let raw: String = if truncated { resp.chars().take(400_000).collect() } else { resp };
    Ok(Res::ok(OpsTraceNlVo {
        params,
        explain,
        raw,
        truncated,
        auth_scheme: scheme,
        request_url: if req_url.len() > 300 { req_url.chars().take(300).collect() } else { req_url },
    }))
}

/// 解析智能体的链路查询 JSON（容忍围栏与前后缀）
fn parse_trace_nl(answer: &str) -> Option<(OpsTraceSearchParams, String)> {
    let trimmed = answer.trim();
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    if end <= start {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(trimmed.get(start..=end)?).ok()?;
    let pick_str = |keys: &[&str]| -> Option<String> {
        keys.iter()
            .find_map(|k| v.get(*k))
            .and_then(|x| x.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let params = OpsTraceSearchParams {
        service: pick_str(&["service", "app", "serviceName"]),
        operation: pick_str(&["operation", "operationName", "endpoint"]),
        state: pick_str(&["state", "traceState"]).filter(|s| matches!(s.as_str(), "all" | "error" | "success")),
        min_duration_ms: v.get("minDurationMs").and_then(|x| x.as_u64()).filter(|n| *n > 0),
        limit: v.get("limit").and_then(|x| x.as_u64()).map(|n| n.clamp(1, 100) as u32),
        lookback_minutes: v.get("lookbackMinutes").and_then(|x| x.as_u64()).filter(|n| *n > 0),
        trace_id: pick_str(&["traceId", "traceID", "trace_id"]),
    };
    // service/traceId 均空也放行：service 缺省 = 查询全部服务（{service} 占位符自动省略）
    let explain = v
        .get("explain")
        .and_then(|e| e.as_str())
        .unwrap_or_default()
        .trim()
        .to_string();
    Some((params, explain))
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
) -> Result<Res<OpsMetricProbeVo>, AppError> {
    require_advanced(&state).await?;
    use crate::config::prometheus_metric_provider::{AuthScheme, QueryApi};
    let url = item.url.trim().to_string();
    if url.is_empty() {
        return Err(AppError::Validation("请先填写来源地址".into()));
    }
    url::Url::parse(&url).map_err(|e| AppError::Validation(format!("API 地址非法: {e}")))?;
    // Token 留空沿用已保存配置（与批量测试 run_obs_item_test 一致）
    let token = match item.token.as_deref() {
        Some(t) if !t.is_empty() => t.to_string(),
        _ => {
            let encrypted = get_system_config(&state, "opsMetricSourceToken")
                .await
                .unwrap_or_default();
            if encrypted.is_empty() {
                String::new()
            } else {
                credential_crypto::decrypt(&state.data_dir, &encrypted).unwrap_or_default()
            }
        }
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
        true,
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
            true,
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

/// 链路查询原始响应
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsTraceQueryVo {
    /// HTTP 状态码
    pub status_code: u16,
    /// 请求耗时（毫秒）
    pub elapsed_ms: u64,
    /// 实际使用的鉴权 scheme：""（无鉴权）/ Bearer / Token
    pub auth_scheme: String,
    /// 响应体（超过 200_000 字符截断）
    pub body: String,
    /// 响应体是否被截断
    pub truncated: bool,
}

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
) -> Result<Res<Vec<crate::config::prometheus_metric_provider::MetricSeries>>, AppError> {
    use crate::config::prometheus_metric_provider::{AuthScheme, PrometheusMetricProvider, QueryApi};
    require_advanced(&state).await?;
    let promql = query.trim();
    if promql.is_empty() {
        return Err(AppError::Validation("请输入 PromQL 查询".into()));
    }
    let url = get_system_config(&state, "opsMetricSourceUrl")
        .await
        .unwrap_or_default();
    if url.trim().is_empty() {
        return Err(AppError::Validation(
            "请先在「配置」页填写外部指标源地址".into(),
        ));
    }
    let token = {
        let encrypted = get_system_config(&state, "opsMetricSourceToken")
            .await
            .unwrap_or_default();
        if encrypted.is_empty() {
            String::new()
        } else {
            credential_crypto::decrypt(&state.data_dir, &encrypted).unwrap_or_default()
        }
    };
    let allowlist = get_system_config(&state, "opsMetricSourceAllowlist")
        .await
        .unwrap_or_default();
    let api_type = get_system_config(&state, "opsMetricSourceApiType")
        .await
        .unwrap_or_else(|| "prometheus".to_string());
    let auth_scheme = get_system_config(&state, "opsMetricSourceAuthScheme")
        .await
        .unwrap_or_else(|| "bearer".to_string());
    let series_path = get_system_config(&state, "opsMetricSourceSeriesPath")
        .await
        .unwrap_or_default();
    let provider = PrometheusMetricProvider::new(
        url.trim().to_string(),
        if token.is_empty() { None } else { Some(token) },
        crate::config::http_egress::parse_allowlist(&allowlist),
        true,
        QueryApi::from_config(&api_type),
        AuthScheme::from_config(&auth_scheme),
        Some(series_path),
    );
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
                Some(now_ms.saturating_sub(mins * 60 * 1000)),
                Some(now_ms),
                step,
            )
        }
        None => (None, None, 60),
    };
    // limit 0 = 不限制（控制台全量展示，前端滚动渲染；响应体有 16MB 出网上限兜底）
    let limit = limit.unwrap_or(0);
    let series = provider
        .query_series(promql, start_ms, end_ms, step, limit)
        .await
        .map_err(AppError::Business)?;
    Ok(Res::ok(series))
}

/// 指标名发现返回（原生数据源 /api/v1/label/__name__/values）
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsMetricNamesVo {
    /// 全部指标名（通常数千个，前端本地过滤）
    pub names: Vec<String>,
}

/// 指标名发现（高级）：原生 Prometheus 拉取全部指标名，供指标查询面板搜索点选 ——
/// 指标系统指标成千上万，不做硬编码枚举，以数据源为准
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_metric_names(
    state: State<'_, AppState>,
) -> Result<Res<OpsMetricNamesVo>, AppError> {
    require_advanced(&state).await?;
    let names = fetch_metric_names(&state).await?;
    Ok(Res::ok(OpsMetricNamesVo { names }))
}

/// 拉取原生指标源的全部指标名（/api/v1/label/__name__/values，含 401/403 Token 重试）
async fn fetch_metric_names(state: &State<'_, AppState>) -> Result<Vec<String>, AppError> {
    use crate::config::prometheus_metric_provider::QueryApi;
    let base = get_system_config(state, "opsMetricSourceUrl")
        .await
        .unwrap_or_default();
    let base = base.trim().trim_end_matches('/').to_string();
    if base.is_empty() {
        return Err(AppError::Validation(
            "请先在「配置」弹窗中填写指标源地址并保存".into(),
        ));
    }
    let api_type = get_system_config(state, "opsMetricSourceApiType")
        .await
        .unwrap_or_else(|| "prometheus".to_string());
    if QueryApi::from_config(&api_type) == QueryApi::Custom {
        return Err(AppError::Validation(
            "业务封装端点为单一查询端点，不提供指标名发现；请用预设或直接输入 PromQL".into(),
        ));
    }
    let token = {
        let encrypted = get_system_config(state, "opsMetricSourceToken")
            .await
            .unwrap_or_default();
        if encrypted.is_empty() {
            String::new()
        } else {
            credential_crypto::decrypt(&state.data_dir, &encrypted).unwrap_or_default()
        }
    };
    let raw_allowlist = get_system_config(state, "opsMetricSourceAllowlist")
        .await
        .unwrap_or_default();
    let url = format!("{base}/api/v1/label/__name__/values");
    let allow = crate::config::http_egress::parse_allowlist(&raw_allowlist);
    let auth: Option<(&str, &str)> =
        if token.is_empty() { None } else { Some(("Bearer", token.as_str())) };
    let (mut status, body) = crate::config::http_egress::fetch_text(
        &url,
        &allow,
        true,
        auth,
        Some(crate::config::http_egress::HTTP_MAX_QUERY_RESPONSE_BYTES),
    )
    .await?;
    // 401/403 → Token scheme 重试（与指标查询同一兼容策略）
    let (status, body) = if matches!(status, 401 | 403) && !token.is_empty() {
        crate::config::http_egress::fetch_text(
            &url,
            &allow,
            true,
            Some(("Token", token.as_str())),
            Some(crate::config::http_egress::HTTP_MAX_QUERY_RESPONSE_BYTES),
        )
        .await?
    } else {
        (status, body)
    };
    if status != 200 {
        return Err(AppError::Business(format!(
            "指标名发现返回非 200: {status}"
        )));
    }
    serde_json::from_str::<serde_json::Value>(&body)
        .ok()
        .and_then(|v| {
            v.get("data")
                .and_then(|d| d.as_array())
                .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        })
        .ok_or_else(|| {
            let excerpt: String = body.chars().take(200).collect();
            AppError::Business(format!("指标名响应解析失败，响应体片段: {excerpt}"))
        })
}

/// 自然语言查指标返回：智能体生成的 PromQL + 一句话解释 + 查询结果
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsMetricNlVo {
    /// 智能体生成的 PromQL（前端回填自定义输入框，可继续修改）
    pub promql: String,
    /// 一句话解释（问题到指标的映射思路）
    pub explain: String,
    /// 查询结果（与 ops_metric_query 相同结构，范围查询近 5 分钟）
    pub series: Vec<crate::config::prometheus_metric_provider::MetricSeries>,
}

/// 从模型回答中提取严格 JSON（容忍 ```json 围栏与前后缀文本）
fn extract_nl_json(answer: &str) -> Option<(String, String)> {
    let trimmed = answer.trim();
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    if end <= start {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(trimmed.get(start..=end)?).ok()?;
    let promql = v.get("promql")?.as_str()?.trim().to_string();
    if promql.is_empty() {
        return None;
    }
    let explain = v
        .get("explain")
        .and_then(|e| e.as_str())
        .unwrap_or_default()
        .trim()
        .to_string();
    Some((promql, explain))
}

/// 自然语言查指标（高级）：智能体（low 档快速模型）把问题转成 PromQL 并立即执行。
/// 上下文：原生数据源注入按问题关键词节选的指标名；业务封装注入前端传来的
/// 最近查询指标名与标签样例（会话内积累）。模型未配置时报错提示。
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_metric_nl_query(
    state: State<'_, AppState>,
    question: String,
    recent: Option<serde_json::Value>,
) -> Result<Res<OpsMetricNlVo>, AppError> {
    use crate::commands::chat::stream_chat::{
        build_chat_ai_model_config, resolve_model_mode, ModelMode, ModelTier,
    };
    use crab_chatmodel::{ChatAiModel, ChatAiModelBuilder, ChatContextManager};
    use crate::config::prometheus_metric_provider::{AuthScheme, PrometheusMetricProvider, QueryApi};
    require_advanced(&state).await?;
    let question = question.trim().to_string();
    if question.is_empty() {
        return Err(AppError::Validation("请描述要查询的指标".into()));
    }
    // 模型配置（与命令风险判定同一来源；未配置报错）
    let vendor = get_system_config(&state, "modelVendor")
        .await
        .unwrap_or_default();
    let name = get_system_config(&state, "modelName")
        .await
        .unwrap_or_default();
    let url = get_system_config(&state, "modelUrl")
        .await
        .unwrap_or_default();
    let api_key = get_system_config(&state, "apiKey")
        .await
        .unwrap_or_default();
    let mode = resolve_model_mode(&state.system_config_mapper, &vendor).await;
    let configured = match mode {
        ModelMode::Remote => !vendor.is_empty(),
        ModelMode::Local => !crate::commands::model_config::read_local_high_models(&state.system_config_mapper)
            .await
            .is_empty(),
        ModelMode::Direct => !name.is_empty(),
    };
    if !configured {
        return Err(AppError::Validation(
            "AI 模型未配置，请先在模型配置中完成设置".into(),
        ));
    }
    // 指标上下文：原生拉指标名（按问题关键词节选 ≤80）；业务封装用前端会话内积累
    let api_type = get_system_config(&state, "opsMetricSourceApiType")
        .await
        .unwrap_or_else(|| "prometheus".to_string());
    let mut metric_context = String::new();
    if QueryApi::from_config(&api_type) == QueryApi::Native {
        if let Ok(names) = fetch_metric_names(&state).await {
            let keys: Vec<&str> = question
                .split(|c: char| c.is_whitespace() || "，。、：？！（）(){}".contains(c))
                .filter(|w| w.chars().count() >= 2)
                .collect();
            let picked: Vec<&String> = names
                .iter()
                .filter(|n| keys.is_empty() || keys.iter().any(|k| n.to_lowercase().contains(&k.to_lowercase())))
                .take(80)
                .collect();
            let shown: Vec<&str> = picked.iter().map(|s| s.as_str()).collect();
            if !shown.is_empty() {
                metric_context = format!("可用指标名（节选）：{}", shown.join(", "));
            }
        }
    } else if let Some(recent) = &recent {
        metric_context = format!(
            "本会话最近查询出现过的指标名与标签样例（JSON）：{}",
            serde_json::to_string(recent).unwrap_or_default()
        );
    }
    // 智能体生成 PromQL
    let prompt = format!(
        "你是运维指标查询助手。把用户的自然语言问题转换成一条 Prometheus PromQL 查询。\n\
         要求：\n\
         1. 只输出一行 JSON：{{\"promql\":\"...\",\"explain\":\"一句话解释映射思路\"}}，不要输出其他任何内容\n\
         2. 指标名优先从「可用指标名」里选最匹配的；未提供时按 Prometheus 社区标准命名习惯（node_/redis_/mysql_/http_server_requests_ 等）\n\
         3. 用标签过滤锁定目标（如 {{env=\"prod\", application=\"xxx\"}}），标签键值以「最近标签样例」为准，不确定就不过滤\n\
         4. rate/increase 等区间函数保留 [5m]；查当前值（瞬时）不写区间\n\
         5. 用户说「近 5 分钟/近 1 小时」等时间范围由系统控制，不要写进 PromQL\n\
         {metric_context}\n\n用户问题：{question}"
    );
    let mut ctx = ChatContextManager::new();
    ctx.add_user_message(&prompt);
    let config = build_chat_ai_model_config(
        &vendor,
        &name,
        &url,
        &api_key,
        &state.system_config_mapper,
        ModelTier::Low,
        None,
    )
    .await;
    let mut builder = ChatAiModelBuilder::new()
        .vendor(config.vendor.clone().unwrap_or_else(|| "openai".to_string()))
        .model_code(config.model_code.clone().unwrap_or_default())
        .context_manager(ctx)
        .quality(crab_serverapi::gateway::QualityType::Low);
    if let Some(v) = &config.api_key {
        builder = builder.api_key(v.clone());
    }
    if let Some(v) = &config.model_url {
        builder = builder.model_url(v.clone());
    }
    if let Some(v) = &config.remote_server_api_key {
        builder = builder.remote_server_api_key(v.clone());
    }
    if let Some(v) = &config.client_id {
        builder = builder.client_id(v.clone());
    }
    if let Some(v) = &config.public_key {
        builder = builder.public_key(v.clone());
    }
    let instance = builder.build()
        .map_err(|e| AppError::Business(format!("构建指标查询模型失败: {e}")))?;
    let answer = match instance {
        crab_chatmodel::builder::ChatModelInstance::OpenAi(m) => m.send_to_ai("ops-metric-nl").await,
        crab_chatmodel::builder::ChatModelInstance::DeepSeek(m) => m.send_to_ai("ops-metric-nl").await,
        crab_chatmodel::builder::ChatModelInstance::Doubao(m) => m.send_to_ai("ops-metric-nl").await,
        crab_chatmodel::builder::ChatModelInstance::GLM(m) => m.send_to_ai("ops-metric-nl").await,
        crab_chatmodel::builder::ChatModelInstance::Kimi(m) => m.send_to_ai("ops-metric-nl").await,
        crab_chatmodel::builder::ChatModelInstance::MiniMax(m) => m.send_to_ai("ops-metric-nl").await,
        crab_chatmodel::builder::ChatModelInstance::Qwen(m) => m.send_to_ai("ops-metric-nl").await,
        crab_chatmodel::builder::ChatModelInstance::OpenRouter(m) => m.send_to_ai("ops-metric-nl").await,
        crab_chatmodel::builder::ChatModelInstance::ServerRemote(m) => m.send_to_ai("ops-metric-nl").await,
    }
    .map_err(|e| AppError::Business(format!("智能体生成查询失败: {e}")))?;
    let answer_text = answer.text_content().trim().to_string();
    let (promql, explain) = extract_nl_json(&answer_text).ok_or_else(|| {
        let excerpt: String = answer_text.chars().take(160).collect();
        AppError::Business(format!("智能体未返回有效查询，回答片段: {excerpt}"))
    })?;
    // 执行（近 5 分钟范围查询；step 15s，图更顺滑）
    let src_url = get_system_config(&state, "opsMetricSourceUrl")
        .await
        .unwrap_or_default();
    if src_url.trim().is_empty() {
        return Err(AppError::Validation("请先在「配置」弹窗中填写指标源地址".into()));
    }
    let token = {
        let encrypted = get_system_config(&state, "opsMetricSourceToken")
            .await
            .unwrap_or_default();
        if encrypted.is_empty() {
            String::new()
        } else {
            credential_crypto::decrypt(&state.data_dir, &encrypted).unwrap_or_default()
        }
    };
    let allowlist = get_system_config(&state, "opsMetricSourceAllowlist")
        .await
        .unwrap_or_default();
    let auth_scheme = get_system_config(&state, "opsMetricSourceAuthScheme")
        .await
        .unwrap_or_else(|| "bearer".to_string());
    let series_path = get_system_config(&state, "opsMetricSourceSeriesPath")
        .await
        .unwrap_or_default();
    let provider = PrometheusMetricProvider::new(
        src_url.trim().to_string(),
        if token.is_empty() { None } else { Some(token) },
        crate::config::http_egress::parse_allowlist(&allowlist),
        true,
        QueryApi::from_config(&api_type),
        AuthScheme::from_config(&auth_scheme),
        Some(series_path),
    );
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let series = provider
        .query_series(
            &promql,
            Some(now_ms.saturating_sub(5 * 60 * 1000)),
            Some(now_ms),
            15,
            0,
        )
        .await
        .map_err(AppError::Business)?;
    Ok(Res::ok(OpsMetricNlVo { promql, explain, series }))
}

/// 链路查询原始控制台（高级）：按已保存的链路查询地址 GET（可带 query 参数），
/// 返回状态码 / 耗时 / 鉴权方式 / 响应体（截断 200KB）；兼作业务 API 形状探索
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_trace_query(
    state: State<'_, AppState>,
    params: Option<String>,
) -> Result<Res<OpsTraceQueryVo>, AppError> {
    require_advanced(&state).await?;
    let base = get_system_config(&state, "opsTraceSourceUrl")
        .await
        .unwrap_or_default();
    let base = base.trim().to_string();
    if base.is_empty() {
        return Err(AppError::Validation("请先在「配置」页填写链路查询地址".into()));
    }
    let token = {
        let encrypted = get_system_config(&state, "opsTraceSourceToken")
            .await
            .unwrap_or_default();
        if encrypted.is_empty() {
            String::new()
        } else {
            credential_crypto::decrypt(&state.data_dir, &encrypted).unwrap_or_default()
        }
    };
    let raw_allowlist = get_system_config(&state, "opsTraceSourceAllowlist")
        .await
        .unwrap_or_default();
    let url = match params.as_deref().map(str::trim) {
        Some(p) if !p.is_empty() => {
            let sep = if base.contains('?') { '&' } else { '?' };
            format!("{base}{sep}{p}")
        }
        _ => base,
    };
    let allowlist = crate::config::http_egress::parse_allowlist(&raw_allowlist);
    let started = std::time::Instant::now();
    let (status, body, auth_scheme) =
        trace_fetch(&url, &allowlist, true, &token).await?;
    let elapsed_ms = started.elapsed().as_millis() as u64;
    let truncated = body.chars().count() > 200_000;
    let body: String = body.chars().take(200_000).collect();
    Ok(Res::ok(OpsTraceQueryVo {
        status_code: status,
        elapsed_ms,
        auth_scheme,
        body,
        truncated,
    }))
}