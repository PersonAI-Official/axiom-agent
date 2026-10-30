//! 服务器运维模式 Tauri 命令 — 阶段 2：服务器资产 CRUD + SSH 连接测试
//! 阶段 3：指标采集刷新 / 指标序列查询 / 告警列表
//! 阶段 7：审计分页 / 远程备份查询与直连恢复 / 场景模式读写 / 网关状态

use serde::{Deserialize, Serialize};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use tauri::Emitter;

use crate::commands::chat::{stream_chat, AgentUploadFile, ChatRequest};
use crate::config::chat_agent_registry::ChatAgentHolder;
use crate::config::ops_alert_report::QUEST_TYPE_ALERT_ANALYSIS;
use crate::config::{AppState, DEFAULT_AGENT_ID};
use crate::error::AppError;

mod backup_commands;
mod chat_commands;
mod helpers;
mod obs_source_commands;
mod resource_commands;
mod server_commands;

pub use backup_commands::*;
pub use chat_commands::*;
pub use helpers::*;
pub use obs_source_commands::*;
pub use resource_commands::*;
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
    /// 会话类型：`channel`（渠道对端会话）| `inspection`（定时巡检）| `normal`（其余，缺省）
    ///
    /// 判据见 [`session_kind_of`]；`inspection` 目前只能靠标题前缀（脆弱判据，替代方案见其注释）。
    pub session_kind: String,
    /// 是否为所属渠道对端的**当前代际**会话（仅渠道会话可能为 `true`；其余恒 `false`）
    pub active: bool,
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

/// 仪表盘趋势（近 60min/5min + 近 24h/2h 各 12 点）
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsOverviewTrendsVo {
    pub servers: Vec<i64>,
    pub datasources: Vec<i64>,
    pub alerts: Vec<i64>,
    pub reports: Vec<i64>,
    pub findings: Vec<i64>,
    pub online_bucket_seconds: i64,
    pub event_bucket_seconds: i64,
}

/// 默认会话标题（创建时占位，首条消息后自动替换）
const DEFAULT_SESSION_TITLE: &str = "新会话";

/// 标题生成 prompt：根据用户首条问题生成简短会话标题
const TITLE_GEN_PROMPT: &str = "请根据用户的问题生成一个简短的会话标题（不超过10个字，只输出标题文字，不要加引号或标点符号）：\n\n用户问题：{content}";

/// 渠道会话 id 前缀（`channel-{渠道}-{对端}`，见 `config::channel_handler::channel_session_key`）
pub(crate) const CHANNEL_SESSION_PREFIX: &str = "channel-";

/// 定时巡检会话标题前缀（触发处 `lib.rs`：`format!("[定时巡检] {task_name}")`）
///
/// ⚠️ 仅为**旧数据兜底**：`quest_type` 标记上线前创建的巡检 quest 没有类型标记，只能靠标题；
/// 新数据一律由 `run_ops_agent_quest_full` 写 [`QUEST_TYPE_INSPECTION`]（见 `session_kind_of`）。
pub(crate) const INSPECTION_TITLE_PREFIX: &str = "[定时巡检]";

/// 定时巡检 quest 的 `quest_info.quest_type` 标记（`operator == "agent-cron"`）
///
/// 这是会话列表 `sessionKind = "inspection"` 的**可靠判据**（标题前缀会因用户改名而失效）。
/// 与 [`crate::config::ops_alert_report::QUEST_TYPE_ALERT_ANALYSIS`]（"告警分析处理"）并列，
/// 两者都由自动任务写入 —— 但**前端「禁用输入」只认"告警分析处理"的等值比较**
/// （`front/src/views/ops/pages/ChatPage.vue:1259`、`stores/chat/index.ts:126`），
/// 故新增本标记不会改变任何前端既有行为。
pub(crate) const QUEST_TYPE_INSPECTION: &str = "定时巡检";

/// 会话标题上限（**必须**与 `chat_commands::OPS_CHAT_SESSION_TITLE_MAX_CHARS` 相等，
/// 有单测锁定二者一致）
pub(crate) const SESSION_TITLE_MAX_CHARS: usize = 60;

/// 历史会话标题的后缀起始标记（幂等判据用）
pub(crate) const HISTORICAL_TITLE_MARK: &str = "（历史 ";

