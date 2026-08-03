//! 服务器运维模式 Tauri 命令 — 阶段 2：服务器资产 CRUD + SSH 连接测试
//! 阶段 3：指标采集刷新 / 指标序列查询 / 告警列表
//! 阶段 7：审计分页 / 远程备份查询与直连恢复 / 场景模式读写 / 网关状态

use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tauri::{Emitter, State};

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
    /// 密码或私钥内容，直存 ops_server.credential，对外返回前脱敏置空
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
    /// 非空时更新 ops_server.credential；空字符串表示不变更凭证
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

/// 当前时间（UTC "YYYY-MM-DD HH:MM:SS"，与 ops_* 表 CURRENT_TIMESTAMP 默认值一致）
fn now_string() -> String {
    chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string()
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
    let mut servers = match keyword {
        Some(kw) if !kw.trim().is_empty() => {
            state.ops_server_mapper.select_by_keyword(kw.trim()).await?
        }
        _ => state.ops_server_mapper.select_all().await?,
    };
    // 凭证直存 ops_server.credential，返回前统一脱敏置空
    for po in servers.iter_mut() {
        po.credential = None;
    }
    Ok(Res::ok(servers))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn ops_server_add(
    state: State<'_, AppState>,
    req: AddOpsServerRequest,
) -> Result<Res<crab_storage::OpsServerPo>, AppError> {
    let server_id = uuid::Uuid::new_v4().to_string();
    let now = now_string();

    // 凭证直存 ops_server.credential（单机桌面应用，与原密钥表明文等价）
    let mut po = crab_storage::OpsServerPo {
        id: server_id.clone(),
        name: req.name,
        host: req.host,
        port: req.port.unwrap_or(22),
        username: req.username,
        auth_type: normalize_auth_type(&req.auth_type),
        credential: Some(req.credential),
        distro: String::new(),
        tags: req.tags.unwrap_or_default().join(","),
        location: req.location.unwrap_or_default(),
        status: "offline".to_string(),
        last_connected_at: None,
        create_time: Some(now.clone()),
        update_time: Some(now),
        notify_channel_ids: String::new(),
        group_id: String::new(),
        env: "unknown".to_string(),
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

    // 返回前脱敏：凭证不下发前端
    po.credential = None;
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

    // 凭证变更：非空时直写 ops_server.credential；空字符串表示不变更
    if let Some(credential) = req.credential {
        if !credential.is_empty() {
            po.credential = Some(credential);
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
    // 凭证随 ops_server 行一并删除；关联指标、告警清理（审计日志保留）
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

use crab_chatmodel::{ChatAiModelBuilder, ChatContextManager};
use crate::commands::chat::{stream_chat, AgentUploadFile, ChatRequest};

/// 默认会话标题（创建时占位，首条消息后自动替换）
const DEFAULT_SESSION_TITLE: &str = "新会话";

/// 标题生成 prompt：根据用户首条问题生成简短会话标题
const TITLE_GEN_PROMPT: &str = "请根据用户的问题生成一个简短的会话标题（不超过10个字，只输出标题文字，不要加引号或标点符号）：\n\n用户问题：{content}";

/// 根据用户首条消息生成会话标题
///
/// - 消息不超过 5 个字：直接用作标题
/// - 消息超过 5 个字：调用 low 档大模型生成简短标题
async fn generate_quest_title(
    content: &str,
    config_mapper: &Arc<dyn crab_storage::SystemConfigMapper>,
) -> Option<String> {
    let char_count = content.chars().count();
    if char_count <= 5 {
        return Some(content.to_string());
    }

    let model_vendor = stream_chat::get_config_value(config_mapper, "modelVendor").await.unwrap_or_default();
    let model_name = stream_chat::get_config_value(config_mapper, "modelName").await.unwrap_or_default();
    let model_url = stream_chat::get_config_value(config_mapper, "modelUrl").await.unwrap_or_default();
    let system_api_key = stream_chat::get_config_value(config_mapper, "apiKey").await.unwrap_or_default();

    if model_name.is_empty() {
        tracing::warn!("[ops] AI 模型未配置，会话标题生成跳过");
        return None;
    }

    let config = stream_chat::build_chat_ai_model_config(
        &model_vendor, &model_name, &model_url, &system_api_key, config_mapper,
    ).await;

    let mut ctx = ChatContextManager::new();
    let prompt = TITLE_GEN_PROMPT.replace("{content}", content);
    ctx.add_user_message(&prompt);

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

    let instance = builder.build().ok()?;
    let answer = instance.send_to_ai("quest-title-gen").await.ok()?;
    let title = answer.text_content().trim().to_string();

    if title.is_empty() { None } else { Some(title) }
}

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
    pub archived: bool,
    pub is_favorite: bool,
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
        archived: po.archived,
        is_favorite: po.is_favorite,
        create_time: po
            .create_time
            .clone()
            .or_else(|| quest.and_then(|q| q.create_time.clone())),
        update_time: po.update_time.clone(),
    }
}

/// 确保内置「运维助手」的运行时初始化完成（幂等）：
/// 智能体身份由常量 [`OPS_AGENT_ID`] / [`OPS_AGENT_NAME`] 表达（ai_agent 表已移除）。
/// 初始化内容：创建工作空间目录；system_config 的 `workspacePath` 为空时写入该路径；
/// `soulContent` 为空时读 resources/ai/ops/soul.txt 写入 system_config。
pub(crate) async fn ensure_ops_assistant(state: &AppState) -> Result<OpsAgentInfoVo, AppError> {
    use crate::constants::{OPS_AGENT_ID, OPS_AGENT_NAME};

    let workspace_dir = state.data_dir.join("workspaces").join(OPS_AGENT_ID);
    std::fs::create_dir_all(&workspace_dir)?;
    if cfg!(debug_assertions) {
        std::fs::create_dir_all(state.data_dir.join("chatLog"))?;
    }

    crate::service::agent::ensure_agent_default_configs(state).await?;

    let soul_empty = state
        .get_config_value("soulContent")
        .await
        .map(|v| v.trim().is_empty())
        .unwrap_or(true);
    if soul_empty {
        let soul_path = state.resource_dir.join("ai").join("ops").join("soul.txt");
        if let Ok(default_soul) = std::fs::read_to_string(&soul_path) {
            if !default_soul.trim().is_empty() {
                crate::commands::agent_config::upsert_system_config(state, "soulContent", &default_soul).await?;
            }
        }
    }

    Ok(OpsAgentInfoVo {
        id: OPS_AGENT_ID.to_string(),
        name: OPS_AGENT_NAME.to_string(),
    })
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
        .unwrap_or_else(|| DEFAULT_SESSION_TITLE.to_string());
    let server_ids = server_ids.unwrap_or_default();

    // 幂等初始化（工作空间目录 / workspacePath / soulContent）
    ensure_ops_assistant(&state).await?;
    let quest = crate::service::workspace::create_quest(
        &state,
        crate::constants::OPS_WORKSPACE_ID.to_string(),
        title.clone(),
    )
    .await?;

    let now = now_string();
    let po = crab_storage::OpsChatSessionPo {
        id: quest.id.clone(),
        title,
        server_ids: server_ids.join(","),
        archived: false,
        is_favorite: false,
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

/// 归档/恢复运维会话（归档后列表默认隐藏，数据保留）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_chat_session_archive(
    state: State<'_, AppState>,
    id: String,
    archived: bool,
) -> Result<Res<OpsChatSessionVo>, AppError> {
    let mut po = state
        .ops_chat_session_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::NotFound("运维会话不存在".into()))?;
    state
        .ops_chat_session_mapper
        .set_archived(&id, archived)
        .await?;
    po.archived = archived;
    let quest = state.quest_info_mapper.get_by_id(&po.id).await.ok().flatten();
    Ok(Res::ok(session_to_vo(&po, quest.as_ref())))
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

/// 按关键词搜索运维会话（标题模糊匹配，收藏会话优先置顶）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_chat_session_search(
    state: State<'_, AppState>,
    keyword: String,
) -> Result<Res<Vec<OpsChatSessionVo>>, AppError> {
    let sessions = state.ops_chat_session_mapper.search(&keyword).await?;
    let mut vos = Vec::with_capacity(sessions.len());
    for po in &sessions {
        let quest = state.quest_info_mapper.get_by_id(&po.id).await.ok().flatten();
        vos.push(session_to_vo(po, quest.as_ref()));
    }
    Ok(Res::ok(vos))
}

/// 收藏/取消收藏运维会话（收藏会话在列表中置顶）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_session_set_favorite(
    state: State<'_, AppState>,
    id: String,
    is_favorite: bool,
) -> Result<Res<bool>, AppError> {
    state
        .ops_chat_session_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::NotFound("运维会话不存在".into()))?;
    state
        .ops_chat_session_mapper
        .set_favorite(&id, is_favorite)
        .await?;
    Ok(Res::ok(true))
}

/// 导出运维会话为 Markdown（会话元数据 + 绑定服务器清单）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_chat_session_export(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<String>, AppError> {
    let po = state
        .ops_chat_session_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::NotFound("运维会话不存在".into()))?;
    let quest = state.quest_info_mapper.get_by_id(&po.id).await.ok().flatten();

    let title = if po.title.is_empty() {
        quest.as_ref().map(|q| q.name.clone()).unwrap_or_default()
    } else {
        po.title.clone()
    };

    // 查询绑定服务器名称
    let server_names: Vec<String> = po
        .server_ids
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(|sid| sid.clone())
        .collect();
    let mut server_lines = Vec::new();
    for sid in &server_names {
        let name = state
            .ops_server_mapper
            .get_by_id(sid)
            .await
            .ok()
            .flatten()
            .map(|s| s.name)
            .unwrap_or_else(|| sid.clone());
        server_lines.push(format!("- {} ({})", name, sid));
    }

    let create_time = po
        .create_time
        .clone()
        .or_else(|| quest.and_then(|q| q.create_time.clone()))
        .unwrap_or_default();
    let archived = if po.archived { "已归档" } else { "正常" };
    let favorite = if po.is_favorite { "⭐ 是" } else { "否" };

    let mut md = String::new();
    md.push_str(&format!("# {}\n\n", title));
    md.push_str("| 属性 | 值 |\n");
    md.push_str("| --- | --- |\n");
    md.push_str(&format!("| 会话 ID | {} |\n", po.id));
    md.push_str(&format!("| 创建时间 | {} |\n", create_time));
    md.push_str(&format!("| 更新时间 | {} |\n", po.update_time.clone().unwrap_or_default()));
    md.push_str(&format!("| 归档状态 | {} |\n", archived));
    md.push_str(&format!("| 收藏 | {} |\n\n", favorite));

    md.push_str("## 绑定服务器\n\n");
    if server_lines.is_empty() {
        md.push_str("_未绑定服务器_\n\n");
    } else {
        for line in &server_lines {
            md.push_str(line);
            md.push('\n');
        }
        md.push('\n');
    }

    md.push_str("---\n\n");
    md.push_str("> 消息记录请于应用内查看\n");

    Ok(Res::ok(md))
}

