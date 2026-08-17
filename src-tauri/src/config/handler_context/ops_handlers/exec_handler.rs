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
    AUDIT_BLOCKED, AUDIT_CANCELLED, AUDIT_FAILED, AUDIT_SUCCESS, DEFAULT_EXEC_TIMEOUT_SEC,
    OPS_EVENT_FINISHED,
};
use super::utils::{
    command_event_payload, exec_strategy, needs_confirmation, truncate_chars, truncate_output,
    OpsRiskVerdict,
};
use crate::config::ops_confirm::ConfirmOutcome;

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
#[allow(clippy::too_many_arguments)]
async fn run_exec_all(
    deps: Arc<OpsSharedDeps>,
    executor_id: String,
    holder: Arc<Mutex<ExecHolder>>,
    servers: Vec<OpsServerPo>,
    command: String,
    intent: String,
    verdict: OpsRiskVerdict,
    per_server_timeout: u64,
    confirmed_by: String,
    output_emitter: Option<crab_chatmodel::ToolOutputEmitter>,
) -> (String, String, Option<i32>) {
    let mut agg = String::new();
    let mut last_exit: Option<i32> = None;
    let mut overall_ok = true;
    let mut stopped = false;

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
        if let Some(em) = &output_emitter {
            em(&header, "system");
        }

        let exec_result = tokio::time::timeout(
            std::time::Duration::from_secs(per_server_timeout),
            deps.ssh_pool.exec(&po.id, &command, output_emitter.clone()),
        )
        .await;

        match exec_result {
            Ok(Ok(result)) => {
                let output = format!("{}{}", result.stdout, result.stderr);
                agg.push_str(&output);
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
            Ok(Err(e)) => {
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
            Err(_) => {
                overall_ok = false;
                let msg = format!("单台执行超过 {} 秒超时", per_server_timeout);
                agg.push_str(&format!("[{}]\n", msg));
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
                    output: Some(msg),
                    exit_code: None,
                    duration_ms: per_server_timeout as i64 * 1000,
                    confirmed_by: Some(confirmed_by.clone()),
                });
            }
        }

        // 中间输出同步到注册表，供 getExecOutput 轮询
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
    {
        let mut h = holder.lock().unwrap();
        h.status = status.to_string();
        h.output = output.clone();
        h.exit_code = last_exit;
    }
    let strategy = exec_strategy(&confirmed_by, &status);
    deps.emit(
        OPS_EVENT_FINISHED,
        command_event_payload(
            json!({ "executorId": executor_id, "status": status, "output": output }),
            &verdict.level,
            strategy,
            None,
        ),
    );
    (status.to_string(), output, last_exit)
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
            _ => self.deps.judge_risk(&request.command, &request.intent),
        };

        // 读取脚本确认执行等级配置，根据阈值判断是否需要人工确认；
        // 用户对 execCommand 配置「每次询问」时也需确认一次（与阈值是「或」关系，
        // 引擎层已强制 Run，不再额外询问，见 stream_chat::read_tool_permissions）
        let confirm_level = self.deps.get_confirm_level("execCommand");
        let mut confirmed_by = "auto".to_string();

        // 告警分析处理流程（agent-auto / agent-report）无人工参与：高危命令直接拒绝，
        // 不进确认流（空等 5 分钟会阻塞后续告警处理与报告生成）。拒绝阈值随
        // opsAlertAutoHandle 配置：未开启自动修复时高危及以上拒绝，开启时仅非常危险拒绝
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
            });
        }

        if needs_confirmation(&verdict.level, &confirm_level) || self.deps.tool_ask_confirmed("execCommand") {
            // 需要确认：推送「待确认」事件，等待人工确认
            let message_id = uuid::Uuid::new_v4().to_string();
            let payload = json!({
                "messageId": message_id,
                "executorId": executor_id,
                "serverIds": request.server_ids,
                "serverNames": servers.iter().map(|p| p.name.clone()).collect::<Vec<_>>(),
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
                            status: AUDIT_CANCELLED.to_string(),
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
                    });
                }
            }
        }

        // 确认后（或无需确认）逐台串行执行；同步等待预算 timeout_sec，超过转后台
        holder.lock().unwrap().status = "running".to_string();
        // Box::pin：超时后整个 future 移入后台 spawn 继续执行（SSH 调用不中断）
        let mut fut = Box::pin(run_exec_all(
            self.deps.clone(),
            executor_id.clone(),
            holder,
            servers,
            request.command.clone(),
            request.intent.clone(),
            verdict,
            timeout_sec,
            confirmed_by,
            output_emitter,
        ));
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
            Some((status, output, _exit_code)) => Ok(OpsExecAcceptedVo {
                executor_id,
                status,
                message: None,
                output: Some(output),
            }),
            None => Ok(OpsExecAcceptedVo {
                executor_id: executor_id.clone(),
                status: "running".to_string(),
                message: Some(format!(
                    "执行超过 {} 秒，已转入后台，可通过 getExecOutput 查询进度",
                    timeout_sec
                )),
                output: None,
            }),
        }
    }

    fn assess_command_risk(&self, command: &str, intent: &str) -> OpsRiskAssessVo {
        let v = self.deps.judge_risk(command, intent);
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

        // 尽力而为：向目标服务器发送 SIGTERM（单台失败不影响其余）
        let pool = self.deps.ssh_pool.clone();
        block_on_async(async move {
            let quoted = command.replace('\'', r"'\''");
            for sid in server_ids {
                let cmd = format!("pkill -TERM -f '{}'", truncate_chars(&quoted, 200));
                if let Err(e) = pool.exec(&sid, &cmd, None).await {
                    tracing::warn!(server_id = %sid, error = %e, "[ops] stopExec 远程 SIGTERM 失败");
                }
            }
        });
        Ok(())
    }
}