/// 被顶替会话的历史标题：`{原标题}（历史 {MM-DD HH:mm}）`
///
/// 用户口径：「新创建会话后，历史会话自动重命名」。约定：
/// - **幂等**：原标题已含 `（历史 …）` 后缀形态时原样返回，重复 `/新会话` 不叠后缀；
/// - 总长 ≤ [`SESSION_TITLE_MAX_CHARS`] 个 **Unicode 字符**：超长时**只截断基底**，
///   后缀的括号与时刻必须完整保留（不得从尾部截掉后缀）；
/// - `superseded_at` 由调用方格式化为 `MM-DD HH:mm`（**本地时区**，用户可见）。
pub(crate) fn historical_session_title(original: &str, superseded_at: &str) -> String {
    let base = original.trim();
    if has_historical_title_suffix(base) {
        return base.to_string();
    }
    let suffix = format!("{HISTORICAL_TITLE_MARK}{superseded_at}）");
    let keep = SESSION_TITLE_MAX_CHARS.saturating_sub(suffix.chars().count());
    let truncated: String = base.chars().take(keep).collect();
    format!("{truncated}{suffix}")
}

/// 是否已带历史后缀（`…（历史 …）` 结尾且前面有基底）—— 幂等判据
pub(crate) fn has_historical_title_suffix(title: &str) -> bool {
    title.ends_with('）')
        && title
            .rfind(HISTORICAL_TITLE_MARK)
            .is_some_and(|pos| pos > 0 && title[pos..].ends_with('）'))
}

/// 归档被拒的**逐字**错误文案（契约冻结；前端 `invoke.ts` 解包后 `Error.message` 即此句）
pub(crate) const ARCHIVE_ACTIVE_CHANNEL_SESSION_MSG: &str =
    "激活中的渠道会话不能归档；如需开启新会话，请在渠道内发送 /新会话";

/// 解析渠道会话代际：`channel-x-y` → `("channel-x-y", 0)`；`channel-x-y-g3` → `("channel-x-y", 3)`
///
/// 只认**末尾**的 `-g{纯数字}`；其余（`-g`、`-gx`、非渠道 id）返回 `None`。
/// 已知格式歧义：对端 id 自身以 `-g{数字}` 结尾时会被解析成上一层的代际 —— 真实渠道对端
/// （`…@im.wechat` / `…@chatroom_…`）不会这样，故当前无影响。
pub(crate) fn channel_session_generation(id: &str) -> Option<(&str, u64)> {
    if !id.starts_with(CHANNEL_SESSION_PREFIX) {
        return None;
    }
    let Some(pos) = id.rfind("-g") else {
        return Some((id, 0));
    };
    let (base, suffix) = id.split_at(pos);
    let digits = &suffix[2..];
    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        digits.parse::<u64>().ok().map(|n| (base, n))
    } else {
        None
    }
}

/// 指定对端（基础 id `base`）的当前代际会话：(id, N)
///
/// 代际相同（如 `-g01` 与 `-g1` 并存，理论上被主键挡掉）时取 **id 字典序更大**者，
/// 保证结果确定、不依赖 `select_all` 的行序。
pub(crate) fn current_generation_for<'a>(
    sessions: &'a [crab_storage::OpsChatSessionPo],
    base: &str,
) -> Option<(&'a str, u64)> {
    let mut best: Option<(&str, u64)> = None;
    for po in sessions {
        let Some((b, n)) = channel_session_generation(&po.id) else {
            continue;
        };
        if b != base {
            continue;
        }
        let better = match best {
            None => true,
            Some((bid, bn)) => n > bn || (n == bn && po.id.as_str() > bid),
        };
        if better {
            best = Some((po.id.as_str(), n));
        }
    }
    best
}

/// 「当前代际」的渠道会话 id 集合（同一 `channel-{渠道}-{对端}` 里 N 最大者）
///
/// 列表（`active` 字段）与归档守卫（`archive_guard`）共用本函数 ⇒ 两边口径不可能不一致。
/// 非渠道会话一律不参与。
pub(crate) fn active_channel_session_ids(
    sessions: &[crab_storage::OpsChatSessionPo],
) -> std::collections::HashSet<String> {
    let mut bases: Vec<&str> = Vec::new();
    for po in sessions {
        if let Some((base, _)) = channel_session_generation(&po.id) {
            if !bases.contains(&base) {
                bases.push(base);
            }
        }
    }
    bases
        .into_iter()
        .filter_map(|b| current_generation_for(sessions, b).map(|(id, _)| id.to_string()))
        .collect()
}

