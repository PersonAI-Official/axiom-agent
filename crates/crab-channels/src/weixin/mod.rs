//! 微信 Bot 协议模块
//!
//! 基于 `wx-aibot-rust-sdk` crate 封装，对应 Java `WeixinClientLifecycleClient`。
//!
//! SDK 已内置扫码登录、长轮询、发消息、输入态 API 及本地状态持久化，
//! 本层负责桥接 SDK 事件到 [`ChannelHandler`](crate::ChannelHandler)、
//! 管理输入态心跳、Token 失效处理与 QR 图片多格式解析。

pub mod client;
pub mod qr_decode;
pub mod qr_login;
pub mod typing;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::RwLock;

use crate::{ChannelError, ChannelHandler, ChannelInterface, Result, UnifiedMessage};
use crab_storage::ChannelMapper;

pub use client::{channel_enabled, WechatClientWrapper, WeixinConfig};
pub use typing::OutboundContext;

/// 游标失效后「重置游标 + 立即重拉」的最大连续次数，超过则转入长退避
const MAX_CURSOR_RESET_STREAK: u32 = 3;
/// 单次游标失效后的短退避（避免服务端连返 `{"ret":-1}` 时形成热循环）
const CURSOR_RESET_DELAY: Duration = Duration::from_secs(1);
/// 游标连续失效超限后的长退避
const CURSOR_RESET_BACKOFF: Duration = Duration::from_secs(30);

/// 会话失效（网关 `errcode=-14`）后的**有限**恢复尝试次数
///
/// 实测（2026-10-21 11:59:36 报 -14、12:00:07 渠道重建后即恢复，并在 12:01:58 成功收到
/// 用户消息）：该网关的 -14 并不总是「token 已死」的终态，也可能来自连接/会话态问题。
/// 因此只重建客户端重试 [`MAX_SESSION_RECOVERY_ATTEMPTS`] 次；仍失败才判终态失效，
/// 既避免「一次抖动就永久停轮询」，也避免无意义的重试风暴。
const MAX_SESSION_RECOVERY_ATTEMPTS: u32 = 1;
/// 会话失效后重建客户端前的短等待（给网关连接池一点收敛时间）
const SESSION_RECOVERY_DELAY: Duration = Duration::from_secs(2);

/// 凭证回落缓存的最大 `user_id` 条目数
///
/// `context_token`/`session_id` 是**会话级**凭证，按联系人记住最近一次非空值，
/// 供「网关后续消息不再下发凭证」时回落（见 [`merge_inbound_credentials`]）。
/// 这是短命会话数据：条目数超限就整体丢弃，下次从网关重新学习，避免无限增长。
const MAX_REMEMBERED_CREDENTIAL_USERS: usize = 64;

/// 游标连续失效时的处理策略
///
/// 返回 `(是否重置游标, 本轮退避时长)`：前 [`MAX_CURSOR_RESET_STREAK`] 次重置游标并短退避，
/// 之后不再重置（重置已证明无效）只做长退避，保证不会变成无间隔热循环。
fn cursor_reset_backoff(streak: u32) -> (bool, Duration) {
    if streak > MAX_CURSOR_RESET_STREAK {
        (false, CURSOR_RESET_BACKOFF)
    } else {
        (true, CURSOR_RESET_DELAY)
    }
}

/// 会话失效（`errcode=-14`）后的下一步动作
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SessionExpiryAction {
    /// 重建客户端后重试一次
    RetryAfterReinit,
    /// 判终态失效：清登录态、置失效标志、停止长轮询
    MarkExpired,
}

/// 由「本轮失效事件已用恢复次数」决定下一步动作
///
/// 纯函数：把「最多重试几次」这类策略从轮询循环里抽出来，便于回归测试。
pub(crate) fn session_expiry_action(attempts_used: u32) -> SessionExpiryAction {
    if attempts_used < MAX_SESSION_RECOVERY_ATTEMPTS {
        SessionExpiryAction::RetryAfterReinit
    } else {
        SessionExpiryAction::MarkExpired
    }
}

/// 置为**终态失效**：写类型化标志（供 UI / 桌面通知读取）并记录最近失败原因
///
/// 返回写好的用户可读文案，便于调用方直接打日志。
pub(crate) async fn mark_session_expired(
    session_expired: &AtomicBool,
    runtime_error: &RwLock<Option<String>>,
    err_str: &str,
) -> String {
    session_expired.store(true, Ordering::Relaxed);
    let msg = format!("微信会话已失效（{err_str}），请重新扫码登录");
    *runtime_error.write().await = Some(msg.clone());
    msg
}

/// 会话恢复可用（成功拉到消息）时**复位**失效标志
///
/// 必须复位，否则面板会一直显示「会话已失效」。返回复位前的值，便于调用方判断是否发生过恢复。
pub(crate) fn clear_session_expired(session_expired: &AtomicBool) -> bool {
    session_expired.swap(false, Ordering::Relaxed)
}

// ─── 「展示思考摘要」开关（默认关闭） ──────────────────────────

/// 「展示思考摘要」开关的配置键（线上 camelCase，与前端设置项字段名一致）
pub const SHOW_THINKING_SUMMARY_KEY: &str = "showThinkingSummary";
/// 同上，蛇形写法（兼容手写/历史配置，口径与 [`WeixinConfig::from_attrs`] 一致）
pub const SHOW_THINKING_SUMMARY_KEY_SNAKE: &str = "show_thinking_summary";
/// 「展示工具调用过程」开关的配置键（线上 camelCase，与前端设置项字段名一致）
pub const SHOW_TOOL_PROGRESS_KEY: &str = "showToolProgress";
/// 同上，蛇形写法（兼容手写/历史配置）
pub const SHOW_TOOL_PROGRESS_KEY_SNAKE: &str = "show_tool_progress";

