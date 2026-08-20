use super::*;
use std::sync::atomic::Ordering;
use tauri::{Emitter, State};

use crate::commands::chat::AgentUploadFile;
use crate::config::time_format::local_time_any;
use crate::config::AppState;
use crate::error::{AppError, Res};

/// 首次进入运维模式时初始化/获取内置运维助手
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_agent_ensure(state: State<'_, AppState>) -> Result<Res<OpsAgentInfoVo>, AppError> {
    Ok(Res::ok(super::helpers::ensure_ops_assistant(&state).await?))
}

/// 运维会话列表（ops_chat_session join quest_info 名称/时间）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_chat_session_list(
    state: State<'_, AppState>,
) -> Result<Res<Vec<OpsChatSessionVo>>, AppError> {
    let sessions = state.ops_chat_session_mapper.select_all().await?;
    let mut vos = Vec::with_capacity(sessions.len());
    for po in &sessions {
        let quest = state
            .quest_info_mapper
            .get_by_id(&po.id)
            .await
            .ok()
            .flatten();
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
    datasource_ids: Option<Vec<String>>,
) -> Result<Res<OpsChatSessionVo>, AppError> {
    let title = title
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| DEFAULT_SESSION_TITLE.to_string());
    let server_ids = server_ids.unwrap_or_default();
    let datasource_ids = datasource_ids.unwrap_or_default();

    // 幂等初始化（工作空间目录 / workspacePath / soulContent）
    super::helpers::ensure_ops_assistant(&state).await?;

    // ops_chat_session.id == quest_info.id：同时插入 quest_info 行
    let quest_id = uuid::Uuid::new_v4().to_string();
    let now = helpers::now_string();
    let quest = crab_storage::QuestInfoPo {
        id: quest_id,
        name: title.clone(),
        quest_type: None,
        create_time: Some(now.clone()),
    };
    state.quest_info_mapper.insert(&quest).await?;

    let po = crab_storage::OpsChatSessionPo {
        id: quest.id.clone(),
        title,
        server_ids: server_ids.join(","),
        datasource_ids: datasource_ids.join(","),
        archived: false,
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
    let quest = state
        .quest_info_mapper
        .get_by_id(&po.id)
        .await
        .ok()
        .flatten();
    Ok(Res::ok(session_to_vo(&po, quest.as_ref())))
}

/// 重新绑定运维会话的目标服务器与数据源（§10.6 同一面板、同一保存链路；
/// `datasource_ids` 传 None 表示不变更既有数据源绑定）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_chat_session_bind_servers(
    state: State<'_, AppState>,
    id: String,
    server_ids: Vec<String>,
    datasource_ids: Option<Vec<String>>,
) -> Result<Res<OpsChatSessionVo>, AppError> {
    let mut po = state
        .ops_chat_session_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::NotFound("运维会话不存在".into()))?;
    po.server_ids = server_ids.join(",");
    if let Some(datasource_ids) = datasource_ids {
        po.datasource_ids = datasource_ids.join(",");
    }
    po.update_time = Some(super::helpers::now_string());
    state.ops_chat_session_mapper.update(&po).await?;
    let quest = state
        .quest_info_mapper
        .get_by_id(&po.id)
        .await
        .ok()
        .flatten();
    Ok(Res::ok(session_to_vo(&po, quest.as_ref())))
}

/// 按关键词搜索运维会话（标题模糊匹配）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_chat_session_search(
    state: State<'_, AppState>,
    keyword: String,
) -> Result<Res<Vec<OpsChatSessionVo>>, AppError> {
    let sessions = state.ops_chat_session_mapper.search(&keyword).await?;
    let mut vos = Vec::with_capacity(sessions.len());
    for po in &sessions {
        let quest = state
            .quest_info_mapper
            .get_by_id(&po.id)
            .await
            .ok()
            .flatten();
        vos.push(session_to_vo(po, quest.as_ref()));
    }
    Ok(Res::ok(vos))
}

