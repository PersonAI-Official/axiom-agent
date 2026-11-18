use super::*;
use std::sync::atomic::Ordering;
use tauri::{Emitter, State};

use crate::commands::chat::{AgentUploadFile, StopCommandVo};
use crate::config::time_format::local_time_any;
use crate::config::AppState;
use crate::error::{AppError, Res};

/// 首次进入运维模式时初始化/获取内置运维助手
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_agent_ensure(state: State<'_, AppState>) -> Result<Res<OpsAgentInfoVo>, AppError> {
    let info = super::helpers::ensure_ops_assistant(&state).await?;
    // 预热智能体启动级初始化（图谱固定节点 / 内置技能同步 / 默认配置补全，
    // 进程内幂等且只真正跑一次）：对话页初始化即触发，用户真正发消息前这段
    // 读盘与建表的 I/O 已在后台跑完，不再占用「发送 → 首个 token」的空窗。
    // 失败不影响本命令返回值（初始化内部逐项告警、各自幂等）。
    let run_data = state.extract_run_data();
    tauri::async_runtime::spawn(async move {
        crate::commands::chat::stream_chat::warm_up_agent_init(&run_data).await;
    });
    Ok(Res::ok(info))
}

/// 运维会话列表（ops_chat_session join quest_info 名称/时间）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_chat_session_list(
    state: State<'_, AppState>,
) -> Result<Res<Vec<OpsChatSessionVo>>, AppError> {
    let sessions = state.ops_chat_session_mapper.select_all().await?;
    Ok(Res::ok(sessions_to_vos(&state, &sessions).await))
}

/// 批量组装会话 VO：一次 IN 查询取回全部 quest_info 后内存关联，
/// 避免逐会话 get_by_id 的 N+1 查询（quest 查询失败时降级为 None，
/// 仅影响标题/类型回退显示，与原逐条查询的容错语义一致）
async fn sessions_to_vos(
    state: &AppState,
    sessions: &[crab_storage::OpsChatSessionPo],
) -> Vec<OpsChatSessionVo> {
    let ids: Vec<String> = sessions.iter().map(|po| po.id.clone()).collect();
    let quests = state
        .quest_info_mapper
        .select_by_ids(&ids)
        .await
        .unwrap_or_default();
    let quest_map: std::collections::HashMap<&str, &crab_storage::QuestInfoPo> =
        quests.iter().map(|q| (q.id.as_str(), q)).collect();
    // 「当前代际」在**同一次 select_all 结果**上统一计算；归档守卫复用同一纯函数，
    // 避免「列表显示 active、归档却按另一套口径判定」的不一致
    let active_ids = active_channel_session_ids(sessions);
    sessions
        .iter()
        .map(|po| {
            session_to_vo(
                po,
                quest_map.get(po.id.as_str()).copied(),
                active_ids.contains(po.id.as_str()),
            )
        })
        .collect()
}

/// 单会话场景下的 `active`（列表场景走 `sessions_to_vos` 的批量计算，避免 N+1）
///
/// 查询失败按 `false` 处理并留下 WARN —— 不能因为算不出 active 就让接口整体失败。
async fn is_active_channel_session(state: &AppState, id: &str) -> bool {
    match state.ops_chat_session_mapper.select_all().await {
        Ok(sessions) => active_channel_session_ids(&sessions).contains(id),
        Err(e) => {
            tracing::warn!("[ops] 计算渠道会话 active 失败（按 false 处理）: id={id}, error={e}");
            false
        }
    }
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
        model_code: None,
        model_type: None,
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
    Ok(Res::ok(session_to_vo(
        &po,
        Some(&quest),
        is_active_channel_session(&state, &po.id).await,
    )))
}

