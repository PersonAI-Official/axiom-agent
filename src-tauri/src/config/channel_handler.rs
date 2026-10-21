//! 渠道消息处理器
//!
//! 对应 Java: `ChatService` 的消息处理逻辑。
//!
//! 将入站渠道消息桥接到 `crab-chatagent` AI 引擎：
//! 复用 `stream_chat::build_chat_agent_only` 构建智能体，
//! AGUI 事件（思考/工具调用/文本增量/子智能体）通过 `ChannelEventSink`
//! 实时转发给渠道展示，同时 emit 到桌面前端并写事件日志。

use async_trait::async_trait;
use crab_channels::{ChannelError, ChannelHandler, Result, UnifiedMessage};
use crab_storage::{OpsChatSessionMapper, QuestInfoMapper};
use std::sync::Arc;

use crate::commands::agent_init::{self, AgentInitContext, build_embedding_model};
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
        let quest_id = channel_session_key(&msg);
        let default_title = default_session_title(&msg.channel_name, &msg);
        tracing::info!(
            "[channel] 收到入站消息: channel={}, sender={}, group={}, quest_id={}, content_len={}",
            msg.channel_name,
            msg.sender_id,
            msg.group_id.as_deref().unwrap_or("-"),
            quest_id,
            msg.content.len()
        );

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
            if flags.contains_key(&quest_id) || self.run_data.chat_agent_registry.is_running(&quest_id).await {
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

        tracing::info!("[channel] 智能体运行完成 agent_id={}", agent_id);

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
}