/// 归档守卫（纯函数，便于定点单测）：`archived == true` 且目标是 active 渠道会话 → 拒绝
///
/// 理由：active 渠道会话是渠道入站消息的落点，归档它会让后续消息写进「已归档」的会话
/// （用户表现为「发了没回复」），必须明确报错而不是静默；开启新会话走渠道内 `/新会话`。
/// 恢复（`archived == false`）恒允许；非渠道会话与历史代际渠道会话行为不变。
pub(crate) fn archive_guard(
    id: &str,
    archived: bool,
    active: bool,
) -> std::result::Result<(), &'static str> {
    if archived && active && id.starts_with(CHANNEL_SESSION_PREFIX) {
        Err(ARCHIVE_ACTIVE_CHANNEL_SESSION_MSG)
    } else {
        Ok(())
    }
}

/// 会话类型判据（优先级自上而下）
///
/// 1. `channel`：id 以 `channel-` 开头（渠道会话 id 由 `channel_session_key` 生成，前缀唯一）；
/// 2. `inspection`：`quest_info.quest_type` **非空** —— 目前只有两类自动 quest 会写：
///    `"告警分析处理"`（`agent-auto` / `agent-report`）与 [`QUEST_TYPE_INSPECTION`]
///    （`"定时巡检"`，`agent-cron`）。**可靠判据**，用户改名不影响；
/// 3. `inspection`（**旧数据兜底**）：标题以 `[定时巡检]` 开头 —— 标记上线前的巡检 quest 没有
///    `quest_type`，只能靠标题；用户重命名后会退化为 `normal`（不会误判成别的类型）；
/// 4. 其余 `normal`。
///
/// 说明：告警分析类自动 quest 与定时巡检都归 `inspection`（前端「排查」页签），
/// 与用户「三页签」口径一致。
pub(crate) fn session_kind_of(id: &str, title: &str, quest_type: Option<&str>) -> &'static str {
    if id.starts_with(CHANNEL_SESSION_PREFIX) {
        "channel"
    } else if quest_type.is_some_and(|t| !t.trim().is_empty()) {
        "inspection"
    } else if title.starts_with(INSPECTION_TITLE_PREFIX) {
        "inspection"
    } else {
        "normal"
    }
}

fn session_to_vo(
    po: &crab_storage::OpsChatSessionPo,
    quest: Option<&crab_storage::QuestInfoPo>,
    active: bool,
) -> OpsChatSessionVo {
    // 标题回退（po.title 空 → quest.name）先算出来：`sessionKind` 的巡检判据要按**显示标题**判定
    let title = if po.title.is_empty() {
        quest.map(|q| q.name.clone()).unwrap_or_default()
    } else {
        po.title.clone()
    };
    let quest_type = quest.and_then(|q| q.quest_type.clone());
    let session_kind = session_kind_of(&po.id, &title, quest_type.as_deref()).to_string();
    OpsChatSessionVo {
        id: po.id.clone(),
        title,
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
        quest_type,
        archived: po.archived,
        session_kind,
        active,
        create_time: po
            .create_time
            .clone()
            .or_else(|| quest.and_then(|q| q.create_time.clone())),
        update_time: po.update_time.clone(),
    }
}

/// 以运维助手驱动一次对话（复用 stream_chat 管线）：
/// 校验会话存在 → 按会话派生独立的 ops 运行实例（白名单 / 审计归属互不共享）→ handle_stream_chat
async fn drive_ops_chat(
    app: tauri::AppHandle,
    state: &AppState,
    session_id: &str,
    operator: &str,
    content: &str,
    files: Option<Vec<AgentUploadFile>>,
    model_code: Option<String>,
    model_type: Option<String>,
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
    // 本次运行使用**独立的** handler 实例（上下文快照），不再写进程级全局上下文：
    // 并发运行（交互会话 / 告警自动排查 / 定时巡检）各持自己的白名单与审计归属，
    // 后启动的运行不会覆盖先启动运行的绑定，也不会把别人的服务器当成「当前绑定」。
    let run_handlers = state.ops_handlers.run_for(
        session_id,
        operator,
        allowed,
        allowed_datasources,
    );

    let req = ChatRequest {
        content: content.to_string(),
        files,
        quest_id: session_id.to_string(),
        model: model_code,
        model_type: model_type,
    };
    // 每次驱动对话都刷新会话 update_time：Quest 列表按它排序并显示相对时间，
    // 否则重启应用后时间退回到创建/改名时刻
    if let Err(e) = state
        .ops_chat_session_mapper
        .touch_update_time(session_id)
        .await
    {
        tracing::warn!(error = %e, "[ops] 刷新会话 update_time 失败");
    }
    // 运行实例随 AgentRunData 进入本轮智能体与工具；运行结束无需清理全局上下文
    // （旧实现的「运行结束守护任务 clear_context_if」会误清同一会话下一轮运行的上下文，
    //  已随全局上下文一并移除）。
    stream_chat::handle_stream_chat(app, state, req, Some(run_handlers)).await?;
    Ok(())
}

