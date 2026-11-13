//! 渠道消息处理器
//!
//! 对应 Java: `ChatService` 的消息处理逻辑。
//!
//! 将入站渠道消息桥接到 `crab-chatagent` AI 引擎：
//! 复用 `stream_chat::build_chat_agent_only` 构建智能体，
//! AGUI 事件（思考/工具调用/文本增量/子智能体）通过 `ChannelEventSink`
//! 实时转发给渠道展示；同一条事件在 `build_chat_agent_only` 内还会补上 `questId`
//! 后 `emit("agui-event")` 给桌面前端，并写事件日志
//! （`commands/chat/stream_chat.rs:814-823`：先 emit 再写日志，**渠道会话同样执行**，
//! 可用 `event_record` 里该渠道会话的事件条数核对）。
//!
//! 除上述 AGUI 事件外，**本模块自己只发两个事件**（task-72）：
//! `/新会话` 成功时按既有前端契约推
//! - `ops_quest_created`（另带 `sessionKind`/`active`，前端据此不刷新即插入「激活中」的渠道会话）；
//! - `ops_session_title_updated`（被顶替的旧代际改名为历史名）。
//!
//! emit 失败只 WARN，**不影响会话切换**（事件仅用于前端 UI 同步）。
//! **`/新会话` 之外的入站刻意不 emit**：首次入站建行（`ensure_channel_session`）不发
//! `ops_quest_created` —— 前端已用「渠道入站必带 `questId` 的 AGUI 事件 → 未知 `questId` 对账」
//! 及「切页签/回到应用时的对账」覆盖该场景，再加一根 emit 属重复信号。

use async_trait::async_trait;
use crab_channels::{ChannelError, ChannelHandler, Result, UnifiedMessage};
use crab_storage::{EventRecordMapper, OpsChatSessionMapper, QuestInfoMapper};
use std::sync::Arc;
use tauri::Emitter;

use crate::commands::agent_init::{self, AgentInitContext, build_embedding_model};
use crate::commands::ops::{current_generation_for, historical_session_title};
use crate::commands::chat::ChatRequest;
use crate::commands::chat::stream_chat;
use crate::config::AgentRunData;
use crate::config::chat_agent_registry::ChatAgentHolder;

/// 渠道消息处理器（真实 AI 引擎实现）
///
/// 每个入站消息构建独立的 ChatAgent 运行，
/// 处理过程中的 AGUI 事件通过 sink 实时推给渠道。
pub struct AgentChannelHandler {
    app: tauri::AppHandle,
    run_data: AgentRunData,
}

impl AgentChannelHandler {
    pub fn new(app: tauri::AppHandle, run_data: AgentRunData) -> Self {
        Self { app, run_data }
    }
}

