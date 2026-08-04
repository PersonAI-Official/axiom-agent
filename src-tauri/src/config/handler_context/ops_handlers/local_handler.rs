use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use serde_json::json;

use crab_chatagent::handler::{
    LocalDirEntryVo, LocalExecAcceptedVo, LocalExecHandler, LocalExecOutputVo,
    LocalExecRequestDto, LocalFileHandler, LocalGrepMatchVo,
};

use super::block_on_async;
use super::shared::{
    truncate_output, ExecHolder, OpsAuditEntry, OpsSharedDeps,
    AUDIT_BLOCKED, AUDIT_FAILED, AUDIT_SUCCESS, DEFAULT_EXEC_TIMEOUT_SEC,
    OPS_BACKUP_QUEST_ID, OPS_EVENT_FINISHED, OPS_EVENT_PROGRESS, OPS_EVENT_RISK,
    OUTPUT_MAX_BYTES, REMOTE_BACKUP_MAX_BYTES, REMOTE_WRITE_MAX_BYTES,
};
use super::utils::{
    command_event_payload, exec_strategy, needs_confirmation, OpsRiskVerdict,
};
use crate::config::file_backup::{
    CHANGE_ADDED, CHANGE_DELETED, CHANGE_MODIFIED, FileBackupManager,
};
use crate::config::ops_confirm::ConfirmOutcome;

// ─── local exec（本地执行） ──────────────────────────────────

pub struct TauriLocalExecHandler {
    deps: Arc<OpsSharedDeps>,
}

impl TauriLocalExecHandler {
    pub fn new(deps: Arc<OpsSharedDeps>) -> Self {
        Self { deps }
    }
}