/// 渠道属性表中的布尔开关：**camelCase 优先、蛇形兜底**，兼容 `true`/`1`/`yes`/`on`
/// （大小写与首尾空白不敏感）；缺失或非法值一律 `false`。
///
/// 口径与 [`crate::weixin::channel_enabled`]（专读 `enabled`）一致，避免同一份配置表里
/// 两种布尔写法互相打架。
pub fn attr_flag(attrs: &HashMap<String, String>, camel: &str, snake: &str) -> bool {
    matches!(
        attrs
            .get(camel)
            .or_else(|| attrs.get(snake))
            .map(|v| v.trim().to_ascii_lowercase())
            .as_deref(),
        Some("true") | Some("1") | Some("yes") | Some("on")
    )
}

/// 读微信渠道配置里的一个布尔开关（camelCase 键 / 蛇形兜底）：**默认 `false`（关闭）**
///
/// 每条入站消息处理前**实时**读 `system_config.weixinConfig`（复用微信设置既有配置载体与
/// 读法，不做进程内单例快照）⇒ 设置保存后**下一轮回复即生效**，无需重建渠道运行时。
/// 读失败/键缺失/非法值一律按 `false` 处理（保守：不外发）。
async fn channel_flag_enabled(db: &Arc<crab_storage::DbPool>, camel: &str, snake: &str) -> bool {
    use crab_storage::SystemConfigMapper;

    let mapper = crab_storage::SystemConfigMapperImpl::new(db.clone());
    let attrs: HashMap<String, String> = match mapper.select_by_key("weixinConfig").await {
        Ok(Some(po)) => po
            .config_value
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default(),
        Ok(None) => HashMap::new(),
        Err(e) => {
            tracing::debug!("[channel] 读取微信渠道配置失败（展示开关按默认关闭处理）: {e}");
            HashMap::new()
        }
    };
    attr_flag(&attrs, camel, snake)
}

/// 里程碑文本是否应外发到渠道
///
/// 关闭「展示工具调用过程」时只拦**进度**类（`🔧 调用工具：…` / `✅ … 执行完成…`）；
/// 其余里程碑（子智能体切换、`❌` 失败、`⚠️` 权限确认）一律照发 —— 失败与待确认属**告警**，
/// 刻意保持可见，避免用户漏掉需要处理的事情。
///
/// **已知边界（按契约接受，不做按行拆分）**：谓词按"包含标记"判断，而 `MilestoneFormatter`
/// 会把子智能体切换通知与工具行**拼在同一条**里（如 `🤖 进入子智能体「巡检」\n🔧 调用工具：x`）
/// ⇒ 该条会被整体拦下，连同那半句子智能体通知一起隐藏。二者同属"过程通知"，且契约要求
/// "不发送任何 `🔧`/`✅` 消息"，故整体隐藏；若将来要保住那半句，需改成按行拆分（会改动消息内容）。
pub(crate) fn should_send_milestone(text: &str, show_tool_progress: bool) -> bool {
    show_tool_progress || !crate::event_format::is_tool_progress_message(text)
}

/// 最终回复拼装：思考摘要段（受开关控制） + 最终答案
///
/// - `show_thinking_summary == false`（**默认**）⇒ 只发最终答案，`💭 思考摘要：` 段完全不出现；
/// - `true` ⇒ 与开关引入前的行为**完全一致**（`💭 思考摘要：\n{摘要}\n\n{正文}`）；
/// - 无论开关如何，**正文逐字不变**（`reply.trim()`；空回复回退 `（无回复）`）。
pub(crate) fn compose_final_reply(
    reply: &str,
    summary: Option<&str>,
    show_thinking_summary: bool,
) -> String {
    let mut final_msg = String::new();
    if show_thinking_summary {
        if let Some(summary) = summary {
            final_msg.push_str("💭 思考摘要：\n");
            final_msg.push_str(summary);
            final_msg.push_str("\n\n");
        }
    }
    final_msg.push_str(if reply.trim().is_empty() {
        "（无回复）"
    } else {
        reply.trim()
    });
    final_msg
}

/// 微信渠道
pub struct WeixinChannel {
    agent_id: String,
    client: Arc<RwLock<WechatClientWrapper>>,
    config: WeixinConfig,
    stop_flag: Arc<AtomicBool>,
    db: Arc<crab_storage::DbPool>,
    last_outbound: Arc<RwLock<Option<OutboundContext>>>,
    /// 按 `user_id` 记忆的最近一次**非空**入站凭证 `(context_token, session_id)`
    ///
    /// 用途：这两个是**会话级**凭证，网关对同一会话的后续入站消息可能不再重复下发；
    /// 本条缺失时若不回落，出站 `sendMessage` 会被网关以
    /// `{"ret":-2,"errmsg":"prepare failed"}` 拒绝（见 `send_msg` 注释，实测）。
    /// **只按 `user_id` 取值，不同用户绝不串用**（串号会把回复发给错误的人）。
    last_credentials: Arc<RwLock<HashMap<String, (Option<String>, Option<String>)>>>,
    /// 运行期最近一次失败原因（Token 失效、发送被网关拒绝等），供 UI 展示
    runtime_error: Arc<RwLock<Option<String>>>,
    /// 会话是否已失效（网关 `errcode=-14 session timeout` 且恢复尝试失败）
    ///
    /// 类型化标志：供 UI 把「Token 已保存/已绑定」与「会话仍可用」解耦，
    /// 不依赖错误文案匹配。启动/恢复成功时复位。
    session_expired: Arc<AtomicBool>,
}