/// 加载运维会话历史事件（从 event_record 重放 AGUI 事件 + ops_command_* 命令审查卡事件）
///
/// 仅返回主智能体事件（排除子智能体事件），按 sequence_no 正序。
/// 子智能体执行记录经 `ops_sub_agent_history` 分页加载，避免一次性加载过多事件
/// 拖慢主智能体历史回放；前端据此重放 TEXT_MESSAGE_* / TOOL_CALL_* / REASONING_* /
/// ops_command_* 重建消息流。
///
/// - 用户输入：从 `RUN_STARTED.input.question` 提取（USER_MESSAGE 不作为独立
///   AGUI 事件持久化，引擎仅把用户问题放入 RUN_STARTED.input）
/// - CHUNK 类事件（TEXT_MESSAGE_CHUNK / REASONING_MESSAGE_CHUNK / TOOL_CALL_CHUNK）
///   落库时已被过滤，完整内容由 CONTENT / END 承载
/// - `ops_command_*` 确认卡事件在 `OpsSharedDeps::emit` 中持久化到 event_record，
///   历史回放可重放命令审查卡片（pending / confirmed / cancelled / blocked / finished）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_chat_history(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<Res<Vec<serde_json::Value>>, AppError> {
    state
        .ops_chat_session_mapper
        .get_by_id(&session_id)
        .await?
        .ok_or_else(|| AppError::NotFound("运维会话不存在".into()))?;
    // select_main_by_quest_id 按 create_time DESC + sequence_no DESC 返回，反转为正序重放
    let mut events = state
        .event_record_mapper
        .select_main_by_quest_id(&session_id, 5000)
        .await?;
    events.reverse();
    let mut payloads = Vec::with_capacity(events.len());
    for record in events {
        let Some(json) = record.payload.as_ref() else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else {
            continue;
        };
        payloads.push(value);
    }
    Ok(Res::ok(payloads))
}

