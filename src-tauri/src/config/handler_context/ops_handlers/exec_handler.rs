use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use serde_json::json;

use crab_chatagent::handler::{
    OpsExecAcceptedVo, OpsExecHandler, OpsExecOutputVo, OpsExecRequestDto, OpsRiskAssessVo,
};

use crab_storage::OpsServerPo;

use super::block_on_async;
use super::shared::{
    ExecHolder, OpsAuditEntry, OpsSharedDeps,
    AUDIT_BLOCKED, AUDIT_FAILED, AUDIT_SUCCESS, DEFAULT_EXEC_TIMEOUT_SEC,
    OPS_EVENT_FINISHED,
};
use super::utils::{
    command_event_payload, exec_strategy, truncate_output, OpsRiskVerdict,
};
use crate::config::os_commands::terminate_by_command;

// ─── exec（远程执行） ────────────────────────────────────────

pub struct TauriOpsExecHandler {
    deps: Arc<OpsSharedDeps>,
}

impl TauriOpsExecHandler {
    pub fn new(deps: Arc<OpsSharedDeps>) -> Self {
        Self { deps }
    }
}

/// 逐台串行执行（前后台共用），结束后更新注册表并推送完成事件
///
/// 单台不设执行超时：前台预算到点转后台后，SSH 调用继续等到远端命令结束，
/// 输出与审计记录真实结果；远端卡死由 remoteStopExec 发送 SIGTERM 兜底。
/// 返回 (状态, 合并输出, stderr 流, 最后一台退出码)。
#[allow(clippy::too_many_arguments)]
async fn run_exec_all(
    deps: Arc<OpsSharedDeps>,
    executor_id: String,
    holder: Arc<Mutex<ExecHolder>>,
    servers: Vec<OpsServerPo>,
    command: String,
    intent: String,
    verdict: OpsRiskVerdict,
    confirmed_by: String,
    output_emitter: Option<crab_chatmodel::ToolOutputEmitter>,
) -> (String, String, String, Option<i32>) {
    let mut agg = String::new();
    let mut stderr_agg = String::new();
    let mut last_exit: Option<i32> = None;
    let mut overall_ok = true;
    let mut stopped = false;

    // 实时输出发射器：透传 TOOL_CALL_CHUNK，同时把增量同步进注册表，
    // 使 remoteGetExecOutput 在命令执行期间也能轮询到实时进度
    let live_holder = holder.clone();
    let live_forward = output_emitter;
    let emitter: crab_chatmodel::ToolOutputEmitter =
        Arc::new(move |chunk: &str, _stream: &str| {
            if let Some(forward) = &live_forward {
                forward(chunk, _stream);
            }
            let mut h = live_holder.lock().unwrap();
            h.output = truncate_output(&format!("{}{}", h.output, chunk));
        });

    for po in &servers {
        if holder.lock().unwrap().stop_flag.load(Ordering::Relaxed) {
            agg.push_str("\n===== 已手动停止，剩余服务器未执行 =====\n");
            overall_ok = false;
            stopped = true;
            break;
        }

        let header = format!("\n===== {} ({}) =====\n", po.name, po.id);
        agg.push_str(&header);
        // 实时上报服务器分隔头（TOOL_CALL_CHUNK），便于前端区分多台输出
        emitter(&header, "system");

        let exec_result = deps.ssh_pool.exec(&po.id, &command, Some(emitter.clone())).await;

        match exec_result {
            Ok(result) => {
                let output = format!("{}{}", result.stdout, result.stderr);
                agg.push_str(&output);
                stderr_agg.push_str(&result.stderr);
                if !output.ends_with('\n') {
                    agg.push('\n');
                }
                last_exit = Some(result.exit_code);
                if result.exit_code != 0 {
                    overall_ok = false;
                }
                deps.write_audit(OpsAuditEntry {
                    session_id: None,
                    server_id: po.id.clone(),
                    server_name: po.name.clone(),
                    operator: "agent".to_string(),
                    intent: intent.clone(),
                    explanation: Some(verdict.explanation.clone()),
                    command: command.clone(),
                    risk: verdict.level.clone(),
                    status: if result.exit_code == 0 {
                        AUDIT_SUCCESS.to_string()
                    } else {
                        AUDIT_FAILED.to_string()
                    },
                    output: Some(output),
                    exit_code: Some(result.exit_code as i64),
                    duration_ms: result.duration_ms as i64,
                    confirmed_by: Some(confirmed_by.clone()),
                });
            }
            Err(e) => {
                overall_ok = false;
                agg.push_str(&format!("[SSH 执行失败: {}]\n", e));
                deps.write_audit(OpsAuditEntry {
                    session_id: None,
                    server_id: po.id.clone(),
                    server_name: po.name.clone(),
                    operator: "agent".to_string(),
                    intent: intent.clone(),
                    explanation: Some(verdict.explanation.clone()),
                    command: command.clone(),
                    risk: verdict.level.clone(),
                    status: AUDIT_FAILED.to_string(),
                    output: Some(e),
                    exit_code: None,
                    duration_ms: 0,
                    confirmed_by: Some(confirmed_by.clone()),
                });
            }
        }

        // 中间输出同步到注册表，供 remoteGetExecOutput 轮询
        holder.lock().unwrap().output = truncate_output(&agg);
    }

    let status = if stopped {
        "cancelled"
    } else if overall_ok {
        "completed"
    } else {
        "failed"
    };
    let output = truncate_output(&agg);
    let stderr = truncate_output(&stderr_agg);
    {
        let mut h = holder.lock().unwrap();
        h.status = status.to_string();
        h.output = output.clone();
        h.stderr = stderr.clone();
        h.exit_code = last_exit;
    }
    let strategy = exec_strategy(&confirmed_by, &status);
    deps.emit(
        OPS_EVENT_FINISHED,
        command_event_payload(
            json!({
                "executorId": executor_id,
                "status": status,
                "output": output,
                "exitCode": last_exit,
                "stderr": stderr
            }),
            &verdict.level,
            strategy,
            None,
        ),
    );
    (status.to_string(), output, stderr, last_exit)
}

