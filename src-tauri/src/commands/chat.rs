//! 对话：会话管理 + 聊天管道（意图识别→命令生成→安全分级→确认→SSH 执行→结果解读）。
//!
//! chat_send 立即返回，管道在后台 tokio 任务中运行，每个阶段通过
//! `chat-event`（ChatEvent{sessionId, message}）推送；agent 消息 id 跨阶段稳定，前端按 id upsert。

use crate::commands::now_ms;
use crate::commands::settings as settings_cmd;
use crate::db::{self, Db};
use crate::llm::{rule_engine, OpenAiClient};
use crate::safety::{self, RiskLevel};
use crate::ssh;
use crate::state::AppState;
use crate::types::{ChatCommand, ChatEvent, ChatMessage, ChatResult, ChatSession, Settings};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::oneshot;

/// 高风险命令确认等待超时（5 分钟），超时按取消处理
const CONFIRM_TIMEOUT_SECS: u64 = 300;

#[tauri::command]
pub fn list_chat_sessions(state: State<'_, AppState>) -> Vec<ChatSession> {
    state
        .db
        .with_conn(|c| {
            let sessions = db::list_sessions(c)?;
            let mut out = Vec::with_capacity(sessions.len());
            for s in sessions {
                let messages = db::list_messages(c, &s.id)?;
                out.push(ChatSession {
                    id: s.id,
                    title: s.title,
                    server_ids: s.server_ids,
                    messages,
                    updated_at: s.updated_at,
                });
            }
            Ok(out)
        })
        .unwrap_or_else(|e| {
            tracing::error!("list_chat_sessions 失败: {}", e);
            Vec::new()
        })
}

#[tauri::command]
pub fn create_chat_session(
    state: State<'_, AppState>,
    title: String,
    server_ids: Vec<String>,
) -> ChatSession {
    let session = ChatSession {
        id: uuid::Uuid::new_v4().to_string(),
        title,
        server_ids,
        messages: Vec::new(),
        updated_at: now_ms(),
    };
    if let Err(e) = state.db.with_conn(|c| {
        db::insert_session(c, &session.id, &session.title, &session.server_ids, session.updated_at)
    }) {
        tracing::error!("create_chat_session 入库失败: {}", e);
    }
    session
}

#[tauri::command]
pub async fn delete_chat_session(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.db.call(move |c| db::delete_session(c, &id)).await
}

#[tauri::command]
pub async fn chat_send(app: AppHandle, session_id: String, text: String) -> Result<(), String> {
    // 校验会话存在（快速失败），随后立即返回，管道异步执行
    let db = app.state::<AppState>().db.clone();
    let sid = session_id.clone();
    db.call(move |c| db::get_session(c, &sid).map(|_| ())).await?;
    tauri::async_runtime::spawn(async move {
        if let Err(e) = run_pipeline(app, session_id, text).await {
            tracing::error!("chat 管道执行失败: {}", e);
        }
    });
    Ok(())
}

#[tauri::command]
pub fn confirm_command(state: State<'_, AppState>, message_id: String) -> Result<(), String> {
    if let Some(tx) = state.pending_confirms.lock().remove(&message_id) {
        let _ = tx.send(true);
    }
    Ok(())
}

#[tauri::command]
pub fn cancel_command(state: State<'_, AppState>, message_id: String) -> Result<(), String> {
    if let Some(tx) = state.pending_confirms.lock().remove(&message_id) {
        let _ = tx.send(false);
    }
    Ok(())
}

// ==================== 管道实现 ====================