/// 本地命令后台/前台执行，结束后更新注册表并推送完成事件；
/// 同步执行时每 3s 推送进度输出（OPS_EVENT_PROGRESS）。
/// 有 ToolOutputEmitter 注入时，stdout/stderr 增量实时上报（TOOL_CALL_CHUNK）。
#[allow(clippy::too_many_arguments)]
async fn run_local_exec(
    deps: Arc<OpsSharedDeps>,
    executor_id: String,
    holder: Arc<Mutex<ExecHolder>>,
    command: String,
    intent: String,
    working_dir: Option<PathBuf>,
    verdict: OpsRiskVerdict,
    confirmed_by: String,
    output_emitter: Option<crab_chatmodel::ToolOutputEmitter>,
) -> (String, String, Option<i32>) {
    use tokio::io::AsyncReadExt;

    let started = std::time::Instant::now();

    // 构建跨平台 shell 命令（与 CommandExecutor::execute_shell 一致）
    let shell_cmd: Vec<String> = if cfg!(target_os = "windows") {
        let utf8_prefix = "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; $OutputEncoding = [System.Text.Encoding]::UTF8; ";
        vec![
            "powershell.exe".to_string(),
            "-NoLogo".to_string(),
            "-NoProfile".to_string(),
            "-NonInteractive".to_string(),
            "-ExecutionPolicy".to_string(),
            "Bypass".to_string(),
            "-Command".to_string(),
            format!("{}{}", utf8_prefix, command),
        ]
    } else {
        vec!["sh".to_string(), "-c".to_string(), command.clone()]
    };

    let mut cmd = tokio::process::Command::new(&shell_cmd[0]);
    if shell_cmd.len() > 1 {
        cmd.args(&shell_cmd[1..]);
    }
    if let Some(wd) = &working_dir {
        cmd.current_dir(wd);
    }
    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());
    cmd.kill_on_drop(true);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let msg = format!("命令启动失败: {e}");
            let output_truncated = truncate_output(&msg);
            finalize_local_exec(
                &deps,
                &executor_id,
                &holder,
                &command,
                &intent,
                &verdict,
                &confirmed_by,
                "failed",
                &msg,
                None,
                started,
            );
            return ("failed".to_string(), output_truncated, None);
        }
    };

    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let output_buf: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));

    // 启动两个任务读取 stdout / stderr 到共享缓冲区，并实时上报增量输出
    let buf1 = output_buf.clone();
    let emitter1 = output_emitter.clone();
    let stdout_task = tokio::spawn(async move {
        let mut reader = stdout;
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    let text = String::from_utf8_lossy(&buf[..n]).to_string();
                    if let Some(em) = &emitter1 {
                        em(&text, "stdout");
                    }
                    buf1.lock().unwrap().push_str(&text);
                }
                Err(_) => break,
            }
        }
    });

    let buf2 = output_buf.clone();
    let emitter2 = output_emitter;
    let stderr_task = tokio::spawn(async move {
        let mut reader = stderr;
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    let text = String::from_utf8_lossy(&buf[..n]).to_string();
                    if let Some(em) = &emitter2 {
                        em(&text, "stderr");
                    }
                    buf2.lock().unwrap().push_str(&text);
                }
                Err(_) => break,
            }
        }
    });

    // 等待进程结束，每 3s 推送进度
    let mut progress_timer = tokio::time::interval(std::time::Duration::from_secs(3));
    progress_timer.tick().await; // 跳过首次立即触发

    let exit_status;
    loop {
        tokio::select! {
            status = child.wait() => {
                exit_status = status;
                break;
            }
            _ = progress_timer.tick() => {
                let snapshot = output_buf.lock().unwrap().clone();
                {
                    let mut h = holder.lock().unwrap();
                    h.output = snapshot.clone();
                }
                deps.emit(
                    OPS_EVENT_PROGRESS,
                    json!({ "executorId": &executor_id, "output": truncate_output(&snapshot) }),
                );
            }
        }
    }

    // 等待读取任务完成
    let _ = stdout_task.await;
    let _ = stderr_task.await;

    let output = output_buf.lock().unwrap().clone();
    let (status, exit_code) = match exit_status {
        Ok(s) => {
            let code = s.code().unwrap_or(-1);
            let st = if code == 0 { "completed" } else { "failed" };
            (st.to_string(), Some(code))
        }
        Err(e) => {
            let combined = format!("{}命令执行异常: {e}", output);
            let output_truncated = truncate_output(&combined);
            finalize_local_exec(
                &deps,
                &executor_id,
                &holder,
                &command,
                &intent,
                &verdict,
                &confirmed_by,
                "failed",
                &combined,
                None,
                started,
            );
            return ("failed".to_string(), output_truncated, None);
        }
    };

    let output_truncated = truncate_output(&output);
    finalize_local_exec(
        &deps,
        &executor_id,
        &holder,
        &command,
        &intent,
        &verdict,
        &confirmed_by,
        &status,
        &output,
        exit_code,
        started,
    );
    (status, output_truncated, exit_code)
}

/// 本地执行完成后的统一收尾：更新 holder + 审计 + 推送完成事件
#[allow(clippy::too_many_arguments)]
fn finalize_local_exec(
    deps: &OpsSharedDeps,
    executor_id: &str,
    holder: &Arc<Mutex<ExecHolder>>,
    command: &str,
    intent: &str,
    verdict: &OpsRiskVerdict,
    confirmed_by: &str,
    status: &str,
    output: &str,
    exit_code: Option<i32>,
    started: std::time::Instant,
) {
    let output_truncated = truncate_output(output);
    {
        let mut h = holder.lock().unwrap();
        h.status = status.to_string();
        h.output = output_truncated.clone();
        h.exit_code = exit_code;
    }
    deps.write_audit(OpsAuditEntry {
        session_id: None,
        server_id: "local".to_string(),
        server_name: "本机".to_string(),
        operator: "agent".to_string(),
        intent: intent.to_string(),
        explanation: Some(verdict.explanation.clone()),
        command: command.to_string(),
        risk: verdict.level.clone(),
        status: status.to_string(),
        output: Some(output.to_string()),
        exit_code: exit_code.map(|c| c as i64),
        duration_ms: started.elapsed().as_millis() as i64,
        confirmed_by: Some(confirmed_by.to_string()),
    });
    deps.emit(
        OPS_EVENT_FINISHED,
        command_event_payload(
            json!({ "executorId": executor_id, "status": status, "output": output_truncated }),
            &verdict.level,
            exec_strategy(confirmed_by, status),
            None,
        ),
    );
}