impl OpsExecHandler for TauriOpsExecHandler {
    fn exec_command(&self, request: OpsExecRequestDto) -> Result<OpsExecAcceptedVo, String> {
        if request.command.trim().is_empty() {
            return Err("命令不能为空".to_string());
        }
        if request.server_ids.is_empty() {
            return Err("目标服务器不能为空".to_string());
        }
        let timeout_sec = request
            .timeout_sec
            .unwrap_or(DEFAULT_EXEC_TIMEOUT_SEC)
            .max(1);

        // 绑定校验：目标服务器必须全部在当前 quest 绑定的白名单内（未启用校验时放行）
        self.deps.authorize_server_ids(&request.server_ids)?;

        // 目标服务器逐台校验（serverId 必须为库中存在的资产）
        let mut servers = Vec::with_capacity(request.server_ids.len());
        for id in &request.server_ids {
            servers.push(self.deps.server_po(id)?);
        }

        let executor_id = uuid::Uuid::new_v4().to_string();
        let holder = self.deps.executor_registry.register(
            &executor_id,
            request.server_ids.clone(),
            &request.command,
        );

        // 工具执行期间由 ReAct 引擎注入的实时输出发射器（TOOL_CALL_CHUNK 通道）；
        // 经 block_on_async / spawn 后 task_local 不可见，故在此同步上下文提前取出显式传递。
        let output_emitter = crab_chatmodel::current_tool_output_emitter();

        // 五级风险判定：优先复用 enrich_start_args 预评估结果（执行卡片与确认/审计保持一致），
        // 缺失时（如挂起确认恢复路径未经过开始事件钩子）现场评估兜底
        let verdict = match (
            &request.risk_level,
            &request.risk_explanation,
            &request.risk_impact,
        ) {
            (Some(level), Some(explanation), Some(impact)) => OpsRiskVerdict {
                level: level.clone(),
                explanation: explanation.clone(),
                impact: impact.clone(),
            },
            _ => self.deps.judge_risk(&request.server_ids, &request.command, &request.intent),
        };

        // 交互式 agent 的确认由引擎权限卡把关（挂起/恢复），handler 侧审计 confirmed_by 固定 auto；
        // 非交互流程（agent-cron 等）命中确认阈值时在下方直接拒绝
        let confirmed_by = "auto".to_string();

        // 告警分析处理流程（agent-auto / agent-report）无人工参与：超过执行等级限制的命令直接拒绝，
        // 不进确认流（空等 5 分钟会阻塞后续告警处理与报告生成）。限制值随 opsAlertAutoHandle
        // 状态分别读 opsAlertFixRejectLevel（缺省 high）/ opsAlertAnalyzeRejectLevel（缺省 medium）
        if self.deps.should_reject_in_auto_flow(&verdict.level) {
            let reason = format!(
                "命令风险等级为{level}（{explanation}），告警分析处理流程拒绝执行，请在结论中给出手动处理建议",
                level = verdict.level,
                explanation = verdict.explanation
            );
            for po in &servers {
                self.deps.write_audit(OpsAuditEntry {
                    session_id: None,
                    server_id: po.id.clone(),
                    server_name: po.name.clone(),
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
            }
            let mut h = holder.lock().unwrap();
            h.status = "cancelled".to_string();
            h.output = reason.clone();
            return Ok(OpsExecAcceptedVo {
                executor_id,
                status: "cancelled".to_string(),
                message: Some(reason),
                output: None,
                exit_code: None,
                stderr: None,
            });
        }

        // 非交互流程（agent-cron 等）命中确认阈值：无人可确认，直接拒绝并逐台写 blocked 审计
        if self.deps.needs_confirm("remoteRunCommand", &verdict.level) {
            let reason = format!(
                "命令风险等级为{level}（{explanation}），需人工确认，当前流程无人值守，命令未执行",
                level = verdict.level,
                explanation = verdict.explanation
            );
            for po in &servers {
                self.deps.write_audit(OpsAuditEntry {
                    session_id: None,
                    server_id: po.id.clone(),
                    server_name: po.name.clone(),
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
            }
            let mut h = holder.lock().unwrap();
            h.status = "cancelled".to_string();
            h.output = reason.clone();
            return Ok(OpsExecAcceptedVo {
                executor_id,
                status: "cancelled".to_string(),
                message: Some(reason),
                output: None,
                exit_code: None,
                stderr: None,
            });
        }

        // 逐台串行执行；同步等待前台预算 timeout_sec，超过自动转后台（命令继续执行，结果照常记录）
        holder.lock().unwrap().status = "running".to_string();
        // Box::pin：前台预算到点后整个 future 移入后台 spawn 继续执行（SSH 调用不中断，
        // 直到远端命令结束，输出/审计记录真实结果）
        let mut fut = Box::pin(run_exec_all(
            self.deps.clone(),
            executor_id.clone(),
            holder,
            servers,
            request.command.clone(),
            request.intent.clone(),
            verdict,
            confirmed_by,
            output_emitter,
        ));
        if request.background {
            // background=true：受理即返回，命令直接转后台执行
            tokio::spawn(async move {
                fut.await;
            });
            return Ok(OpsExecAcceptedVo {
                executor_id,
                status: "running".to_string(),
                message: Some("已在后台执行，可通过 remoteGetExecOutput 查询进度".to_string()),
                output: None,
                exit_code: None,
                stderr: None,
            });
        }
        let budget = std::time::Duration::from_secs(timeout_sec);
        let outcome = block_on_async(async move {
            match tokio::time::timeout(budget, &mut fut).await {
                Ok(done) => Some(done),
                Err(_) => {
                    // 转后台：spawn 继续执行，审计照常写入
                    tokio::spawn(async move {
                        fut.await;
                    });
                    None
                }
            }
        });

        match outcome {
            Some((status, output, stderr, exit_code)) => Ok(OpsExecAcceptedVo {
                executor_id,
                status,
                message: None,
                output: Some(output),
                exit_code,
                stderr: Some(stderr),
            }),
            None => Ok(OpsExecAcceptedVo {
                executor_id: executor_id.clone(),
                status: "running".to_string(),
                message: Some(format!(
                    "执行超过 {} 秒，已转入后台继续执行，可通过 remoteGetExecOutput 查询进度",
                    timeout_sec
                )),
                output: None,
                exit_code: None,
                stderr: None,
            }),
        }
    }

    fn assess_command_risk(
        &self,
        server_ids: &[String],
        command: &str,
        intent: &str,
    ) -> OpsRiskAssessVo {
        let v = self.deps.judge_risk(server_ids, command, intent);
        OpsRiskAssessVo {
            level: v.level,
            explanation: v.explanation,
            impact: v.impact,
        }
    }

    fn get_exec_output(&self, executor_id: &str) -> Result<OpsExecOutputVo, String> {
        let holder = self
            .deps
            .executor_registry
            .get(executor_id)
            .ok_or_else(|| format!("执行不存在: {executor_id}"))?;
        let h = holder.lock().unwrap();
        Ok(OpsExecOutputVo {
            executor_id: executor_id.to_string(),
            status: h.status.clone(),
            output: truncate_output(&h.output),
            exit_code: h.exit_code,
            stderr: truncate_output(&h.stderr),
        })
    }

    fn stop_exec(&self, executor_id: &str) -> Result<(), String> {
        let holder = self
            .deps
            .executor_registry
            .get(executor_id)
            .ok_or_else(|| format!("执行不存在: {executor_id}"))?;

        let (server_ids, command) = {
            let h = holder.lock().unwrap();
            match h.status.as_str() {
                "pending" | "running" => {}
                terminal => return Err(format!("执行已结束（{}），无需停止", terminal)),
            }
            h.stop_flag.store(true, Ordering::Relaxed);
            (h.server_ids.clone(), h.command.clone())
        };

        // 尽力而为：向目标服务器后台发送终止信号（单台失败不影响其余）。
        // 不阻塞等待：运行中命令持有该服务器的 SSH 会话锁，终止命令排队至其结束后送达
        let pool = self.deps.ssh_pool.clone();
        let mapper = self.deps.ops_server_mapper.clone();
        tokio::spawn(async move {
            for sid in server_ids {
                // 目标系统判定：distro 优先，缺失（从未连接测试）时由 server_is_windows
                // 自行发探测命令；判定失败按非 Windows 处理（与 os_probe 口径一致）
                let distro = mapper
                    .get_by_id(&sid)
                    .await
                    .ok()
                    .flatten()
                    .map(|po| po.distro)
                    .unwrap_or_default();
                let is_windows = pool.server_is_windows(&sid, &distro).await;
                // Linux：pkill -TERM -f；Windows：命令行子串匹配后强杀（排除自身祖先链）
                let cmd = terminate_by_command(&command, is_windows);
                if let Err(e) = pool.exec(&sid, &cmd, None).await {
                    tracing::warn!(server_id = %sid, error = %e, "[ops] remoteStopExec 远程终止进程失败");
                }
            }
        });
        Ok(())
    }
}