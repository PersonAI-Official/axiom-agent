use std::sync::Arc;

use serde_json::{json, Value};

use crab_chatagent::handler::{
    OpsMetricSampleVo, OpsServerVo,
};

use crab_storage::{OpsServerMapper, OpsServerMetricPo, OpsServerPo};

use super::block_on_async;
use super::shared::{
    OpsAuditEntry, OpsSharedDeps,
    AUDIT_BLOCKED, AUDIT_CANCELLED, AUDIT_FAILED, AUDIT_SUCCESS,
    OPS_BACKUP_CONVERSATION_ID, OPS_BACKUP_QUEST_ID,
    OUTPUT_MAX_BYTES,
};
use crate::config::file_backup::FileBackupManager;
use crate::config::ops_confirm::ConfirmOutcome;

// Re-export so that `pub use utils::*;` in mod.rs makes these accessible
pub use crate::config::ops_command_risk_judge::{needs_confirmation, OpsRiskVerdict};
use crate::config::ssh_connection_pool::TestConnectionResult;

/// 本地操作在审计/确认事件中的虚拟服务器标识与名称
pub const LOCAL_SERVER_ID: &str = "local";
pub const LOCAL_SERVER_NAME: &str = "本地";

// ─── 工具函数 ────────────────────────────────────────────────

/// 输出截断（64KB，超出标注 ...[truncated]）
pub fn truncate_output(s: &str) -> String {
    if s.len() <= OUTPUT_MAX_BYTES {
        return s.to_string();
    }
    let mut end = OUTPUT_MAX_BYTES;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...[truncated]", &s[..end])
}

/// 按字符数截断（审计 intent 等定长字段）
pub fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max).collect()
    }
}

/// 执行策略：auto 自动执行 / confirm 确认执行 / cancel 取消执行。
/// confirmed_by == "user" 表示经过人工确认后执行；status == "cancelled" 表示中途取消。
pub fn exec_strategy(confirmed_by: &str, status: &str) -> &'static str {
    if status == "cancelled" {
        "cancel"
    } else if confirmed_by == "user" {
        "confirm"
    } else {
        "auto"
    }
}

/// 为命令事件 payload 补充公共字段并返回新 payload：
/// - `risk`：风险等级（safe / low / medium / high / critical）
/// - `execStrategy`：执行策略（auto 自动执行 / confirm 确认执行 / cancel 取消执行）
/// - `cancelReason`：取消原因（仅取消事件携带）
pub fn command_event_payload(
    base: Value,
    risk: &str,
    strategy: &str,
    cancel_reason: Option<&str>,
) -> Value {
    let mut map = match base {
        Value::Object(m) => m,
        _ => serde_json::Map::new(),
    };
    map.insert("risk".to_string(), Value::String(risk.to_string()));
    map.insert(
        "execStrategy".to_string(),
        Value::String(strategy.to_string()),
    );
    if let Some(r) = cancel_reason {
        map.insert("cancelReason".to_string(), Value::String(r.to_string()));
    }
    Value::Object(map)
}

/// 前端 authType 归一化：privateKey → private_key（与 commands/ops.rs 一致）
pub fn normalize_auth_type(auth_type: &str) -> String {
    match auth_type {
        "privateKey" => "private_key".to_string(),
        other => other.to_string(),
    }
}

