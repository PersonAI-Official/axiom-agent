//! 配置驱动的子智能体委派处理器

use std::sync::Arc;

use crate::handler::{DelegationContext, SubAgentChatHandler};
use crate::sub_agent_manager::{MAX_DELEGATION_DEPTH, SubAgentManager};

/// 配置驱动的子智能体委派处理器
///
/// 绑定配置的下级 ID 集合（list_configured_children）与本级调用链上下文：
/// - 集合外 ID 直接返回错误文本；
/// - 目标命中祖先序列（含自身）返回「禁止循环委派」；
/// - 委派深度超过 [`MAX_DELEGATION_DEPTH`] 返回「已达到最大委派深度」；
/// 校验通过的调用经 SubAgentManager 按 ID 路由（内置 ID 与未知 ID 逻辑不变），
/// 并把本级调用链上下文（祖先序列 + 本级 ID、深度 +1、本级 invocationId）贯通给下级。
pub struct ConfiguredDelegationHandler {
    allowed_children: Vec<String>,
    manager: Arc<dyn SubAgentManager>,
    /// 本级调用链上下文（祖先序列含主 agent_id 与本级 ID，深度为本级深度）
    base_context: DelegationContext,
    /// 本级调用的 invocationId（作为下级 ref 的 parent_invocation_id）
    own_invocation_id: Option<String>,
}

impl ConfiguredDelegationHandler {
    pub fn new(
        allowed_children: Vec<String>,
        manager: Arc<dyn SubAgentManager>,
        base_context: DelegationContext,
        own_invocation_id: Option<String>,
    ) -> Self {
        Self {
            allowed_children,
            manager,
            base_context,
            own_invocation_id,
        }
    }
}

#[async_trait::async_trait]
impl SubAgentChatHandler for ConfiguredDelegationHandler {
    async fn chat_with_sub_agent(&self, sub_agent_id: &str, content: &str) -> String {
        self.chat_with_sub_agent_with_context(sub_agent_id, content, DelegationContext::default())
            .await
    }

    async fn chat_with_sub_agent_with_context(
        &self,
        sub_agent_id: &str,
        content: &str,
        context: DelegationContext,
    ) -> String {
        if let Err(message) = self.validate_delegation(sub_agent_id) {
            return message;
        }
        // 出站上下文：父级会话由工具层注入（本级 conversation_id），
        // 祖先序列与深度沿调用链贯通（本级已是最后一环，由管理器侧追加下级 ID 与深度）
        let outbound = DelegationContext {
            parent_conversation_id: context.parent_conversation_id,
            parent_invocation_id: self.own_invocation_id.clone(),
            ancestor_sub_agent_ids: self.base_context.ancestor_sub_agent_ids.clone(),
            depth: self.base_context.depth,
        };
        self.manager
            .chat_with_sub_agent_by_id(sub_agent_id, content, &outbound)
            .await
    }

    async fn search_context(&self, task_content: &str) -> String {
        match self.manager.search_context_handler() {
            Some(handler) => handler.search_context(task_content).await,
            None => "子智能体委派链路未初始化".to_string(),
        }
    }

