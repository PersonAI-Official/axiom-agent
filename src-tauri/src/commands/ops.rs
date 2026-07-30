//! 服务器运维模式 Tauri 命令 — 阶段 2：服务器资产 CRUD + SSH 连接测试
//! 阶段 3：指标采集刷新 / 指标序列查询 / 告警列表
//! 阶段 7：审计分页 / 远程备份查询与直连恢复 / 场景模式读写 / 网关状态

use serde::Deserialize;
use std::sync::Arc;
use tauri::State;

use crate::config::ops_metric_collector::OpsRefreshResult;
use crate::config::ssh_connection_pool::TestConnectionResult;
use crate::config::AppState;
use crate::error::{AppError, Res};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddOpsServerRequest {
    pub name: String,
    pub host: String,
    pub port: Option<i64>,
    pub username: String,
    /// password / privateKey（落库前归一化为 private_key）
    pub auth_type: String,
    /// 密码或私钥内容，仅存密钥表，不回显
    pub credential: String,
    pub tags: Option<Vec<String>>,
    pub location: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateOpsServerRequest {
    pub id: String,
    pub name: Option<String>,
    pub host: Option<String>,
    pub port: Option<i64>,
    pub username: Option<String>,
    pub auth_type: Option<String>,
    /// 提供时更新密钥表中的凭证
    pub credential: Option<String>,
    pub tags: Option<Vec<String>>,
    pub location: Option<String>,
}

/// 前端 authType 归一化：privateKey → private_key
fn normalize_auth_type(auth_type: &str) -> String {
    match auth_type {
        "privateKey" => "private_key".to_string(),
        other => other.to_string(),
    }
}

fn now_string() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

/// 连接测试结果回写：成功更新 distro + status=online + last_connected_at，失败置 offline
async fn write_back_test_result(
    ops_server_mapper: &Arc<dyn crab_storage::OpsServerMapper>,
    server_id: &str,
    result: &TestConnectionResult,
) {
    if result.ok {
        if let Ok(Some(mut po)) = ops_server_mapper.get_by_id(server_id).await {
            po.distro = result.distro.clone();
            po.status = "online".to_string();
            po.last_connected_at = Some(now_string());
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

#[tauri::command(rename_all = "camelCase")]
pub async fn ops_server_list(
    state: State<'_, AppState>,
    keyword: Option<String>,
) -> Result<Res<Vec<crab_storage::OpsServerPo>>, AppError> {
    let servers = match keyword {
        Some(kw) if !kw.trim().is_empty() => {
            state.ops_server_mapper.select_by_keyword(kw.trim()).await?
        }
        _ => state.ops_server_mapper.select_all().await?,
    };
    Ok(Res::ok(servers))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn ops_server_add(
    state: State<'_, AppState>,
    req: AddOpsServerRequest,
) -> Result<Res<crab_storage::OpsServerPo>, AppError> {
    let server_id = uuid::Uuid::new_v4().to_string();
    let secret_key_id = uuid::Uuid::new_v4().to_string();
    let now = now_string();

    // 凭证写入密钥表，ops_server 只留 secret_key_id 引用
    let secret = crab_storage::SecretKeyPo {
        id: secret_key_id.clone(),
        agent_id: "ops".to_string(),
        name: format!("ops-server-{server_id}"),
        content: req.credential,
        description: Some(format!("服务器 {} 的 SSH 凭证", req.name)),
        create_time: Some(now.clone()),
        update_time: Some(now.clone()),
    };
    state.secret_key_mapper.insert(&secret).await?;

    let po = crab_storage::OpsServerPo {
        id: server_id.clone(),
        name: req.name,
        host: req.host,
        port: req.port.unwrap_or(22),
        username: req.username,
        auth_type: normalize_auth_type(&req.auth_type),
        secret_key_id: Some(secret_key_id),
        distro: String::new(),
        tags: req.tags.unwrap_or_default().join(","),
        location: req.location.unwrap_or_default(),
        status: "offline".to_string(),
        last_connected_at: None,
        create_time: Some(now.clone()),
        update_time: Some(now),
    };
    state.ops_server_mapper.insert(&po).await?;

    // 后台自动连接测试并回写 distro/status
    let pool = state.ssh_connection_pool.clone();
    let mapper = state.ops_server_mapper.clone();
    let sid = server_id.clone();
    tokio::spawn(async move {
        match pool.test_connection(&sid).await {
            Ok(result) => write_back_test_result(&mapper, &sid, &result).await,
            Err(e) => tracing::warn!(server_id = sid, error = %e, "[ops] 自动连接测试失败"),
        }
    });

    Ok(Res::ok(po))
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
        po.auth_type = normalize_auth_type(&auth_type);
    }
    if let Some(tags) = req.tags {
        po.tags = tags.join(",");
    }
    if let Some(location) = req.location {
        po.location = location;
    }

    // 凭证变更：更新密钥表
    if let Some(credential) = req.credential {
        if !credential.is_empty() {
            let now = now_string();
            let secret_key_id = match po.secret_key_id.clone() {
                Some(id) => id,
                None => {
                    let id = uuid::Uuid::new_v4().to_string();
                    po.secret_key_id = Some(id.clone());
                    id
                }
            };
            let secret = crab_storage::SecretKeyPo {
                id: secret_key_id,
                agent_id: "ops".to_string(),
                name: format!("ops-server-{}", po.id),
                content: credential,
                description: Some(format!("服务器 {} 的 SSH 凭证", po.name)),
                create_time: Some(now.clone()),
                update_time: Some(now),
            };
            // 已存在则更新，不存在则插入
            if state
                .secret_key_mapper
                .get_content_by_id(&secret.id)
                .await?
                .is_some()
            {
                state.secret_key_mapper.update(&secret).await?;
            } else {
                state.secret_key_mapper.insert(&secret).await?;
            }
        }
    }

    state.ops_server_mapper.update(&po).await?;
    // 连接信息可能已变更，断开缓存会话强制重连
    state.ssh_connection_pool.disconnect(&req.id).await;
    Ok(Res::ok(po))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn ops_server_delete(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<bool>, AppError> {
    let po = state
        .ops_server_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::NotFound("服务器不存在".into()))?;

    state.ssh_connection_pool.disconnect(&id).await;
    state.ops_server_mapper.delete(&id).await?;
    // 关联密钥、指标、告警一并清理（审计日志保留）
    if let Some(secret_key_id) = po.secret_key_id {
        state.secret_key_mapper.delete(&secret_key_id).await?;
    }
    state.ops_server_metric_mapper.delete_by_server(&id).await?;
    state.ops_alert_mapper.delete_by_server(&id).await?;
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
    write_back_test_result(&state.ops_server_mapper, &id, &result).await;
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

/// 告警列表：未恢复优先（按时间倒序），includeResolved 时追加最近 50 条已恢复
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_alert_list(
    state: State<'_, AppState>,
    server_id: Option<String>,
    include_resolved: Option<bool>,
) -> Result<Res<Vec<crab_storage::OpsAlertPo>>, AppError> {
    let mut alerts = state
        .ops_alert_mapper
        .select_unresolved(server_id.as_deref())
        .await?;
    if include_resolved.unwrap_or(false) {
        let mut resolved = state
            .ops_alert_mapper
            .select_resolved(server_id.as_deref(), 50)
            .await?;
        alerts.append(&mut resolved);
    }
    Ok(Res::ok(alerts))
}

// ==================== 阶段 4b2：运维助手 + 对话运维 ====================

use serde::Serialize;

use crate::commands::chat::{stream_chat, ChatRequest};

/// 内置「运维助手」智能体的 role_name
pub const OPS_ASSISTANT_ROLE: &str = "ops-assistant";

/// 运维助手智能体信息
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct OpsAgentInfoVo {
    pub id: String,
    pub name: String,
}

/// 运维会话 VO（ops_chat_session join quest_info）
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct OpsChatSessionVo {
    pub id: String,
    pub title: String,
    pub server_ids: Vec<String>,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

fn session_to_vo(po: &crab_storage::OpsChatSessionPo, quest: Option<&crab_storage::QuestInfoPo>) -> OpsChatSessionVo {
    OpsChatSessionVo {
        id: po.id.clone(),
        title: if po.title.is_empty() {
            quest.map(|q| q.name.clone()).unwrap_or_default()
        } else {
            po.title.clone()
        },
        server_ids: po
            .server_ids
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        create_time: po
            .create_time
            .clone()
            .or_else(|| quest.and_then(|q| q.create_time.clone())),
        update_time: po.update_time.clone(),
    }
}

/// 确保内置「运维助手」智能体存在（幂等）：无则创建 ai_agent 记录 + 默认工作空间
/// + 默认配置（参照 service/agent.rs create_agent），场景提示词读 resources/ai/ops/soul.txt
pub(crate) async fn ensure_ops_assistant(state: &AppState) -> Result<OpsAgentInfoVo, AppError> {
    if let Some(po) = state
        .ai_agent_mapper
        .select_all()
        .await?
        .into_iter()
        .find(|a| a.role_name == OPS_ASSISTANT_ROLE)
    {
        return Ok(OpsAgentInfoVo { id: po.id, name: po.name });
    }

    let agent_id = uuid::Uuid::new_v4().to_string().replace("-", "");
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let po = crab_storage::AiAgentPo {
        id: agent_id.clone(),
        name: "运维助手".to_string(),
        role_name: OPS_ASSISTANT_ROLE.to_string(),
        description: Some("服务器运维模式内置智能体".to_string()),
        create_time: Some(now.clone()),
        update_time: Some(now.clone()),
    };
    state.ai_agent_mapper.insert(&po).await?;

    let workspace_dir = state.data_dir.join("workspaces").join(&agent_id);
    std::fs::create_dir_all(&workspace_dir)?;
    if cfg!(debug_assertions) {
        std::fs::create_dir_all(state.data_dir.join("chatLog"))?;
    }
    let workspace_path = workspace_dir.to_string_lossy().to_string();
    let ws_po = crab_storage::WorkspaceInfoPo {
        id: uuid::Uuid::new_v4().to_string().replace("-", ""),
        agent_id: agent_id.clone(),
        name: "默认工作空间".to_string(),
        absolute_path: Some(workspace_path.clone()),
        create_time: Some(now.clone()),
    };
    state.workspace_info_mapper.insert(&ws_po).await?;

    crate::service::agent::ensure_agent_default_configs(state, &agent_id, &workspace_path, &now).await?;

    let soul_path = state.resource_dir.join("ai").join("ops").join("soul.txt");
    if let Ok(default_soul) = std::fs::read_to_string(&soul_path) {
        if !default_soul.trim().is_empty() {
            crate::commands::agent_config::upsert_agent_config(state, &agent_id, "soulContent", &default_soul).await?;
        }
    }

    Ok(OpsAgentInfoVo { id: agent_id, name: po.name })
}

/// 运维助手默认工作空间 ID
async fn ops_assistant_workspace_id(state: &AppState, agent_id: &str) -> Result<String, AppError> {
    state
        .workspace_info_mapper
        .select_by_agent_id(agent_id)
        .await?
        .into_iter()
        .next()
        .map(|w| w.id)
        .ok_or_else(|| AppError::Business("运维助手默认工作空间不存在".into()))
}

/// 首次进入运维模式时初始化/获取内置运维助手
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_agent_ensure(state: State<'_, AppState>) -> Result<Res<OpsAgentInfoVo>, AppError> {
    Ok(Res::ok(ensure_ops_assistant(&state).await?))
}

/// 运维会话列表（ops_chat_session join quest_info 名称/时间）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_chat_session_list(
    state: State<'_, AppState>,
) -> Result<Res<Vec<OpsChatSessionVo>>, AppError> {
    let sessions = state.ops_chat_session_mapper.select_all().await?;
    let mut vos = Vec::with_capacity(sessions.len());
    for po in &sessions {
        let quest = state.quest_info_mapper.get_by_id(&po.id).await.ok().flatten();
        vos.push(session_to_vo(po, quest.as_ref()));
    }
    Ok(Res::ok(vos))
}

/// 创建运维会话：quest_info（运维助手默认工作空间）+ ops_chat_session 绑定（同 id）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_chat_session_create(
    state: State<'_, AppState>,
    title: Option<String>,
    server_ids: Option<Vec<String>>,
) -> Result<Res<OpsChatSessionVo>, AppError> {
    let title = title
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| "新会话".to_string());
    let server_ids = server_ids.unwrap_or_default();

    let agent = ensure_ops_assistant(&state).await?;
    let workspace_id = ops_assistant_workspace_id(&state, &agent.id).await?;
    let quest = crate::service::workspace::create_quest(&state, workspace_id, title.clone()).await?;

    let now = now_string();
    let po = crab_storage::OpsChatSessionPo {
        id: quest.id.clone(),
        title,
        server_ids: server_ids.join(","),
        create_time: Some(now.clone()),
        update_time: Some(now),
    };
    state.ops_chat_session_mapper.insert(&po).await?;
    Ok(Res::ok(session_to_vo(&po, Some(&quest))))
}

/// 删除运维会话绑定（quest 与 event_record 保留）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_chat_session_delete(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<bool>, AppError> {
    state.ops_chat_session_mapper.delete(&id).await?;
    Ok(Res::ok(true))
}

/// 重新绑定运维会话的目标服务器
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_chat_session_bind_servers(
    state: State<'_, AppState>,
    id: String,
    server_ids: Vec<String>,
) -> Result<Res<OpsChatSessionVo>, AppError> {
    let mut po = state
        .ops_chat_session_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::NotFound("运维会话不存在".into()))?;
    po.server_ids = server_ids.join(",");
    po.update_time = Some(now_string());
    state.ops_chat_session_mapper.update(&po).await?;
    let quest = state.quest_info_mapper.get_by_id(&po.id).await.ok().flatten();
    Ok(Res::ok(session_to_vo(&po, quest.as_ref())))
}

/// 以运维助手驱动一次对话（复用 stream_chat 管线）：
/// 校验会话存在 → 设置 ops 驱动上下文（审计 session_id / operator 从此取）→ handle_stream_chat
/// → 守护任务等待该 quest 运行结束后清理上下文
async fn drive_ops_chat(
    app: tauri::AppHandle,
    state: &AppState,
    session_id: &str,
    operator: &str,
    content: &str,
) -> Result<(), AppError> {
    state
        .ops_chat_session_mapper
        .get_by_id(session_id)
        .await?
        .ok_or_else(|| AppError::NotFound("运维会话不存在".into()))?;
    let quest = state
        .quest_info_mapper
        .get_by_id(session_id)
        .await?
        .ok_or_else(|| AppError::NotFound("运维会话对应的 quest 不存在".into()))?;
    let agent = ensure_ops_assistant(state).await?;

    state
        .ops_handlers
        .set_context(Some(session_id.to_string()), operator);

    let req = ChatRequest {
        agent_id: agent.id.clone(),
        content: content.to_string(),
        files: None,
        workspace_id: quest.workspace_id.clone(),
        quest_id: session_id.to_string(),
        workspace_path: None,
    };
    stream_chat::handle_stream_chat(app, state, req, "main".to_string()).await?;

    // handle_stream_chat 返回时 stop_flag 已占位；守护任务轮询其移除（运行结束）后清理上下文
    {
        let ops_handlers = state.ops_handlers.clone();
        let registry = state.chat_agent_registry.clone();
        let flags = state.chat_stop_flags.clone();
        let sid = session_id.to_string();
        tokio::spawn(async move {
            for _ in 0..7200 {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                let running = flags.lock().await.contains_key(&sid)
                    || registry.is_running(&sid).await;
                if !running {
                    break;
                }
            }
            ops_handlers.clear_context_if(&sid);
        });
    }
    Ok(())
}

/// 发送运维对话消息（AGUI 事件流回推）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_chat_send(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    content: String,
) -> Result<Res<()>, AppError> {
    let content = content.trim().to_string();
    if content.is_empty() {
        return Err(AppError::Validation("content不能为空".into()));
    }
    drive_ops_chat(app, &state, &session_id, "agent", &content).await?;
    Ok(Res::ok(()))
}

/// 确认执行待确认命令
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_chat_confirm(
    state: State<'_, AppState>,
    message_id: String,
) -> Result<Res<bool>, AppError> {
    if state.ops_confirm_manager.resolve(&message_id, true) {
        Ok(Res::ok(true))
    } else {
        Err(AppError::Business("确认已超时或已处理".into()))
    }
}

/// 取消待确认命令
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_chat_cancel(
    state: State<'_, AppState>,
    message_id: String,
) -> Result<Res<bool>, AppError> {
    if state.ops_confirm_manager.resolve(&message_id, false) {
        Ok(Res::ok(true))
    } else {
        Err(AppError::Business("确认已超时或已处理".into()))
    }
}

/// 查询后台执行输出/退出码（ops_command_finished 事件 output 缺失时前端补拉）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_get_exec_output(
    state: State<'_, AppState>,
    executor_id: String,
) -> Result<Res<crab_chatagent::handler::OpsExecOutputVo>, AppError> {
    let vo = state
        .ops_handlers
        .exec_handler()
        .get_exec_output(&executor_id)
        .map_err(AppError::Business)?;
    Ok(Res::ok(vo))
}