/// 子智能体历史事件分页结果（游标分页，events 按 sequence_no 正序）
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsSubAgentHistoryVo {
    /// 本页子智能体事件 payload（前端按 invocationId 聚合执行卡片）
    pub events: Vec<serde_json::Value>,
    /// 下一页游标（本页最小 sequence_no；无更早事件时为 None）
    pub next_seq: Option<i64>,
    /// 是否还有更早的子智能体事件
    pub has_more: bool,
}

/// 分页加载子智能体执行记录（游标分页，before_seq 之前更旧的事件）
///
/// 子智能体事件随主会话同 quest_id 落库（payload 携带 subAgent 字段），
/// 与主智能体历史（ops_chat_history）分离加载，避免一次性加载过多事件。
/// 每页默认 200 条，多取一条判断 has_more；前端以 next_seq 作为下一页游标。
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_sub_agent_history(
    state: State<'_, AppState>,
    session_id: String,
    before_seq: Option<i64>,
    limit: Option<i64>,
) -> Result<Res<OpsSubAgentHistoryVo>, AppError> {
    state
        .ops_chat_session_mapper
        .get_by_id(&session_id)
        .await?
        .ok_or_else(|| AppError::NotFound("运维会话不存在".into()))?;
    let page_size = limit.unwrap_or(200).clamp(1, 1000);
    // 多取一条判断是否有更早的事件
    let mut events = state
        .event_record_mapper
        .select_sub_agent_by_quest_id_before(
            &session_id,
            before_seq.unwrap_or(i64::MAX),
            page_size + 1,
        )
        .await?;
    let has_more = events.len() as i64 > page_size;
    if has_more {
        events.pop();
    }
    // 反转为 sequence_no 正序（前端按事件流顺序聚合执行卡片）
    events.reverse();
    let next_seq = events.first().map(|e| e.sequence_no);
    let mut payloads = Vec::with_capacity(events.len());
    for record in events {
        let Some(json) = record.payload.as_ref() else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else {
            continue;
        };
        payloads.push(value);
    }
    Ok(Res::ok(OpsSubAgentHistoryVo {
        events: payloads,
        next_seq,
        has_more,
    }))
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
    files: Option<Vec<AgentUploadFile>>,
) -> Result<(), AppError> {
    let session = state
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

    // 首条消息自动生成会话标题（仅交互式会话，标题仍为默认"新会话"时触发）
    if operator == "agent" && session.title == DEFAULT_SESSION_TITLE {
        let app_clone = app.clone();
        let session_mapper = state.ops_chat_session_mapper.clone();
        let quest_mapper = state.quest_info_mapper.clone();
        let config_mapper = state.system_config_mapper.clone();
        let sid = session_id.to_string();
        let content_owned = content.to_string();
        tokio::spawn(async move {
            match generate_quest_title(&content_owned, &config_mapper).await {
                Some(title) => {
                    if let Err(e) = quest_mapper.update_name(&sid, &title).await {
                        tracing::warn!(error = %e, "[ops] 更新 quest_info 名称失败");
                        return;
                    }
                    if let Ok(Some(mut po)) = session_mapper.get_by_id(&sid).await {
                        po.title = title.clone();
                        if let Err(e) = session_mapper.update(&po).await {
                            tracing::warn!(error = %e, "[ops] 更新 ops_chat_session 标题失败");
                            return;
                        }
                    }
                    let _ = app_clone.emit(
                        "ops_session_title_updated",
                        serde_json::json!({ "sessionId": &sid, "title": &title }),
                    );
                    tracing::info!(session_id = %sid, title = %title, "[ops] 会话标题已自动生成");
                }
                None => {
                    tracing::debug!("[ops] 会话标题生成跳过（模型未配置或生成失败）");
                }
            }
        });
    }

    // 脚本/文件工具仅允许操作当前 quest 绑定的服务器：
    // 交互式会话（operator='agent'）注入白名单（空集表示未绑定，全部拒绝）；
    // 自动排查 / 定时巡检（operator='agent-auto'/'agent-cron'）豁免（其 quest 可能无绑定服务器）。
    let allowed = if operator == "agent" {
        Some(
            session
                .server_ids
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect::<std::collections::HashSet<String>>(),
        )
    } else {
        None
    };
    state
        .ops_handlers
        .set_context(Some(session_id.to_string()), operator, allowed);

    let req = ChatRequest {
        agent_id: agent.id.clone(),
        content: content.to_string(),
        files,
        workspace_id: quest.workspace_id.clone(),
        quest_id: session_id.to_string(),
        workspace_path: None,
    };
    stream_chat::handle_stream_chat(app, state, req).await?;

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
    files: Option<Vec<AgentUploadFile>>,
) -> Result<Res<()>, AppError> {
    let content = content.trim().to_string();
    if content.is_empty() && files.as_ref().map(|f| f.is_empty()).unwrap_or(true) {
        return Err(AppError::Validation("content不能为空".into()));
    }
    drive_ops_chat(app, &state, &session_id, "agent", &content, files).await?;
    Ok(Res::ok(()))
}

