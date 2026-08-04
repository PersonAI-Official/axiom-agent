//! 活跃子智能体注册表

use std::sync::{Arc, Weak};

use parking_lot::Mutex;

use crate::agent::ChatAgent;

/// 活跃子智能体注册表
///
/// 以弱引用跟踪正在执行的子智能体 ChatAgent，
/// 支持按需停止与执行完毕后的自动清理。
#[derive(Default)]
pub struct ActiveSubAgentRegistry {
    agents: Mutex<Vec<Weak<ChatAgent>>>,
}

impl ActiveSubAgentRegistry {
    pub fn register(&self, agent: &Arc<ChatAgent>) {
        self.agents.lock().push(Arc::downgrade(agent));
    }

    pub fn unregister(&self, agent: &Arc<ChatAgent>) {
        self.agents
            .lock()
            .retain(|weak| weak.upgrade().map_or(false, |a| !Arc::ptr_eq(&a, agent)));
    }

    /// 返回仍存活的子智能体，并清理已释放的弱引用
    pub fn live_agents(&self) -> Vec<Arc<ChatAgent>> {
        let mut guard = self.agents.lock();
        let live: Vec<Arc<ChatAgent>> = guard.iter().filter_map(|w| w.upgrade()).collect();
        guard.retain(|w| w.strong_count() > 0);
        live
    }

    pub fn stop_all(&self) {
        for agent in self.live_agents() {
            agent.stop_react_loop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use crate::agent::{ChatAgent, ChatAgentOption, PersonAgentEngineBuilder};
    use crab_chatmodel::ChatAiModelConfig;
    use crate::AguiEventHandler;

    fn build_test_agent() -> Arc<ChatAgent> {
        let config = ChatAiModelConfig {
            api_key: Some("key".to_string()),
            model_url: Some("http://localhost".to_string()),
            model_code: Some("model".to_string()),
            ..Default::default()
        };
        let agui_handler: AguiEventHandler = Arc::new(|_| {});
        let agent = PersonAgentEngineBuilder::new()
            .handler_context(Arc::new(crate::sub_agent_manager::tests::MockHandlerContext::default()))
            .chat_agent_option(ChatAgentOption::default())
            .chat_ai_model_config(config)
            .agui_event_handler(agui_handler)
            .build()
            .expect("构建测试智能体失败");
        Arc::new(agent)
    }

    #[test]
    fn registry_register_and_unregister() {
        let registry = ActiveSubAgentRegistry::default();
        let agent_a = build_test_agent();
        let agent_b = build_test_agent();
        registry.register(&agent_a);
        registry.register(&agent_b);
        assert_eq!(registry.live_agents().len(), 2);

        registry.unregister(&agent_a);
        let live = registry.live_agents();
        assert_eq!(live.len(), 1);
        assert!(Arc::ptr_eq(&live[0], &agent_b));
    }

    #[test]
    fn registry_purges_dropped_agents() {
        let registry = ActiveSubAgentRegistry::default();
        let agent = build_test_agent();
        registry.register(&agent);
        drop(agent);
        assert!(registry.live_agents().is_empty());
    }

    #[test]
    fn registry_stop_all_runs_with_mixed_agents() {
        let registry = ActiveSubAgentRegistry::default();
        let live = build_test_agent();
        let dropped = build_test_agent();
        registry.register(&live);
        registry.register(&dropped);
        drop(dropped);
        registry.stop_all();
        assert_eq!(registry.live_agents().len(), 1);
        assert!(Arc::ptr_eq(&registry.live_agents()[0], &live));
    }
}