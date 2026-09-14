//! ChatAgent 运行时注册表
//!
//! 对应 Java: `ChatAgentRuntime.chatAgentCache` (ConcurrentMap<String, ChatAgent>)
//!
//! 按 questId 管理运行中/暂停中的 ChatAgent 实例，支持多 quest 并发:
//! - `stop_answering` 通过 questId 找到并停止智能体
//! - `answer_ask_user` 恢复 askUser 暂停的智能体
//! - `confirm_tool_executions` 恢复权限确认暂停的智能体

use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Mutex;

use crab_chatagent::{ChatAgent, SubAgentManager};

/// 智能体运行时持有者
#[derive(Clone)]
pub struct ChatAgentHolder {
    /// ChatAgent 实例
    pub agent: Arc<ChatAgent>,
    /// 智能体 ID（供按 agent 维度匹配运行实例）
    pub agent_id: String,
    /// 会话 ID
    pub conversation_id: String,
    /// 该 quest 的子智能体管理器（按 quest 维度定向停止）
    pub sub_agent_manager: Option<Arc<dyn SubAgentManager>>,
}

/// ChatAgent 注册表
///
/// 按 questId 管理运行中的 ChatAgent 实例，同一 quest 串行、跨 quest 并发。
pub struct ChatAgentRegistry {
    inner: Mutex<HashMap<String, ChatAgentHolder>>,
}

impl ChatAgentRegistry {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(HashMap::new()),
        }
    }

    /// 注册一个 ChatAgent
    pub async fn register(&self, quest_id: String, holder: ChatAgentHolder) {
        let mut map = self.inner.lock().await;
        map.insert(quest_id, holder);
    }

    /// 注销 ChatAgent
    pub async fn unregister(&self, quest_id: &str) {
        let mut map = self.inner.lock().await;
        map.remove(quest_id);
    }

    /// 获取 ChatAgent 的 Arc 引用
    pub async fn get(&self, quest_id: &str) -> Option<Arc<ChatAgent>> {
        let map = self.inner.lock().await;
        map.get(quest_id).map(|h| h.agent.clone())
    }

    /// 获取指定 quest 运行实例的会话 ID
    pub async fn get_conversation_id(&self, quest_id: &str) -> Option<String> {
        let map = self.inner.lock().await;
        map.get(quest_id).map(|h| h.conversation_id.clone())
    }

    /// 获取完整的 ChatAgentHolder 副本（含子智能体管理器）
    pub async fn get_holder(&self, quest_id: &str) -> Option<ChatAgentHolder> {
        let map = self.inner.lock().await;
        map.get(quest_id).cloned()
    }

    /// 停止智能体的 ReAct 循环
    pub async fn stop_agent(&self, quest_id: &str) -> bool {
        let map = self.inner.lock().await;
        if let Some(holder) = map.get(quest_id) {
            holder.agent.stop_react_loop();
            true
        } else {
            false
        }
    }

    /// 检查指定 quest 是否正在运行
    pub async fn is_running(&self, quest_id: &str) -> bool {
        let map = self.inner.lock().await;
        map.contains_key(quest_id)
    }

    /// 检查是否有任意 quest 在运行（仅用于记忆清空防护，不用于并发检查）
    pub async fn is_any_running(&self) -> bool {
        let map = self.inner.lock().await;
        !map.is_empty()
    }
}

impl Default for ChatAgentRegistry {
    fn default() -> Self {
        Self::new()
    }
}
