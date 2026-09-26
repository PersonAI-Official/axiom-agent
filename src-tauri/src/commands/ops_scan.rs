//! 自动扫描 Tauri 命令（§3.2）
//!
//! 内置规则库查询、扫描任务 CRUD / 立即执行、隐患列表（过滤分页）与状态流转。

use serde::{Deserialize, Serialize};
use tauri::State;

use crab_storage::{OpsFindingPo, OpsScanTaskPo, SystemConfigMapper, SystemConfigPo};

use crate::config::ops_scan_rules::{
    builtin_rules, parse_rule_states, rule_enabled, serialize_rule_states, RuleProbe,
    RULE_STATES_KEY,
};
use crate::config::AppState;
use crate::error::{AppError, Res};

// ─── 响应 DTO ────────────────────────────────────────────────

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanRuleVo {
    pub id: String,
    pub category: String,
    pub level: String,
    pub title: String,
    /// 规则说明（前端字段名 description）
    #[serde(rename = "description")]
    pub desc: String,
    pub command: String,
    /// 重规则（高开销探测），无用户覆盖时默认禁用
    pub heavy: bool,
    /// 有效启用状态（opsScanRuleStates 覆盖，无覆盖默认 !heavy）
    pub enabled: bool,
    /// 是否数据库规则（probe = Sql，经数据源连接执行）
    pub database: bool,
    /// 适用目标操作系统：固定取值 `linux` / `windows` / `any`
    pub platform: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanTaskVo {
    pub id: String,
    pub name: String,
    pub server_scope: String,
    /// 规则 ID 列表（存储层为逗号分隔串，VO 层拆分为数组）
    pub rule_ids: Vec<String>,
    pub interval_secs: i64,
    /// 每日定点执行时刻（HH:MM，本地时区；null = 按 intervalSecs 周期执行）
    pub daily_time: Option<String>,
    pub enabled: bool,
    pub last_run_at: Option<String>,
    pub last_status: Option<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

impl From<OpsScanTaskPo> for ScanTaskVo {
    fn from(po: OpsScanTaskPo) -> Self {
        Self {
            id: po.id,
            name: po.name,
            server_scope: po.server_scope,
            rule_ids: po
                .rule_ids
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect(),
            interval_secs: po.interval_secs,
            daily_time: po.daily_time,
            enabled: po.enabled != 0,
            last_run_at: po.last_run_at,
            last_status: po.last_status,
            create_time: po.create_time,
            update_time: po.update_time,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FindingVo {
    pub id: String,
    pub server_id: String,
    pub task_id: Option<String>,
    pub rule_id: String,
    pub category: String,
    pub level: String,
    pub title: String,
    pub detail: Option<String>,
    pub evidence: Option<String>,
    pub status: String,
    pub first_seen: Option<String>,
    pub last_seen: Option<String>,
    pub resolved_at: Option<String>,
}

impl From<OpsFindingPo> for FindingVo {
    fn from(po: OpsFindingPo) -> Self {
        Self {
            id: po.id,
            server_id: po.server_id,
            task_id: po.task_id,
            rule_id: po.rule_id,
            category: po.category,
            level: po.level,
            title: po.title,
            detail: po.detail,
            evidence: po.evidence,
            status: po.status,
            first_seen: po.first_seen,
            last_seen: po.last_seen,
            resolved_at: po.resolved_at,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FindingPageVo {
    pub total: i64,
    pub list: Vec<FindingVo>,
}

/// 任务保存入参（id 为空 = 新建，否则更新）
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanTaskInput {
    pub id: Option<String>,
    pub name: String,
    pub server_scope: String,
    /// 规则 ID 列表（存储时合并为逗号分隔串）
    #[serde(default)]
    pub rule_ids: Vec<String>,
    pub interval_secs: Option<i64>,
    /// 每日定点执行时刻（HH:MM；不传 = 更新时保留原值，传空串 = 清除）
    pub daily_time: Option<String>,
    pub enabled: Option<bool>,
}

// ─── 命令 ────────────────────────────────────────────────────

/// 读取规则启停覆盖（opsScanRuleStates，读取失败视为无覆盖）
async fn load_rule_states(
    mapper: &std::sync::Arc<dyn SystemConfigMapper>,
) -> std::collections::HashMap<String, bool> {
    mapper
        .select_by_key(RULE_STATES_KEY)
        .await
        .ok()
        .flatten()
        .and_then(|po| po.config_value)
        .map(|v| parse_rule_states(&v))
        .unwrap_or_default()
}

/// 查询内置扫描规则库（带 heavy 标记与有效启用状态）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_scan_rule_list(
    state: State<'_, AppState>,
) -> Result<Res<Vec<ScanRuleVo>>, AppError> {
    let states = load_rule_states(&state.system_config_mapper).await;
    let rules = builtin_rules()
        .iter()
        .map(|r| ScanRuleVo {
            id: r.id.to_string(),
            category: r.category.to_string(),
            level: r.level.to_string(),
            title: r.title.to_string(),
            desc: r.desc.to_string(),
            command: r.command.to_string(),
            heavy: r.heavy,
            enabled: rule_enabled(r, &states),
            database: r.probe == RuleProbe::Sql,
            platform: r.platform.as_str().to_string(),
        })
        .collect();
    Ok(Res::ok(rules))
}

/// 设置扫描规则启停（写入 opsScanRuleStates 覆盖项）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_scan_rule_set_enabled(
    state: State<'_, AppState>,
    rule_id: String,
    enabled: bool,
) -> Result<Res<()>, AppError> {
    let rule_id = rule_id.trim();
    if !builtin_rules().iter().any(|r| r.id == rule_id) {
        return Err(AppError::Validation(format!("扫描规则不存在: {rule_id}")));
    }
    let mut states = load_rule_states(&state.system_config_mapper).await;
    states.insert(rule_id.to_string(), enabled);
    let value = serialize_rule_states(&states);
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    if let Some(mut po) = state
        .system_config_mapper
        .select_by_key(RULE_STATES_KEY)
        .await?
    {
        po.config_value = Some(value);
        po.update_time = Some(now);
        state.system_config_mapper.update(&po).await?;
    } else {
        let po = SystemConfigPo {
            id: uuid::Uuid::new_v4().to_string(),
            config_key: RULE_STATES_KEY.to_string(),
            config_value: Some(value),
            config_desc: Some("自动扫描规则启停覆盖（逗号分隔 id=0/id=1）".to_string()),
            create_time: Some(now.clone()),
            update_time: Some(now),
        };
        state.system_config_mapper.insert(&po).await?;
    }
    Ok(Res::<()>::ok_empty())
}

/// 查询扫描任务列表
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_scan_task_list(
    state: State<'_, AppState>,
) -> Result<Res<Vec<ScanTaskVo>>, AppError> {
    let rows = state.ops_scan_task_mapper.select_list().await?;
    Ok(Res::ok(rows.into_iter().map(Into::into).collect()))
}

/// 新建 / 更新扫描任务
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_scan_task_save(
    state: State<'_, AppState>,
    input: ScanTaskInput,
) -> Result<Res<ScanTaskVo>, AppError> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err(AppError::Validation("任务名称不能为空".into()));
    }
    let interval_secs = input.interval_secs.unwrap_or(300).clamp(60, 86400);
    let enabled = if input.enabled.unwrap_or(true) { 1 } else { 0 };
    // 规则 ID 列表 → 逗号分隔存储串（逐项去空白、去空项）
    let rule_ids = input
        .rule_ids
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(",");
    // daily_time：None = 未传（新建为 None / 更新保留原值）；Some("") = 显式清除；否则校验 HH:MM
    let daily_time: Option<Option<String>> = match input.daily_time.as_deref().map(str::trim) {
        None => None,
        Some("") => Some(None),
        Some(v) => {
            chrono::NaiveTime::parse_from_str(v, "%H:%M")
                .map_err(|_| AppError::Validation("dailyTime 格式应为 HH:MM（24小时制）".into()))?;
            Some(Some(v.to_string()))
        }
    };

    let id = match input.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(id) => {
            let existing = state
                .ops_scan_task_mapper
                .get_by_id(id)
                .await?
                .ok_or_else(|| AppError::NotFound("扫描任务不存在".into()))?;
            let daily_time = daily_time.unwrap_or_else(|| existing.daily_time.clone());
            let po = OpsScanTaskPo {
                name: name.to_string(),
                server_scope: input.server_scope.trim().to_string(),
                rule_ids: rule_ids.clone(),
                interval_secs,
                daily_time,
                enabled,
                ..existing
            };
            state.ops_scan_task_mapper.update(&po).await?;
            id.to_string()
        }
        None => {
            let po = OpsScanTaskPo {
                id: uuid::Uuid::new_v4().to_string(),
                name: name.to_string(),
                server_scope: input.server_scope.trim().to_string(),
                scope_type: "server".to_string(),
                rule_ids,
                interval_secs,
                daily_time: daily_time.flatten(),
                enabled,
                last_run_at: None,
                last_status: None,
                create_time: None,
                update_time: None,
            };
            state.ops_scan_task_mapper.insert(&po).await?;
            po.id
        }
    };
    let po = state
        .ops_scan_task_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::Internal("扫描任务保存后读取失败".into()))?;
    Ok(Res::ok(po.into()))
}

/// 删除扫描任务
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_scan_task_delete(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<()>, AppError> {
    let deleted = state.ops_scan_task_mapper.delete(&id).await?;
    if deleted == 0 {
        return Err(AppError::NotFound("扫描任务不存在".into()));
    }
    Ok(Res::<()>::ok_empty())
}

/// 立即执行扫描任务（同步等待扫描完成）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_scan_task_run(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<()>, AppError> {
    state
        .ops_scan_engine
        .run_task_now(&id)
        .await
        .map_err(AppError::Business)?;
    Ok(Res::<()>::ok_empty())
}

/// 隐患列表（server/status/category/keyword/database 过滤 + 分页，按 last_seen 倒序；
/// keyword 匹配 title/detail；database=true 仅数据库规则隐患，false 仅服务器规则隐患）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_finding_list(
    state: State<'_, AppState>,
    server_id: Option<String>,
    status: Option<String>,
    category: Option<String>,
    keyword: Option<String>,
    database: Option<bool>,
    page: Option<i64>,
    page_size: Option<i64>,
) -> Result<Res<FindingPageVo>, AppError> {
    let server_id = server_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let status = status.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let category = category.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let keyword = keyword.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let page = page.unwrap_or(1).max(1);
    let page_size = page_size.unwrap_or(20).clamp(1, 200);
    let total = state
        .ops_finding_mapper
        .count_filtered(server_id, status, category, keyword, database)
        .await?;
    let rows = state
        .ops_finding_mapper
        .select_filtered(
            server_id,
            status,
            category,
            keyword,
            database,
            page_size,
            (page - 1) * page_size,
        )
        .await?;
    Ok(Res::ok(FindingPageVo {
        total,
        list: rows.into_iter().map(Into::into).collect(),
    }))
}

/// 隐患状态流转（open / ignored / resolved）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_finding_update_status(
    state: State<'_, AppState>,
    id: String,
    status: String,
) -> Result<Res<FindingVo>, AppError> {
    let status = status.trim();
    if !["open", "ignored", "resolved"].contains(&status) {
        return Err(AppError::Validation(
            "状态仅支持 open / ignored / resolved".into(),
        ));
    }
    state
        .ops_finding_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::NotFound("隐患记录不存在".into()))?;
    state.ops_finding_mapper.update_status(&id, status).await?;
    let po = state
        .ops_finding_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::Internal("隐患状态更新后读取失败".into()))?;
    // 处理（resolved/ignored）后立即重算对应扫描聚合告警：无剩余 open 隐患则恢复，否则刷新内容
    if matches!(status, "resolved" | "ignored") {
        if let Some(task_id) = po.task_id.as_deref().filter(|s| !s.is_empty()) {
            state
                .ops_scan_engine
                .reconcile_task_alert(&po.server_id, task_id)
                .await;
        }
    }
    Ok(Res::ok(po.into()))
}

