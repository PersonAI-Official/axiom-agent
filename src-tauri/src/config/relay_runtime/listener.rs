use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use tauri::Emitter;
use crab_serverapi::relay::{
    self, AskUserAnswerMessage, ChatSendMessage, QuestMessageItem, QuestMessagesMessage, QuestNewMessage, QuestsListMessage,
    QuestSummary, RelayListener, ToolConfirmMessage, WorkspacesListMessage,
    WorkspaceSummary,
};

use tokio::sync::{mpsc, Mutex};

use crate::config::AgentRunData;

use super::handlers::{handle_ask_user_answer, handle_chat_send, handle_quest_new};
use super::helpers::load_quest_chat_messages;
use super::relay_loop::{current_device_name, current_millis, get_config};
use super::types::RelayInner;

pub(crate) struct RelayRuntimeListener {
    pub(crate) app: tauri::AppHandle,
    pub(crate) run_data: AgentRunData,
    pub(crate) inner: Arc<Mutex<RelayInner>>,
    pub(crate) tx: mpsc::Sender<String>,
    pub(crate) last_pong_at: Arc<AtomicU64>,
}

#[async_trait]
impl RelayListener for RelayRuntimeListener {
    async fn on_quest_new(&self, msg: QuestNewMessage) {
        let tx = self.tx.clone();
        let app = self.app.clone();
        let run_data = self.run_data.clone();
        let inner = self.inner.clone();

        tokio::spawn(async move {
            handle_quest_new(app, run_data, inner, tx, msg).await;
        });
    }

    async fn on_tool_confirm(&self, msg: ToolConfirmMessage) {
        let quest_id = msg.quest_id.clone();
        let tool_call_id = msg.tool_call_id.clone();
        let confirmed = msg.confirmed;

        // 从注册表获取运行中的 ChatAgent（有状态路径）
        let agent = self.run_data.chat_agent_registry.get(&quest_id).await;
        if let Some(agent) = agent {
            let _ = agent
                .resolve_pending_permission_tool_call(&tool_call_id, confirmed, None)
                .await;
            // 同批待确认全部处理完才恢复循环，仍有待确认时仅记录决策
            if !agent.pending_permission_all_resolved().await {
                tracing::info!(
                    "[relay] tool_confirm 同批仍有待确认工具，暂不恢复 quest_id={}",
                    quest_id
                );
                return;
            }
            let registry = self.run_data.chat_agent_registry.clone();
            let inner_clone = self.inner.clone();
            tokio::spawn(async move {
                let result = agent.resume().await;
                tracing::info!(
                    "[relay] tool_confirm 恢复完成 quest_id={}, result_len={}",
                    quest_id,
                    result.len()
                );
                if let Some(a) = registry.get(&quest_id).await {
                    if !a.is_awaiting_user_input() {
                        registry.unregister(&quest_id).await;
                        let mut inner = inner_clone.lock().await;
                        inner.quest_meta.remove(&quest_id);
                    }
                }
            });
        } else {
            tracing::warn!(
                "[relay] tool_confirm 未找到运行中的智能体 quest_id={}",
                quest_id
            );
        }
    }

    async fn on_ask_user_answer(&self, msg: AskUserAnswerMessage) {
        let app = self.app.clone();
        let tx = self.tx.clone();
        let run_data = self.run_data.clone();
        let inner = self.inner.clone();

        tokio::spawn(async move {
            handle_ask_user_answer(app, run_data, inner, tx, msg).await;
        });
    }

    async fn on_quest_messages(&self, msg: QuestMessagesMessage) {
        let tx = self.tx.clone();
        let run_data = self.run_data.clone();
        let quest_id = msg.quest_id.clone();
        let req_id = msg.req_id.clone();
        let limit = msg.limit.unwrap_or(20) as usize;
        let page = msg.page.unwrap_or(1) as usize;
        let before = msg.before;

        tokio::spawn(async move {
            let messages = load_quest_chat_messages(&run_data, &quest_id, page, limit, before).await;
            let has_more = messages.len() > limit;
            // 多取的 1 条仅用于判断 hasMore：helpers 返回正序（最旧在前），
            // 多余的 1 条在最旧端，须从头部剔除。若直接 take(limit) 会丢弃本窗口
            // 最新的一条事件（如 RUN_FINISHED），且游标前移后该事件永不回补
            let skip = messages.len().saturating_sub(limit);
            let items: Vec<QuestMessageItem> = messages.into_iter().skip(skip).collect();
            let result = relay::build_quest_messages_result(&req_id, &quest_id, &items, has_more);
            let _ = tx.send(result).await;
        });
    }

