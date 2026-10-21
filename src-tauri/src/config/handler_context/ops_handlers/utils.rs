use std::sync::Arc;

use serde_json::Value;

use crab_chatagent::handler::{
    OpsMetricSampleVo, OpsServerVo,
};

use crab_storage::{OpsServerMapper, OpsServerMetricPo, OpsServerPo};

use super::block_on_async;
use super::shared::{
    OpsAuditEntry, OpsSharedDeps,
    AUDIT_BLOCKED, AUDIT_FAILED, AUDIT_SUCCESS,
    OPS_BACKUP_CONVERSATION_ID, OPS_BACKUP_QUEST_ID,
    OUTPUT_MAX_BYTES,
};
use crate::config::file_backup::FileBackupManager;

// Re-export so that `pub use utils::*;` in mod.rs makes these accessible
pub use crate::config::ops_command_risk_judge::OpsRiskVerdict;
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
        timestamp: crate::config::time_format::local_time(po.create_time.as_deref()),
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

/// 连接测试在**连接层直接报错**（`Err`，非 `ok=false`）时的状态回写：一律置离线。
///
/// `SshConnectionPool::test_connection` 约定「连接/执行失败返回 `ok=false`」，
/// 只有取资产失败、插件通道异常等才返回 `Err`；这些同属「连不上」，若不回写会让
/// `ops_server.status` 停留在旧值（如仍显示在线），故与 [`write_back_test_result`]
/// 的失败分支保持一致：`status=offline`（`last_connected_at` 保留最近一次成功连接时间，
/// mapper 传 `None` 时不覆写该列）。
pub async fn write_back_test_error(ops_server_mapper: &Arc<dyn OpsServerMapper>, server_id: &str) {
    if let Err(e) = ops_server_mapper
        .update_status(server_id, "offline", None)
        .await
    {
        tracing::warn!(server_id, error = %e, "[ops] 回写服务器离线状态失败（连接测试报错）");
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

/// 远程路径校验（按目标系统）
///
/// - Linux：`/` 起始的绝对路径（与 [`validate_remote_path`] 一致）；
/// - Windows：盘符路径（`C:\` / `C:/`）或 UNC 路径（`\\server\share`）。
///   另禁止 `%`：cmd 对整行（含引号内）做 `%VAR%` 展开，路径含百分号会被替换。
pub fn validate_remote_path_os(path: &str, is_windows: bool) -> Result<(), String> {
    if !is_windows {
        return validate_remote_path(path);
    }
    if !is_windows_abs_path(path) {
        return Err(format!(
            "路径必须为绝对路径: {path}（Windows 需为 C:\\… 或 \\\\server\\share 形式）"
        ));
    }
    if path.contains('%') {
        return Err(format!("路径含非法字符 {:?}（cmd 会做 %VAR% 展开）", '%'));
    }
    validate_no_injection(path)
}

/// 远程路径形态 + 注入校验（不依赖目标系统）
///
/// 接受 Linux 绝对路径（`/…`）与 Windows 绝对路径（`C:\…` / `\\server\share`）两种形态，
/// 用于「尚未解析目标服务器时」的快速拒绝；按目标系统的严格校验见 [`validate_remote_path_os`]。
pub fn validate_remote_path_any(path: &str) -> Result<(), String> {
    if !path.starts_with('/') && !is_windows_abs_path(path) {
        return Err(format!("路径必须为绝对路径: {path}"));
    }
    validate_no_injection(path)
}

/// Windows 绝对路径：盘符（`C:\` / `C:/`）或 UNC（`\\server\share`）
fn is_windows_abs_path(path: &str) -> bool {
    path.starts_with("\\\\")
        || matches!(path.as_bytes(), [d, b':', b'\\' | b'/', ..] if d.is_ascii_alphabetic())
}

/// 判定目标服务器是否 Windows
///
/// 优先用连接测试回写的 `distro`；`distro` 为空（从未连接测试）时经 ssh 池
/// 发一次 Windows 探测命令（探测往返失败按非 Windows 处理，与 `os_probe` 口径一致）。
pub fn target_is_windows(deps: &OpsSharedDeps, server_id: &str, distro: &str) -> bool {
    if !distro.trim().is_empty() {
        return crate::config::os_probe::is_windows_distro(distro);
    }
    block_on_async(deps.ssh_pool.server_is_windows(server_id, distro))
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

/// 文件类变更的执行门 + 审计公共骨架
///
/// - 无人值守自动化流程（agent-auto / agent-report）超过执行等级限制 → 写 blocked 审计并拒绝；
/// - 非交互流程命中确认阈值（needs_confirm）→ 写 blocked 审计并拒绝（不再阻塞等待人工确认）；
/// - 其余（交互式 agent 已由引擎权限卡把关，或低于阈值）→ 直接 SSH 执行 + 审计（confirmed_by = auto）。
///
/// 交互式 agent 的用户确认/取消由引擎权限挂起/恢复承担，决策持久化在 event_record
/// （TOOL_PERMISSION_RESOLVED）；取消决策由 confirm_tool_executions 补写 cancelled 审计。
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
    remote_mutation_gate(deps, po, tool_command, intent, verdict, tool_name)?;
    exec_remote_and_audit(
        deps,
        po,
        tool_command,
        intent,
        verdict,
        remote_cmd,
        Some("auto"),
    )
}

/// 远程变更的执行门（拒绝分支写 blocked 审计并返回 Err，放行返回 Ok）
///
/// 无人值守自动化流程（agent-auto / agent-report）无人工参与：超过执行等级限制的操作直接拒绝，
/// 不进确认流。限制值随 opsAlertAutoHandle 状态分别读 opsAlertFixRejectLevel（缺省 high）/
/// opsAlertAnalyzeRejectLevel（缺省 medium），配置值为允许自动执行的最高等级。
fn remote_mutation_gate(
    deps: &Arc<OpsSharedDeps>,
    po: &OpsServerPo,
    tool_command: &str,
    intent: &str,
    verdict: &OpsRiskVerdict,
    tool_name: &str,
) -> Result<(), String> {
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

    // 非交互流程（agent-cron 等）命中确认阈值：无人可确认，直接拒绝并写 blocked 审计
    if deps.needs_confirm(tool_name, &verdict.level) {
        let reason = format!(
            "操作风险等级为{level}（{explanation}），需人工确认，当前流程无人值守，操作未执行",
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
    Ok(())
}

/// 远程内容写回（按目标系统选机制）+ 审计
///
/// - Linux：单条 `base64 -d > path` 命令一次 ssh exec 完成，天然原子；
/// - Windows：`cmd.exe` 单行上限约 8191 字符（实测超出报
///   `The command line is too long.`，退出码 1），64KB 内容 base64 后约 87KB
///   无法单条下发，故先落本地临时文件，再经传输通道（插件 FileTransfer / SFTP）
///   覆盖写入 —— 字节安全且一次往返完成。
#[allow(clippy::too_many_arguments)]
pub fn write_remote_content(
    deps: &Arc<OpsSharedDeps>,
    po: &OpsServerPo,
    is_windows: bool,
    tool_command: &str,
    intent: &str,
    verdict: &OpsRiskVerdict,
    remote_path: &str,
    content: &[u8],
    confirmed_by: Option<&str>,
) -> Result<(), String> {
    if !is_windows {
        let b64 =
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, content);
        let cmd = crate::config::os_commands::write_file_b64(remote_path, &b64);
        return exec_remote_and_audit(
            deps,
            po,
            tool_command,
            intent,
            verdict,
            &cmd,
            confirmed_by,
        );
    }

    let started = std::time::Instant::now();
    let tmp_dir = deps.data_dir.join("downloads");
    let tmp_path = tmp_dir.join(format!("upload-{}", uuid::Uuid::new_v4()));
    let result = std::fs::create_dir_all(&tmp_dir)
        .map_err(|e| format!("创建临时目录失败 {}: {e}", tmp_dir.display()))
        .and_then(|_| {
            std::fs::write(&tmp_path, content)
                .map_err(|e| format!("写临时文件失败 {}: {e}", tmp_path.display()))
        })
        .and_then(|_| {
            block_on_async(deps.ssh_pool.upload_file(
                &po.id,
                &tmp_path.to_string_lossy(),
                remote_path,
                None,
            ))
        });
    std::fs::remove_file(&tmp_path).ok();

    let (status, output) = match &result {
        Ok(()) => (
            AUDIT_SUCCESS,
            Some(format!("文件传输通道写入 {} 字节", content.len())),
        ),
        Err(e) => (AUDIT_FAILED, Some(e.clone())),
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
        status: status.to_string(),
        output,
        exit_code: None,
        duration_ms: started.elapsed().as_millis() as i64,
        confirmed_by: confirmed_by.map(|s| s.to_string()),
    });
    result.map_err(|e| format!("远程写入失败: {e}"))
}

/// 内容写回的执行门 + 审计公共骨架（`confirmed_remote_mutation` 的内容写回版）
#[allow(clippy::too_many_arguments)]
pub fn confirmed_remote_content_write(
    deps: &Arc<OpsSharedDeps>,
    po: &OpsServerPo,
    is_windows: bool,
    tool_command: &str,
    intent: &str,
    verdict: &OpsRiskVerdict,
    remote_path: &str,
    content: &[u8],
    tool_name: &str,
) -> Result<(), String> {
    remote_mutation_gate(deps, po, tool_command, intent, verdict, tool_name)?;
    write_remote_content(
        deps,
        po,
        is_windows,
        tool_command,
        intent,
        verdict,
        remote_path,
        content,
        Some("auto"),
    )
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

/// 本地命令/文件变更的执行门 + 审计公共骨架（confirmed_remote_mutation 的本地对偶）
///
/// - 无人值守自动化流程（agent-auto / agent-report）超过执行等级限制 → 写 blocked 审计并拒绝；
/// - 非交互流程命中确认阈值（needs_confirm）→ 写 blocked 审计并拒绝（不执行闭包，不产生任何变更）；
/// - 其余（交互式 agent 已由引擎权限卡把关，或低于阈值）→ 直接执行 + 审计（confirmed_by = auto）。
///
/// 审计 server_id/server_name 固定为 "local"/"本地"。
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
    // 无人值守自动化流程（agent-auto / agent-report）无人工参与：超过执行等级限制的操作直接拒绝，不进确认流。
    // 限制值随 opsAlertAutoHandle 状态分别读 opsAlertFixRejectLevel（缺省 high）/
    // opsAlertAnalyzeRejectLevel（缺省 medium），配置值为允许自动执行的最高等级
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

    // 非交互流程（agent-cron 等）命中确认阈值：无人可确认，直接拒绝并写 blocked 审计
    if deps.needs_confirm(tool_name, &verdict.level) {
        let reason = format!(
            "操作风险等级为{level}（{explanation}），需人工确认，当前流程无人值守，操作未执行",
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

    exec_local_and_audit(deps, tool_command, intent, verdict, execute, Some("auto"))
}#[cfg(test)]
mod tests {
    use super::*;

    /// Linux 路径校验保持不变（tests.rs 已有用例，此处覆盖 Windows 分支）
    #[test]
    fn validate_remote_path_os_linux_unchanged() {
        assert!(validate_remote_path_os("/etc/nginx/nginx.conf", false).is_ok());
        assert!(validate_remote_path_os("C:\\Windows\\a.txt", false).is_err());
        assert_eq!(
            validate_remote_path_os("etc/passwd", false).unwrap_err(),
            "路径必须为绝对路径: etc/passwd"
        );
    }

    #[test]
    fn validate_remote_path_os_windows_accepts_absolute() {
        assert!(validate_remote_path_os("C:\\Windows\\System32\\drivers\\etc\\hosts", true).is_ok());
        assert!(validate_remote_path_os("D:/data/日志 文件.txt", true).is_ok());
        assert!(validate_remote_path_os("\\\\srv\\share\\a.txt", true).is_ok());
        assert!(validate_remote_path_os("C:\\Program Files\\a&b (x).txt", true).is_ok());
        // 相对路径 / 盘符缺分隔符 / 无盘符
        assert!(validate_remote_path_os("Windows\\a.txt", true).is_err());
        assert!(validate_remote_path_os("C:a.txt", true).is_err());
        assert!(validate_remote_path_os("/etc/passwd", true).is_err());
        assert!(validate_remote_path_os("1:\\a.txt", true).is_err());
    }

    #[test]
    fn validate_remote_path_os_windows_rejects_injection() {
        assert!(validate_remote_path_os("C:\\a;b.txt", true).is_err());
        assert!(validate_remote_path_os("C:\\a|b.txt", true).is_err());
        assert!(validate_remote_path_os("C:\\a\"b.txt", true).is_err());
        assert!(validate_remote_path_os("C:\\a>b.txt", true).is_err());
        assert!(validate_remote_path_os("C:\\a\nb.txt", true).is_err());
        // cmd 会对整行（含引号内）做 %VAR% 展开
        assert!(validate_remote_path_os("C:\\a%PATH%b.txt", true).is_err());
    }

    /// 先于目标服务器解析的形态校验：两种 OS 的绝对路径都放行，相对路径/注入一律拒
    #[test]
    fn validate_remote_path_any_accepts_both_os_shapes() {
        assert!(validate_remote_path_any("/etc/passwd").is_ok());
        assert!(validate_remote_path_any("C:\\Windows\\a.txt").is_ok());
        assert!(validate_remote_path_any("\\\\srv\\share\\a.txt").is_ok());
        // % 仅在 Windows 严格校验里禁；Linux 路径合法字符不受影响
        assert!(validate_remote_path_any("/var/log/a%2Fb.log").is_ok());
        assert_eq!(
            validate_remote_path_any("etc/passwd").unwrap_err(),
            "路径必须为绝对路径: etc/passwd"
        );
        assert!(validate_remote_path_any("/etc/a;b").is_err());
        assert!(validate_remote_path_any("C:\\a|b").is_err());
    }
}