#[async_trait]
impl ChannelHandler for AgentChannelHandler {
    async fn handle_message(
        &self,
        msg: UnifiedMessage,
        sink: crab_channels::ChannelEventSink,
    ) -> Result<String> {
        let base_id = channel_session_key(&msg);
        // 入站必须落到该对端的**当前代际**会话：`/新会话` 之后的消息若仍写进上一条
        // （已归档）会话，用户在新会话里将看不到任何反应。
        let quest_id =
            resolve_current_channel_session_id(&self.run_data.ops_chat_session_mapper, &base_id)
                .await;
        let default_title = default_session_title(&msg.channel_name, &msg);
        tracing::info!(
            "[channel] 收到入站消息: channel={}, sender={}, group={}, quest_id={}, content_len={}",
            msg.channel_name,
            msg.sender_id,
            msg.group_id.as_deref().unwrap_or("-"),
            quest_id,
            msg.content.len()
        );

        // `/新会话` 指令拦截：位置**必须在 `ensure_channel_session` 与构建 ChatAgent
        // （LLM + 事件流）之前** —— 它只切换会话代际，不进 LLM、不写任何事件。
        // 确认回复由本函数返回，走正常出站路径 ⇒ task-65 的「缺 context_token 按 user_id 回落」
        // 同样覆盖这条回复。
        if is_new_session_command(&msg.content) {
            return Ok(match apply_new_session_command(
                &self.run_data.ops_chat_session_mapper,
                &self.run_data.quest_info_mapper,
                &self.run_data.event_record_mapper,
                &base_id,
                &default_title,
            )
            .await
            {
                Ok(outcome) => {
                    tracing::info!(
                        "[channel] /新会话: base={}, session={}, created={}, renamed={:?}, renamed_title={:?}",
                        base_id,
                        outcome.session_id,
                        outcome.created,
                        outcome.renamed,
                        outcome.renamed_title
                    );
                    // 复用既有两条事件把「新会话 + 旧会话改名」推给前端，否则左侧列表要等手动刷新
                    // （失败只 WARN：会话已切换成功，事件只是 UI 同步）
                    let events = plan_session_sync_events(
                        &outcome,
                        &default_title,
                        &crate::config::handler_context::ops_handlers::utils::now_string(),
                    );
                    if !events.is_empty() {
                        let results = emit_session_sync_events(&self.app, &events);
                        let names: Vec<&'static str> =
                            results.iter().map(|(name, _)| *name).collect();
                        let all_ok = results.iter().all(|(_, r)| r.is_ok());
                        tracing::info!(
                            "[channel] /新会话: 已推送前端同步事件 count={}, names={:?}, all_ok={}",
                            results.len(),
                            names,
                            all_ok
                        );
                    }
                    NEW_SESSION_CONFIRMATION.to_string()
                }
                Err(e) => {
                    // 不静默、也不谎报成功：明确告知本次未切换会话并留 ERROR 日志
                    tracing::error!(
                        "[channel] /新会话 处理失败（会话未切换）: base={base_id}, error={e}"
                    );
                    NEW_SESSION_FAILED_REPLY.to_string()
                }
            });
        }

        // 会话可见化（A 档）：**首个**入站就补 quest_info + ops_chat_session 两行（同 id 绑定，
        // 与 `ops_chat_session_create` 同一约定），此后每次入站只推进 update_time。
        // 标题只在「新建那一刻」写默认值 —— 已存在的会话**绝不重写 title**，否则用户改的备注名会被覆盖。
        // 写库失败不阻断消息处理（那会变成用户眼里的「发了没回复」），但必须留下可查日志。
        match ensure_channel_session(
            &self.run_data.ops_chat_session_mapper,
            &self.run_data.quest_info_mapper,
            &quest_id,
            &default_title,
        )
        .await
        {
            Ok(true) => tracing::info!(
                "[channel] 已创建渠道会话（会话列表可见）: quest_id={quest_id}, title={default_title}"
            ),
            Ok(false) => tracing::debug!(
                "[channel] 渠道会话已存在，仅推进 update_time（不改标题）: quest_id={quest_id}"
            ),
            Err(e) => tracing::error!(
                "[channel] 渠道会话行写入失败（会话列表可能看不到该对话）: quest_id={quest_id}, error={e}"
            ),
        }

        // 同一渠道同时只允许一个运行实例；并发检查 + stop_flag 占位在同一锁内完成
        // 锁顺序固定为 chat_stop_flags → chat_agent_registry，不得反向获取
        {
            let mut flags = self.run_data.chat_stop_flags.lock().await;
            // 注册表同时保存运行与暂停实例；暂停需要人工处理，单纯等待不会结束。
            if let Some(agent) = self.run_data.chat_agent_registry.get(&quest_id).await {
                if agent.is_awaiting_user_input() {
                    return Ok(channel_pause_reply(&agent).await.to_string());
                }
                return Ok("智能体正在运行中，请等待完成后再试".to_string());
            }
            if flags.contains_key(&quest_id) {
                return Ok("智能体正在运行中，请等待完成后再试".to_string());
            }
            flags.insert(quest_id.clone(), std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)));
        }

        // 渠道入站统一使用单运维智能体与默认工作空间
        let agent_id = crate::config::DEFAULT_AGENT_ID.to_string();
        let req = ChatRequest {
            content: msg.content.clone(),
            files: None,
            quest_id: quest_id.clone(),
            model: None,
            model_type: None,
        };

        // 1. 构建 ChatAgent + Runtime（事件经 sink 转发到渠道）
        let (chat_agent, runtime, conversation_id) = match stream_chat::build_chat_agent_only(
            self.app.clone(),
            &self.run_data,
            &req,
            None,
            None,
            Some(sink),
            None,
        )
        .await
        {
            Ok(v) => v,
            Err(e) => {
                self.run_data.chat_stop_flags.lock().await.remove(&quest_id);
                return Err(ChannelError::Other(e));
            }
        };

        // 2. 首次启动初始化（图谱 + 内置技能 + 默认配置回填）
        let embedding_model = build_embedding_model(&self.run_data.system_config_mapper).await;
        let init_ctx = AgentInitContext {
            app_metadata_mapper: self.run_data.app_metadata_mapper.clone(),
            system_config_mapper: self.run_data.system_config_mapper.clone(),
            kg_entities_mapper: self.run_data.kg_entities_mapper.clone(),
            kg_entity_content_mapper: self.run_data.kg_entity_content_mapper.clone(),
            kg_relations_mapper: self.run_data.kg_relations_mapper.clone(),
            skill_mapper: self.run_data.skill_mapper.clone(),
            skill_resource_mapper: self.run_data.skill_resource_mapper.clone(),
            data_dir: self.run_data.data_dir.clone(),
            resource_dir: self.run_data.resource_dir.clone(),
        };
        agent_init::initialize_agent(&init_ctx, embedding_model.as_ref()).await;

        // 3. 注册到 ChatAgentRegistry
        self.run_data.chat_agent_registry.register(
            quest_id.clone(),
            ChatAgentHolder {
                agent: chat_agent.clone(),
                agent_id: agent_id.clone(),
                conversation_id: conversation_id.clone(),
                sub_agent_manager: runtime.sub_agent_manager(),
            },
        ).await;

        tracing::info!(
            "[channel] 开始运行智能体 agent_id={}, conversation_id={}",
            agent_id,
            conversation_id
        );

        // 4. 运行 ReAct 循环
        let result = runtime
            .run_agent(&chat_agent, &conversation_id, &msg.content, vec![])
            .await;

        tracing::info!(
            "[channel] 智能体本轮退出: quest_id={}, agent_id={}, awaiting_user_input={}, suspended={}, result_len={}",
            quest_id,
            agent_id,
            chat_agent.is_awaiting_user_input(),
            chat_agent.is_suspended(),
            result.len()
        );

        // 暂停时引擎可能返回空字符串；明确说明恢复方式，避免渠道显示「（无回复）」。
        let result = if chat_agent.is_awaiting_user_input() {
            let notice = channel_pause_reply(&chat_agent).await;
            if result.trim().is_empty() {
                notice.to_string()
            } else {
                format!("{result}\n\n{notice}")
            }
        } else if result.trim().is_empty() && chat_agent.is_suspended() {
            "任务已挂起，正在等待子任务完成或工具权限确认，请在桌面端的对应渠道会话中查看进度；也可发送 /新会话 开始新对话。".to_string()
        } else {
            result
        };

        // 5. 清理 stop_flag（含暂停保留 registry 的情况）
        {
            let mut flags = self.run_data.chat_stop_flags.lock().await;
            flags.remove(&quest_id);
        }
        // 注销智能体（等待用户输入/权限确认时保留在注册表）
        if let Some(agent) = self.run_data.chat_agent_registry.get(&quest_id).await {
            if !agent.is_awaiting_user_input() {
                self.run_data.chat_agent_registry.unregister(&quest_id).await;
            }
        } else {
            self.run_data.chat_agent_registry.unregister(&quest_id).await;
        }

        Ok(result)
    }
}