/// 驱动运维智能体完成一次任务（阶段 5 告警联动排查、阶段 6 定时巡检复用；完整版）
///
/// - `quest_id`：会话 ID；若 `ops_chat_session` 无此记录则同时创建 quest_info + 绑定（标题取 `title`）
/// - `operator`：审计操作人，自动排查传 'agent-auto'，定时巡检传 'agent-cron'，告警分析处理传 'agent-report'
/// - `server_ids`：创建会话时绑定的服务器 ID 列表（逗号分隔，无绑定传空串）；
///   'agent-report' 会话会以此作为白名单，智能体仅能操作/看到绑定的服务器
/// - `datasource_ids`：额外绑定数据源白名单（§10.6，逗号分隔，无绑定传空串）；
///   数据源告警排查（§5.3b）创建会话时绑定 `datasource_ids`（`server_ids` 传空串），
///   会话内数据源工具仅能操作绑定的数据源（空集 = 拒绝全部）。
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
        // 该类型 quest 执行时工具权限写死为全部直接执行（见 stream_chat::build_chat_agent_only）；
        // 定时巡检（agent-cron）标记为「定时巡检」—— 供会话列表 `sessionKind` 的**可靠判据**使用
        // （此前只能靠标题前缀 `[定时巡检]` 判定，用户改名即失效）。
        // 注：前端「禁用输入」只对 `"告警分析处理"` 做等值判断，新增本标记不改变其行为。
        let quest_type = if matches!(operator, "agent-auto" | "agent-report") {
            Some(QUEST_TYPE_ALERT_ANALYSIS.to_string())
        } else if operator == "agent-cron" {
            Some(QUEST_TYPE_INSPECTION.to_string())
        } else {
            None
        };
        state
            .quest_info_mapper
            .insert(&crab_storage::QuestInfoPo {
                id: quest_id.clone(),
                name: title.clone(),
                quest_type: quest_type.clone(),
                model_code: None,
                model_type: None,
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
    drive_ops_chat(app, state, &quest_id, operator, &content, None, None, None)
        .await
        .map_err(|e| e.to_string())
}

/// 续跑已有运维 quest（告警排查被应用重启中断后的「重新触发」）：
/// 从 short_term_memory 重建主会话上下文（销毁-重建，同 chat/resume 引擎），
/// 注入 ops 工具白名单上下文后发送 `content`（「继续」）驱动智能体续跑。
/// 与 drive_ops_chat 的差异：agent 构建时注入重建的 ChatContextManager 并保持原
/// conversation_id——重启后内存上下文已丢失，否则续跑消息将脱离原排查上下文。
pub(crate) async fn resume_ops_agent_quest(
    app: tauri::AppHandle,
    state: &AppState,
    quest_id: &str,
    operator: &str,
    content: &str,
) -> Result<(), String> {
    let session = state
        .ops_chat_session_mapper
        .get_by_id(quest_id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "运维会话不存在".to_string())?;
    state
        .quest_info_mapper
        .get_by_id(quest_id)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "运维会话对应的 quest 不存在".to_string())?;
    helpers::ensure_ops_assistant(state)
        .await
        .map_err(|e| e.to_string())?;

    // 定位主会话（parent_conversation_id 为空）最近一次的 conversation_id
    // （select_by_quest_id 按时间倒序，首条命中即最新）
    let recent = state
        .short_term_memory_mapper
        .select_by_quest_id(quest_id, 200)
        .await
        .map_err(|e| e.to_string())?;
    let conversation_id = recent
        .iter()
        .filter(|r| r.parent_conversation_id.is_none())
        .find_map(|r| r.conversation_id.clone())
        .ok_or_else(|| "排查会话无历史记录，无法续跑".to_string())?;
    let records = state
        .short_term_memory_mapper
        .select_by_conversation_id(&conversation_id)
        .await
        .map_err(|e| e.to_string())?;
    if records.is_empty() {
        return Err("排查会话无历史记录，无法续跑".to_string());
    }
    let messages = crate::commands::chat::message_convert::convert_to_ai_messages(records);
    let context_manager = crab_chatmodel::ChatContextManager::from_messages_with_conversation(
        messages,
        &conversation_id,
    );

    // 注入 ops 工具白名单上下文（重启后内存上下文已清空，白名单语义同 drive_ops_chat）：
    // 脚本/文件工具仅允许操作当前 quest 绑定的服务器/数据源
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
    let allowed_datasources =
        if matches!(operator, "agent" | "agent-report" | "agent-auto" | "agent-cron") {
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
    let mut run_data = state.extract_run_data();
    // 并发检查 + stop_flag 占位在同一锁内完成（同 run_chat_in_background，消除竞态空窗）
    {
        let mut flags = run_data.chat_stop_flags.lock().await;
        if flags.contains_key(quest_id) || run_data.chat_agent_registry.is_running(quest_id).await
        {
            return Err("智能体正在运行中，请等待完成或停止后再试".to_string());
        }
        flags.insert(quest_id.to_string(), Arc::new(AtomicBool::new(false)));
    }

    // 续跑同样使用独立的运行实例，与其它并发运行互不覆盖（见 drive_ops_chat）；
    // 并发检查通过后再登记，避免被拒绝的续跑覆盖该会话已登记的快照。
    run_data.ops_handlers = state.ops_handlers.run_for(
        quest_id,
        operator,
        allowed,
        allowed_datasources,
    );

    let req = ChatRequest {
        content: content.to_string(),
        files: None,
        quest_id: quest_id.to_string(),
        model: None,
        model_type: None,
    };
    // 追问队列：续跑期间复用该 quest 的队列占位（运行中追加的消息由循环入口排空），
    // 否则登记新队列——否则续跑期间发送会被并发检查拒绝（"智能体正在运行中"）
    let pending_queue = stream_chat::ensure_pending_queue(&run_data, quest_id).await;
    let built = stream_chat::build_chat_agent_only(
        app.clone(),
        &run_data,
        &req,
        Some(context_manager),
        Some(&conversation_id),
        None,
        Some(pending_queue.clone()),
    )
    .await;
    let (chat_agent, runtime, conversation_id) = match built {
        Ok(v) => v,
        Err(e) => {
            run_data.chat_stop_flags.lock().await.remove(quest_id);
            stream_chat::detach_pending_queue_if_empty(&run_data, quest_id).await;
            return Err(e);
        }
    };
    run_data
        .chat_agent_registry
        .register(
            quest_id.to_string(),
            ChatAgentHolder {
                agent: chat_agent.clone(),
                agent_id: DEFAULT_AGENT_ID.to_string(),
                conversation_id: conversation_id.clone(),
                sub_agent_manager: runtime.sub_agent_manager(),
            },
        )
        .await;

    // 后台运行 + 结束清理（同 run_chat_in_background 尾部语义：
    // 移除 stop_flag；askUser 暂停保留注册表供恢复，其余注销；
    // 暂停/挂起保留队列占位供恢复续跑排空，否则无未消费消息时摘除）
    {
        let flags = run_data.chat_stop_flags.clone();
        let registry = run_data.chat_agent_registry.clone();
        let pending_queues = run_data.chat_pending_messages.clone();
        let qid = quest_id.to_string();
        let content = content.to_string();
        tokio::spawn(async move {
            let _result = runtime
                .run_agent(&chat_agent, &conversation_id, &content, vec![])
                .await;
            flags.lock().await.remove(&qid);
            let paused = match registry.get(&qid).await {
                Some(agent) => agent.is_awaiting_user_input() || agent.is_suspended(),
                None => false,
            };
            if let Some(agent) = registry.get(&qid).await {
                if !agent.is_awaiting_user_input() {
                    registry.unregister(&qid).await;
                }
            } else {
                registry.unregister(&qid).await;
            }
            if !paused {
                let mut queues = pending_queues.lock().await;
                let empty = match queues.get(&qid) {
                    Some(queue) => queue.lock().await.is_empty(),
                    None => true,
                };
                if empty {
                    queues.remove(&qid);
                }
            }
        });
    }
    // 运行实例随 run_data 进入本轮智能体与工具；运行结束无需清理全局上下文
    // （旧实现的守护任务会误清同一会话下一轮运行的上下文，已随全局上下文移除）
    Ok(())
}