/// 确认执行待确认命令
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_chat_confirm(
    state: State<'_, AppState>,
    message_id: String,
) -> Result<Res<bool>, AppError> {
    if state.ops_confirm_manager.resolve(&message_id, true, None) {
        Ok(Res::ok(true))
    } else {
        Err(AppError::Business("确认已超时或已处理".into()))
    }
}

/// 取消待确认命令（可选携带取消原因，透传给 AI）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_chat_cancel(
    state: State<'_, AppState>,
    message_id: String,
    reason: Option<String>,
) -> Result<Res<bool>, AppError> {
    if state
        .ops_confirm_manager
        .resolve(&message_id, false, reason)
    {
        Ok(Res::ok(true))
    } else {
        Err(AppError::Business("确认已超时或已处理".into()))
    }
}

/// 停止当前运维对话运行（中断 ReAct 循环 + 解除 pending 确认 + 兜底 emit RUN_FINISHED）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_chat_stop(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
) -> Result<Res<bool>, AppError> {
    let mut stopped = false;

    // 1. 设置停止标志
    {
        let flags = state.chat_stop_flags.lock().await;
        if let Some(flag) = flags.get(&session_id) {
            flag.store(true, Ordering::Relaxed);
            stopped = true;
        }
    }

    // 2. 取消该会话的 pending 确认（解除 await_confirmation 的 oneshot 等待，避免 5 分钟死锁）
    state.ops_confirm_manager.cancel_for_session(&session_id);

    // 3. 停止 ReAct 循环
    state.chat_agent_registry.stop_agent(&session_id).await;

    // 4. 定向停止子智能体
    if let Some(holder) = state.chat_agent_registry.get_holder(&session_id).await {
        if let Some(manager) = holder.sub_agent_manager {
            manager.stop_all_react_loops();
        }
    }

    // 5. 兜底 emit RUN_FINISHED（loop_engine 早退路径不派发，前端会卡死）
    let _ = app.emit(
        "agui-event",
        serde_json::json!({ "type": "RUN_FINISHED" }),
    );

    Ok(Res::ok(stopped))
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
        ensure_ops_assistant(state).await.map_err(|e| e.to_string())?;
        let now = now_string();
        state
            .quest_info_mapper
            .insert(&crab_storage::QuestInfoPo {
                id: quest_id.clone(),
                workspace_id: crate::constants::OPS_WORKSPACE_ID.to_string(),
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
                archived: false,
                is_favorite: false,
                create_time: Some(now.clone()),
                update_time: Some(now),
            })
            .await
            .map_err(|e| e.to_string())?;
    }
    drive_ops_chat(app, state, &quest_id, operator, &content, None)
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
