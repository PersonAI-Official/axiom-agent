//! A2A AgentExecutor - 桥接 A2A 协议到 ChatAgent
//!
//! 对应 Java: `SpringA2aAgentExecutor`
//! 从 A2A Message 提取文本，调用 ChatAgent.run()，返回结果

use std::sync::Arc;

use crate::a2a::task_store::BoundedTaskStore;
use crate::a2a::types::{
    A2aArtifact, A2aMessage, A2aPart, A2aTask, A2aTaskStatus, StreamingEventKind, TaskState,
    extract_text_from_message,
};
use crate::a2a::queue_manager::A2aQueueManager;
use crate::ChatAgent;

/// A2A 智能体执行器
pub struct A2aAgentExecutor {
    task_store: Arc<BoundedTaskStore>,
    queue_manager: Arc<A2aQueueManager>,
}

impl A2aAgentExecutor {
    pub fn new(task_store: Arc<BoundedTaskStore>, queue_manager: Arc<A2aQueueManager>) -> Self {
        Self { task_store, queue_manager }
    }

    /// 执行 A2A 消息 (同步)
    ///
    /// 桥接逻辑: 提取文本 -> ChatAgent.run() -> 返回结果
    pub async fn execute(&self, task_id: &str, message: &A2aMessage, agent: &ChatAgent) -> A2aTask {
        let content = extract_text_from_message(message);
        let prefixed = format!("{} {}", build_collaboration_prefix(message), content);

        // 更新状态为 working
        let working_task = A2aTask {
            id: task_id.to_string(),
            context_id: None,
            status: A2aTaskStatus {
                state: TaskState::Working,
                message: Some(message.clone()),
                timestamp: Some(chrono::Utc::now().to_rfc3339()),
            },
            artifacts: Vec::new(),
            history: vec![message.clone()],
            metadata: None,
        };
        self.task_store.save(working_task.clone()).await;

        // 推送状态更新
        self.queue_manager.push(task_id, StreamingEventKind::TaskStatusUpdate {
            task_id: task_id.to_string(),
            status: working_task.status.clone(),
            final_event: false,
        }).await;

        // 调用 ChatAgent
        let reply = agent.run(&prefixed).await;

        // 构建完成结果
        let artifact = A2aArtifact {
            name: Some("reply".to_string()),
            description: None,
            parts: vec![A2aPart::Text { text: reply.clone(), metadata: None }],
            index: 0,
            metadata: None,
        };

        let completed_task = A2aTask {
            id: task_id.to_string(),
            context_id: None,
            status: A2aTaskStatus {
                state: TaskState::Completed,
                message: None,
                timestamp: Some(chrono::Utc::now().to_rfc3339()),
            },
            artifacts: vec![artifact],
            history: Vec::new(),
            metadata: None,
        };
        self.task_store.save(completed_task.clone()).await;

        // 推送完成事件
        self.queue_manager.push(task_id, StreamingEventKind::TaskStatusUpdate {
            task_id: task_id.to_string(),
            status: completed_task.status.clone(),
            final_event: true,
        }).await;
        self.queue_manager.close(task_id).await;

        completed_task
    }

    /// 取消任务
    pub async fn cancel(&self, task_id: &str) -> Result<A2aTask, String> {
        let task = self.task_store.get(task_id).await
            .ok_or_else(|| format!("Task not found: {task_id}"))?;

        if task.status.state.is_final() {
            return Err(format!("Task not cancelable: {task_id}"));
        }

        let canceled_task = A2aTask {
            id: task_id.to_string(),
            context_id: task.context_id,
            status: A2aTaskStatus {
                state: TaskState::Canceled,
                message: None,
                timestamp: Some(chrono::Utc::now().to_rfc3339()),
            },
            artifacts: task.artifacts,
            history: task.history,
            metadata: task.metadata,
        };
        self.task_store.save(canceled_task.clone()).await;
        self.queue_manager.close(task_id).await;

        Ok(canceled_task)
    }
}

/// 从 A2A 消息 metadata 中提取发送方智能体 ID，缺失时使用 "remote"
fn extract_sender_agent_id(message: &A2aMessage) -> String {
    if let Some(metadata) = &message.metadata {
        for key in ["agentId", "agent_id", "subAgentId"] {
            if let Some(id) = metadata.get(key).and_then(|v| v.as_str()) {
                if !id.trim().is_empty() {
                    return id.to_string();
                }
            }
        }
    }
    "remote".to_string()
}

/// 构建多智能体协同标记前缀，与系统提示词约定的 `[多智能体协作|智能体id{xxx}]` 格式一致
fn build_collaboration_prefix(message: &A2aMessage) -> String {
    format!("[多智能体协作|智能体id{{{}}}]", extract_sender_agent_id(message))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn make_message(metadata: Option<serde_json::Value>) -> A2aMessage {
        A2aMessage {
            role: "user".to_string(),
            parts: vec![],
            message_id: None,
            metadata,
        }
    }

    #[test]
    fn prefix_uses_sender_agent_id_from_metadata() {
        let message = make_message(Some(json!({"agentId": "agent-abc"})));
        assert_eq!(
            build_collaboration_prefix(&message),
            "[多智能体协作|智能体id{agent-abc}]"
        );
    }

    #[test]
    fn prefix_supports_snake_case_metadata_key() {
        let message = make_message(Some(json!({"agent_id": "agent-xyz"})));
        assert_eq!(
            build_collaboration_prefix(&message),
            "[多智能体协作|智能体id{agent-xyz}]"
        );
    }

    #[test]
    fn prefix_falls_back_to_remote_without_metadata() {
        let message = make_message(None);
        assert_eq!(
            build_collaboration_prefix(&message),
            "[多智能体协作|智能体id{remote}]"
        );
    }

    #[test]
    fn prefix_falls_back_to_remote_for_empty_id() {
        let message = make_message(Some(json!({"agentId": "  "})));
        assert_eq!(
            build_collaboration_prefix(&message),
            "[多智能体协作|智能体id{remote}]"
        );
    }
}