/// 推送风险判定结果到页面（无论是否需要确认都推送，让用户始终看到风险等级）
fn emit_risk(
    deps: &OpsSharedDeps,
    executor_id: &str,
    command: &str,
    intent: &str,
    verdict: &OpsRiskVerdict,
    strategy: &str,
) {
    deps.emit(
        OPS_EVENT_RISK,
        command_event_payload(
            json!({
                "executorId": executor_id,
                "command": command,
                "intent": intent,
                "explanation": verdict.explanation,
                "impact": verdict.impact,
            }),
            &verdict.level,
            strategy,
            None,
        ),
    );
}

impl LocalExecHandler for TauriLocalExecHandler {
    fn exec_local_command(
        &self,
        request: LocalExecRequestDto,
    ) -> Result<LocalExecAcceptedVo, String> {
        if request.command.trim().is_empty() {
            return Err("命令不能为空".to_string());
        }
        let timeout_sec = request
            .timeout_sec
            .unwrap_or(DEFAULT_EXEC_TIMEOUT_SEC)
            .max(1);

        let working_dir = request
            .working_dir
            .as_ref()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from);

        let executor_id = uuid::Uuid::new_v4().to_string();
        let holder = self
            .deps
            .executor_registry
            .register(&executor_id, vec!["local".to_string()], &request.command);

        // 工具执行期间由 ReAct 引擎注入的实时输出发射器（TOOL_CALL_CHUNK 通道）；
        // 经 block_on_async / spawn 后 task_local 不可见，故在此同步上下文提前取出显式传递。
        let output_emitter = crab_chatmodel::current_tool_output_emitter();

        // 五级风险判定
        let verdict = self.deps.judge_risk(&request.command, &request.intent);

        // 确认流
        let confirm_level = self.deps.get_confirm_level();
        let mut confirmed_by = "auto".to_string();
        let needs_confirm = needs_confirmation(&verdict.level, &confirm_level);

        // 推送风险判定结果到页面（无论是否需要确认），附执行策略
        emit_risk(
            &self.deps,
            &executor_id,
            &request.command,
            &request.intent,
            &verdict,
            if needs_confirm { "confirm" } else { "auto" },
        );

        if needs_confirm {
            let message_id = uuid::Uuid::new_v4().to_string();
            let payload = json!({
                "messageId": message_id,
                "executorId": executor_id,
                "command": request.command,
                "intent": request.intent,
                "risk": verdict.level,
                "explanation": verdict.explanation,
                "impact": verdict.impact,
            });
            match self.deps.await_confirmation(&message_id, payload) {
                ConfirmOutcome::Confirmed => {
                    confirmed_by = "user".to_string();
                }
                outcome => {
                    let reason = match outcome {
                        ConfirmOutcome::Cancelled { reason } => match reason {
                            Some(r) if !r.trim().is_empty() => {
                                format!("执行失败，原因：{}", r.trim())
                            }
                            _ => "执行失败，原因：用户取消执行".to_string(),
                        },
                        _ => "确认超时（5 分钟）自动取消，命令未执行".to_string(),
                    };
                    self.deps.write_audit(OpsAuditEntry {
                        session_id: None,
                        server_id: "local".to_string(),
                        server_name: "本机".to_string(),
                        operator: "agent".to_string(),
                        intent: request.intent.clone(),
                        explanation: Some(verdict.explanation.clone()),
                        command: request.command.clone(),
                        risk: verdict.level.clone(),
                        status: AUDIT_BLOCKED.to_string(),
                        output: Some(reason.clone()),
                        exit_code: None,
                        duration_ms: 0,
                        confirmed_by: None,
                    });
                    let mut h = holder.lock().unwrap();
                    h.status = "cancelled".to_string();
                    h.output = reason.clone();
                    return Ok(LocalExecAcceptedVo {
                        executor_id,
                        status: "cancelled".to_string(),
                        message: Some(reason),
                        output: None,
                    });
                }
            }
        }