/// 兼容已暂停的旧渠道会话；不把渠道普通追问当作工具执行许可。
async fn channel_pause_reply(agent: &crab_chatagent::ChatAgent) -> &'static str {
    if !agent.pending_permission_all_resolved().await {
        "当前任务正在等待工具权限确认，请在桌面端的对应渠道会话中确认或拒绝；也可发送 /新会话 开始新对话。"
    } else {
        "当前任务正在等待回答，请在桌面端的对应渠道会话中提交回答；也可发送 /新会话 开始新对话。"
    }
}

// ─── 渠道会话：键 / 默认标题 / 会话行落地 ─────────────────────

/// 对端短标识保留的字符数（默认标题用）
const PEER_SHORT_CHARS: usize = 6;

/// 渠道会话键（同时用作 `quest_id`）
///
/// 一个渠道**不再**共用一个 quest：每个联系人/群一个稳定会话。否则同一渠道下所有联系人
/// 共享同一段上下文（甲说的话会进乙的上下文），会话列表里也只有一条「channel-weixin」
/// 看不出对话对象是谁。
/// - 群聊：用 `group_id`（同群不同人 → 同一会话）
/// - 单聊：用 `sender_id`
fn channel_session_key(msg: &UnifiedMessage) -> String {
    format!("channel-{}-{}", msg.channel_name, channel_peer_id(msg))
}

/// 会话对端标识：群 ID 优先，其次发送者 ID（空值降级）
fn channel_peer_id(msg: &UnifiedMessage) -> &str {
    msg.group_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| msg.sender_id.trim())
}

/// 渠道中文名（默认会话标题用）
fn channel_label(channel_name: &str) -> &str {
    match channel_name {
        "weixin" => "微信",
        "wecom" => "企业微信",
        "feishu" => "飞书",
        other => other,
    }
}

/// 默认会话标题：`{渠道中文名} · {对端短标识}`（如「微信 · o9cq80…」）
///
/// 网关不提供昵称（`WeixinMessage` 无 nick/nickname 字段，已核实），只能用对端 ID：
/// 去掉 `@domain` 后缀、最多取前 [`PEER_SHORT_CHARS`] 个字符并加省略号，避免长 ID 撑爆列表。
/// 用户想要可读名称就用会话列表的「重命名」写备注名，此后入站不会覆盖（见 [`ensure_channel_session`]）。
fn default_session_title(channel_name: &str, msg: &UnifiedMessage) -> String {
    let peer = channel_peer_id(msg);
    let stem = peer.split('@').next().unwrap_or(peer);
    let short: String = stem.chars().take(PEER_SHORT_CHARS).collect();
    let ellipsis = if stem.chars().count() > PEER_SHORT_CHARS {
        "…"
    } else {
        ""
    };
    format!("{} · {}{}", channel_label(channel_name), short, ellipsis)
}

/// 确保渠道会话在「会话列表」中可见，返回是否**新建**
///
/// - 不存在：插 `quest_info` + `ops_chat_session` 两行（同 id 绑定，与 `ops_chat_session_create`
///   同一约定）并写默认标题；
/// - 已存在：只 `touch_update_time`，**绝不改 title** —— 这是用户备注名能被保留的前提。
async fn ensure_channel_session(
    session_mapper: &Arc<dyn OpsChatSessionMapper>,
    quest_mapper: &Arc<dyn QuestInfoMapper>,
    quest_id: &str,
    title: &str,
) -> std::result::Result<bool, crab_storage::StorageError> {
    if session_mapper.get_by_id(quest_id).await?.is_some() {
        session_mapper.touch_update_time(quest_id).await?;
        return Ok(false);
    }
    // ops_chat_session.id == quest_info.id（与 ops_chat_session_create 一致）
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    quest_mapper
        .insert(&crab_storage::QuestInfoPo {
            id: quest_id.to_string(),
            name: title.to_string(),
            quest_type: None,
            model_code: None,
            model_type: None,
            create_time: Some(now.clone()),
        })
        .await?;
    session_mapper
        .insert(&crab_storage::OpsChatSessionPo {
            id: quest_id.to_string(),
            title: title.to_string(),
            server_ids: String::new(),
            datasource_ids: String::new(),
            archived: false,
            create_time: Some(now.clone()),
            update_time: Some(now),
        })
        .await?;
    Ok(true)
}

/// `/新会话` 指令的**逐字**确认（渠道内回给用户；改动必须同步单测）
///
/// 用户口径更正：`/新会话` **不自动归档**旧会话（历史会话只改名、保持可见，
/// 归档交由用户在 UI 里操作），故文案不含「已归档」。
pub(crate) const NEW_SESSION_CONFIRMATION: &str = "已开启新会话。";

/// `/新会话` 失败时的回复：不得与成功文案混用（不静默，也不谎报成功）
pub(crate) const NEW_SESSION_FAILED_REPLY: &str = "开启新会话失败，请稍后重试。";

/// 事件名：**既有契约**（前端 `front/src/views/ops/stores/chat/events.ts` 已按名监听），
/// 改名即破坏前后端对接 —— 有单测锁死字面量
pub(crate) const EVENT_QUEST_CREATED: &str = "ops_quest_created";
/// 事件名：**既有契约**（前端监听后就地改会话标题），同上
pub(crate) const EVENT_SESSION_TITLE_UPDATED: &str = "ops_session_title_updated";