/// 批量隐患状态流转：将当前过滤范围内（server_id / category / keyword / database 可空表示不过滤）所有 open 的记录
/// 更新为目标状态（一键忽略 / 一键标记已解决），返回更新的条数
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_finding_batch_update_status(
    state: State<'_, AppState>,
    server_id: Option<String>,
    category: Option<String>,
    keyword: Option<String>,
    database: Option<bool>,
    status: String,
) -> Result<Res<i64>, AppError> {
    let status = status.trim();
    if !["open", "ignored", "resolved"].contains(&status) {
        return Err(AppError::Validation(
            "状态仅支持 open / ignored / resolved".into(),
        ));
    }
    let server_id = server_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let category = category.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let keyword = keyword.as_deref().map(str::trim).filter(|s| !s.is_empty());
    // 处理（resolved/ignored）前收集受影响 (server, task) 去重集合，更新后逐个重算聚合告警
    let pairs = if matches!(status, "resolved" | "ignored") {
        state
            .ops_finding_mapper
            .list_open_task_pairs(server_id, category, keyword, database)
            .await?
    } else {
        Vec::new()
    };
    let updated = state
        .ops_finding_mapper
        .batch_update_status(server_id, category, keyword, database, status)
        .await?;
    for (sid, tid) in pairs {
        state.ops_scan_engine.reconcile_task_alert(&sid, &tid).await;
    }
    Ok(Res::ok(updated as i64))
}