/// 导出运维会话为 Markdown（会话元数据 + 绑定服务器清单 + 对话过程）
///
/// 对话过程从 event_record 重放主智能体 AGUI 事件生成（与 ops_chat_history 同一
/// 数据源），包含用户提问、助手回复、思考过程、工具调用与命令确认记录。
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
    let quest = state
        .quest_info_mapper
        .get_by_id(&po.id)
        .await
        .ok()
        .flatten();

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

    let create_time = local_time_any(
        po.create_time
            .as_deref()
            .or_else(|| quest.as_ref().and_then(|q| q.create_time.as_deref())),
    );
    let archived = if po.archived { "已归档" } else { "正常" };

    let mut md = String::new();
    md.push_str(&format!("# {}\n\n", title));
    md.push_str("| 属性 | 值 |\n");
    md.push_str("| --- | --- |\n");
    md.push_str(&format!("| 会话 ID | {} |\n", po.id));
    md.push_str(&format!("| 创建时间 | {} |\n", create_time));
    md.push_str(&format!(
        "| 更新时间 | {} |\n",
        local_time_any(po.update_time.as_deref())
    ));
    md.push_str(&format!("| 归档状态 | {} |\n\n", archived));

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
    md.push_str("## 对话过程\n\n");

    // 从 event_record 重放主智能体事件（select_main_by_quest_id 按 rowid DESC 返回，反转为正序）
    let mut events = state
        .event_record_mapper
        .select_main_by_quest_id(&id, 5000)
        .await?;
    events.reverse();
    let conversation = render_conversation_markdown(&events);
    if conversation.is_empty() {
        md.push_str("_暂无对话记录_\n");
    } else {
        md.push_str(&conversation);
    }

    Ok(Res::ok(md))
}

/// 加载运维会话历史事件（从 event_record 重放 AGUI 事件 + ops_command_* 命令审查卡事件）
///
/// 仅返回主智能体事件（排除子智能体事件），按正序重放。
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
    // select_main_by_quest_id 按 rowid DESC 返回（过滤 memory/ontology/skill 与子智能体事件），反转为正序重放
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
    let _ = app.emit("agui-event", serde_json::json!({ "type": "RUN_FINISHED" }));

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

/// 审计日志分页查询（直接透传 mapper；前端 kw/risk/status 变更时防抖调用）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_audit_list(
    state: State<'_, AppState>,
    filter: crab_storage::OpsAuditQueryFilter,
) -> Result<Res<crab_storage::OpsAuditLogPage>, AppError> {
    let page = state.ops_audit_log_mapper.select_page(&filter).await?;
    Ok(Res::ok(page))
}
/// 子智能体执行记录 VO
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsSubAgentHistoryVo {
    pub events: Vec<serde_json::Value>,
    pub next_seq: Option<i64>,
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
    // 反转为正序（前端按事件流顺序聚合执行卡片）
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

// ---- 导出：对话过程渲染 ----

/// 导出用消息块（按事件顺序重放主智能体 AGUI 事件聚合）
struct ExportMsg {
    role: &'static str, // "user" / "agent"
    ts: String,
    content: String,
    reasoning: String,
    tools: Vec<ExportTool>,
}

/// 导出用工具调用记录
struct ExportTool {
    name: String,
    args_text: String,
    status: &'static str, // "成功" / "失败"
    result: String,
}

/// 导出用命令确认记录（ops_command_* 事件聚合）
struct ExportCommand {
    ts: String,
    text: String,
    risk: String,
    intent: String,
    status: String, // 待确认 / 已确认 / 已取消 / 执行结果
    output: String,
}

/// 截断过长文本（按字符数），避免工具大输出撑爆导出文件
fn truncate_export(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!(
            "{}\n…（内容过长已截断）",
            s.chars().take(max).collect::<String>()
        )
    }
}

fn payload_str<'a>(p: &'a serde_json::Value, key: &str) -> &'a str {
    p.get(key).and_then(|v| v.as_str()).unwrap_or("")
}

/**
 * 将 event_record 中的主智能体事件重放为 Markdown 对话记录。
 *
 * 与前端 replayHistory（front/src/views/ops/stores/chat/history.ts）同一套事件语义：
 * - 用户消息取自 RUN_STARTED.input.question（USER_MESSAGE 不作为独立事件持久化）
 * - TEXT_MESSAGE_START/CONTENT/END 按 messageId 聚合为一条助手消息
 * - REASONING_END 的 content 作为对应消息的思考过程
 * - TOOL_CALL_START/END 按 toolCallId 聚合（宿主为最近一条助手消息）
 * - ops_command_* 命令审查事件渲染为命令确认块（pending 建块，confirmed/cancelled/finished 更新状态）
 */