impl WeixinChannel {
    pub fn new(agent_id: String, config: WeixinConfig, db: Arc<crab_storage::DbPool>) -> Self {
        let wrapper = WechatClientWrapper::new(config.clone());
        Self {
            agent_id,
            client: Arc::new(RwLock::new(wrapper)),
            config,
            stop_flag: Arc::new(AtomicBool::new(false)),
            db,
            last_outbound: Arc::new(RwLock::new(None)),
            last_credentials: Arc::new(RwLock::new(HashMap::new())),
            runtime_error: Arc::new(RwLock::new(None)),
            session_expired: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn client(&self) -> Arc<RwLock<WechatClientWrapper>> {
        self.client.clone()
    }

    pub fn config(&self) -> &WeixinConfig {
        &self.config
    }

    pub fn agent_id(&self) -> &str {
        &self.agent_id
    }

    #[allow(dead_code)]
    async fn clear_auth_in_db(&self) {
        let mapper = crab_storage::ChannelMapperImpl::new(self.db.clone());
        match mapper
            .select_by_type("weixin")
            .await
        {
            Ok(Some(_po)) => {
                tracing::info!("已清空微信渠道鉴权信息: agent_id={}", self.agent_id);
            }
            Ok(None) => {}
            Err(e) => {
                tracing::error!("清空微信鉴权信息失败: {e}");
            }
        }
    }

    /// 游标落库：写入 `system_config.weixinConfig`（`getUpdatesBuf`，并同步历史键 `cursor`）
    ///
    /// 游标此前只存在于内存，渠道重建/应用重启后必然从空游标重新拉取，
    /// 停机期间到达的消息会永久丢失（实测空游标即「从当前位置开始」）。
    async fn persist_cursor(db: &Arc<crab_storage::DbPool>, buf: &str) {
        use crab_storage::SystemConfigMapper;

        let key = "weixinConfig";
        let mapper = crab_storage::SystemConfigMapperImpl::new(db.clone());
        let Some(mut po) = mapper.select_by_key(key).await.ok().flatten() else {
            return;
        };
        let mut value: serde_json::Value = po
            .config_value
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or_else(|| serde_json::json!({}));
        let Some(obj) = value.as_object_mut() else {
            return;
        };
        if obj.get("getUpdatesBuf").and_then(|v| v.as_str()) == Some(buf) {
            return;
        }
        obj.insert("getUpdatesBuf".into(), buf.into());
        obj.insert("cursor".into(), buf.into());

        po.config_value = Some(value.to_string());
        po.update_time = Some(chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string());
        if let Err(e) = mapper.update(&po).await {
            tracing::error!("微信游标落库失败: {e}");
        }
    }
}

#[async_trait::async_trait]
impl ChannelInterface for WeixinChannel {
    fn channel_name(&self) -> &str {
        "weixin"
    }

    async fn is_available(&self) -> bool {
        self.client.read().await.is_available().await
    }

    async fn refresh(&self) -> Result<()> {
        self.stop_flag.store(true, Ordering::Relaxed);
        tokio::time::sleep(Duration::from_millis(100)).await;
        self.stop_flag.store(false, Ordering::Relaxed);

        if self.config.bot_token.is_some() {
            let mut client = self.client.write().await;
            client.reinit(&self.config)?;
        }
        Ok(())
    }

    async fn send_msg(&self, _agent_id: &str, content: &str) -> Result<()> {
        let client = self.client.read().await;
        let outbound = self.last_outbound.read().await;
        let ctx = outbound.as_ref().ok_or(ChannelError::NoContext)?;
        // 必须带上入站消息的 context_token/session_id，否则网关返回
        // {"ret":-2,"errmsg":"prepare failed"}（实测）
        client
            .send_text_message_with_session(
                &ctx.user_id,
                content,
                ctx.context_token.as_deref(),
                ctx.session_id.as_deref(),
            )
            .await
    }

    async fn last_error(&self) -> Option<String> {
        self.runtime_error.read().await.clone()
    }

    fn session_expired(&self) -> bool {
        self.session_expired.load(Ordering::Relaxed)
    }

    fn credential_fingerprint(&self) -> Option<String> {
        // 内存内比对用（重新扫码后 bot_token 变化 → 需要重建实例），禁止落日志
        self.config.bot_token.clone()
    }

    async fn start(&self, handler: Arc<dyn ChannelHandler>) -> Result<()> {
        self.stop_flag.store(false, Ordering::Relaxed);
        *self.runtime_error.write().await = None;
        self.session_expired.store(false, Ordering::Relaxed);

        {
            let client = self.client.read().await;
            if !client.is_available().await {
                if self.config.bot_token.is_some() {
                    drop(client);
                    let mut client = self.client.write().await;
                    client.reinit(&self.config)?;
                } else {
                    return Err(ChannelError::NotLoggedIn(
                        "微信未登录，请先扫码登录".into(),
                    ));
                }
            }
        }

        let client = self.client.clone();
        let stop = self.stop_flag.clone();
        let last_outbound = self.last_outbound.clone();
        let last_credentials = self.last_credentials.clone();
        let agent_id = self.agent_id.clone();
        let db = self.db.clone();
        let runtime_error = self.runtime_error.clone();
        let session_expired = self.session_expired.clone();
        let config = self.config.clone();

        tokio::spawn(async move {
            tracing::info!("微信长轮询启动: agent_id={}", agent_id);
            // 游标连续失效计数：`CursorInvalid` 分支会 `continue`，若不加计数与退避，
            // 服务端持续返回 {"ret":-1} 时这里会变成无间隔热循环（打满网络与 CPU）
            let mut cursor_reset_streak: u32 = 0;
            // 会话失效后的有限恢复计数（见 MAX_SESSION_RECOVERY_ATTEMPTS 说明）
            let mut session_recovery_attempts: u32 = 0;
            loop {
                if stop.load(Ordering::Relaxed) {
                    break;
                }

                let fetched = {
                    let c = client.read().await;
                    c.get_updates().await
                };

                let messages = match fetched {
                    Ok(msgs) => {
                        cursor_reset_streak = 0;
                        // 成功拉到（含空列表）即视为会话可用：复位失效标志与恢复计数，
                        // 使恢复预算按「每次失效事件」重置（连续两次 -14 才判终态，避免抖动即永久停）
                        clear_session_expired(&session_expired);
                        session_recovery_attempts = 0;
                        msgs
                    }
                    Err(e) => {
                        let err_str = format!("{e}");
                        match e {
                            ChannelError::SessionExpired(_) => {
                                // 先做有限恢复：-14 可能是连接/会话态问题（实测重建客户端即可恢复），
                                // 只有在恢复尝试用尽后才判终态失效，避免一次抖动就永久停轮询。
                                match session_expiry_action(session_recovery_attempts) {
                                    SessionExpiryAction::RetryAfterReinit => {
                                        session_recovery_attempts += 1;
                                        tracing::warn!(
                                            "微信会话失效，重建客户端后重试（第 {session_recovery_attempts}/\
                                             {MAX_SESSION_RECOVERY_ATTEMPTS} 次，暂不判终态）: \
                                             agent_id={agent_id}, {err_str}"
                                        );
                                        let reinit_err = {
                                            let mut c = client.write().await;
                                            c.reinit(&config).err().map(|e| e.to_string())
                                        };
                                        if let Some(e) = reinit_err {
                                            tracing::error!(
                                                "微信会话失效且重建客户端失败: {e}: agent_id={agent_id}"
                                            );
                                        }
                                        tokio::time::sleep(SESSION_RECOVERY_DELAY).await;
                                        continue;
                                    }
                                    SessionExpiryAction::MarkExpired => {}
                                }
                                let mut c = client.write().await;
                                c.clear_auth_state();
                                // 类型化终态：供 UI 把「已绑定」改为「会话已失效，请重新扫码」，
                                // 也供桌面通知监听读取
                                let msg = mark_session_expired(
                                    &session_expired,
                                    &runtime_error,
                                    &err_str,
                                )
                                .await;
                                tracing::error!("{msg}: agent_id={agent_id}");
                                break;
                            }
                            ChannelError::CursorInvalid(_) => {
                                // 服务端不认识该游标：重置为空游标重新拉取（实测空游标从最新位置开始）
                                cursor_reset_streak += 1;
                                let (reset, delay) = cursor_reset_backoff(cursor_reset_streak);
                                if reset {
                                    client.write().await.reset_cursor().await;
                                    tracing::warn!(
                                        "微信游标失效，已重置游标重拉（第 {cursor_reset_streak} 次）: \
                                         agent_id={agent_id}, {err_str}"
                                    );
                                } else {
                                    tracing::error!(
                                        "微信游标连续失效 {cursor_reset_streak} 次，退避 {}s 后重试: \
                                         agent_id={agent_id}, {err_str}",
                                        delay.as_secs()
                                    );
                                }
                                tokio::time::sleep(delay).await;
                                continue;
                            }
                            _ => {}
                        }
                        if Self::is_auth_error_from_str(&err_str) {
                            let mut c = client.write().await;
                            c.clear_auth_state();
                            let msg = format!("微信 Token 失效，已清空登录态（{err_str}）");
                            *runtime_error.write().await = Some(msg.clone());
                            tracing::error!("{msg}: agent_id={agent_id}");
                            break;
                        }
                        tracing::error!("微信长轮询错误: {e}");
                        tokio::time::sleep(Duration::from_secs(5)).await;
                        continue;
                    }
                };

                // 游标落库：只在真正消费到消息后写，重启/重编译后可续拉，避免漏消息
                if !messages.is_empty() {
                    let cursor = client.read().await.cursor().await;
                    if let Some(buf) = cursor {
                        WeixinChannel::persist_cursor(&db, &buf).await;
                    }
                }

                for msg in messages {
                    let content = WechatClientWrapper::extract_text_content(&msg);
                    if content.is_empty() {
                        continue;
                    }

                    let from_user_id = msg.from_user_id.clone().unwrap_or_default();
                    let message_id = msg.message_id.map(|id| id.to_string()).unwrap_or_default();
                    // 入站凭证：回复必须原样带回 context_token/session_id（见 OutboundContext 说明）
                    let context_token = msg
                        .context_token
                        .clone()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty());
                    let session_id = msg
                        .session_id
                        .clone()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty());
                    // 群/群聊 ID（SDK WeixinMessage.group_id，见
                    // …/wx-aibot-rust-sdk/src/weixin/message.rs:25）：单聊为空 → None
                    let group_id = msg
                        .group_id
                        .clone()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty());

                    // 会话级凭证回落（task-65）：`context_token`/`session_id` 是**会话级**凭证，
                    // 网关对同一会话的后续入站消息可能不再下发；本条缺失时沿用同一 `user_id`
                    // 最近一次非空凭证，否则出站 `sendMessage` 会被网关以 `ret=-2 prepare failed`
                    // 拒绝（见 `send_msg` 上的实测注释），整轮回复全丢且用户侧无感。
                    // 只按 `user_id` 取历史槽位：**不同用户绝不串用**。
                    let (context_token, session_id, reused_credentials) = {
                        let mut store = last_credentials.write().await;
                        if store.len() >= MAX_REMEMBERED_CREDENTIAL_USERS
                            && !store.contains_key(&from_user_id)
                        {
                            store.clear();
                        }
                        let (ctx, ses, reused) = merge_inbound_credentials(
                            context_token.as_deref(),
                            session_id.as_deref(),
                            remembered_credentials_for(&store, &from_user_id),
                        );
                        store.insert(from_user_id.clone(), (ctx.clone(), ses.clone()));
                        (ctx, ses, reused)
                    };

                    let outbound = OutboundContext {
                        user_id: from_user_id.clone(),
                        context_token: context_token.clone(),
                        session_id: session_id.clone(),
                    };
                    *last_outbound.write().await = Some(outbound.clone());

                    let unified = UnifiedMessage {
                        channel_name: "weixin".into(),
                        agent_id: agent_id.clone(),
                        content: content.clone(),
                        sender_id: from_user_id.clone(),
                        group_id,
                        msg_id: format!("weixin-{message_id}"),
                        files: vec![],
                    };

                    // 启动输入态
                    let typing_ticket = {
                        let c = client.read().await;
                        c.get_config(&from_user_id, context_token.as_deref())
                            .await
                            .ok()
                            .and_then(|resp| resp.typing_ticket)
                    };

                    // 凭证取证（task-65，**只记有无、绝不记值**）：把「网关没给 token ⇒
                    // prepare failed」从推论变成实证，并记录本次是否沿用了历史凭证。
                    tracing::info!(
                        "{}",
                        inbound_credentials_log(
                            &context_token,
                            &session_id,
                            &typing_ticket,
                            reused_credentials
                        )
                    );

                    let typing_task = if let Some(ref ticket) = typing_ticket {
                        {
                            let c = client.read().await;
                            let _ = c.send_typing(&from_user_id, ticket).await;
                        }

                        let c2 = client.clone();
                        let uid = from_user_id.clone();
                        let ticket2 = ticket.clone();
                        let stop2 = stop.clone();
                        Some(tokio::spawn(async move {
                            let mut interval =
                                tokio::time::interval(Duration::from_secs(4));
                            loop {
                                interval.tick().await;
                                if stop2.load(Ordering::Relaxed) {
                                    break;
                                }
                                let c = c2.read().await;
                                let _ = c.send_typing(&uid, &ticket2).await;
                            }
                        }))
                    } else {
                        None
                    };

                    // 串行发送队列：里程碑进度消息 + 最终回复
                    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
                    let sender_task = {
                        let client = client.clone();
                        let outbound = outbound.clone();
                        let runtime_error = runtime_error.clone();
                        tokio::spawn(async move {
                            while let Some(text) = rx.recv().await {
                                let c = client.read().await;
                                if let Err(e) = c
                                    .send_text_message_with_session(
                                        &outbound.user_id,
                                        &text,
                                        outbound.context_token.as_deref(),
                                        outbound.session_id.as_deref(),
                                    )
                                    .await
                                {
                                    // 出站失败必须可见：此前为 `let _ =`，网关拒绝被完全吞掉
                                    let msg = format!("微信回复发送失败: {e}");
                                    *runtime_error.write().await = Some(msg.clone());
                                    tracing::error!("{msg}: user_id={}", outbound.user_id);
                                }
                            }
                        })
                    };

                    // 「展示思考摘要」/「展示工具调用过程」开关：**每条入站消息读一次**
                    // （实时读 `system_config.weixinConfig`）⇒ 设置保存后下一轮即生效，
                    // **无需重建渠道运行时**。两个开关相互独立、互不联动。
                    let show_thinking_summary = channel_flag_enabled(
                        &db,
                        SHOW_THINKING_SUMMARY_KEY,
                        SHOW_THINKING_SUMMARY_KEY_SNAKE,
                    )
                    .await;
                    let show_tool_progress = channel_flag_enabled(
                        &db,
                        SHOW_TOOL_PROGRESS_KEY,
                        SHOW_TOOL_PROGRESS_KEY_SNAKE,
                    )
                    .await;

                    // AGUI 事件 -> 里程碑进度消息（工具调用/子智能体/错误）
                    let milestones = Arc::new(std::sync::Mutex::new(
                        crate::event_format::MilestoneFormatter::new(),
                    ));
                    let sink: crate::ChannelEventSink = {
                        let milestones = milestones.clone();
                        let tx = tx.clone();
                        Arc::new(move |event| {
                            let msg = match milestones.lock() {
                                // **始终** on_event：保住格式化器内部状态（摘要累积、子智能体
                                // 同步）⇒ 关闭「展示工具调用过程」绝不会影响摘要段与最终答案
                                Ok(mut m) => m.on_event(&event),
                                Err(_) => None,
                            };
                            if let Some(text) = msg {
                                // 只有进度类（🔧/✅）受开关控制；❌ 失败、⚠️ 权限确认刻意保留。
                                // 注：子智能体通知与工具行同处一条时整条隐藏（已知边界，见
                                // `should_send_milestone` 文档）
                                if should_send_milestone(&text, show_tool_progress) {
                                    let _ = tx.send(text);
                                }
                            }
                        })
                    };

                    // AI 处理并发送回复
                    match handler.handle_message(unified, sink).await {
                        Ok(reply) => {
                            // 最终回复：思考摘要（受「展示思考摘要」开关控制，**默认关闭**）
                            // + 最终答案，超长拆分为多条。开关每轮实时读
                            // `system_config.weixinConfig` ⇒ 保存后下一轮回复即生效，
                            // **无需重建渠道运行时**。
                            let summary = milestones
                                .lock()
                                .ok()
                                .and_then(|m| m.thinking_summary(800));
                            let final_msg = compose_final_reply(
                                &reply,
                                summary.as_deref(),
                                show_thinking_summary,
                            );
                            for part in crate::event_format::split_message(&final_msg, 1500) {
                                let _ = tx.send(part);
                            }
                        }
                        Err(e) => {
                            tracing::error!("微信消息处理失败: {e}");
                            let _ = tx.send("处理失败，请稍后重试".to_string());
                        }
                    }

                    // 等待队列发送完毕（超时兜底，避免发送任务悬挂）
                    drop(tx);
                    let _ = tokio::time::timeout(Duration::from_secs(15), sender_task).await;

                    // 先终止输入态心跳再发取消，否则心跳会在取消之后继续续期，导致"正在输入"永不消失
                    if let Some(task) = typing_task {
                        task.abort();
                        let _ = task.await;
                    }
                    if let Some(ref ticket) = typing_ticket {
                        let c = client.read().await;
                        let _ = c.send_typing_cancel(&from_user_id, ticket).await;
                    }
                }
            }
            tracing::info!("微信长轮询已停止: agent_id={}", agent_id);
        });

