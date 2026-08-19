//! 服务器运维模式 Tauri 命令 — 阶段 2：服务器资产 CRUD + SSH 连接测试
//! 阶段 3：指标采集刷新 / 指标序列查询 / 告警列表
//! 阶段 7：审计分页 / 远程备份查询与直连恢复 / 场景模式读写 / 网关状态

use serde::{Deserialize, Serialize};
use tauri::Emitter;

use crate::commands::chat::{stream_chat, AgentUploadFile, ChatRequest};
use crate::config::ops_alert_report::QUEST_TYPE_ALERT_ANALYSIS;
use crate::config::AppState;
use crate::error::AppError;

mod backup_commands;
mod chat_commands;
mod helpers;
mod server_commands;

pub use backup_commands::*;
pub use chat_commands::*;
pub use helpers::*;
pub use server_commands::*;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddOpsServerRequest {
    pub name: String,
    pub host: String,
    pub port: Option<i64>,
    pub username: String,
    /// password / privateKey（落库前归一化为 private_key）
    pub auth_type: String,
    /// 密码或私钥内容，AES-256-GCM 加密后存入 ops_server.credential，对外返回前脱敏置空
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
    /// 非空时加密后更新 ops_server.credential；空字符串表示不变更凭证
    pub credential: Option<String>,
    pub tags: Option<Vec<String>>,
    pub location: Option<String>,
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
    /// 会话绑定的数据源 ID 白名单（§10.6，与服务器绑定同面板保存）
    pub datasource_ids: Vec<String>,
    /// 任务类型（quest_info.quest_type，如「告警分析处理」；普通会话为 None），前端据此禁用自动会话的输入
    pub quest_type: Option<String>,
    pub archived: bool,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

/// 网关状态：在线数（online + warning，warning 仍可连接）/ 总数 / 最近采样时间
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsGatewayStatusVo {
    pub online_servers: i64,
    pub total_servers: i64,
    pub last_sample_time: Option<String>,
}

/// 告警统计（未恢复）：总数 + 已排查(done)数，供仪表盘统计卡
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsAlertStatsVo {
    pub total: i64,
    pub done: i64,
}

/// 默认会话标题（创建时占位，首条消息后自动替换）
const DEFAULT_SESSION_TITLE: &str = "新会话";

/// 标题生成 prompt：根据用户首条问题生成简短会话标题
const TITLE_GEN_PROMPT: &str = "请根据用户的问题生成一个简短的会话标题（不超过10个字，只输出标题文字，不要加引号或标点符号）：\n\n用户问题：{content}";

fn session_to_vo(
    po: &crab_storage::OpsChatSessionPo,
    quest: Option<&crab_storage::QuestInfoPo>,
) -> OpsChatSessionVo {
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
        datasource_ids: po
            .datasource_ids
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        quest_type: quest.and_then(|q| q.quest_type.clone()),
        archived: po.archived,
        create_time: po
            .create_time
            .clone()
            .or_else(|| quest.and_then(|q| q.create_time.clone())),
        update_time: po.update_time.clone(),
    }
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
    // ops_chat_session.id == quest_info.id：会话对应的 quest 必须存在
    state
        .quest_info_mapper
        .get_by_id(session_id)
        .await?
        .ok_or_else(|| AppError::NotFound("运维会话对应的 quest 不存在".into()))?;
    helpers::ensure_ops_assistant(state).await?;

    // 首条消息自动生成会话标题（仅交互式会话，标题仍为默认"新会话"时触发）
    if operator == "agent" && session.title == DEFAULT_SESSION_TITLE {
        let app_clone = app.clone();
        let session_mapper = state.ops_chat_session_mapper.clone();
        let quest_mapper = state.quest_info_mapper.clone();
        let config_mapper = state.system_config_mapper.clone();
        let sid = session_id.to_string();
        let content_owned = content.to_string();
        tokio::spawn(async move {
            match helpers::generate_quest_title(&content_owned, &config_mapper).await {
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
    // 交互式会话（operator='agent'）、告警联动排查处理会话（operator='agent-auto'）、
    // 告警分析处理会话（operator='agent-report'）与定时巡检会话（operator='agent-cron'）注入白名单
    // （空集表示未绑定，全部拒绝；agent-auto/agent-report 在创建会话时已绑定告警所属服务器，
    // agent-cron 在触发时已按任务的 target_type/target_ids 绑定目标，空=该类型全部目标的实时全量）。
    let allowed = if matches!(operator, "agent" | "agent-report" | "agent-auto" | "agent-cron") {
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
    // §10.6 会话数据源白名单：与服务器白名单同链路注入（allowed_datasource_ids），
    // 空集 = 拒绝全部、未绑定提示先绑定的语义由 handler 侧 authorize_datasource_id 使用
    let allowed_datasources = if matches!(operator, "agent" | "agent-report" | "agent-auto" | "agent-cron") {
        Some(
            session
                .datasource_ids
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect::<std::collections::HashSet<String>>(),
        )
    } else {
        None
    };
    state.ops_handlers.set_context(
        Some(session_id.to_string()),
        operator,
        allowed,
        allowed_datasources,
    );

    let req = ChatRequest {
        content: content.to_string(),
        files,
        quest_id: session_id.to_string(),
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
                let running =
                    flags.lock().await.contains_key(&sid) || registry.is_running(&sid).await;
                if !running {
                    break;
                }
            }
            ops_handlers.clear_context_if(&sid);
        });
    }
    Ok(())
}

/// 驱动运维智能体完成一次任务（阶段 5 告警联动排查、阶段 6 定时巡检复用）
///
/// - `quest_id`：会话 ID；若 `ops_chat_session` 无此记录则同时创建 quest_info + 绑定（标题取 `title`）
/// - `operator`：审计操作人，自动排查传 'agent-auto'，定时巡检传 'agent-cron'，告警分析处理传 'agent-report'
/// - `server_ids`：创建会话时绑定的服务器 ID 列表（逗号分隔，无绑定传空串）；
///   'agent-report' 会话会以此作为白名单，智能体仅能操作/看到绑定的服务器
pub(crate) async fn run_ops_agent_quest(
    app: tauri::AppHandle,
    state: &AppState,
    quest_id: String,
    title: String,
    content: String,
    operator: &str,
    server_ids: String,
) -> Result<(), String> {
    run_ops_agent_quest_full(
        app, state, quest_id, title, content, operator, server_ids, "",
    )
    .await
}

/// [`run_ops_agent_quest`] 完整版：额外绑定数据源白名单（§10.6，逗号分隔，无绑定传空串）。
/// 数据源告警排查（§5.3b）创建会话时绑定 `datasource_ids`（`server_ids` 传空串），
/// 会话内数据源工具仅能操作绑定的数据源（空集 = 拒绝全部）。
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_ops_agent_quest_full(
    app: tauri::AppHandle,
    state: &AppState,
    quest_id: String,
    title: String,
    content: String,
    operator: &str,
    server_ids: String,
    datasource_ids: &str,
) -> Result<(), String> {
    let exists = state
        .ops_chat_session_mapper
        .get_by_id(&quest_id)
        .await
        .map_err(|e| e.to_string())?
        .is_some();
    if !exists {
        helpers::ensure_ops_assistant(state)
            .await
            .map_err(|e| e.to_string())?;
        let now = helpers::now_string();
        // 任务类型：告警联动排查处理（agent-auto）/ 告警分析处理（agent-report）标记为「告警分析处理」，
        // 该类型 quest 执行时工具权限写死为全部直接执行（见 stream_chat::build_chat_agent_only）
        let quest_type = if matches!(operator, "agent-auto" | "agent-report") {
            Some(QUEST_TYPE_ALERT_ANALYSIS.to_string())
        } else {
            None
        };
        state
            .quest_info_mapper
            .insert(&crab_storage::QuestInfoPo {
                id: quest_id.clone(),
                name: title.clone(),
                quest_type: quest_type.clone(),
                create_time: Some(now.clone()),
            })
            .await
            .map_err(|e| e.to_string())?;
        state
            .ops_chat_session_mapper
            .insert(&crab_storage::OpsChatSessionPo {
                id: quest_id.clone(),
                title: title.clone(),
                server_ids: server_ids.clone(),
                datasource_ids: datasource_ids.to_string(),
                archived: false,
                create_time: Some(now.clone()),
                update_time: Some(now.clone()),
            })
            .await
            .map_err(|e| e.to_string())?;
        // 实时告知前端新增了 quest 会话（告警分析处理/定时巡检等后台自动任务异步创建），
        // 前端据此在会话列表实时插入，无需刷新即可进入查看其 AGUI 事件流
        let server_ids_list: Vec<String> = server_ids
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let datasource_ids_list: Vec<String> = datasource_ids
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if let Err(e) = app.emit(
            "ops_quest_created",
            serde_json::json!({
                "questId": &quest_id,
                "title": &title,
                "questType": &quest_type,
                "serverIds": server_ids_list,
                "datasourceIds": datasource_ids_list,
                "createTime": &now,
            }),
        ) {
            tracing::warn!(quest_id = %quest_id, error = %e, "[ops] 推送新建 quest 会话事件失败");
        }
    }
    drive_ops_chat(app, state, &quest_id, operator, &content, None)
        .await
        .map_err(|e| e.to_string())
}