fn render_conversation_markdown(records: &[crab_storage::EventRecordPo]) -> String {
    use std::collections::HashMap;

    enum Block {
        Msg(usize),
        Cmd(usize),
    }

    let mut msgs: Vec<ExportMsg> = Vec::new();
    let mut cmds: Vec<ExportCommand> = Vec::new();
    let mut order: Vec<Block> = Vec::new();
    let mut text_by_id: HashMap<String, usize> = HashMap::new();
    let mut tool_by_id: HashMap<String, (usize, usize)> = HashMap::new();
    let mut cmd_by_msg_id: HashMap<String, usize> = HashMap::new();
    let mut cmd_by_exec_id: HashMap<String, usize> = HashMap::new();

    // 工具调用挂到最近一条助手消息（无则新建空消息），与 replayHistory 宿主语义一致
    fn last_agent_idx(msgs: &mut Vec<ExportMsg>, order: &mut Vec<Block>, ts: &str) -> usize {
        if let Some(Block::Msg(i)) = order.last() {
            if msgs[*i].role == "agent" {
                return *i;
            }
        }
        msgs.push(ExportMsg {
            role: "agent",
            ts: ts.to_string(),
            content: String::new(),
            reasoning: String::new(),
            tools: Vec::new(),
        });
        order.push(Block::Msg(msgs.len() - 1));
        msgs.len() - 1
    }

    for record in records {
        if record
            .visibility
            .as_deref()
            .map(|v| v.eq_ignore_ascii_case("HIDDEN"))
            .unwrap_or(false)
        {
            continue;
        }
        let Some(json) = record.payload.as_ref() else {
            continue;
        };
        let Ok(p) = serde_json::from_str::<serde_json::Value>(json) else {
            continue;
        };
        let ts = local_time_any(record.create_time.as_deref());
        match record.event_type.as_str() {
            "RUN_STARTED" => {
                let question = p
                    .get("input")
                    .and_then(|i| i.get("question"))
                    .and_then(|q| q.as_str())
                    .unwrap_or("");
                if !question.is_empty() {
                    msgs.push(ExportMsg {
                        role: "user",
                        ts,
                        content: question.to_string(),
                        reasoning: String::new(),
                        tools: Vec::new(),
                    });
                    order.push(Block::Msg(msgs.len() - 1));
                }
            }
            "TEXT_MESSAGE_START" => {
                let message_id = payload_str(&p, "messageId").to_string();
                if message_id.is_empty() {
                    continue;
                }
                if !text_by_id.contains_key(&message_id) {
                    // 合并紧邻的思考占位消息（无正文且无工具调用），与前端回放语义一致
                    let reuse = matches!(order.last(), Some(Block::Msg(i)) if {
                        let m = &msgs[*i];
                        m.role == "agent" && m.content.is_empty() && m.tools.is_empty()
                    });
                    if reuse {
                        if let Some(Block::Msg(i)) = order.last() {
                            text_by_id.insert(message_id, *i);
                        }
                    } else {
                        msgs.push(ExportMsg {
                            role: "agent",
                            ts,
                            content: String::new(),
                            reasoning: String::new(),
                            tools: Vec::new(),
                        });
                        order.push(Block::Msg(msgs.len() - 1));
                        text_by_id.insert(message_id, msgs.len() - 1);
                    }
                }
            }
            "TEXT_MESSAGE_CONTENT" | "TEXT_MESSAGE_END" => {
                let message_id = payload_str(&p, "messageId");
                if let Some(&i) = text_by_id.get(message_id) {
                    let c = payload_str(&p, "content");
                    if !c.is_empty() && msgs[i].content.is_empty() {
                        msgs[i].content = c.to_string();
                    }
                }
            }
            "REASONING_START" => {
                let message_id = payload_str(&p, "messageId").to_string();
                if !message_id.is_empty() && !text_by_id.contains_key(&message_id) {
                    msgs.push(ExportMsg {
                        role: "agent",
                        ts,
                        content: String::new(),
                        reasoning: String::new(),
                        tools: Vec::new(),
                    });
                    order.push(Block::Msg(msgs.len() - 1));
                    text_by_id.insert(message_id, msgs.len() - 1);
                }
            }
            "REASONING_END" => {
                let message_id = payload_str(&p, "messageId");
                if let Some(&i) = text_by_id.get(message_id) {
                    let c = payload_str(&p, "content");
                    if !c.is_empty() {
                        msgs[i].reasoning = c.to_string();
                    }
                }
            }
            "TOOL_CALL_START" => {
                let tool_call_id = payload_str(&p, "toolCallId").to_string();
                if tool_call_id.is_empty() || tool_by_id.contains_key(&tool_call_id) {
                    continue;
                }
                let host = last_agent_idx(&mut msgs, &mut order, &ts);
                let args_text = p
                    .get("toolArgs")
                    .map(|a| {
                        if a.is_string() {
                            a.as_str().unwrap_or("").to_string()
                        } else {
                            serde_json::to_string(a).unwrap_or_default()
                        }
                    })
                    .unwrap_or_default();
                msgs[host].tools.push(ExportTool {
                    name: payload_str(&p, "toolCallName").to_string(),
                    args_text: truncate_export(&args_text, 500),
                    status: "成功",
                    result: String::new(),
                });
                tool_by_id.insert(tool_call_id, (host, msgs[host].tools.len() - 1));
            }
            "TOOL_CALL_END" => {
                let tool_call_id = payload_str(&p, "toolCallId");
                if let Some(&(mi, ti)) = tool_by_id.get(tool_call_id) {
                    let tool = &mut msgs[mi].tools[ti];
                    tool.result = truncate_export(payload_str(&p, "result"), 4000);
                    tool.status = if p.get("success").and_then(|s| s.as_bool()) == Some(false) {
                        "失败"
                    } else {
                        "成功"
                    };
                }
            }
            "ops_command_pending" => {
                let message_id = payload_str(&p, "messageId").to_string();
                if message_id.is_empty() {
                    continue;
                }
                cmds.push(ExportCommand {
                    ts,
                    text: payload_str(&p, "command").to_string(),
                    risk: payload_str(&p, "risk").to_string(),
                    intent: payload_str(&p, "intent").to_string(),
                    status: "待确认".to_string(),
                    output: String::new(),
                });
                order.push(Block::Cmd(cmds.len() - 1));
                cmd_by_msg_id.insert(message_id, cmds.len() - 1);
                let exec_id = payload_str(&p, "executorId");
                if !exec_id.is_empty() {
                    cmd_by_exec_id.insert(exec_id.to_string(), cmds.len() - 1);
                }
            }
            "ops_command_confirmed" => {
                if let Some(&i) = cmd_by_msg_id.get(payload_str(&p, "messageId")) {
                    cmds[i].status = "已确认".to_string();
                }
            }
            "ops_command_cancelled" => {
                if let Some(&i) = cmd_by_msg_id.get(payload_str(&p, "messageId")) {
                    let reason = payload_str(&p, "reason");
                    cmds[i].status = if reason.is_empty() {
                        "已取消，命令未执行".to_string()
                    } else {
                        format!("已取消：{reason}")
                    };
                }
            }
            "ops_command_finished" => {
                if let Some(&i) = cmd_by_exec_id.get(payload_str(&p, "executorId")) {
                    let status = payload_str(&p, "status");
                    cmds[i].status = format!(
                        "执行完成（{}）",
                        if status.is_empty() { "未知" } else { status }
                    );
                    cmds[i].output = truncate_export(payload_str(&p, "output"), 4000);
                }
            }
            "RUN_ERROR" => {
                let err = payload_str(&p, "message");
                msgs.push(ExportMsg {
                    role: "agent",
                    ts,
                    content: if err.is_empty() {
                        "执行失败，请稍后重试".to_string()
                    } else {
                        format!("执行失败：{err}")
                    },
                    reasoning: String::new(),
                    tools: Vec::new(),
                });
                order.push(Block::Msg(msgs.len() - 1));
            }
            _ => {}
        }
    }

    let mut out = String::new();
    for block in &order {
        match block {
            Block::Msg(i) => {
                let m = &msgs[*i];
                // 跳过既无正文也无思考、无工具调用的空占位消息
                if m.role == "agent"
                    && m.content.is_empty()
                    && m.reasoning.is_empty()
                    && m.tools.is_empty()
                {
                    continue;
                }
                let (icon, label) = if m.role == "user" {
                    ("👤", "用户")
                } else {
                    ("🤖", "助手")
                };
                out.push_str(&format!("### {icon} {label} · {}\n\n", m.ts));
                if !m.reasoning.is_empty() {
                    out.push_str("<details><summary>思考过程</summary>\n\n");
                    out.push_str(&m.reasoning);
                    out.push_str("\n\n</details>\n\n");
                }
                if !m.content.is_empty() {
                    out.push_str(&m.content);
                    out.push_str("\n\n");
                }
                for t in &m.tools {
                    out.push_str(&format!("- 🔧 工具调用 `{}`（{}）\n", t.name, t.status));
                    if !t.args_text.is_empty() {
                        out.push_str(&format!("  - 参数：`{}`\n", t.args_text));
                    }
                    if !t.result.is_empty() {
                        out.push_str("  - 结果：\n\n````text\n");
                        out.push_str(&t.result);
                        out.push_str("\n````\n\n");
                    }
                }
            }
            Block::Cmd(i) => {
                let c = &cmds[*i];
                out.push_str(&format!("### ⚠️ 命令确认 · {}\n\n", c.ts));
                out.push_str(&format!("- 命令：`{}`\n", c.text));
                if !c.risk.is_empty() {
                    out.push_str(&format!("- 风险等级：{}\n", c.risk));
                }
                if !c.intent.is_empty() {
                    out.push_str(&format!("- 意图：{}\n", c.intent));
                }
                out.push_str(&format!("- 状态：{}\n", c.status));
                if !c.output.is_empty() {
                    out.push_str("\n````text\n");
                    out.push_str(&c.output);
                    out.push_str("\n````\n");
                }
                out.push('\n');
            }
        }
    }
    out
}