/// 驱动运维智能体完成一次任务（阶段 5 告警联动排查、阶段 6 定时巡检复用）
///
/// - `quest_id`：会话 ID；若 `ops_chat_session` 无此记录则同时创建 quest_info + 绑定（标题取 `title`）
/// - `operator`：审计操作人，自动排查传 'agent-auto'，定时巡检传 'agent-cron'
pub(crate) async fn run_ops_agent_quest(
    app: tauri::AppHandle,
    state: &AppState,
    quest_id: String,
    title: String,
    content: String,
    operator: &str,
) -> Result<(), String> {
    let exists = state
        .ops_chat_session_mapper
        .get_by_id(&quest_id)
        .await
        .map_err(|e| e.to_string())?
        .is_some();
    if !exists {
        let agent = ensure_ops_assistant(state).await.map_err(|e| e.to_string())?;
        let workspace_id = ops_assistant_workspace_id(state, &agent.id)
            .await
            .map_err(|e| e.to_string())?;
        let now = now_string();
        state
            .quest_info_mapper
            .insert(&crab_storage::QuestInfoPo {
                id: quest_id.clone(),
                workspace_id,
                name: title.clone(),
                create_time: Some(now.clone()),
            })
            .await
            .map_err(|e| e.to_string())?;
        state
            .ops_chat_session_mapper
            .insert(&crab_storage::OpsChatSessionPo {
                id: quest_id.clone(),
                title,
                server_ids: String::new(),
                create_time: Some(now.clone()),
                update_time: Some(now),
            })
            .await
            .map_err(|e| e.to_string())?;
    }
    drive_ops_chat(app, state, &quest_id, operator, &content)
        .await
        .map_err(|e| e.to_string())
}