/// 删除运维会话绑定（quest 与 event_record 保留）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_chat_session_delete(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<bool>, AppError> {
    state.ops_chat_session_mapper.delete(&id).await?;
    // 会话已删，清掉其运行实例缓存（白名单快照），避免注册表随删除会话无界增长
    state.ops_handlers.forget_session(&id);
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
    // 归档守卫（契约冻结）：active 渠道会话是渠道入站消息的落点，归档它会让后续消息写进
    // 「已归档」会话（用户表现为「发了没回复」）⇒ **明确报错**，不做静默归档。
    // 恢复（archived=false）恒允许；非渠道会话与历史代际渠道会话（-gN）行为不变。
    let active = is_active_channel_session(&state, &id).await;
    if let Err(msg) = archive_guard(&id, archived, active) {
        return Err(AppError::Validation(msg.to_string()));
    }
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
    Ok(Res::ok(session_to_vo(
        &po,
        quest.as_ref(),
        is_active_channel_session(&state, &po.id).await,
    )))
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
    Ok(Res::ok(session_to_vo(
        &po,
        quest.as_ref(),
        is_active_channel_session(&state, &po.id).await,
    )))
}

/// 按关键词搜索运维会话（标题模糊匹配）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_chat_session_search(
    state: State<'_, AppState>,
    keyword: String,
) -> Result<Res<Vec<OpsChatSessionVo>>, AppError> {
    let sessions = state.ops_chat_session_mapper.search(&keyword).await?;
    Ok(Res::ok(sessions_to_vos(&state, &sessions).await))
}

/// 会话标题（备注名）最大字符数
///
/// 理由：会话列表项是单行标题，宽度有限；`quest_info.name` / `ops_chat_session.title` 虽为
/// VARCHAR(300)，但超长标题会把列表布局撑坏、也无实际备注价值。60 个字符足够写中文备注名
/// （如「张三（支付组）」），留有余量又不失控。按 **Unicode 字符数**（`chars().count()`）
/// 而非字节数计算，避免中文标题被误判超长。
const OPS_CHAT_SESSION_TITLE_MAX_CHARS: usize = 60;

/// 校验并归一化会话标题：去首尾空白；空/纯空白与超长都明确报错（不得静默写空）
fn normalize_session_title(title: &str) -> Result<String, AppError> {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return Err(AppError::Validation("会话标题不能为空".into()));
    }
    let len = trimmed.chars().count();
    if len > OPS_CHAT_SESSION_TITLE_MAX_CHARS {
        return Err(AppError::Validation(format!(
            "会话标题过长：最多 {OPS_CHAT_SESSION_TITLE_MAX_CHARS} 个字符，当前 {len} 个"
        )));
    }
    Ok(trimmed.to_string())
}

/// 重命名运维会话（用户备注名）
///
/// 标题是「用户资产」：渠道入站只推进 `update_time`、**绝不重写 `title`**
/// （见 `config::channel_handler::ensure_channel_session`），所以这里写进去的备注名会被长期保留。
/// 同时同步 `quest_info.name`，避免只改一处导致其它读 quest 名称的位置仍显示旧名。
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_chat_session_rename(
    state: State<'_, AppState>,
    id: String,
    title: String,
) -> Result<Res<OpsChatSessionVo>, AppError> {
    let title = normalize_session_title(&title)?;
    let mut po = state
        .ops_chat_session_mapper
        .get_by_id(&id)
        .await?
        .ok_or_else(|| AppError::NotFound("运维会话不存在".into()))?;
    po.title = title.clone();
    state.ops_chat_session_mapper.update(&po).await?;
    // quest_info 同名同步：会话列表 VO 仅在 title 为空时才回退 quest.name，
    // 但「QUEST 列表」/搜索等位置直接读 quest_info.name，不同步会出现两处名字不一致
    state.quest_info_mapper.update_name(&po.id, &title).await?;
    let quest = state.quest_info_mapper.get_by_id(&po.id).await.ok().flatten();
    Ok(Res::ok(session_to_vo(
        &po,
        quest.as_ref(),
        is_active_channel_session(&state, &po.id).await,
    )))
}

