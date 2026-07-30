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
        let agent_id = msg.agent_id.clone();
        let quest_id = format!("channel-{}", msg.channel_name);
        tracing::info!(
            "[channel] 收到入站消息: channel={}, agent_id={}, sender={}, content_len={}",
            msg.channel_name,
            agent_id,
            msg.sender_id,
            msg.content.len()
        );

        // 同一渠道同时只允许一个运行实例；并发检查 + stop_flag 占位在同一锁内完成
        // 锁顺序固定为 chat_stop_flags → chat_agent_registry，不得反向获取
        {
            let mut flags = self.run_data.chat_stop_flags.lock().await;
            if flags.contains_key(&quest_id) || self.run_data.chat_agent_registry.is_running(&quest_id).await {
                return Ok("智能体正在运行中，请等待完成后再试".to_string());
            }
            flags.insert(quest_id.clone(), std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)));
        }

        // 渠道入口通过 agent_id 查关联的首个工作空间
        let workspace_id = self.run_data
            .workspace_info_mapper
            .select_by_agent_id(&agent_id)
            .await
            .ok()
            .and_then(|list| list.into_iter().next())
            .map(|ws| ws.id)
            .ok_or_else(|| ChannelError::Other(format!("智能体 {} 没有关联的工作空间", agent_id)))?;

        let req = ChatRequest {
            agent_id: agent_id.clone(),
            content: msg.content.clone(),
            files: None,
            workspace_id,
            quest_id: quest_id.clone(),
            workspace_path: None,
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

        // 2. 首次启动初始化（图谱 + 内置技能 + 默认灵魂内容）
        let embedding_model = build_embedding_model(&self.run_data.system_config_mapper).await;
        let init_ctx = AgentInitContext {
            agent_id: agent_id.clone(),
            ai_agent_config_mapper: self.run_data.ai_agent_config_mapper.clone(),
            app_metadata_mapper: self.run_data.app_metadata_mapper.clone(),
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