/// 待推送的前端同步事件（纯数据，便于定点断言 wire 形状）
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SessionSyncEvent {
    /// 事件名（沿用既有契约，不新增事件类型）
    pub name: &'static str,
    /// camelCase 载荷（与既有 `ops_quest_created` 发射点同风格）
    pub payload: serde_json::Value,
}

/// 规划 `/新会话` 成功后要推给前端的事件（纯函数）
///
/// **为什么复用既有事件而不是让前端轮询**：`ops_chat_session_list` 只在 `init`/搜索时拉取，
/// 而 `/新会话` 发生在渠道内（前端没有任何用户动作可触发刷新）⇒ 必须由后端推。
///
/// - **新建代际** → `ops_quest_created`：前端 `onQuestCreated` 实时插入会话列表，
///   且对已存在的 id 幂等跳过（重复推送不会插出重复行）。额外带
///   `sessionKind = "channel"` 与 `active = true`（**可选字段**，向后兼容、老前端忽略即可）：
///   让插进来的这条自带「激活中」标识、UI 不误给归档入口（服务端 `archive_guard` 始终权威，
///   即使前端滞后也不会有数据风险）。
/// - **旧代际改名** → `ops_session_title_updated`：前端就地改标题（该行本就在列表里）。
/// - **复用路径**（当前会话为空、既未新建也未改名）→ 空 vec：前端无需任何同步。
pub(crate) fn plan_session_sync_events(
    outcome: &NewSessionOutcome,
    default_title: &str,
    create_time: &str,
) -> Vec<SessionSyncEvent> {
    let mut events = Vec::new();
    if outcome.created {
        let title = if outcome.session_title.trim().is_empty() {
            default_title
        } else {
            outcome.session_title.as_str()
        };
        events.push(SessionSyncEvent {
            name: EVENT_QUEST_CREATED,
            payload: serde_json::json!({
                "questId": outcome.session_id,
                "title": title,
                // 渠道会话没有任务类型（前端按"非字符串"即视为 undefined）
                "questType": serde_json::Value::Null,
                "serverIds": Vec::<String>::new(),
                "datasourceIds": Vec::<String>::new(),
                "createTime": create_time,
                "sessionKind": "channel",
                "active": true,
            }),
        });
    }
    if let (Some(renamed_id), Some(renamed_title)) =
        (outcome.renamed.as_deref(), outcome.renamed_title.as_deref())
    {
        events.push(SessionSyncEvent {
            name: EVENT_SESSION_TITLE_UPDATED,
            payload: serde_json::json!({
                "sessionId": renamed_id,
                "title": renamed_title,
            }),
        });
    }
    events
}

/// 推送事件；**失败只 WARN，绝不让 `/新会话` 失败**（事件只是前端 UI 同步，
/// 会话数据已在 `apply_new_session_command` 落库完成）
///
/// 返回每条事件的发送结果，供单测断言"各发一次"。
pub(crate) fn emit_session_sync_events<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    events: &[SessionSyncEvent],
) -> Vec<(&'static str, tauri::Result<()>)> {
    events
        .iter()
        .map(|event| {
            let result = app.emit(event.name, event.payload.clone());
            if let Err(e) = &result {
                // 与既有 `[ops] 推送新建 quest 会话事件失败` 同口径（同一 desktop.log 落盘）
                tracing::warn!(
                    event = event.name,
                    error = %e,
                    "[channel] /新会话: 推送会话同步事件失败（会话已切换，仅前端列表未即时刷新）"
                );
            }
            (event.name, result)
        })
        .collect()
}

/// `/新会话` 指令识别：**trim 后完全等于** `/新会话`（大小写不敏感）
///
/// 刻意不做前缀/模糊匹配：`/新会话x`、`/新会话 现在开`、多行正文都不算指令，
/// 避免把用户正文误吞成指令（反例见单测）。
pub(crate) fn is_new_session_command(text: &str) -> bool {
    text.trim().eq_ignore_ascii_case("/新会话")
}

/// `/新会话` 的执行计划（纯函数，便于定点单测）
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum NewSessionPlan {
    /// 当前会话为空 → 直接复用（不新建、不改名）：连续两次 `/新会话` 不会堆叠空会话
    Reuse { current_id: String },
    /// 新建 `new_id`；`rename` 非空时把旧会话改名为历史名（**不归档**）
    Create {
        new_id: String,
        rename: Option<String>,
        title: String,
    },
}

/// 依据「当前代际会话」规划 `/新会话`（纯函数）
///
/// - 无当前会话 → 新建基础会话（id = `base`，即历史口径的 N=0，不写 `-g1`）；
/// - 有当前会话且**已有内容** → 把旧会话改名为历史名（`archived` 保持 **0**），
///   新建 `base-g{N+1}`（N 单调递增）；
/// - 有当前会话但**为空** → 复用，不新建、不改名；
/// - 新会话标题：沿用当前会话标题（用户改的备注名如「我的微信」在新代际延续），
///   当前会话无标题时回退 `default_title`。
///
/// 「只改名不归档」的依据（用户口径）：「新创建会话后，历史会话自动重命名」+
/// 「某个渠道只有一个会话时不能归档，**其他历史会话可以归档**」——要能归档，
/// 历史会话就必须默认可见。
pub(crate) fn plan_new_session(
    base: &str,
    current: Option<(&str, u64, &str, bool)>,
    default_title: &str,
) -> NewSessionPlan {
    match current {
        None => NewSessionPlan::Create {
            new_id: base.to_string(),
            rename: None,
            title: default_title.to_string(),
        },
        Some((id, _, _, false)) => NewSessionPlan::Reuse {
            current_id: id.to_string(),
        },
        Some((id, n, title, true)) => NewSessionPlan::Create {
            new_id: format!("{base}-g{}", n + 1),
            rename: Some(id.to_string()),
            title: if title.trim().is_empty() {
                default_title.to_string()
            } else {
                title.to_string()
            },
        },
    }
}