    fn validate_delegation(&self, sub_agent_id: &str) -> Result<(), String> {
        if self
            .base_context
            .ancestor_sub_agent_ids
            .iter()
            .any(|id| id == sub_agent_id)
        {
            return Err(format!(
                "子智能体委派失败：禁止循环委派 ID 为 {} 的子智能体",
                sub_agent_id
            ));
        }
        if self.base_context.depth + 1 > MAX_DELEGATION_DEPTH {
            return Err(format!(
                "子智能体委派失败：已达到最大委派深度 {}",
                MAX_DELEGATION_DEPTH
            ));
        }
        if !self.allowed_children.iter().any(|id| id == sub_agent_id) {
            return Err(format!(
                "子智能体委派失败：无权委派 ID 为 {} 的子智能体",
                sub_agent_id
            ));
        }
        self.manager.validate_delegation_target(sub_agent_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use crate::handler::{DelegationContext, SubAgentChatHandler};
    use crate::sub_agent_manager::SubAgentManager;

    struct MockManager;

    #[async_trait::async_trait]
    impl SubAgentManager for MockManager {
        fn search_context_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>> { None }
        fn long_memory_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>> { None }
        fn ontology_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>> { None }
        fn skill_refiner_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>> { None }
        fn stop_all_react_loops(&self) {}
        async fn chat_with_sub_agent_by_id(
            &self,
            sub_agent_id: &str,
            _content: &str,
            _context: &DelegationContext,
        ) -> String {
            format!("routed:{}", sub_agent_id)
        }
    }

    fn make_delegation_handler(children: Vec<&str>) -> ConfiguredDelegationHandler {
        ConfiguredDelegationHandler::new(
            children.into_iter().map(String::from).collect(),
            Arc::new(MockManager),
            DelegationContext::default(),
            None,
        )
    }

    #[tokio::test]
    async fn delegation_handler_allows_configured_child() {
        let handler = make_delegation_handler(vec!["child-a"]);
        let reply = handler.chat_with_sub_agent("child-a", "task").await;
        assert_eq!(reply, "routed:child-a");
    }

    #[tokio::test]
    async fn delegation_handler_rejects_unconfigured_id() {
        let handler = make_delegation_handler(vec!["child-a"]);
        let reply = handler.chat_with_sub_agent("child-b", "task").await;
        assert!(reply.contains("无权委派"));
        assert!(reply.contains("child-b"));
    }

    #[tokio::test]
    async fn delegation_handler_rejects_cyclic_delegation() {
        let handler = ConfiguredDelegationHandler::new(
            vec!["child-a".to_string()],
            Arc::new(MockManager),
            DelegationContext {
                ancestor_sub_agent_ids: vec!["main".to_string(), "agent-a".to_string()],
                depth: 1,
                ..Default::default()
            },
            None,
        );
        let reply = handler.chat_with_sub_agent("agent-a", "task").await;
        assert!(reply.contains("禁止循环委派"));
        assert!(reply.contains("agent-a"));
        let reply = handler.chat_with_sub_agent("main", "task").await;
        assert!(reply.contains("禁止循环委派"));
    }

    #[tokio::test]
    async fn delegation_handler_rejects_when_max_depth_exceeded() {
        let handler = ConfiguredDelegationHandler::new(
            vec!["child-a".to_string()],
            Arc::new(MockManager),
            DelegationContext {
                ancestor_sub_agent_ids: vec!["main".to_string(), "a".to_string(), "b".to_string(), "c".to_string()],
                depth: MAX_DELEGATION_DEPTH,
                ..Default::default()
            },
            None,
        );
        let reply = handler.chat_with_sub_agent("child-a", "task").await;
        assert!(reply.contains("已达到最大委派深度"));
    }

    #[tokio::test]
    async fn delegation_handler_at_boundary_depth_still_allows() {
        let handler = ConfiguredDelegationHandler::new(
            vec!["child-a".to_string()],
            Arc::new(MockManager),
            DelegationContext {
                ancestor_sub_agent_ids: vec!["main".to_string(), "a".to_string(), "b".to_string()],
                depth: MAX_DELEGATION_DEPTH - 1,
                ..Default::default()
            },
            None,
        );
        let reply = handler.chat_with_sub_agent("child-a", "task").await;
        assert_eq!(reply, "routed:child-a");
    }

    #[tokio::test]
    async fn delegation_handler_search_context_without_builtin_returns_uninitialized() {
        let handler = make_delegation_handler(vec![]);
        let reply = handler.search_context("task").await;
        assert!(reply.contains("未初始化"));
    }

    struct CtxCapturingManager {
        captured: Arc<parking_lot::Mutex<Option<DelegationContext>>>,
    }

    #[async_trait::async_trait]
    impl SubAgentManager for CtxCapturingManager {
        fn search_context_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>> { None }
        fn long_memory_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>> { None }
        fn ontology_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>> { None }
        fn skill_refiner_handler(&self) -> Option<Arc<dyn SubAgentChatHandler>> { None }
        fn stop_all_react_loops(&self) {}
        async fn chat_with_sub_agent_by_id(
            &self,
            _sub_agent_id: &str,
            _content: &str,
            context: &DelegationContext,
        ) -> String {
            *self.captured.lock() = Some(context.clone());
            "routed".to_string()
        }
    }

    #[tokio::test]
    async fn delegation_handler_with_context_passes_parent_conversation_id() {
        let captured = Arc::new(parking_lot::Mutex::new(None));
        let handler = ConfiguredDelegationHandler::new(
            vec!["child-a".to_string()],
            Arc::new(CtxCapturingManager {
                captured: captured.clone(),
            }),
            DelegationContext {
                ancestor_sub_agent_ids: vec!["main".to_string(), "agent-a".to_string()],
                depth: 1,
                ..Default::default()
            },
            Some("inv-a".to_string()),
        );
        let reply = handler
            .chat_with_sub_agent_with_context(
                "child-a",
                "task",
                DelegationContext {
                    parent_conversation_id: Some("conv-a".to_string()),
                    ..Default::default()
                },
            )
            .await;
        assert_eq!(reply, "routed");
        let ctx = captured.lock().take().expect("应捕获委派上下文");
        assert_eq!(ctx.parent_conversation_id.as_deref(), Some("conv-a"));
        assert_eq!(ctx.parent_invocation_id.as_deref(), Some("inv-a"));
        assert_eq!(ctx.ancestor_sub_agent_ids, vec!["main".to_string(), "agent-a".to_string()]);
        assert_eq!(ctx.depth, 1);
    }
}