        // 确认后执行
        holder.lock().unwrap().status = "running".to_string();

        // 异步模式：立即转入后台，返回 executorId
        if request.async_mode == Some(true) {
            let deps = self.deps.clone();
            let cmd = request.command.clone();
            let intent = request.intent.clone();
            let eid = executor_id.clone();
            let emitter_for_task = output_emitter.clone();
            block_on_async(async {
                tokio::spawn(async move {
                    run_local_exec(
                        deps, eid, holder, cmd, intent, working_dir, verdict, confirmed_by,
                        emitter_for_task,
                    )
                    .await;
                });
            });
            return Ok(LocalExecAcceptedVo {
                executor_id,
                status: "running".to_string(),
                message: Some("异步执行已提交，可通过 getLocalExecOutput 查询进度".to_string()),
                output: None,
            });
        }

        // 同步模式：等待完成（超时转入后台），每 3s 推送进度
        let mut fut = Box::pin(run_local_exec(
            self.deps.clone(),
            executor_id.clone(),
            holder,
            request.command.clone(),
            request.intent.clone(),
            working_dir,
            verdict,
            confirmed_by,
            output_emitter,
        ));
        let budget = std::time::Duration::from_secs(timeout_sec);
        let outcome = block_on_async(async move {
            match tokio::time::timeout(budget, &mut fut).await {
                Ok(done) => Some(done),
                Err(_) => {
                    tokio::spawn(async move {
                        fut.await;
                    });
                    None
                }
            }
        });

        match outcome {
            Some((status, output, _exit_code)) => Ok(LocalExecAcceptedVo {
                executor_id,
                status,
                message: None,
                output: Some(output),
            }),
            None => Ok(LocalExecAcceptedVo {
                executor_id: executor_id.clone(),
                status: "running".to_string(),
                message: Some(format!(
                    "执行超过 {} 秒，已转入后台，可通过 getLocalExecOutput 查询进度",
                    timeout_sec
                )),
                output: None,
            }),
        }
    }

    fn get_local_exec_output(&self, executor_id: &str) -> Result<LocalExecOutputVo, String> {
        let holder = self
            .deps
            .executor_registry
            .get(executor_id)
            .ok_or_else(|| format!("执行不存在: {executor_id}"))?;
        let h = holder.lock().unwrap();
        Ok(LocalExecOutputVo {
            executor_id: executor_id.to_string(),
            status: h.status.clone(),
            output: truncate_output(&h.output),
            exit_code: h.exit_code,
        })
    }

    fn stop_local_exec(&self, executor_id: &str) -> Result<(), String> {
        let holder = self
            .deps
            .executor_registry
            .get(executor_id)
            .ok_or_else(|| format!("执行不存在: {executor_id}"))?;
        let h = holder.lock().unwrap();
        match h.status.as_str() {
            "pending" | "running" => {}
            terminal => return Err(format!("执行已结束（{}），无需停止", terminal)),
        }
        h.stop_flag.store(true, Ordering::Relaxed);
        Ok(())
    }
}

// ─── local file（本地文件） ──────────────────────────────────

/// 本地备份 quest / conversation 标识
const LOCAL_BACKUP_CONVERSATION_ID: &str = "ops-local";

pub struct TauriLocalFileHandler {
    deps: Arc<OpsSharedDeps>,
}

impl TauriLocalFileHandler {
    pub fn new(deps: Arc<OpsSharedDeps>) -> Self {
        Self { deps }
    }

    /// 本地文件备份（写/删前快照；备份失败中止操作）
    fn backup_local(&self, path: &str, old: Option<&[u8]>, new: Option<&[u8]>, change_type: &str) -> Result<(), String> {
        let mgr = FileBackupManager::new(
            &self.deps.data_dir.to_string_lossy(),
            OPS_BACKUP_QUEST_ID,
            LOCAL_BACKUP_CONVERSATION_ID,
        )
        .ok_or_else(|| "备份管理器初始化失败".to_string())?;
        mgr.backup_change(std::path::Path::new(path), old, new, change_type)
            .map_err(|e| format!("本地文件备份失败，操作已中止: {e}"))
    }