async fn save_and_emit(
    app: &AppHandle,
    db: &Db,
    session_id: &str,
    msg: &ChatMessage,
) -> Result<(), String> {
    let m = msg.clone();
    let sid = session_id.to_string();
    db.call(move |c| db::upsert_message(c, &sid, &m)).await?;
    if let Err(e) = app.emit(
        "chat-event",
        ChatEvent {
            session_id: session_id.to_string(),
            message: msg.clone(),
        },
    ) {
        tracing::warn!("emit chat-event 失败: {}", e);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn write_audit(
    db: &Db,
    user: String,
    server: String,
    command: String,
    risk: RiskLevel,
    status: String,
    duration: i64,
    exit_code: Option<i32>,
) {
    let id = uuid::Uuid::new_v4().to_string();
    let ts = now_ms();
    if let Err(e) = db
        .call(move |c| {
            db::insert_audit(c, &id, ts, &user, &server, &command, risk.as_str(), &status, duration, exit_code)
        })
        .await
    {
        tracing::error!("写审计日志失败: {}", e);
    }
}

async fn run_pipeline(app: AppHandle, session_id: String, text: String) -> Result<(), String> {
    let db = app.state::<AppState>().db.clone();

    // 1. 用户消息入库并 emit
    let user_msg = ChatMessage {
        id: uuid::Uuid::new_v4().to_string(),
        role: "user".to_string(),
        content: text.clone(),
        command: None,
        result: None,
        pending: None,
        ts: now_ms(),
    };
    save_and_emit(&app, &db, &session_id, &user_msg).await?;

    // 2. 读取会话与设置，生成命令（LLM 优先，失败/未配置回退本地规则引擎）
    let sid = session_id.clone();
    let (server_ids, settings) = db
        .call(move |c| {
            let session = db::get_session(c, &sid)?;
            Ok((session.server_ids, settings_cmd::load_settings(c)))
        })
        .await?;

    // 会话绑定的服务器（用于 servers_desc / 审计归属 / 执行目标）
    let sid_list = server_ids.clone();
    let server_rows = db
        .call(move |c| {
            let mut rows = Vec::new();
            for id in &sid_list {
                if let Ok(row) = db::get_server_row(c, id) {
                    rows.push(row);
                }
            }
            Ok(rows)
        })
        .await?;

    let servers_desc = if server_rows.is_empty() {
        "（未绑定服务器）".to_string()
    } else {
        server_rows
            .iter()
            .map(|r| {
                format!(
                    "{} ({}:{}, 用户 {}, {})",
                    r.server.name, r.server.host, r.server.port, r.server.username, r.server.distro
                )
            })
            .collect::<Vec<_>>()
            .join("; ")
    };

    let llm_client = |settings: &Settings| {
        OpenAiClient::new(
            app.state::<AppState>().http.clone(),
            &settings.llm_base_url,
            &settings.llm_api_key,
            &settings.llm_model,
        )
    };
    let llm_available = !settings.llm_api_key.trim().is_empty();

    let generated = if llm_available {
        match llm_client(&settings).generate_command(&text, &servers_desc).await {
            Some(g) => g,
            None => {
                tracing::warn!("LLM 命令生成失败，回退本地规则引擎");
                rule_engine::generate(&text)
            }
        }
    } else {
        rule_engine::generate(&text)
    };

    // 3. 本地安全分级（LLM 返回的 risk 不可信，以 classify 为准）
    let risk = safety::classify(&generated.command);

    // 4. emit agent 消息（pending，等待确认/执行）
    let agent_msg_id = uuid::Uuid::new_v4().to_string();
    let mut agent_msg = ChatMessage {
        id: agent_msg_id.clone(),
        role: "agent".to_string(),
        content: format!("已识别意图：{}。{}", generated.intent, generated.explanation),
        command: Some(ChatCommand {
            text: generated.command.clone(),
            risk: risk.as_str().to_string(),
            intent: generated.intent.clone(),
            explanation: generated.explanation.clone(),
            impact: generated.impact.clone(),
        }),
        result: None,
        pending: Some(true),
        ts: now_ms(),
    };
    save_and_emit(&app, &db, &session_id, &agent_msg).await?;

    // 审计归属：会话第一台服务器（命令可能未执行，取绑定服务器而非执行目标）
    let audit_user = server_rows
        .first()
        .map(|r| r.server.username.clone())
        .unwrap_or_else(|| "local".to_string());
    let audit_server = server_rows
        .first()
        .map(|r| r.server.name.clone())
        .unwrap_or_else(|| "-".to_string());

    // 5. 分级处置
    match risk {
        RiskLevel::Forbidden => {
            agent_msg.pending = Some(false);
            agent_msg.result = Some(ChatResult {
                output: "命令被安全策略拦截：该命令具有不可逆破坏性，禁止执行".to_string(),
                exit_code: -1,
                duration: 0,
                status: "blocked".to_string(),
            });
            save_and_emit(&app, &db, &session_id, &agent_msg).await?;
            write_audit(
                &db, audit_user, audit_server, generated.command, risk,
                "blocked".to_string(), 0, None,
            )
            .await;
            return Ok(());
        }
        RiskLevel::High | RiskLevel::Low => {
            // 挂起等待 confirm_command / cancel_command，超时 5 分钟按取消处理
            let (tx, rx) = oneshot::channel::<bool>();
            app.state::<AppState>()
                .pending_confirms
                .lock()
                .insert(agent_msg_id.clone(), tx);
            let confirmed = matches!(
                tokio::time::timeout(Duration::from_secs(CONFIRM_TIMEOUT_SECS), rx).await,
                Ok(Ok(true))
            );
            app.state::<AppState>()
                .pending_confirms
                .lock()
                .remove(&agent_msg_id);
            if !confirmed {
                agent_msg.pending = Some(false);
                agent_msg.content.push_str("（已取消执行）");
                agent_msg.result = Some(ChatResult {
                    output: "用户取消或确认超时，命令未执行".to_string(),
                    exit_code: -1,
                    duration: 0,
                    status: "blocked".to_string(),
                });
                save_and_emit(&app, &db, &session_id, &agent_msg).await?;
                write_audit(
                    &db, audit_user, audit_server, generated.command, risk,
                    "blocked".to_string(), 0, None,
                )
                .await;
                return Ok(());
            }
        }
        RiskLevel::Readonly => {}
    }

    // 6. 选择执行目标：会话 serverIds 中第一台在线服务器
    let target = server_rows.into_iter().find(|r| r.server.status == "online");
    let Some(target) = target else {
        agent_msg.pending = Some(false);
        agent_msg.content = "无可用服务器，请先在服务器管理中添加并确认在线".to_string();
        save_and_emit(&app, &db, &session_id, &agent_msg).await?;
        return Ok(());
    };

    // 7. SSH 执行（整体超时 = execTimeoutSecs + 余量）
    let timeout_secs = settings.exec_timeout_secs;
    let cmd = generated.command.clone();
    let host = target.server.host.clone();
    let port = target.server.port;
    let username = target.server.username.clone();
    let password = target.password.clone();
    let exec = tokio::time::timeout(
        Duration::from_secs(timeout_secs + 15),
        tokio::task::spawn_blocking(move || {
            ssh::exec_blocking(&host, port, &username, password.as_deref(), &cmd, timeout_secs)
        }),
    )
    .await;

    let result = match exec {
        Ok(Ok(Ok(out))) => ChatResult {
            output: out.output,
            exit_code: out.exit_code,
            duration: out.duration_ms,
            status: if out.exit_code == 0 { "success" } else { "failed" }.to_string(),
        },
        Ok(Ok(Err(e))) => ChatResult {
            output: format!("SSH 执行失败：{}", e),
            exit_code: -1,
            duration: 0,
            status: "failed".to_string(),
        },
        Ok(Err(e)) => ChatResult {
            output: format!("执行任务异常：{}", e),
            exit_code: -1,
            duration: 0,
            status: "failed".to_string(),
        },
        Err(_) => ChatResult {
            output: format!("执行超时（超过 {} 秒）", timeout_secs),
            exit_code: -1,
            duration: (timeout_secs as i64) * 1000,
            status: "failed".to_string(),
        },
    };

    // 8. emit 最终 agent 消息（pending:false）+ 写审计
    agent_msg.pending = Some(false);
    agent_msg.result = Some(result.clone());
    save_and_emit(&app, &db, &session_id, &agent_msg).await?;
    write_audit(
        &db,
        target.server.username.clone(),
        target.server.name.clone(),
        generated.command.clone(),
        risk,
        result.status.clone(),
        result.duration,
        Some(result.exit_code),
    )
    .await;

    // 9. 结果解读：LLM 可用时生成中文总结，否则用模板
    let summary = if llm_available {
        match llm_client(&settings)
            .summarize(&generated.command, &result.output, result.exit_code)
            .await
        {
            Some(s) => s,
            None => template_summary(&result),
        }
    } else {
        template_summary(&result)
    };
    let summary_msg = ChatMessage {
        id: uuid::Uuid::new_v4().to_string(),
        role: "agent".to_string(),
        content: summary,
        command: None,
        result: None,
        pending: None,
        ts: now_ms(),
    };
    save_and_emit(&app, &db, &session_id, &summary_msg).await?;

    Ok(())
}

fn template_summary(result: &ChatResult) -> String {
    if result.status == "success" {
        format!("命令执行成功，退出码 {}。", result.exit_code)
    } else {
        format!("命令执行失败，退出码 {}。", result.exit_code)
    }
}