pub fn now_string() -> String {
    chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

/// 数据库 status → VO status：warning → alerting
pub fn map_server_status(status: &str) -> String {
    match status {
        "warning" => "alerting".to_string(),
        other => other.to_string(),
    }
}

pub fn server_po_to_vo(po: &OpsServerPo, latest: Option<&OpsServerMetricPo>) -> OpsServerVo {
    OpsServerVo {
        id: po.id.clone(),
        name: po.name.clone(),
        host: po.host.clone(),
        port: po.port as u16,
        username: po.username.clone(),
        os: if po.distro.is_empty() {
            None
        } else {
            Some(po.distro.clone())
        },
        tags: po
            .tags
            .split(',')
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect(),
        location: if po.location.is_empty() {
            None
        } else {
            Some(po.location.clone())
        },
        status: map_server_status(&po.status),
        cpu_percent: latest.map(|m| m.cpu),
        memory_percent: latest.map(|m| m.memory),
        disk_percent: latest.map(|m| m.disk),
    }
}

pub fn metric_po_to_vo(po: &OpsServerMetricPo) -> OpsMetricSampleVo {
    OpsMetricSampleVo {
        server_id: po.server_id.clone(),
        timestamp: po.create_time.clone().unwrap_or_default(),
        cpu_percent: Some(po.cpu),
        memory_percent: Some(po.memory),
        disk_percent: Some(po.disk),
        load_avg: if po.load_avg.is_empty() {
            None
        } else {
            Some(po.load_avg.clone())
        },
        net_in_kbps: Some(po.net_in),
        net_out_kbps: Some(po.net_out),
        disk_read_kbps: Some(po.disk_read),
        disk_write_kbps: Some(po.disk_write),
        net_latency_ms: Some(po.net_latency),
        net_loss_percent: Some(po.net_loss),
    }
}

/// 连接测试结果回写（与 commands/ops.rs write_back_test_result 同逻辑）
pub async fn write_back_test_result(
    ops_server_mapper: &Arc<dyn OpsServerMapper>,
    server_id: &str,
    result: &TestConnectionResult,
) {
    if result.ok {
        if let Ok(Some(mut po)) = ops_server_mapper.get_by_id(server_id).await {
            po.distro = result.distro.clone();
            po.status = "online".to_string();
            po.last_connected_at = Some(now_string());
            // 主机名未填写时用命令探测结果回填（保留用户显式填写的主机名）
            if po.name.trim().is_empty() && !result.hostname.is_empty() {
                po.name = result.hostname.clone();
            }
            if let Err(e) = ops_server_mapper.update(&po).await {
                tracing::warn!(server_id, error = %e, "[ops] 回写服务器发行版失败");
            }
        }
    } else if let Err(e) = ops_server_mapper
        .update_status(server_id, "offline", None)
        .await
    {
        tracing::warn!(server_id, error = %e, "[ops] 回写服务器离线状态失败");
    }
}

/// 路径/参数注入校验：禁 `;` `|` `` ` `` `$()` `>` `<` `"` 换行
pub fn validate_no_injection(s: &str) -> Result<(), String> {
    for bad in [";", "|", "`", "$(", ">", "<", "\"", "\n", "\r"] {
        if s.contains(bad) {
            return Err(format!("参数含非法字符 {:?}（禁止 ; | ` $() > < \" 换行）", bad));
        }
    }
    Ok(())
}

/// 远程路径校验：必须绝对路径 + 注入校验
pub fn validate_remote_path(path: &str) -> Result<(), String> {
    if !path.starts_with('/') {
        return Err(format!("路径必须为绝对路径: {path}"));
    }
    validate_no_injection(path)
}

/// 远程文件本地备份（§4.6 写前快照；备份失败中止操作）
pub fn backup_remote(
    deps: &OpsSharedDeps,
    path: &str,
    server_id: &str,
    old: Option<&[u8]>,
    new: Option<&[u8]>,
    change_type: &str,
) -> Result<(), String> {
    let mgr = FileBackupManager::new(
        &deps.data_dir.to_string_lossy(),
        OPS_BACKUP_QUEST_ID,
        OPS_BACKUP_CONVERSATION_ID,
    )
    .ok_or_else(|| "备份管理器初始化失败".to_string())?;
    mgr.backup_change_remote(path, server_id, old, new, change_type)
        .map_err(|e| format!("远程文件备份失败，操作已中止: {e}"))
}

/// SSH 执行 + 审计（confirmed_remote_mutation 的执行段；页面直连恢复复用）
pub fn exec_remote_and_audit(
    deps: &Arc<OpsSharedDeps>,
    po: &OpsServerPo,
    tool_command: &str,
    intent: &str,
    verdict: &OpsRiskVerdict,
    remote_cmd: &str,
    confirmed_by: Option<&str>,
) -> Result<(), String> {
    let started = std::time::Instant::now();
    let audit = |status: &str, output: Option<String>, exit_code: Option<i64>, duration: i64| {
        deps.write_audit(OpsAuditEntry {
            session_id: None,
            server_id: po.id.clone(),
            server_name: po.name.clone(),
            operator: "agent".to_string(),
            intent: intent.to_string(),
            explanation: Some(verdict.explanation.clone()),
            command: tool_command.to_string(),
            risk: verdict.level.clone(),
            status: status.to_string(),
            output,
            exit_code,
            duration_ms: duration,
            confirmed_by: confirmed_by.map(|s| s.to_string()),
        });
    };

    match block_on_async(deps.ssh_pool.exec(&po.id, remote_cmd, None)) {
        Ok(result) => {
            let output = format!("{}{}", result.stdout, result.stderr);
            let status = if result.exit_code == 0 {
                AUDIT_SUCCESS
            } else {
                AUDIT_FAILED
            };
            audit(status, Some(output), Some(result.exit_code as i64), result.duration_ms as i64);
            if result.exit_code == 0 {
                Ok(())
            } else {
                Err(format!(
                    "远程执行失败 (exit={}): {}",
                    result.exit_code,
                    truncate_chars(result.stderr.trim(), 300)
                ))
            }
        }
        Err(e) => {
            audit(AUDIT_FAILED, Some(e.clone()), None, started.elapsed().as_millis() as i64);
            Err(format!("SSH 执行失败: {e}"))
        }
    }
}

/// 文件类变更的确认流 + 审计公共骨架
///
/// 读取 `opsScriptConfirmLevel` 配置，根据 `verdict.level` 与阈值比较：
/// - 无需确认 → 直接 SSH 执行 + 审计（confirmed_by = auto）
/// - 需要确认 → 推送「待确认」事件 → 等待人工确认 → SSH 执行 + 审计（confirmed_by = user）
///
/// 任何阶段失败/取消均写好审计后返回 Err（取消/超时记 cancelled 状态，output 为取消原因）。
#[allow(clippy::too_many_arguments)]
pub fn confirmed_remote_mutation(
    deps: &Arc<OpsSharedDeps>,
    po: &OpsServerPo,
    tool_command: &str,
    intent: &str,
    verdict: &OpsRiskVerdict,
    remote_cmd: &str,
    tool_name: &str,
) -> Result<(), String> {
    // 无人值守自动化流程（agent-auto / agent-report）无人工参与：高危操作直接拒绝，不进确认流。
    // 拒绝阈值随 opsAlertAutoHandle 配置：未开启自动修复时高危及以上拒绝，开启时仅非常危险拒绝
    if deps.should_reject_in_auto_flow(&verdict.level) {
        let reason = format!(
            "操作风险等级为{level}（{explanation}），无人值守自动化流程拒绝执行，请在结论中给出手动处理建议",
            level = verdict.level,
            explanation = verdict.explanation
        );
        deps.write_audit(OpsAuditEntry {
            session_id: None,
            server_id: po.id.clone(),
            server_name: po.name.clone(),
            operator: "agent".to_string(),
            intent: intent.to_string(),
            explanation: Some(verdict.explanation.clone()),
            command: tool_command.to_string(),
            risk: verdict.level.clone(),
            status: AUDIT_BLOCKED.to_string(),
            output: Some(reason.clone()),
            exit_code: None,
            duration_ms: 0,
            confirmed_by: None,
        });
        return Err(reason);
    }

    // 读取脚本确认执行等级配置，根据阈值判断是否需要人工确认；
    // 用户对当前工具配置「每次询问」时也需确认一次（与阈值是「或」关系，引擎层已强制 Run 不再额外询问）
    let confirm_level = deps.get_confirm_level(tool_name);
    if !(needs_confirmation(&verdict.level, &confirm_level) || deps.tool_ask_confirmed(tool_name)) {
        return exec_remote_and_audit(
            deps,
            po,
            tool_command,
            intent,
            verdict,
            remote_cmd,
            Some("auto"),
        );
    }

    // 需要确认：推送「待确认」事件，等待人工确认
    let message_id = uuid::Uuid::new_v4().to_string();
    let payload = json!({
        "messageId": message_id,
        "serverIds": [po.id],
        "serverNames": [po.name],
        "command": tool_command,
        "intent": intent,
        "risk": verdict.level,
        "explanation": verdict.explanation,
        "impact": verdict.impact,
    });

    match deps.await_confirmation(&message_id, payload) {
        ConfirmOutcome::Confirmed => {}
        outcome => {
            let reason = match outcome {
                ConfirmOutcome::Cancelled { reason } => match reason {
                    Some(r) if !r.trim().is_empty() => {
                        format!("操作失败，原因：{}", r.trim())
                    }
                    _ => "用户取消，操作未执行".to_string(),
                },
                _ => "确认超时自动取消，操作未执行".to_string(),
            };
            deps.write_audit(OpsAuditEntry {
                session_id: None,
                server_id: po.id.clone(),
                server_name: po.name.clone(),
                operator: "agent".to_string(),
                intent: intent.to_string(),
                explanation: Some(verdict.explanation.clone()),
                command: tool_command.to_string(),
                risk: verdict.level.clone(),
                status: AUDIT_CANCELLED.to_string(),
                output: Some(reason.clone()),
                exit_code: None,
                duration_ms: 0,
                confirmed_by: None,
            });
            return Err(reason);
        }
    }

    exec_remote_and_audit(deps, po, tool_command, intent, verdict, remote_cmd, Some("user"))
}

/// 本地变更执行 + 审计（confirmed_local_mutation 的执行段）
///
/// 审计 server_id/server_name 固定为 "local"/"本地"；闭包 Err 记 failed 审计并透传错误。
pub fn exec_local_and_audit<T, F>(
    deps: &Arc<OpsSharedDeps>,
    tool_command: &str,
    intent: &str,
    verdict: &OpsRiskVerdict,
    execute: F,
    confirmed_by: Option<&str>,
) -> Result<T, String>
where
    F: FnOnce() -> Result<T, String>,
{
    let started = std::time::Instant::now();
    let result = execute();
    let (status, output) = match &result {
        Ok(_) => (AUDIT_SUCCESS, None),
        Err(e) => (AUDIT_FAILED, Some(e.clone())),
    };
    deps.write_audit(OpsAuditEntry {
        session_id: None,
        server_id: LOCAL_SERVER_ID.to_string(),
        server_name: LOCAL_SERVER_NAME.to_string(),
        operator: "agent".to_string(),
        intent: intent.to_string(),
        explanation: Some(verdict.explanation.clone()),
        command: tool_command.to_string(),
        risk: verdict.level.clone(),
        status: status.to_string(),
        output,
        exit_code: None,
        duration_ms: started.elapsed().as_millis() as i64,
        confirmed_by: confirmed_by.map(|s| s.to_string()),
    });
    result
}

/// 本地命令/文件变更的确认流 + 审计公共骨架（confirmed_remote_mutation 的本地对偶）
///
/// 读取 `opsScriptConfirmLevel` 配置，根据 `verdict.level` 与阈值比较：
/// - 无需确认 → 直接执行 + 审计（confirmed_by = auto）
/// - 需要确认 → 推送「待确认」事件 → 等待人工确认 → 执行 + 审计（confirmed_by = user）
///
/// 确认事件 payload 与远程版一致，serverIds = ["local"]、serverNames = ["本地"]。
/// 取消/超时不执行闭包（不产生任何变更与备份），写好 cancelled 审计（output 为取消原因）后返回 Err。
pub fn confirmed_local_mutation<T, F>(
    deps: &Arc<OpsSharedDeps>,
    tool_command: &str,
    intent: &str,
    verdict: &OpsRiskVerdict,
    execute: F,
    tool_name: &str,
) -> Result<T, String>
where
    F: FnOnce() -> Result<T, String>,
{
    // 无人值守自动化流程（agent-auto / agent-report）无人工参与：高危操作直接拒绝，不进确认流。
    // 拒绝阈值随 opsAlertAutoHandle 配置：未开启自动修复时高危及以上拒绝，开启时仅非常危险拒绝
    if deps.should_reject_in_auto_flow(&verdict.level) {
        let reason = format!(
            "操作风险等级为{level}（{explanation}），无人值守自动化流程拒绝执行，请在结论中给出手动处理建议",
            level = verdict.level,
            explanation = verdict.explanation
        );
        deps.write_audit(OpsAuditEntry {
            session_id: None,
            server_id: LOCAL_SERVER_ID.to_string(),
            server_name: LOCAL_SERVER_NAME.to_string(),
            operator: "agent".to_string(),
            intent: intent.to_string(),
            explanation: Some(verdict.explanation.clone()),
            command: tool_command.to_string(),
            risk: verdict.level.clone(),
            status: AUDIT_BLOCKED.to_string(),
            output: Some(reason.clone()),
            exit_code: None,
            duration_ms: 0,
            confirmed_by: None,
        });
        return Err(reason);
    }

    // 读取脚本确认执行等级配置，根据阈值判断是否需要人工确认；
    // 用户对当前工具配置「每次询问」时也需确认一次（与阈值是「或」关系，引擎层已强制 Run 不再额外询问）
    let confirm_level = deps.get_confirm_level(tool_name);
    if !(needs_confirmation(&verdict.level, &confirm_level) || deps.tool_ask_confirmed(tool_name)) {
        return exec_local_and_audit(deps, tool_command, intent, verdict, execute, Some("auto"));
    }

    // 需要确认：推送「待确认」事件，等待人工确认
    let message_id = uuid::Uuid::new_v4().to_string();
    let payload = json!({
        "messageId": message_id,
        "serverIds": [LOCAL_SERVER_ID],
        "serverNames": [LOCAL_SERVER_NAME],
        "command": tool_command,
        "intent": intent,
        "risk": verdict.level,
        "explanation": verdict.explanation,
        "impact": verdict.impact,
    });

    match deps.await_confirmation(&message_id, payload) {
        ConfirmOutcome::Confirmed => {}
        outcome => {
            let reason = match outcome {
                ConfirmOutcome::Cancelled { reason } => match reason {
                    Some(r) if !r.trim().is_empty() => {
                        format!("操作失败，原因：{}", r.trim())
                    }
                    _ => "用户取消，操作未执行".to_string(),
                },
                _ => "确认超时自动取消，操作未执行".to_string(),
            };
            deps.write_audit(OpsAuditEntry {
                session_id: None,
                server_id: LOCAL_SERVER_ID.to_string(),
                server_name: LOCAL_SERVER_NAME.to_string(),
                operator: "agent".to_string(),
                intent: intent.to_string(),
                explanation: Some(verdict.explanation.clone()),
                command: tool_command.to_string(),
                risk: verdict.level.clone(),
                status: AUDIT_CANCELLED.to_string(),
                output: Some(reason.clone()),
                exit_code: None,
                duration_ms: 0,
                confirmed_by: None,
            });
            return Err(reason);
        }
    }

    exec_local_and_audit(deps, tool_command, intent, verdict, execute, Some("user"))
}