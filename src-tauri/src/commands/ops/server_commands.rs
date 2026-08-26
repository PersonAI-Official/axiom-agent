use super::*;
use tauri::State;

use crate::config::credential_crypto;
use crate::config::ops_metric_collector::OpsRefreshResult;
use crate::config::ssh_connection_pool::TestConnectionResult;
use crate::config::AppState;
use crate::error::{AppError, Res};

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