        Ok(())
    }

    async fn stop(&self) -> Result<()> {
        self.stop_flag.store(true, Ordering::Relaxed);
        let mut client = self.client.write().await;
        client.clear_auth_state();
        tracing::info!("微信渠道已停止: agent_id={}", self.agent_id);
        Ok(())
    }
}

impl WeixinChannel {
    fn is_auth_error_from_str(msg: &str) -> bool {
        let msg = msg.to_lowercase();
        msg.contains("401")
            || msg.contains("403")
            || msg.contains("unauthorized")
            || msg.contains("session timeout")
            || msg.contains("session expired")
            || !msg.contains("游标") && (msg.contains("token")
                && (msg.contains("invalid") || msg.contains("expired")))
    }
}

/// `Some/None` → `present/absent`（仅用于日志文案，**绝不打印凭证值**）
fn presence(value: &Option<String>) -> &'static str {
    if value.is_some() {
        "present"
    } else {
        "absent"
    }
}

/// 入站凭证诊断文案（**纯函数**，便于单测反向断言「不含凭证值」）
fn inbound_credentials_log(
    context_token: &Option<String>,
    session_id: &Option<String>,
    typing_ticket: &Option<String>,
    reused_credentials: bool,
) -> String {
    format!(
        "[channel] 微信入站凭证: context_token={}, session_id={}, typing_ticket={}, reused_remembered_credentials={}",
        presence(context_token),
        presence(session_id),
        presence(typing_ticket),
        reused_credentials
    )
}