// ==================== 阶段 7：审计 / 备份 / 场景模式 / 网关状态 ====================

/// 审计日志分页查询（直接透传 mapper；前端 kw/risk/status 变更时防抖调用）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_audit_list(
    state: State<'_, AppState>,
    filter: crab_storage::OpsAuditQueryFilter,
) -> Result<Res<crab_storage::OpsAuditLogPage>, AppError> {
    let page = state.ops_audit_log_mapper.select_page(&filter).await?;
    Ok(Res::ok(page))
}

/// 远程备份列表（serverId / filePath 过滤）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_backup_list(
    state: State<'_, AppState>,
    server_id: Option<String>,
    file_path: Option<String>,
) -> Result<Res<Vec<crab_chatagent::handler::OpsRemoteBackupEntryVo>>, AppError> {
    let entries = state
        .ops_handlers
        .backup_handler()
        .list_remote_backups(server_id.as_deref(), file_path.as_deref())
        .map_err(AppError::Business)?;
    Ok(Res::ok(entries))
}

/// 远程备份版本内容（version: old / new）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_backup_content(
    state: State<'_, AppState>,
    file_uuid: String,
    version: String,
) -> Result<Res<String>, AppError> {
    let content = state
        .ops_handlers
        .backup_handler()
        .get_remote_backup_content(&file_uuid, &version)
        .map_err(AppError::Business)?;
    Ok(Res::ok(content))
}