/// `/新会话` 的执行结果（供日志与单测断言）
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct NewSessionOutcome {
    /// 切换后（或复用）的会话 id
    pub session_id: String,
    /// 切换后（或复用）会话的标题（推送前端事件要用）
    pub session_title: String,
    /// 是否真的新建了会话
    pub created: bool,
    /// 被改名为历史名的旧会话 id（无可改时 None）
    pub renamed: Option<String>,
    /// 旧会话改名后的标题（供日志/单测/真机锚点）
    pub renamed_title: Option<String>,
}

/// 解析该对端「当前代际」的会话 id：`-gN` 里 N 最大者；无代际时回退基础 id
///
/// 同一渠道的入站是**单循环**顺序处理，跨渠道的对端各不相同；仍按「先查询、再取最大代际」
/// 的确定性口径解析。极端并发下若两路同时新建同一代际，主键约束会让后者插入失败并留下
/// ERROR 日志（不会产生重复行）。
async fn resolve_current_channel_session_id(
    session_mapper: &Arc<dyn OpsChatSessionMapper>,
    base: &str,
) -> String {
    match session_mapper.select_all().await {
        Ok(sessions) => current_generation_for(&sessions, base)
            .map(|(id, _)| id.to_string())
            .unwrap_or_else(|| base.to_string()),
        Err(e) => {
            tracing::warn!("[channel] 解析当前代际渠道会话失败，回退基础 id: base={base}, error={e}");
            base.to_string()
        }
    }
}