/// 按 `user_id` 取历史凭证：**只按键取，不同用户天然取不到**（防串号的实现点）
fn remembered_credentials_for<'a>(
    store: &'a HashMap<String, (Option<String>, Option<String>)>,
    user_id: &str,
) -> Option<&'a (Option<String>, Option<String>)> {
    store.get(user_id)
}

/// 合并本条入站凭证与历史凭证（**纯函数**，便于单测）
///
/// 语义：`context_token`/`session_id` 是**会话级**凭证；本条缺失（`None` 或空串）时
/// 沿用**同一 `user_id`** 最近一次的非空值（逐字段回落）。本条自带值优先，永不被历史值覆盖。
/// **不同 `user_id` 绝不串用**：调用方只用 [`remembered_credentials_for`] 取同 id 的槽位。
///
/// 返回 `(生效的 context_token, 生效的 session_id, 是否真的沿用了历史值)`。
fn merge_inbound_credentials(
    current_context_token: Option<&str>,
    current_session_id: Option<&str>,
    remembered: Option<&(Option<String>, Option<String>)>,
) -> (Option<String>, Option<String>, bool) {
    /// 空串/纯空白等价于缺失（网关的空白凭证与缺失同义）
    fn non_empty(value: Option<&str>) -> Option<String> {
        value
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }

    let (context_token, reused_context_token) = match non_empty(current_context_token) {
        Some(current) => (Some(current), false),
        None => match remembered.and_then(|(ctx, _)| ctx.clone()) {
            Some(remembered) => (Some(remembered), true),
            None => (None, false),
        },
    };
    let (session_id, reused_session_id) = match non_empty(current_session_id) {
        Some(current) => (Some(current), false),
        None => match remembered.and_then(|(_, session)| session.clone()) {
            Some(remembered) => (Some(remembered), true),
            None => (None, false),
        },
    };
    (
        context_token,
        session_id,
        reused_context_token || reused_session_id,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // ─── 「展示思考摘要」开关（默认关闭） ─────────────────────

    /// ① 默认关闭（`false`）：回复**不含** `💭 思考摘要` 段
    #[test]
    fn compose_final_reply_hides_summary_when_switch_off() {
        let out = compose_final_reply("最终答案", Some("我思考了一会儿"), false);
        assert_eq!(out, "最终答案");
        assert!(!out.contains("💭"), "关闭时不得出现思考摘要段: {out}");
        assert!(!out.contains("思考摘要"));
    }

    /// ② 开启：与开关引入前的行为**完全一致**（摘要 + 空行 + 正文）
    #[test]
    fn compose_final_reply_matches_legacy_behavior_when_switch_on() {
        assert_eq!(
            compose_final_reply("最终答案", Some("我思考了一会儿"), true),
            "💭 思考摘要：\n我思考了一会儿\n\n最终答案"
        );
        // 无思考内容时不额外插空段（与旧行为一致）
        assert_eq!(compose_final_reply("最终答案", None, true), "最终答案");
    }

    /// ⑤ 关闭时正文**逐字不变**（多行/含空白/空回复回退都不受影响）
    #[test]
    fn compose_final_reply_keeps_body_verbatim_when_switch_off() {
        let body = "第一行\n第二行  带空格\n\n第四行";
        assert_eq!(compose_final_reply(body, Some("思考"), false), body.trim());
        assert_eq!(compose_final_reply("   ", Some("思考"), false), "（无回复）");
        // 开启时与旧行为一致：摘要照发，正文为空才回退「（无回复）」
        assert_eq!(
            compose_final_reply("   ", Some("思考"), true),
            "💭 思考摘要：\n思考\n\n（无回复）"
        );
        // 只有摘要段消失，其余字节完全一致
        let with_summary = compose_final_reply(body, Some("思考"), true);
        assert!(with_summary.ends_with(&compose_final_reply(body, None, true)));
    }

    /// ③ 开关翻转后**下一轮回复**即按新值（纯函数级：同一正文，两次取值只差摘要段）
    ///
    /// 生产侧每轮回复都调 `show_thinking_summary_enabled`（实时读 `system_config`），
    /// 故无需重建渠道运行时即可生效。
    #[test]
    fn switch_flip_applies_to_next_reply() {
        let body = "最终答案";
        let off = compose_final_reply(body, Some("思考"), false);
        let on = compose_final_reply(body, Some("思考"), true);
        assert_eq!(off, body);
        assert!(on.starts_with("💭 思考摘要："));
        assert!(on.ends_with(body), "正文必须逐字保留: {on}");
        // 再翻回关闭 ⇒ 立即回到只发正文
        assert_eq!(compose_final_reply(body, Some("思考"), false), off);
    }

    /// 配置口径：camelCase 优先、蛇形兜底；`true/1/yes/on` 为真；缺失/非法一律 false
    #[test]
    fn attr_flag_follows_channel_boolean_convention() {
        let mut attrs: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        assert!(
            !attr_flag(&attrs, SHOW_THINKING_SUMMARY_KEY, SHOW_THINKING_SUMMARY_KEY_SNAKE),
            "键缺失 ⇒ false（默认关闭）"
        );
        for truthy in ["true", "TRUE", " 1 ", "yes", "On"] {
            attrs.insert(SHOW_THINKING_SUMMARY_KEY.into(), truthy.into());
            assert!(
                attr_flag(&attrs, SHOW_THINKING_SUMMARY_KEY, SHOW_THINKING_SUMMARY_KEY_SNAKE),
                "{truthy:?} 应判真"
            );
        }
        for falsy in ["false", "0", "no", "off", "", "  "] {
            attrs.insert(SHOW_THINKING_SUMMARY_KEY.into(), falsy.into());
            assert!(
                !attr_flag(&attrs, SHOW_THINKING_SUMMARY_KEY, SHOW_THINKING_SUMMARY_KEY_SNAKE),
                "{falsy:?} 应判假"
            );
        }
        // 蛇形兜底（手写/历史配置）
        attrs.clear();
        attrs.insert(SHOW_THINKING_SUMMARY_KEY_SNAKE.into(), "true".into());
        assert!(attr_flag(
            &attrs,
            SHOW_THINKING_SUMMARY_KEY,
            SHOW_THINKING_SUMMARY_KEY_SNAKE
        ));
        // camelCase 优先于蛇形
        attrs.insert(SHOW_THINKING_SUMMARY_KEY.into(), "false".into());
        assert!(
            !attr_flag(&attrs, SHOW_THINKING_SUMMARY_KEY, SHOW_THINKING_SUMMARY_KEY_SNAKE),
            "camelCase 优先"
        );
    }

    // ─── 「展示工具调用过程」开关（默认关闭，独立于摘要开关） ──────

    /// task-78 ①/②：进度类（🔧/✅）关则拦、开则原样放（逐字不改格式由 event_format 用例断言）；
    /// 非进度类（❌ 失败、⚠️ 权限确认、🤖 子智能体、摘要块）**任何取值都照发**
    #[test]
    fn tool_progress_switch_only_gates_progress_messages() {
        for text in [
            "🔧 调用工具：getCurrentTime",
            "✅ getCurrentTime 执行完成：[getCurrentTime] 当前时间：2026-10-21 17:06:07",
            "【巡检】✅ getCurrentTime 执行完成：ok",
            "🤖 进入子智能体「巡检」\n🔧 调用工具：getCurrentTime",
        ] {
            assert!(
                crate::event_format::is_tool_progress_message(text),
                "应判为工具进度: {text}"
            );
            assert!(!should_send_milestone(text, false), "关闭时不得外发: {text}");
            assert!(should_send_milestone(text, true), "开启时必须外发: {text}");
        }
        for text in [
            "❌ runCommand 执行失败：权限不足",
            "❌ 运行出错：boom",
            "⚠️ 工具 runCommand 需要权限确认，请在桌面端处理",
            "🤖 进入子智能体「巡检」\n",
            "💭 思考摘要：\n思考\n",
        ] {
            assert!(
                !crate::event_format::is_tool_progress_message(text),
                "不应判为工具进度: {text}"
            );
            assert!(should_send_milestone(text, false), "非进度类必须照发: {text}");
            assert!(should_send_milestone(text, true));
        }
    }

    /// task-78 ③：翻转后下一轮（下一批文本）即按新值
    #[test]
    fn tool_progress_switch_flip_applies_to_next_message() {
        let text = "🔧 调用工具：loadToolCategoryTools";
        assert!(!should_send_milestone(text, false));
        assert!(should_send_milestone(text, true));
        assert!(!should_send_milestone(text, false));
    }

    /// task-78 ⑤：两开关**互不联动**的两条交叉反例
    /// - 关进度 + 开摘要 ⇒ 进度不发、摘要照发、答案逐字不变
    /// - 开进度 + 关摘要 ⇒ 进度照发、摘要不发、答案逐字不变
    #[test]
    fn summary_and_tool_progress_switches_are_independent() {
        let progress = "🔧 调用工具：getCurrentTime";
        let answer = "现在是 2026-10-21 17:06:02（周二），下午五点刚过。";

        // 关进度 + 开摘要
        let with_summary = compose_final_reply(answer, Some("思考"), true);
        assert!(!should_send_milestone(progress, false), "关进度：进度不发");
        assert!(with_summary.starts_with("💭 思考摘要："), "开摘要：摘要照发");
        assert!(with_summary.ends_with(answer), "答案逐字不变");

        // 开进度 + 关摘要
        let no_summary = compose_final_reply(answer, Some("思考"), false);
        assert!(should_send_milestone(progress, true), "开进度：进度照发");
        assert_eq!(no_summary, answer, "关摘要：摘要不发且答案逐字不变");
    }

    /// 游标连续失效必须有退避，否则 `continue` 会变成无间隔热循环
    #[test]
    fn cursor_reset_has_backoff_and_stops_resetting() {
        for streak in 1..=MAX_CURSOR_RESET_STREAK {
            let (reset, delay) = cursor_reset_backoff(streak);
            assert!(reset, "第 {streak} 次应重置游标");
            assert_eq!(delay, CURSOR_RESET_DELAY);
            assert!(!delay.is_zero(), "退避时长不得为零（热循环风险）");
        }
        let (reset, delay) = cursor_reset_backoff(MAX_CURSOR_RESET_STREAK + 1);
        assert!(!reset, "重置已证明无效后不应继续重置");
        assert_eq!(delay, CURSOR_RESET_BACKOFF);
        assert!(CURSOR_RESET_BACKOFF > CURSOR_RESET_DELAY);
    }

    /// 失效 Token 判定：既覆盖网关 errcode/-14 文案，也覆盖 SDK 的 HTTP 文案
    #[test]
    fn auth_error_detection_covers_gateway_and_http_messages() {
        for msg in [
            "渠道会话已失效: getUpdates 被网关拒绝: errcode=Some(-14) errmsg=Some(\"session timeout\")",
            "session expired",
            "HTTP 调用失败: 401 Unauthorized",
            "invalid token",
            "token expired",
        ] {
            assert!(WeixinChannel::is_auth_error_from_str(msg), "应判为鉴权失败: {msg}");
        }
        // 游标类错误不得误判为鉴权失败（否则会清空登录态并停掉渠道）
        assert!(!WeixinChannel::is_auth_error_from_str(
            "getUpdates 被网关拒绝: ret=Some(-1)"
        ));
    }

    /// 会话失效：最多重建客户端重试 1 次，之后判终态失效（不得重试风暴）
    #[test]
    fn session_expiry_retries_at_most_once_then_terminal() {
        assert_eq!(
            session_expiry_action(0),
            SessionExpiryAction::RetryAfterReinit,
            "首次 -14 应重建客户端重试一次（实测该网关 -14 可能是瞬时态）"
        );
        for used in 1..=5 {
            assert_eq!(
                session_expiry_action(used),
                SessionExpiryAction::MarkExpired,
                "已用 {used} 次恢复后必须判终态，避免重试风暴"
            );
        }
        assert_eq!(MAX_SESSION_RECOVERY_ATTEMPTS, 1);
        assert!(!SESSION_RECOVERY_DELAY.is_zero(), "重试前应有短等待");
    }

    /// 终态失效必须写「类型化标志 + 最近失败原因」，两者都要能被 UI/通知读到
    #[tokio::test]
    async fn mark_session_expired_sets_flag_and_user_readable_message() {
        let flag = AtomicBool::new(false);
        let runtime_error: RwLock<Option<String>> = RwLock::new(None);
        let msg = mark_session_expired(
            &flag,
            &runtime_error,
            "渠道会话已失效: errcode=Some(-14) errmsg=Some(\"session timeout\")",
        )
        .await;
        assert!(flag.load(Ordering::Relaxed), "失效标志必须置位（面板据此显示失效态）");
        assert!(msg.contains("请重新扫码登录"), "文案要给出用户动作: {msg}");
        assert!(msg.contains("-14"), "文案应保留网关原始判定依据: {msg}");
        assert_eq!(
            runtime_error.read().await.clone().as_deref(),
            Some(msg.as_str()),
            "最近失败原因必须与返回文案一致"
        );
    }

    /// 恢复路径：成功拉到消息后标志必须复位（否则面板会一直显示「会话已失效」）
    #[tokio::test]
    async fn clear_session_expired_resets_flag_after_successful_fetch() {
        let flag = AtomicBool::new(false);
        let runtime_error: RwLock<Option<String>> = RwLock::new(None);
        // 先进入失效态
        mark_session_expired(&flag, &runtime_error, "session timeout").await;
        assert!(flag.load(Ordering::Relaxed));
        // 模拟 Ok(msgs) 分支：复位，并告知调用方确实发生过恢复
        assert!(clear_session_expired(&flag), "应返回复位前的值 true（发生过恢复）");
        assert!(!flag.load(Ordering::Relaxed), "恢复后标志必须为 false");
        // 幂等：健康态下再次调用不应报错、也不应置位
        assert!(!clear_session_expired(&flag));
        assert!(!flag.load(Ordering::Relaxed));
    }

    /// task-65：本条凭证存在 → 原样使用，**不得**被历史凭证覆盖；空串按缺失处理
    #[test]
    fn inbound_credentials_win_over_remembered() {
        let remembered = (
            Some("ctx-old".to_string()),
            Some("session-old".to_string()),
        );
        let (ctx, session, reused) = merge_inbound_credentials(
            Some("ctx-new"),
            Some("session-new"),
            Some(&remembered),
        );
        assert_eq!(ctx.as_deref(), Some("ctx-new"));
        assert_eq!(session.as_deref(), Some("session-new"));
        assert!(!reused, "本条自带凭证时不得算作沿用");

        let (ctx_blank, session_blank, reused_blank) =
            merge_inbound_credentials(Some("   "), None, Some(&remembered));
        assert_eq!(ctx_blank.as_deref(), Some("ctx-old"), "空白等同缺失，应回落");
        assert_eq!(session_blank.as_deref(), Some("session-old"));
        assert!(reused_blank);
    }

    /// task-65：本条缺失且存在**同 user_id** 历史凭证 → 沿用（逐字段回落）
    #[test]
    fn missing_credentials_fall_back_to_same_user_history() {
        let mut store: HashMap<String, (Option<String>, Option<String>)> = HashMap::new();
        store.insert(
            "o9cq806@im.wechat".to_string(),
            (Some("ctx-1".to_string()), Some("session-1".to_string())),
        );

        let (ctx, session, reused) = merge_inbound_credentials(
            None,
            None,
            remembered_credentials_for(&store, "o9cq806@im.wechat"),
        );
        assert_eq!(ctx.as_deref(), Some("ctx-1"), "应沿用同一 user_id 的 context_token");
        assert_eq!(
            session.as_deref(),
            Some("session-1"),
            "应沿用同一 user_id 的 session_id"
        );
        assert!(reused, "沿用历史凭证必须被标记出来（供日志与验收）");

        let (ctx2, session2, reused2) = merge_inbound_credentials(
            Some("ctx-2"),
            None,
            remembered_credentials_for(&store, "o9cq806@im.wechat"),
        );
        assert_eq!(ctx2.as_deref(), Some("ctx-2"), "本条值优先");
        assert_eq!(session2.as_deref(), Some("session-1"), "缺失字段回落");
        assert!(reused2);
    }

    /// task-65 **必测反例**：历史凭证属于**另一 user_id** → 绝不沿用（否则回复发给错误的人）
    #[test]
    fn credentials_are_never_reused_across_users() {
        let mut store: HashMap<String, (Option<String>, Option<String>)> = HashMap::new();
        store.insert(
            "alice@im.wechat".to_string(),
            (
                Some("ctx-alice".to_string()),
                Some("session-alice".to_string()),
            ),
        );

        assert!(
            remembered_credentials_for(&store, "bob@im.wechat").is_none(),
            "不同 user_id 不得取到别人的凭证槽"
        );
        let (ctx, session, reused) = merge_inbound_credentials(
            None,
            None,
            remembered_credentials_for(&store, "bob@im.wechat"),
        );
        assert_eq!(ctx, None, "不同 user_id 绝不能拿到别人的 context_token");
        assert_eq!(session, None, "不同 user_id 绝不能拿到别人的 session_id");
        assert!(!reused);
    }

    /// task-65：诊断日志只记有无/是否沿用，**不得**出现凭证字面量
    #[test]
    fn credentials_log_has_no_secret_values() {
        let log = inbound_credentials_log(
            &Some("ctx-secret-token".to_string()),
            &Some("session-secret-token".to_string()),
            &None,
            true,
        );
        assert!(log.contains("context_token=present"), "应记录有无: {log}");
        assert!(log.contains("session_id=present"), "应记录有无: {log}");
        assert!(log.contains("typing_ticket=absent"), "应记录有无: {log}");
        assert!(
            log.contains("reused_remembered_credentials=true"),
            "应记录是否沿用: {log}"
        );
        assert!(
            !log.contains("ctx-secret-token") && !log.contains("session-secret-token"),
            "日志绝不能出现凭证值: {log}"
        );
    }
}