/// 页面直连恢复：跳过对话确认流（页面按钮发起无人确认会 5 分钟超时失败），
/// 仍保留恢复前再备份与审计（confirmed_by='user'）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_backup_restore(
    state: State<'_, AppState>,
    file_uuid: String,
    version: String,
    intent: Option<String>,
) -> Result<Res<bool>, AppError> {
    state
        .ops_handlers
        .restore_remote_backup_direct(&file_uuid, &version, intent.as_deref().unwrap_or(""))
        .map_err(AppError::Business)?;
    Ok(Res::ok(true))
}

// ─── 场景模式（system_config.scene_mode，默认 free） ──────────

const SCENE_MODE_KEY: &str = "scene_mode";
const SCENE_MODE_DEFAULT: &str = "free";

#[tauri::command(rename_all = "camelCase")]
pub async fn get_scene_mode(state: State<'_, AppState>) -> Result<Res<String>, AppError> {
    let mode = state
        .get_config_value(SCENE_MODE_KEY)
        .await
        .filter(|m| m == "free" || m == "ops")
        .unwrap_or_else(|| SCENE_MODE_DEFAULT.to_string());
    Ok(Res::ok(mode))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn set_scene_mode(state: State<'_, AppState>, mode: String) -> Result<Res<bool>, AppError> {
    if mode != "free" && mode != "ops" {
        return Err(AppError::Validation("mode 只能为 free / ops".into()));
    }
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    if let Some(mut po) = state.system_config_mapper.select_by_key(SCENE_MODE_KEY).await? {
        po.config_value = Some(mode.clone());
        po.update_time = Some(now);
        state.system_config_mapper.update(&po).await?;
    } else {
        let po = crab_storage::SystemConfigPo {
            id: uuid::Uuid::new_v4().to_string(),
            config_key: SCENE_MODE_KEY.to_string(),
            config_value: Some(mode.clone()),
            config_desc: Some("场景模式：free 自由模式 / ops 服务器运维模式".to_string()),
            create_time: Some(now.clone()),
            update_time: Some(now),
        };
        state.system_config_mapper.insert(&po).await?;
    }
    state
        .system_config_cache
        .lock()
        .await
        .insert(SCENE_MODE_KEY.to_string(), mode);
    Ok(Res::ok(true))
}

// ─── 网关状态卡 ─────────────────────────────────────────────

/// 网关状态：在线数（online + warning，warning 仍可连接）/ 总数 / 最近采样时间
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsGatewayStatusVo {
    pub online_servers: i64,
    pub total_servers: i64,
    pub last_sample_time: Option<String>,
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