/// 导出运维会话为 Markdown（会话元数据 + 绑定服务器清单 + 对话过程）
///
/// 对话过程从 event_record 重放主智能体 AGUI 事件生成（与 ops_chat_history 同一
/// 数据源），包含用户提问、助手回复、思考过程、工具调用与命令确认记录。
///
/// 传入 savePath 时由后端直接写入该路径并返回文件路径（前端经 Tauri 原生保存
/// 对话框取得路径，规避 WebView2 File System Access API 对系统目录的限制）；
/// 否则返回 Markdown 文本。
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_chat_session_export(
    state: State<'_, AppState>,
    id: String,
    save_path: Option<String>,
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

    // 查询绑定服务器名称（一次 IN 批量查询后内存关联，避免逐台 get_by_id 的 N+1 查询；
    // 已删除/缺失的服务器回退显示 ID）
    let server_ids: Vec<String> = po
        .server_ids
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let name_map: std::collections::HashMap<String, String> = state
        .ops_server_mapper
        .select_names_by_ids(&server_ids)
        .await
        .unwrap_or_default()
        .into_iter()
        .collect();
    let server_lines: Vec<String> = server_ids
        .iter()
        .map(|sid| format!("- {} ({})", name_map.get(sid).unwrap_or(sid), sid))
        .collect();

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

    if let Some(save_path) = save_path {
        std::fs::write(&save_path, &md)
            .map_err(|e| AppError::Internal(format!("导出会话失败: {e}")))?;
        return Ok(Res::ok(save_path));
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
///
/// `model_code` / `model_type`：用户在输入框显式选择的模型（remote=远程高质量模型编码 /
/// local=本地高档模型名）；传空即自动选择。每次发送同步落库到 quest_info 会话偏好。
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_chat_send(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    content: String,
    files: Option<Vec<AgentUploadFile>>,
    model_code: Option<String>,
    model_type: Option<String>,
) -> Result<Res<()>, AppError> {
    let content = content.trim().to_string();
    if content.is_empty() && files.as_ref().map(|f| f.is_empty()).unwrap_or(true) {
        return Err(AppError::Validation("content不能为空".into()));
    }
    // 会话模型偏好落库（含置空=自动选择）：消息队列与无状态恢复路径未显式携带模型时回退读取
    if let Err(e) = state
        .quest_info_mapper
        .update_model(&session_id, model_code.clone(), model_type.clone())
        .await
    {
        tracing::warn!(session_id = %session_id, error = %e, "[ops] 更新会话模型偏好失败");
    }
    drive_ops_chat(
        app,
        &state,
        &session_id,
        "agent",
        &content,
        files,
        model_code,
        model_type,
    )
    .await?;
    Ok(Res::ok(()))
}

/// 停止当前运维对话运行（中断 ReAct 循环 + 兜底 emit RUN_FINISHED）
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

    // 2. 停止 ReAct 循环
    state.chat_agent_registry.stop_agent(&session_id).await;

    // 3. 定向停止子智能体
    if let Some(holder) = state.chat_agent_registry.get_holder(&session_id).await {
        if let Some(manager) = holder.sub_agent_manager {
            manager.stop_all_react_loops();
        }
    }

    // 4. 兜底 emit RUN_FINISHED（loop_engine 早退路径不派发，前端会卡死）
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

/// 停止远程后台执行中的命令（remoteRunCommand 转后台后卡片停止按钮用；远程尽力 SIGTERM）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_stop_exec(
    state: State<'_, AppState>,
    executor_id: String,
) -> Result<Res<StopCommandVo>, AppError> {
    if executor_id.is_empty() {
        return Err(AppError::Validation("executorId不能为空".into()));
    }
    let result = state
        .ops_handlers
        .exec_handler()
        .stop_exec(&executor_id)
        .is_ok();
    Ok(Res::ok(StopCommandVo {
        success: result,
        message: if result {
            "已发送停止信号".into()
        } else {
            "未找到执行器或命令已结束".into()
        },
    }))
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
 */
fn render_conversation_markdown(records: &[crab_storage::EventRecordPo]) -> String {
    use std::collections::HashMap;

    enum Block {
        Msg(usize),
    }

    let mut msgs: Vec<ExportMsg> = Vec::new();
    let mut order: Vec<Block> = Vec::new();
    let mut text_by_id: HashMap<String, usize> = HashMap::new();
    let mut tool_by_id: HashMap<String, (usize, usize)> = HashMap::new();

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
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crab_storage::{
        DbPool, OpsChatSessionMapper, OpsChatSessionMapperImpl, OpsChatSessionPo, QuestInfoMapper,
        QuestInfoMapperImpl, QuestInfoPo,
    };
    use std::sync::Arc;

    const TABLES_DDL: &str = r#"
        CREATE TABLE IF NOT EXISTS `ops_chat_session` (
            `id` VARCHAR(60) PRIMARY KEY,
            `title` VARCHAR(300) NOT NULL DEFAULT '新会话',
            `server_ids` VARCHAR(2000) NOT NULL DEFAULT '',
            `datasource_ids` VARCHAR(2000) NOT NULL DEFAULT '',
            `archived` INTEGER NOT NULL DEFAULT 0,
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE TABLE IF NOT EXISTS `quest_info` (
            `id` VARCHAR(60) PRIMARY KEY,
            `name` VARCHAR(300) NOT NULL,
            `quest_type` VARCHAR(30) DEFAULT '',
            `model_code` VARCHAR(200) DEFAULT NULL,
            `model_type` VARCHAR(20) DEFAULT NULL,
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
    "#;

    fn session_po(id: &str, title: &str) -> OpsChatSessionPo {
        OpsChatSessionPo {
            id: id.to_string(),
            title: title.to_string(),
            server_ids: String::new(),
            datasource_ids: String::new(),
            archived: false,
            create_time: None,
            update_time: None,
        }
    }

    /// 归档守卫（契约冻结）：active 渠道会话拒绝归档且 msg 逐字；恢复与历史代际恒允许
    #[test]
    fn archive_guard_blocks_active_channel_session_with_verbatim_msg() {
        let active = "channel-weixin-alice@im.wechat-g2";
        let msg = crate::commands::ops::archive_guard(active, true, true).unwrap_err();
        assert_eq!(msg, "激活中的渠道会话不能归档；如需开启新会话，请在渠道内发送 /新会话");

        // wire 形态：invoke.ts 解包后 Error.message 就是这句（无前缀）
        let wire = serde_json::to_value(AppError::Validation(msg.to_string())).unwrap();
        assert_eq!(wire["code"], 400);
        assert_eq!(
            wire["msg"],
            "激活中的渠道会话不能归档；如需开启新会话，请在渠道内发送 /新会话"
        );

        // 恢复恒允许（即使它是 active）
        assert!(crate::commands::ops::archive_guard(active, false, true).is_ok());
        // 历史代际（非 active）可归档
        assert!(crate::commands::ops::archive_guard("channel-weixin-alice@im.wechat-g1", true, false).is_ok());
        // 非渠道会话不受影响
        assert!(crate::commands::ops::archive_guard("3f2b-uuid", true, false).is_ok());
        assert!(crate::commands::ops::archive_guard("uuid-inspection", true, false).is_ok());
    }

    /// 会话类型判据：渠道按 id 前缀；inspection 的**可靠判据是 quest_type 非空**；
    /// 标题前缀仅在旧数据（无 quest_type）时兜底
    #[test]
    fn session_kind_of_prefers_quest_type_over_title_prefix() {
        use crate::commands::ops::session_kind_of;
        let uuid = "a".repeat(36);
        // 可靠判据：两类自动 quest 的 quest_type
        assert_eq!(session_kind_of(&uuid, "普通标题", Some("告警分析处理")), "inspection");
        assert_eq!(session_kind_of(&uuid, "普通标题", Some("定时巡检")), "inspection");
        // 旧数据兜底：无 quest_type 时看标题前缀
        assert_eq!(session_kind_of(&uuid, "[定时巡检] 夜间磁盘检查", None), "inspection");
        assert_eq!(session_kind_of(&uuid, "[定时巡检] 旧数据（用户已改名）", Some("")), "inspection");
        // 普通会话
        assert_eq!(session_kind_of(&uuid, "新会话", None), "normal");
        assert_eq!(session_kind_of(&uuid, "", None), "normal");
        assert_eq!(session_kind_of(&uuid, "普通标题", Some("   ")), "normal", "纯空白不算标记");
        assert_eq!(
            session_kind_of(&uuid, "[定时巡检] 前缀但用户已改名", None),
            "inspection",
            "旧数据口径：无标记时按标题前缀"
        );
    }

    /// id 是唯一事实源：渠道会话即使带了巡检标记/标题也仍是 channel（渠道优先级最高）
    #[test]
    fn channel_kind_survives_user_rename() {
        use crate::commands::ops::session_kind_of;
        assert_eq!(
            session_kind_of("channel-weixin-o9cq@im.wechat-g1", "[定时巡检] 被误改名", None),
            "channel",
            "渠道会话优先按 id 判类型"
        );
        assert_eq!(
            session_kind_of("channel-weixin-o9cq@im.wechat-g1", "我的微信", Some("定时巡检")),
            "channel",
            "渠道优先级高于 quest_type"
        );
    }

    /// 历史标题：`{原标题}（历史 MM-DD HH:mm）`；超长只截基底、后缀与时刻完整
    #[test]
    fn historical_title_truncates_base_and_keeps_suffix() {
        use crate::commands::ops::{historical_session_title as hist, SESSION_TITLE_MAX_CHARS};
        // 与 chat_commands 的标题上限常量必须一致（两处独立定义，靠本断言锁定）
        assert_eq!(SESSION_TITLE_MAX_CHARS, OPS_CHAT_SESSION_TITLE_MAX_CHARS);

        assert_eq!(hist("我的微信", "10-21 15:30"), "我的微信（历史 10-21 15:30）");

        // 超长标题：总长压到上限，后缀完整保留（基底被截断）
        let long = "字".repeat(200);
        let suffix = "（历史 10-21 15:30）";
        let out = hist(&long, "10-21 15:30");
        assert_eq!(out.chars().count(), SESSION_TITLE_MAX_CHARS, "{out}");
        assert!(out.ends_with(suffix), "后缀与时刻不得被截掉: {out}");
        let base_part: String = out
            .chars()
            .take(SESSION_TITLE_MAX_CHARS - suffix.chars().count())
            .collect();
        assert!(long.starts_with(&base_part), "基底必须是原标题前缀: {base_part}");
        assert!(!base_part.is_empty());
    }

    /// 历史标题幂等：已带 `（历史 …）` 后缀的标题不再叠加
    #[test]
    fn historical_title_is_idempotent() {
        use crate::commands::ops::{has_historical_title_suffix, historical_session_title as hist};
        let once = hist("我的微信", "10-21 15:30");
        assert_eq!(hist(&once, "10-21 16:00"), once, "不得叠加第二个历史后缀");
        assert_eq!(hist(&once, "10-21 16:00"), hist(&once, "10-21 16:00"));
        // 幂等判据
        assert!(has_historical_title_suffix(&once));
        assert!(!has_historical_title_suffix("我的微信"));
        assert!(!has_historical_title_suffix("（历史 "), "只有后缀标记不算已带后缀");
        assert!(!has_historical_title_suffix("历史 10-21 15:30"));
        // 其它括号结尾不算历史后缀
        assert!(!has_historical_title_suffix("运维会话（生产）"));
    }

    /// 代际解析必须是**严格**后缀匹配（不做模糊）
    #[test]
    fn generation_parsing_is_strict_suffix() {
        use crate::commands::ops::channel_session_generation as gen;
        assert_eq!(gen("channel-weixin-peer"), Some(("channel-weixin-peer", 0)));
        assert_eq!(gen("channel-weixin-peer-g12"), Some(("channel-weixin-peer", 12)));
        // 对端 id 自身含 -g 时取**最后一个** -g{数字} 后缀
        assert_eq!(gen("channel-weixin-peer-g1-g2"), Some(("channel-weixin-peer-g1", 2)));
        assert_eq!(gen("channel-weixin-peer-g"), None);
        assert_eq!(gen("channel-weixin-peer-gx"), None);
        // 无 `-g{数字}` 后缀 = 基础代际 N=0（历史数据口径，见契约第 4 条）
        assert_eq!(gen("channel-weixin-peer-1"), Some(("channel-weixin-peer-1", 0)));
        assert_eq!(gen("uuid-1"), None, "非渠道 id 一律 None");
    }

    /// 每个对端各自取 N 最大者；非渠道会话不参与
    #[test]
    fn active_channel_session_ids_picks_latest_generation_per_peer() {
        use crate::commands::ops::active_channel_session_ids;
        let sessions = vec![
            session_po("channel-weixin-a@im.wechat", "A"),
            session_po("channel-weixin-a@im.wechat-g1", "A"),
            session_po("channel-weixin-a@im.wechat-g2", "A"),
            session_po("channel-weixin-b@im.wechat", "B"),
            session_po("3f2b-uuid", "普通会话"),
            session_po("uuid-cron", "[定时巡检] 夜间检查"),
        ];
        let active = active_channel_session_ids(&sessions);
        assert!(active.contains("channel-weixin-a@im.wechat-g2"), "{active:?}");
        assert!(!active.contains("channel-weixin-a@im.wechat-g1"));
        assert!(!active.contains("channel-weixin-a@im.wechat"));
        assert!(active.contains("channel-weixin-b@im.wechat"), "无代际=基础会话即当前");
        assert_eq!(active.len(), 2, "非渠道会话必须不参与: {active:?}");
    }

    /// VO 线上契约：新增两个 camelCase 字段（前端 task 依赖）
    #[test]
    fn session_vo_wire_exposes_camel_case_session_kind_and_active() {
        let vo = OpsChatSessionVo {
            id: "channel-weixin-a@im.wechat-g1".to_string(),
            title: "我的微信".to_string(),
            server_ids: vec![],
            datasource_ids: vec![],
            quest_type: None,
            archived: false,
            create_time: None,
            update_time: None,
            session_kind: "channel".to_string(),
            active: true,
        };
        let wire = serde_json::to_value(&vo).unwrap();
        assert_eq!(wire["sessionKind"], "channel");
        assert_eq!(wire["active"], true);
        assert!(wire.get("session_kind").is_none(), "线上必须是 camelCase");
    }

    /// 标题校验：空/纯空白与超长都必须明确报错，且按字符数（非字节数）计算
    #[test]
    fn normalize_session_title_rejects_blank_and_too_long() {
        for blank in ["", "   ", "\t\n", "　"] {
            let err = normalize_session_title(blank).unwrap_err();
            assert!(matches!(err, AppError::Validation(_)), "空标题必须是校验错误: {err}");
            assert_eq!(err.to_string(), "参数校验失败: 会话标题不能为空");
        }

        let over = "字".repeat(OPS_CHAT_SESSION_TITLE_MAX_CHARS + 1);
        let err = normalize_session_title(&over).unwrap_err();
        assert!(matches!(err, AppError::Validation(_)));
        assert_eq!(
            err.to_string(),
            format!(
                "参数校验失败: 会话标题过长：最多 {OPS_CHAT_SESSION_TITLE_MAX_CHARS} 个字符，当前 {} 个",
                OPS_CHAT_SESSION_TITLE_MAX_CHARS + 1
            )
        );

        // 边界：正好上限（60 个中文 = 180 字节）必须通过 —— 证明按字符数而非字节数
        let exact = "字".repeat(OPS_CHAT_SESSION_TITLE_MAX_CHARS);
        assert_eq!(
            normalize_session_title(&exact).unwrap().chars().count(),
            OPS_CHAT_SESSION_TITLE_MAX_CHARS
        );
        // 去首尾空白后写入
        assert_eq!(normalize_session_title("  张三（支付组） ").unwrap(), "张三（支付组）");
    }

    /// 改名落库：ops_chat_session.title 与 quest_info.name 同步更新；不存在的会话由调用方转 NotFound
    #[tokio::test]
    async fn rename_writes_session_title_and_syncs_quest_name() {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(TABLES_DDL)?;
            Ok(())
        })
        .await
        .unwrap();
        let sessions: Arc<dyn OpsChatSessionMapper> =
            Arc::new(OpsChatSessionMapperImpl::new(db.clone()));
        let quests: Arc<dyn QuestInfoMapper> = Arc::new(QuestInfoMapperImpl::new(db));

        let id = "channel-weixin-alice@im.wechat";
        sessions
            .insert(&OpsChatSessionPo {
                id: id.to_string(),
                title: "微信 · alice…".to_string(),
                server_ids: String::new(),
                datasource_ids: String::new(),
                archived: false,
                create_time: None,
                update_time: None,
            })
            .await
            .unwrap();
        quests
            .insert(&QuestInfoPo {
                id: id.to_string(),
                name: "微信 · alice…".to_string(),
                quest_type: None,
                model_code: None,
                model_type: None,
                create_time: None,
            })
            .await
            .unwrap();

        // 模拟 ops_chat_session_rename 的落库动作
        let title = normalize_session_title("  张三（支付组） ").unwrap();
        let mut po = sessions.get_by_id(id).await.unwrap().expect("会话存在");
        po.title = title.clone();
        sessions.update(&po).await.unwrap();
        quests.update_name(id, &title).await.unwrap();

        assert_eq!(
            sessions.get_by_id(id).await.unwrap().unwrap().title,
            "张三（支付组）",
            "ops_chat_session.title 必须写成备注名"
        );
        assert_eq!(
            quests.get_by_id(id).await.unwrap().unwrap().name,
            "张三（支付组）",
            "quest_info.name 必须同步，否则别处仍显示旧名"
        );
        // 不存在的 id：命令侧据此返回 NotFound「运维会话不存在」
        assert!(sessions.get_by_id("not-exist").await.unwrap().is_none());
    }

    /// 命令层真实返回：三条错误在 **wire 上**的逐字形状 `{ code, msg }`
    ///
    /// 前端 `invokeCommand` 拿到的是 serde 序列化的 `AppError`（字段名是 `msg`，不是 `message`），
    /// 并把 `msg` 作为 `Error.message` 抛给调用方 —— 所以这里断言的是**前端会看到的原文**。
    /// 用 tauri mock runtime + 内存库直接调用命令函数本体（不依赖 GUI/真库）。
    ///
    /// 注：`AppState::new` 内部走 `block_on_sync` → `block_in_place`，只在多线程运行时合法
    /// （见 `config/app_state.rs` 同处注释），因此这里必须用 multi_thread flavor。
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn rename_command_wire_errors_are_verbatim() {
        use tauri::Manager;

        /// `Res<T>` 未实现 Debug，不能用 `unwrap_err()`，这里手工取错误分支
        async fn err_of(res: Result<Res<OpsChatSessionVo>, AppError>) -> AppError {
            match res {
                Ok(_) => panic!("该入参必须返回错误"),
                Err(e) => e,
            }
        }

        let db = DbPool::open_in_memory().unwrap();
        db.query(|conn| {
            conn.execute_batch(TABLES_DDL)?;
            Ok(())
        })
        .await
        .unwrap();
        let dir = std::env::temp_dir().join("axiom-rename-cmd-test");
        std::fs::create_dir_all(&dir).unwrap();
        let app = tauri::test::mock_builder()
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        app.manage(AppState::new(db, dir.clone(), dir));

        // 1) 空 / 纯空白
        for blank in ["", "   ", "\t\n", "　"] {
            let err = err_of(
                ops_chat_session_rename(app.state::<AppState>(), "any".into(), blank.into()).await,
            )
            .await;
            assert_eq!(
                serde_json::to_value(&err).unwrap(),
                serde_json::json!({ "code": 400, "msg": "会话标题不能为空" }),
                "空标题的 wire 文案必须逐字一致"
            );
        }

        // 2) 超长（按字符数）
        let over = "字".repeat(OPS_CHAT_SESSION_TITLE_MAX_CHARS + 1);
        let err = err_of(ops_chat_session_rename(app.state::<AppState>(), "any".into(), over).await).await;
        assert_eq!(
            serde_json::to_value(&err).unwrap(),
            serde_json::json!({
                "code": 400,
                "msg": format!("会话标题过长：最多 {OPS_CHAT_SESSION_TITLE_MAX_CHARS} 个字符，当前 {} 个", OPS_CHAT_SESSION_TITLE_MAX_CHARS + 1)
            })
        );

        // 3) 会话不存在（合法标题，但不存在的 id）
        let err = err_of(
            ops_chat_session_rename(app.state::<AppState>(), "not-exist".into(), "张三".into()).await,
        )
        .await;
        assert_eq!(
            serde_json::to_value(&err).unwrap(),
            serde_json::json!({ "code": 404, "msg": "运维会话不存在" })
        );
    }
}