/// 执行 `/新会话`：定位当前代际 → 按内容规划 → 旧代际改名为历史名 / 新建新代际
///
/// **不写任何事件、不调用 LLM**：只读写 `ops_chat_session` / `quest_info`，
/// 对 `event_record` 只做「当前会话是否已有内容」的只读存在性查询（limit=1）。
/// 旧会话**只改名（`archived` 保持 0）不归档**：历史会话必须默认可见，
/// 用户才能在 UI 里自行归档「其他历史会话」。
pub(crate) async fn apply_new_session_command(
    session_mapper: &Arc<dyn OpsChatSessionMapper>,
    quest_mapper: &Arc<dyn QuestInfoMapper>,
    event_mapper: &Arc<dyn EventRecordMapper>,
    base: &str,
    default_title: &str,
) -> std::result::Result<NewSessionOutcome, crab_storage::StorageError> {
    let sessions = session_mapper.select_all().await?;
    let current = current_generation_for(&sessions, base);
    let current_id = current.map(|(id, _)| id);
    let current_title = current_id
        .and_then(|id| sessions.iter().find(|po| po.id == id))
        .map(|po| po.title.as_str())
        .unwrap_or("");
    // 「已有内容」= 该会话已有事件：只取 1 条做存在性判断，不拉全量
    let has_content = match current_id {
        Some(id) => !event_mapper.select_by_quest(id, 1).await?.is_empty(),
        None => false,
    };
    // 旧会话被顶替的时刻（本地时区，写进历史后缀，用户可见）
    let superseded_at = chrono::Local::now().format("%m-%d %H:%M").to_string();
    match plan_new_session(
        base,
        current.map(|(id, n)| (id, n, current_title, has_content)),
        default_title,
    ) {
        NewSessionPlan::Reuse { current_id } => Ok(NewSessionOutcome {
            session_id: current_id,
            session_title: current_title.to_string(),
            created: false,
            renamed: None,
            renamed_title: None,
        }),
        NewSessionPlan::Create {
            new_id,
            rename,
            title,
        } => {
            // 旧会话**只改名为历史名、不归档**（`archived` 保持 0）
            let mut renamed_title = None;
            if let Some(old_id) = rename.as_deref() {
                let old_title = sessions
                    .iter()
                    .find(|po| po.id == old_id)
                    .map(|po| po.title.clone())
                    .unwrap_or_default();
                let historical = historical_session_title(&old_title, &superseded_at);
                if let Some(mut po) = sessions.iter().find(|po| po.id == old_id).cloned() {
                    po.title = historical.clone();
                    session_mapper.update(&po).await?;
                }
                // quest_info.name 与会话标题同步（与 `ops_chat_session_rename` 同一口径）；
                // 旧数据可能没有 quest_info 行（`update_name` 对缺失行报错），不阻断改名、留 WARN
                if let Err(e) = quest_mapper.update_name(old_id, &historical).await {
                    tracing::warn!(
                        "[channel] /新会话: quest_info.name 同步失败（会话标题已改）: id={old_id}, error={e}"
                    );
                }
                renamed_title = Some(historical);
            }
            let created =
                ensure_channel_session(session_mapper, quest_mapper, &new_id, &title).await?;
            Ok(NewSessionOutcome {
                session_id: new_id,
                session_title: title,
                created,
                renamed: rename,
                renamed_title,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crab_storage::{DbPool, OpsChatSessionMapperImpl, QuestInfoMapperImpl};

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

    const EVENT_TABLES_DDL: &str = r#"
        CREATE TABLE IF NOT EXISTS `event_record` (
            `id` VARCHAR(60) PRIMARY KEY,
            `event_type` VARCHAR(60) NOT NULL,
            `agent_type` VARCHAR(30) NOT NULL DEFAULT 'main',
            `conversation_id` VARCHAR(60),
            `agent_phase` VARCHAR(30),
            `visibility` VARCHAR(30),
            `payload` TEXT,
            `sequence_no` INTEGER DEFAULT 0,
            `quest_id` VARCHAR(60),
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
    "#;

    /// 三 mapper 共用同一内存库（`/新会话` 需要事件表判断「当前会话是否已有内容」）
    async fn test_mappers_with_events() -> (
        Arc<dyn OpsChatSessionMapper>,
        Arc<dyn QuestInfoMapper>,
        Arc<dyn EventRecordMapper>,
    ) {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(TABLES_DDL)?;
            conn.execute_batch(EVENT_TABLES_DDL)?;
            Ok(())
        })
        .await
        .unwrap();
        (
            Arc::new(OpsChatSessionMapperImpl::new(db.clone())),
            Arc::new(QuestInfoMapperImpl::new(db.clone())),
            Arc::new(crab_storage::EventRecordMapperImpl::new(db.clone())),
        )
    }

    async fn insert_event(event_mapper: &Arc<dyn EventRecordMapper>, quest_id: &str) {
        event_mapper
            .insert(&crab_storage::EventRecordPo {
                id: uuid::Uuid::new_v4().to_string(),
                event_type: "TEXT_MESSAGE_CONTENT".to_string(),
                agent_type: "main".to_string(),
                conversation_id: None,
                agent_phase: Some("OUTPUT".to_string()),
                visibility: Some("SHOW".to_string()),
                payload: Some("{}".to_string()),
                sequence_no: 1,
                quest_id: Some(quest_id.to_string()),
                create_time: Some("2026-10-21 14:00:00".to_string()),
            })
            .await
            .unwrap();
    }

    async fn test_mappers() -> (Arc<dyn OpsChatSessionMapper>, Arc<dyn QuestInfoMapper>) {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            conn.execute_batch(TABLES_DDL)?;
            Ok(())
        })
        .await
        .unwrap();
        (
            Arc::new(OpsChatSessionMapperImpl::new(db.clone())),
            Arc::new(QuestInfoMapperImpl::new(db)),
        )
    }

    fn inbound(channel: &str, sender: &str, group: Option<&str>) -> UnifiedMessage {
        UnifiedMessage {
            channel_name: channel.to_string(),
            agent_id: "default".to_string(),
            content: "你好".to_string(),
            sender_id: sender.to_string(),
            group_id: group.map(str::to_string),
            msg_id: "m1".to_string(),
            files: vec![],
        }
    }

    /// 会话键按「联系人 / 群」拆分：同渠道不同人不再是同一个 quest
    #[test]
    fn session_key_is_per_contact_and_per_group() {
        let a = channel_session_key(&inbound("weixin", "alice@im.wechat", None));
        let b = channel_session_key(&inbound("weixin", "bob@im.wechat", None));
        assert_ne!(a, b, "同渠道不同联系人不得共用一个 quest（否则上下文互相串）");
        assert_eq!(a, "channel-weixin-alice@im.wechat");
        // 群聊：用群 ID，同一群里不同人 → 同一会话
        let g1 = channel_session_key(&inbound("weixin", "alice@im.wechat", Some("G123")));
        let g2 = channel_session_key(&inbound("weixin", "bob@im.wechat", Some("G123")));
        assert_eq!(g1, g2, "同群不同人必须进同一会话");
        assert_eq!(g1, "channel-weixin-G123");
        // 空白 group_id 不得当成群（降级到 sender）
        let blank = channel_session_key(&inbound("weixin", "alice@im.wechat", Some("   ")));
        assert_eq!(blank, a);
    }

    /// 默认标题：渠道中文名 + 对端短标识（不含公司/厂商专有名）
    #[test]
    fn default_title_uses_channel_label_and_short_peer() {
        assert_eq!(
            default_session_title("weixin", &inbound("weixin", "o9cq806ubhfU8X7uRG0qKdS1p1Ts@im.wechat", None)),
            "微信 · o9cq80…"
        );
        // 短 ID 不加省略号
        assert_eq!(
            default_session_title("weixin", &inbound("weixin", "abc", None)),
            "微信 · abc"
        );
        // 群聊用群 ID（同样截断）
        assert_eq!(
            default_session_title("weixin", &inbound("weixin", "alice@im.wechat", Some("G1234567890"))),
            "微信 · G12345…"
        );
        assert_eq!(channel_label("wecom"), "企业微信");
        assert_eq!(channel_label("feishu"), "飞书");
    }

    /// 首个入站建两行（quest_info + ops_chat_session 同 id），第二次入站只推进 update_time
    #[tokio::test]
    async fn first_inbound_creates_rows_then_only_touches_update_time() {
        let (sessions, quests) = test_mappers().await;
        let key = "channel-weixin-alice@im.wechat";
        let title = "微信 · alice…";

        assert!(
            ensure_channel_session(&sessions, &quests, key, title).await.unwrap(),
            "首次入站应新建会话行"
        );
        let created = sessions.get_by_id(key).await.unwrap().expect("会话行必须存在");
        assert_eq!(created.title, title);
        assert!(!created.archived);
        let quest = quests.get_by_id(key).await.unwrap().expect("quest_info 必须同 id 存在");
        assert_eq!(quest.name, title, "quest_info.name 应与默认标题一致");
        let first_update = created.update_time.clone();

        // 第二次入站：不新建、不改标题，只推进 update_time
        assert!(
            !ensure_channel_session(&sessions, &quests, key, "另一个标题").await.unwrap(),
            "已存在的会话不得重复新建"
        );
        let after = sessions.get_by_id(key).await.unwrap().expect("会话行仍在");
        assert_eq!(after.title, title, "入站不得重写标题");
        assert!(
            after.update_time.as_deref().unwrap_or("") >= first_update.as_deref().unwrap_or(""),
            "update_time 必须推进（或至少不回退）"
        );
    }

    /// **备注名回归**：用户改名后再入站，标题必须仍是用户改过的（不得被默认标题覆盖）
    #[tokio::test]
    async fn existing_title_is_never_overwritten_by_inbound() {
        let (sessions, quests) = test_mappers().await;
        let key = "channel-weixin-alice@im.wechat";
        ensure_channel_session(&sessions, &quests, key, "微信 · alice…")
            .await
            .unwrap();

        // 用户备注名（等价于 ops_chat_session_rename 的效果）
        let mut po = sessions.get_by_id(key).await.unwrap().unwrap();
        po.title = "张三".to_string();
        sessions.update(&po).await.unwrap();

        // 再入站
        ensure_channel_session(&sessions, &quests, key, "微信 · alice…")
            .await
            .unwrap();
        let after = sessions.get_by_id(key).await.unwrap().unwrap();
        assert_eq!(after.title, "张三", "备注名必须保留：入站只能推进 update_time");
    }

    /// 指令识别：trim 后完全相等才认（`/新会话x` 等一律不认）
    #[test]
    fn new_session_command_requires_exact_trimmed_match() {
        assert!(is_new_session_command("/新会话"));
        assert!(is_new_session_command("  /新会话 "), "首尾空白要 trim");
        assert!(is_new_session_command("/新会话\n"));
        assert!(is_new_session_command("\t/新会话\t"));
        // 反例：不得模糊匹配
        assert!(!is_new_session_command("/新会话x"));
        assert!(!is_new_session_command("/新会话 现在开"));
        assert!(!is_new_session_command("请执行 /新会话"));
        assert!(!is_new_session_command("/新会话\n第二行"));
        assert!(!is_new_session_command(""));
        assert!(!is_new_session_command("   "));
    }

    /// 规划：无会话→基础会话；空会话→复用；有内容→归档并递增代际；空标题→回退默认标题
    #[test]
    fn plan_new_session_covers_create_reuse_and_increment() {
        assert_eq!(
            plan_new_session("channel-weixin-a", None, "微信 · a"),
            NewSessionPlan::Create {
                new_id: "channel-weixin-a".to_string(),
                rename: None,
                title: "微信 · a".to_string(),
            }
        );
        assert_eq!(
            plan_new_session(
                "channel-weixin-a",
                Some(("channel-weixin-a-g1", 1, "我的微信", false)),
                "微信 · a"
            ),
            NewSessionPlan::Reuse {
                current_id: "channel-weixin-a-g1".to_string(),
            },
            "空会话复用，不新建"
        );
        assert_eq!(
            plan_new_session(
                "channel-weixin-a",
                Some(("channel-weixin-a-g1", 1, "我的微信", true)),
                "微信 · a"
            ),
            NewSessionPlan::Create {
                new_id: "channel-weixin-a-g2".to_string(),
                rename: Some("channel-weixin-a-g1".to_string()),
                title: "我的微信".to_string(),
            },
            "标题沿用备注名"
        );
        assert_eq!(
            plan_new_session(
                "channel-weixin-a",
                Some(("channel-weixin-a", 0, "", true)),
                "微信 · a"
            ),
            NewSessionPlan::Create {
                new_id: "channel-weixin-a-g1".to_string(),
                rename: Some("channel-weixin-a".to_string()),
                title: "微信 · a".to_string(),
            },
            "无标题回退默认；N=0 → g1"
        );
    }

    /// 真落库：旧会话**改名为历史名且不归档** + 新建 g1 + 第二次（当前为空）不新建 + 零事件写入
    #[tokio::test]
    async fn new_session_renames_previous_to_history_then_reuses_when_empty() {
        let (sessions, quests, events) = test_mappers_with_events().await;
        let base = "channel-weixin-alice@im.wechat";
        ensure_channel_session(&sessions, &quests, base, "我的微信")
            .await
            .unwrap();
        insert_event(&events, base).await; // 当前会话已有内容

        let first = apply_new_session_command(&sessions, &quests, &events, base, "微信 · alice")
            .await
            .unwrap();
        assert_eq!(first.session_id, format!("{base}-g1"));
        assert!(first.created);
        assert_eq!(first.renamed.as_deref(), Some(base));

        let old = sessions.get_by_id(base).await.unwrap().unwrap();
        assert!(
            !old.archived,
            "不得自动归档：历史会话必须默认可见，用户才能自行归档"
        );
        assert!(
            old.title.starts_with("我的微信（历史 "),
            "旧会话必须自动改名为历史名: {}",
            old.title
        );
        assert!(old.title.ends_with('）'), "后缀括号必须完整: {}", old.title);
        assert!(
            old.title.chars().count() <= 60,
            "标题总长受限: {} ({} 字)",
            old.title,
            old.title.chars().count()
        );
        assert_eq!(
            Some(old.title.clone()),
            first.renamed_title,
            "返回值须与落库标题一致（真机锚点用）"
        );

        let created = sessions.get_by_id(&first.session_id).await.unwrap().unwrap();
        assert_eq!(created.title, "我的微信", "新代际沿用备注名");
        assert!(!created.archived);

        // /新会话 不写任何事件（原事件按原 quest_id 只读保留）
        assert!(
            events
                .select_by_quest(&first.session_id, 100)
                .await
                .unwrap()
                .is_empty(),
            "/新会话 不得产生任何事件"
        );
        assert_eq!(events.select_by_quest(base, 100).await.unwrap().len(), 1);

        // 第二次：当前会话（g1）为空 → 复用，不新建、不改名
        let second = apply_new_session_command(&sessions, &quests, &events, base, "微信 · alice")
            .await
            .unwrap();
        assert_eq!(second.session_id, first.session_id);
        assert!(!second.created);
        assert!(second.renamed.is_none());
        assert!(second.renamed_title.is_none());
        let after = sessions.select_all().await.unwrap();
        assert_eq!(after.len(), 2, "不得堆叠空会话");
        let old_again = after.iter().find(|po| po.id == base).unwrap();
        assert_eq!(old_again.title, old.title, "复用路径不得再次改名（幂等）");
    }

    /// 事件名是**既有契约**（前端按名监听），改名即破坏前后端 —— 锁死字面量
    #[test]
    fn session_sync_event_names_are_frozen_contract() {
        assert_eq!(EVENT_QUEST_CREATED, "ops_quest_created");
        assert_eq!(EVENT_SESSION_TITLE_UPDATED, "ops_session_title_updated");
    }

    /// 事件规划：新建 → `ops_quest_created`（含本卡增强的 sessionKind/active）；改名 → `ops_session_title_updated`
    #[test]
    fn plan_session_sync_events_covers_create_and_rename() {
        let outcome = NewSessionOutcome {
            session_id: "channel-weixin-a-g1".to_string(),
            session_title: "我的微信".to_string(),
            created: true,
            renamed: Some("channel-weixin-a".to_string()),
            renamed_title: Some("我的微信（历史 10-21 16:06）".to_string()),
        };
        let events = plan_session_sync_events(&outcome, "微信 · a", "2026-10-21 16:06:02");
        assert_eq!(events.len(), 2, "新建 + 改名各一条");

        assert_eq!(events[0].name, EVENT_QUEST_CREATED);
        let created = &events[0].payload;
        assert_eq!(created["questId"], "channel-weixin-a-g1");
        assert_eq!(created["title"], "我的微信", "新会话沿用备注名");
        assert_eq!(
            created["questType"],
            serde_json::Value::Null,
            "渠道会话无任务类型"
        );
        assert_eq!(created["serverIds"], serde_json::json!([]));
        assert_eq!(created["datasourceIds"], serde_json::json!([]));
        assert_eq!(created["createTime"], "2026-10-21 16:06:02");
        // 本卡增强：前端据此显示「激活中」、不误给归档入口
        assert_eq!(created["sessionKind"], "channel");
        assert_eq!(created["active"], true);

        assert_eq!(events[1].name, EVENT_SESSION_TITLE_UPDATED);
        assert_eq!(
            events[1].payload,
            serde_json::json!({
                "sessionId": "channel-weixin-a",
                "title": "我的微信（历史 10-21 16:06）",
            }),
            "改名前缀事件的 wire 形状（前端 events.ts 按 sessionId/title 读取）"
        );
    }

    /// 标题为空时事件回退默认标题（与落库口径一致）
    #[test]
    fn plan_session_sync_events_falls_back_to_default_title() {
        let outcome = NewSessionOutcome {
            session_id: "channel-weixin-b-g1".to_string(),
            session_title: "   ".to_string(),
            created: true,
            renamed: None,
            renamed_title: None,
        };
        let events = plan_session_sync_events(&outcome, "微信 · b", "2026-10-21 16:06:02");
        assert_eq!(events.len(), 1, "只改名不新建时只有一条；此处只新建 → 一条");
        assert_eq!(events[0].payload["title"], "微信 · b");
        assert_eq!(events[0].payload["active"], true);
    }

    /// 复用路径：既未新建也未改名 → **不推任何事件**（避免前端插重复行/无谓刷新）
    #[test]
    fn plan_session_sync_events_is_empty_for_reuse() {
        let outcome = NewSessionOutcome {
            session_id: "channel-weixin-a".to_string(),
            session_title: "我的微信".to_string(),
            created: false,
            renamed: None,
            renamed_title: None,
        };
        assert!(plan_session_sync_events(&outcome, "微信 · a", "2026-10-21 16:06:02").is_empty());
    }

    /// 发射器：两条事件各发一次、顺序稳定（MockRuntime 下只断言调用与事件名，
    /// 不依赖真实事件投递 —— 投递由前端 `listen` 承担）
    #[test]
    fn emit_session_sync_events_sends_each_once() {
        let app = tauri::test::mock_builder()
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        let handle = app.handle().clone();
        let events = vec![
            SessionSyncEvent {
                name: EVENT_QUEST_CREATED,
                payload: serde_json::json!({ "questId": "channel-weixin-a-g1" }),
            },
            SessionSyncEvent {
                name: EVENT_SESSION_TITLE_UPDATED,
                payload: serde_json::json!({ "sessionId": "channel-weixin-a" }),
            },
        ];
        let results = emit_session_sync_events(&handle, &events);
        assert_eq!(results.len(), 2, "两条事件各发一次");
        assert_eq!(results[0].0, EVENT_QUEST_CREATED);
        assert_eq!(results[1].0, EVENT_SESSION_TITLE_UPDATED);
    }

    /// 入站路由：同级对端互不影响；无代际会话时用基础 id；别的对端不受牵连
    #[tokio::test]
    async fn current_generation_routes_per_peer_and_ignores_others() {
        let (sessions, quests) = test_mappers().await;
        let alice = "channel-weixin-alice@im.wechat";
        let bob = "channel-weixin-bob@im.wechat";
        ensure_channel_session(&sessions, &quests, alice, "Alice").await.unwrap();
        ensure_channel_session(&sessions, &quests, &format!("{alice}-g3"), "Alice g3")
            .await
            .unwrap();
        ensure_channel_session(&sessions, &quests, bob, "Bob").await.unwrap();

        assert_eq!(
            resolve_current_channel_session_id(&sessions, alice).await,
            format!("{alice}-g3"),
            "取 N 最大者"
        );
        assert_eq!(
            resolve_current_channel_session_id(&sessions, bob).await,
            bob,
            "无代际对端用基础 id"
        );
        assert_eq!(
            resolve_current_channel_session_id(&sessions, "channel-weixin-carol@im.wechat").await,
            "channel-weixin-carol@im.wechat",
            "无任何会话时回退基础 id"
        );
    }
}