    /// 风险判定（explanation 优先取 intent）
    fn local_verdict(&self, tool_command: &str, intent: &str) -> OpsRiskVerdict {
        let judged = self.deps.judge_risk(tool_command, intent);
        OpsRiskVerdict {
            level: judged.level.clone(),
            explanation: if intent.is_empty() {
                judged.explanation.clone()
            } else {
                intent.to_string()
            },
            impact: judged.impact.clone(),
        }
    }

    /// 本地文件变更的确认流 + 审计 + 执行公共骨架
    fn confirmed_local_mutation(
        &self,
        executor_id: &str,
        path: &str,
        intent: &str,
        verdict: &OpsRiskVerdict,
        tool_command: &str,
        action: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let confirm_level = self.deps.get_confirm_level();
        let confirmed_by;

        if !needs_confirmation(&verdict.level, &confirm_level) {
            confirmed_by = "auto".to_string();
        } else {
            let message_id = uuid::Uuid::new_v4().to_string();
            let payload = json!({
                "messageId": message_id,
                "executorId": executor_id,
                "command": tool_command,
                "path": path,
                "intent": intent,
                "risk": verdict.level,
                "explanation": verdict.explanation,
                "impact": verdict.impact,
            });
            match self.deps.await_confirmation(&message_id, payload) {
                ConfirmOutcome::Confirmed => {
                    confirmed_by = "user".to_string();
                }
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
                    self.deps.write_audit(OpsAuditEntry {
                        session_id: None,
                        server_id: "local".to_string(),
                        server_name: "本机".to_string(),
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
            }
        }

        let started = std::time::Instant::now();
        match action() {
            Ok(()) => {
                self.deps.write_audit(OpsAuditEntry {
                    session_id: None,
                    server_id: "local".to_string(),
                    server_name: "本机".to_string(),
                    operator: "agent".to_string(),
                    intent: intent.to_string(),
                    explanation: Some(verdict.explanation.clone()),
                    command: tool_command.to_string(),
                    risk: verdict.level.clone(),
                    status: AUDIT_SUCCESS.to_string(),
                    output: None,
                    exit_code: None,
                    duration_ms: started.elapsed().as_millis() as i64,
                    confirmed_by: Some(confirmed_by),
                });
                Ok(())
            }
            Err(e) => {
                self.deps.write_audit(OpsAuditEntry {
                    session_id: None,
                    server_id: "local".to_string(),
                    server_name: "本机".to_string(),
                    operator: "agent".to_string(),
                    intent: intent.to_string(),
                    explanation: Some(verdict.explanation.clone()),
                    command: tool_command.to_string(),
                    risk: verdict.level.clone(),
                    status: AUDIT_FAILED.to_string(),
                    output: Some(e.clone()),
                    exit_code: None,
                    duration_ms: started.elapsed().as_millis() as i64,
                    confirmed_by: Some(confirmed_by),
                });
                Err(e)
            }
        }
    }
}

impl LocalFileHandler for TauriLocalFileHandler {
    fn read_local_file(&self, path: &str) -> Result<String, String> {
        if path.trim().is_empty() {
            return Err("路径不能为空".to_string());
        }
        let content = std::fs::read_to_string(path)
            .map_err(|e| format!("读取本地文件失败: {e}"))?;
        Ok(truncate_output(&content))
    }

    fn list_local_dir(&self, path: &str) -> Result<Vec<LocalDirEntryVo>, String> {
        if path.trim().is_empty() {
            return Err("路径不能为空".to_string());
        }
        let entries = std::fs::read_dir(path)
            .map_err(|e| format!("读取目录失败: {e}"))?;

        let mut result = Vec::new();
        for entry in entries.flatten() {
            let meta = entry.metadata().map_err(|e| format!("读取元数据失败: {e}"))?;
            let name = entry.file_name().to_string_lossy().to_string();
            let entry_type = if meta.is_dir() {
                "dir"
            } else if meta.is_symlink() {
                "link"
            } else {
                "file"
            };
            let modify_time = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| {
                    chrono::DateTime::from_timestamp(d.as_secs() as i64, 0)
                        .map(|dt| dt.format("%Y-%m-%d %H:%M:%S").to_string())
                        .unwrap_or_default()
                });
            result.push(LocalDirEntryVo {
                name,
                entry_type: entry_type.to_string(),
                size: if meta.is_dir() { None } else { Some(meta.len()) },
                modify_time,
            });
        }
        result.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        Ok(result)
    }

    fn write_local_file(&self, path: &str, content: &str, intent: &str) -> Result<(), String> {
        if path.trim().is_empty() {
            return Err("路径不能为空".to_string());
        }
        if content.len() > REMOTE_WRITE_MAX_BYTES {
            return Err(format!(
                "写入内容超过 {}KB 上限，请改用 localExecCommand",
                REMOTE_WRITE_MAX_BYTES / 1024
            ));
        }

        // 1. 读取原文件（写前快照）
        let (exists, old) = match std::fs::read(path) {
            Ok(bytes) => {
                if bytes.len() > REMOTE_BACKUP_MAX_BYTES {
                    return Err("原文件超过 1MB 备份上限，不允许走 writeLocalFile，请改用 localExecCommand".to_string());
                }
                (true, bytes)
            }
            Err(_) => (false, Vec::new()),
        };

        // 2. 本地备份（备份失败中止写入）
        let change_type = if exists { CHANGE_MODIFIED } else { CHANGE_ADDED };
        self.backup_local(
            path,
            if exists { Some(&old) } else { None },
            Some(content.as_bytes()),
            change_type,
        )?;

        // 3. 风险判定
        let tool_command = format!("writeLocalFile {}", path);
        let verdict = self.local_verdict(&tool_command, intent);
        let executor_id = uuid::Uuid::new_v4().to_string();

        // 推送风险判定结果到页面（附执行策略）
        emit_risk(
            &self.deps,
            &executor_id,
            &tool_command,
            intent,
            &verdict,
            if needs_confirmation(&verdict.level, &self.deps.get_confirm_level()) {
                "confirm"
            } else {
                "auto"
            },
        );

        // 4. 确认流 + 写入 + 审计
        let path_owned = path.to_string();
        let content_owned = content.to_string();
        self.confirmed_local_mutation(&executor_id, path, intent, &verdict, &tool_command, move || {
            // 确保父目录存在
            if let Some(parent) = std::path::Path::new(&path_owned).parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("创建父目录失败: {e}"))?;
            }
            std::fs::write(&path_owned, &content_owned)
                .map_err(|e| format!("写入本地文件失败: {e}"))?;
            Ok(())
        })
    }

    fn delete_local_file(&self, path: &str, intent: &str) -> Result<(), String> {
        if path.trim().is_empty() {
            return Err("路径不能为空".to_string());
        }

        // 1. 读取原文件（必须存在；删前快照）
        let old = std::fs::read(path)
            .map_err(|e| format!("本地文件不存在或不可读: {path} ({e})"))?;
        if old.len() > REMOTE_BACKUP_MAX_BYTES {
            return Err("原文件超过 1MB 备份上限，不允许走 deleteLocalFile，请改用 localExecCommand".to_string());
        }

        // 2. 本地备份（备份失败中止删除）
        self.backup_local(path, Some(&old), None, CHANGE_DELETED)?;

        // 3. 风险判定
        let tool_command = format!("deleteLocalFile {}", path);
        let verdict = self.local_verdict(&tool_command, intent);
        let executor_id = uuid::Uuid::new_v4().to_string();

        // 推送风险判定结果到页面（附执行策略）
        emit_risk(
            &self.deps,
            &executor_id,
            &tool_command,
            intent,
            &verdict,
            if needs_confirmation(&verdict.level, &self.deps.get_confirm_level()) {
                "confirm"
            } else {
                "auto"
            },
        );

        // 4. 确认流 + 删除 + 审计
        let path_owned = path.to_string();
        self.confirmed_local_mutation(&executor_id, path, intent, &verdict, &tool_command, move || {
            std::fs::remove_file(&path_owned)
                .map_err(|e| format!("删除本地文件失败: {e}"))?;
            Ok(())
        })
    }

    fn grep_local_files(
        &self,
        pattern: &str,
        path: &str,
        include: Option<&str>,
        max_results: Option<u32>,
    ) -> Result<Vec<LocalGrepMatchVo>, String> {
        if pattern.trim().is_empty() {
            return Err("搜索关键字不能为空".to_string());
        }
        if path.trim().is_empty() {
            return Err("搜索路径不能为空".to_string());
        }
        let root = std::path::Path::new(path);
        if !root.is_dir() {
            return Err(format!("路径不是目录: {path}"));
        }

        let limit = max_results.unwrap_or(50).min(200) as usize;
        let pattern_lower = pattern.to_lowercase();
        let include_ext = include.filter(|s| !s.trim().is_empty()).map(|s| {
            let trimmed = s.trim();
            if let Some(ext) = trimmed.strip_prefix("*.") {
                ext.to_lowercase()
            } else if let Some(ext) = trimmed.strip_prefix('.') {
                ext.to_lowercase()
            } else {
                trimmed.to_lowercase()
            }
        });

        let mut results: Vec<LocalGrepMatchVo> = Vec::new();
        let mut queue: Vec<std::path::PathBuf> = vec![root.to_path_buf()];

        while let Some(dir) = queue.pop() {
            if results.len() >= limit {
                break;
            }
            let entries = match std::fs::read_dir(&dir) {
                Ok(e) => e,
                Err(_) => continue,
            };
            for entry in entries.flatten() {
                if results.len() >= limit {
                    break;
                }
                let entry_path = entry.path();
                match entry.file_type() {
                    Ok(t) if t.is_dir() => continue,
                    Ok(t) if t.is_file() => {}
                    _ => continue,
                }

                // 扩展名过滤
                if let Some(ref ext) = include_ext {
                    let matches = entry_path
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.to_lowercase() == *ext)
                        .unwrap_or(false);
                    if !matches {
                        continue;
                    }
                }

                // 读取文件内容（跳过非 UTF-8 / 过大文件）
                let content = match std::fs::read_to_string(&entry_path) {
                    Ok(c) => c,
                    Err(_) => continue,
                };
                if content.len() > OUTPUT_MAX_BYTES {
                    continue;
                }

                for (i, line) in content.lines().enumerate() {
                    if results.len() >= limit {
                        break;
                    }
                    if line.to_lowercase().contains(&pattern_lower) {
                        results.push(LocalGrepMatchVo {
                            file: entry_path.to_string_lossy().to_string(),
                            line_number: (i + 1) as u32,
                            line: line.to_string(),
                        });
                    }
                }
            }

            // 收集子目录
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    if let Ok(t) = entry.file_type() {
                        if t.is_dir() {
                            queue.push(entry.path());
                        }
                    }
                }
            }
        }

        Ok(results)
    }

    fn upload_local_file(
        &self,
        local_path: &str,
        server_id: &str,
        remote_path: &str,
        intent: &str,
    ) -> Result<(), String> {
        if local_path.trim().is_empty() {
            return Err("本地文件路径不能为空".to_string());
        }
        if server_id.trim().is_empty() {
            return Err("服务器 ID 不能为空".to_string());
        }
        if remote_path.trim().is_empty() {
            return Err("远程文件路径不能为空".to_string());
        }

        // 1. 校验本地文件存在
        let meta = std::fs::metadata(local_path)
            .map_err(|e| format!("本地文件不存在或不可读: {local_path} ({e})"))?;
        if !meta.is_file() {
            return Err(format!("路径不是文件: {local_path}"));
        }
        let file_size = meta.len();

        // 2. 绑定校验：目标服务器必须在白名单内
        self.deps.authorize_server_id(server_id)?;
        let po = self.deps.server_po(server_id)?;

        // 3. 风险判定
        let tool_command = format!("uploadLocalFile {} -> {}@{}", local_path, server_id, remote_path);
        let verdict = self.local_verdict(&tool_command, intent);
        let executor_id = uuid::Uuid::new_v4().to_string();

        // 确认流
        let confirm_level = self.deps.get_confirm_level();
        let needs_confirm = needs_confirmation(&verdict.level, &confirm_level);

        // 推送风险判定结果到页面（附执行策略）
        emit_risk(
            &self.deps,
            &executor_id,
            &tool_command,
            intent,
            &verdict,
            if needs_confirm { "confirm" } else { "auto" },
        );

        // 4. 确认流
        let mut confirmed_by = "auto".to_string();

        if needs_confirm {
            let message_id = uuid::Uuid::new_v4().to_string();
            let payload = json!({
                "messageId": message_id,
                "executorId": executor_id,
                "command": tool_command,
                "path": local_path,
                "intent": intent,
                "risk": verdict.level,
                "explanation": verdict.explanation,
                "impact": verdict.impact,
            });
            match self.deps.await_confirmation(&message_id, payload) {
                ConfirmOutcome::Confirmed => {
                    confirmed_by = "user".to_string();
                }
                outcome => {
                    let reason = match outcome {
                        ConfirmOutcome::Cancelled { reason } => match reason {
                            Some(r) if !r.trim().is_empty() => {
                                format!("上传失败，原因：{}", r.trim())
                            }
                            _ => "上传失败，原因：用户取消".to_string(),
                        },
                        _ => "确认超时（5 分钟）自动取消，上传未执行".to_string(),
                    };
                    self.deps.write_audit(OpsAuditEntry {
                        session_id: None,
                        server_id: server_id.to_string(),
                        server_name: po.name.clone(),
                        operator: "agent".to_string(),
                        intent: intent.to_string(),
                        explanation: Some(verdict.explanation.clone()),
                        command: tool_command.clone(),
                        risk: verdict.level.clone(),
                        status: AUDIT_BLOCKED.to_string(),
                        output: Some(reason.clone()),
                        exit_code: None,
                        duration_ms: 0,
                        confirmed_by: None,
                    });
                    return Err(reason);
                }
            }
        }

        // 5. SFTP 上传（每 3s 推送进度）
        let started = std::time::Instant::now();
        let upload_id = uuid::Uuid::new_v4().to_string();
        let last_emit = Arc::new(Mutex::new(std::time::Instant::now()));
        let deps_for_cb = self.deps.clone();
        let uid_for_cb = upload_id.clone();
        let progress_cb: Arc<dyn Fn(u64, u64) + Send + Sync> = Arc::new(move |sent, total| {
            let mut last = last_emit.lock().unwrap();
            if last.elapsed() >= std::time::Duration::from_secs(3) || sent == total {
                let percent = if total > 0 { (sent * 100 / total) as u32 } else { 100 };
                deps_for_cb.emit(
                    OPS_EVENT_PROGRESS,
                    json!({
                        "executorId": &uid_for_cb,
                        "bytesUploaded": sent,
                        "totalBytes": total,
                        "percent": percent,
                    }),
                );
                *last = std::time::Instant::now();
            }
        });

        let result = block_on_async(self.deps.ssh_pool.upload_file(
            server_id,
            local_path,
            remote_path,
            Some(progress_cb),
        ));

        let (status, output) = match result {
            Ok(()) => ("success".to_string(), format!("上传成功: {} ({} bytes) -> {}:{}", local_path, file_size, server_id, remote_path)),
            Err(e) => ("failed".to_string(), format!("上传失败: {e}")),
        };

        // 6. 审计
        self.deps.write_audit(OpsAuditEntry {
            session_id: None,
            server_id: server_id.to_string(),
            server_name: po.name.clone(),
            operator: "agent".to_string(),
            intent: intent.to_string(),
            explanation: Some(verdict.explanation.clone()),
            command: tool_command.clone(),
            risk: verdict.level.clone(),
            status: status.clone(),
            output: Some(output.clone()),
            exit_code: None,
            duration_ms: started.elapsed().as_millis() as i64,
            confirmed_by: Some(confirmed_by),
        });

        if status == "success" {
            Ok(())
        } else {
            Err(output)
        }
    }
}