    async fn on_chat_send(&self, msg: ChatSendMessage) {
        let tx = self.tx.clone();
        let app = self.app.clone();
        let run_data = self.run_data.clone();
        let inner = self.inner.clone();

        tokio::spawn(async move {
            handle_chat_send(app, run_data, inner, tx, msg).await;
        });
    }

    async fn on_quest_cancel(&self, quest_id: String) {
        tracing::info!("[relay] 取消任务 quest_id={}", quest_id);

        // 设置停止标志
        {
            let flags = self.run_data.chat_stop_flags.lock().await;
            if let Some(flag) = flags.get(&quest_id) {
                flag.store(true, Ordering::Relaxed);
            }
        }
        // 通过注册表停止 ReAct 循环
        self.run_data.chat_agent_registry.stop_agent(&quest_id).await;

        // 清理元数据 + 发送 quest.done
        {
            let mut inner = self.inner.lock().await;
            inner.quest_meta.remove(&quest_id);
        }
        let done = relay::build_quest_done(&quest_id, "cancelled", None);
        let _ = self.tx.send(done).await;
    }

    async fn on_workspaces_list(&self, msg: WorkspacesListMessage) {
        // 单运维智能体收敛：系统只有一个默认工作空间
        let summaries: Vec<WorkspaceSummary> = vec![WorkspaceSummary {
            workspace_id: crate::config::DEFAULT_WORKSPACE_ID.to_string(),
            name: "默认工作空间".to_string(),
            agent_id: crate::config::DEFAULT_AGENT_ID.to_string(),
            agent_name: "默认智能体".to_string(),
        }];
        let result = relay::build_workspaces_list_result(&msg.req_id, &summaries);
        let _ = self.tx.send(result).await;
    }

    async fn on_quests_list(&self, msg: QuestsListMessage) {
        let quests = self
            .run_data
            .quest_info_mapper
            .select_all()
            .await
            .unwrap_or_default();

        let limit = msg.limit.unwrap_or(20) as usize;
        let registry = self.run_data.chat_agent_registry.clone();

        let mut summaries: Vec<QuestSummary> = Vec::new();
        for q in quests.into_iter().take(limit) {
            let status = if registry.is_running(&q.id).await {
                "running"
            } else {
                "finished"
            };
            summaries.push(QuestSummary {
                quest_id: q.id,
                title: q.name,
                status: status.to_string(),
                workspace_id: crate::config::DEFAULT_WORKSPACE_ID.to_string(),
                created_at: q.create_time.clone(),
                updated_at: q.create_time,
            });
        }

        let result = relay::build_quests_list_result(&msg.req_id, &summaries);
        let _ = self.tx.send(result).await;
    }

    async fn on_pong(&self) {
        self.last_pong_at.store(current_millis(), Ordering::Relaxed);
    }

    async fn on_client_online(&self, client_id: String) {
        tracing::info!("[relay] 移动端上线 client_id={}，发送 register", client_id);

        let client_id_self =
            get_config(&self.run_data.system_config_mapper, "serverAuthClientId").await;
        let device_name = current_device_name(&self.inner, &client_id_self).await;
        // 单运维智能体：注册列表恒为内置 default 智能体
        let agent_pairs: Vec<(String, String)> = vec![(
            crate::config::DEFAULT_AGENT_ID.to_string(),
            "默认智能体".to_string(),
        )];
        let register_json = relay::build_register(&device_name, &agent_pairs);
        let _ = self.tx.send(register_json).await;

        {
            let mut inner = self.inner.lock().await;
            inner.mobile_online = true;
        }
        let _ = self.app.emit("relay-status-changed", ());
    }

    async fn on_client_offline(&self, client_id: String) {
        tracing::info!("[relay] 移动端离线 client_id={}", client_id);
        {
            let mut inner = self.inner.lock().await;
            inner.mobile_online = false;
        }
        let _ = self.app.emit("relay-status-changed", ());
    }

    async fn on_closed(&self, code: u16, reason: String) {
        tracing::info!("[relay] 连接关闭 code={}, reason={}", code, reason);
    }

    async fn on_failure(&self, error: String) {
        tracing::warn!("[relay] 连接异常: {}", error);
    }
}