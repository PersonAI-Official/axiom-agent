//! DB 子智能体处理器构建与执行

use std::sync::Arc;

use crab_chatmodel::FunctionTool;
use crab_reactmodel::{ToolCategory, ToolDefinition};

use crate::handler::{DelegationContext, SubAgentChatHandler, SubAgentInfo};
use crate::sub_agent_manager::{
    ConfiguredDelegationHandler, SubAgentChatHandlerImpl,
    SubAgentManager, SubAgentManagerDefault,
};
use crate::tools::{CallSubAgentTool, SearchContextTool, SourcedTool, ToolCategoryType};
use crate::ChatAgentOptionBuilder;

impl SubAgentManagerDefault {
    /// 构建绑定配置下级 ID 集合与本级调用链上下文的 subAgentWork 分类及委派 handler
    ///
    /// 返回 None 表示不注入委派工具：未配置下级、或管理器尚未绑定自身 Arc。
    pub(super) fn build_delegation_tooling(
        &self,
        children: Vec<String>,
        base_context: DelegationContext,
        own_invocation_id: Option<String>,
    ) -> Option<(ToolCategory, Arc<ConfiguredDelegationHandler>)> {
        if children.is_empty() {
            return None;
        }
        let manager = self
            .self_ref
            .get()
            .and_then(|w| w.upgrade())
            .map(|m| m as Arc<dyn SubAgentManager>)?;
        let handler = Arc::new(ConfiguredDelegationHandler::new(
            children,
            manager,
            base_context,
            own_invocation_id,
        ));
        let chat_handler: Arc<dyn SubAgentChatHandler> = handler.clone();
        let tools: Vec<Arc<dyn FunctionTool>> = vec![
            Arc::new(CallSubAgentTool::new(chat_handler.clone())),
            Arc::new(SearchContextTool::new(chat_handler)),
        ];
        let category_type = ToolCategoryType::SUB_AGENT_WORK;
        let definitions = tools
            .into_iter()
            .map(|tool| {
                let sourced = Arc::new(SourcedTool::new(
                    tool,
                    category_type.category_id,
                    category_type.display_name,
                )) as Arc<dyn FunctionTool>;
                ToolDefinition::new(sourced)
            })
            .collect();
        Some((
            ToolCategory {
                category_id: category_type.category_id.to_string(),
                name: category_type.display_name.to_string(),
                desc: category_type.description.to_string(),
                load_notice: None,
                tools: definitions,
            },
            handler,
        ))
    }

    /// 构建 DB 子智能体处理器（local/virtual 共用，运行与无状态续跑共用）
    ///
    /// 包含：工具分类解析、配置下级查询与委派工具集注入、
    /// 委派上下文/调用标识/完成回调贯通；virtual 子智能体标记权限继承主智能体。
    pub(super) fn build_db_handler(
        &self,
        info: &SubAgentInfo,
        child_context: DelegationContext,
        invocation_id: String,
    ) -> Result<SubAgentChatHandlerImpl, String> {
        let agent_option = ChatAgentOptionBuilder::new()
            .agent_id(self.handler_context.agent_id())
            .data_dir(self.handler_context.data_dir())
            .workspace(self.handler_context.workspace())
            .agent_base_url("http://localhost")
            .agent_apikey("internal")
            .workspace_id(self.handler_context.workspace_id())
            .quest_id(self.handler_context.quest_id())
            .react_max_iterations(20)
            .context_window_resolver(self.context_window_resolver.clone())
            .build()
            .map_err(|e| format!("子智能体 {} 配置构建失败: {}", info.sub_agent_name, e))?;
        let allowed_tool_categories: Vec<String> =
            serde_json::from_str(&info.tool_categories).unwrap_or_default();

        // 配置驱动的委派例外：仅当该 local 子智能体配置了下级时，
        // 才为其注入绑定下级 ID 集合的 subAgentWork 分类
        let children = self
            .handler_context
            .sub_agent_handler()
            .list_configured_children(&info.sub_agent_id);
        let delegation_tooling = self.build_delegation_tooling(
            children,
            child_context.clone(),
            Some(invocation_id.clone()),
        );
        let mut handler = SubAgentChatHandlerImpl::new(
            info.system_prompt.clone().unwrap_or_default(),
            info.sub_agent_id.clone(),
            info.sub_agent_name.clone(),
            info.r#type.clone(),
            self.chat_ai_model_config.clone(),
            self.handler_context.clone(),
            agent_option,
            allowed_tool_categories,
            self.all_tool_categories.clone(),
            self.agui_event_handler.clone(),
            self.active_agents.clone(),
        )
        .with_delegation_context(child_context)
        .with_invocation_id(invocation_id)
        .with_prompt_identity(crate::system_prompt::SubAgentPromptIdentity {
            sub_agent_id: info.sub_agent_id.clone(),
            name: info.sub_agent_name.clone(),
            role: info.sub_agent_role.clone(),
            description: info.sub_agent_description.clone(),
            dedicated_prompt: info.system_prompt.clone().unwrap_or_default(),
        });
        if info.r#type == "virtual" {
            handler = handler.with_inherit_main_permissions();
        }
        if let Some((category, delegation_handler)) = delegation_tooling {
            handler = handler.with_delegation_tooling(category, delegation_handler);
        }
        if let Some(completion_handler) = self.delegate_completion_handler.get() {
            handler = handler.with_delegate_completion_handler(completion_handler.clone());
        }
        Ok(handler)
    }

    /// 按 DB 记录动态构建并执行 local/virtual 类型子智能体（委派工具链路，交互式执行）
    pub(super) async fn run_db_sub_agent(
        &self,
        info: &SubAgentInfo,
        content: &str,
        context: &DelegationContext,
    ) -> String {
        // 调用链上下文：祖先序列追加本级 ID（首环追加主 agent_id），深度 +1
        let mut ancestors = context.ancestor_sub_agent_ids.clone();
        if ancestors.is_empty() {
            ancestors.push(self.handler_context.agent_id().to_string());
        }
        ancestors.push(info.sub_agent_id.clone());
        let child_context = DelegationContext {
            parent_conversation_id: context.parent_conversation_id.clone(),
            parent_invocation_id: context.parent_invocation_id.clone(),
            ancestor_sub_agent_ids: ancestors,
            depth: context.depth + 1,
        };

        // 本级调用标识：同时用于事件 ref 与下级 ref 的 parent_invocation_id
        let invocation_id = uuid::Uuid::new_v4().to_string();

        let handler = match self.build_db_handler(info, child_context, invocation_id) {
            Ok(h) => h,
            Err(message) => return message,
        };
        handler.chat_with_sub_agent(&info.sub_agent_id, content).await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use crate::handler::DelegationContext;
    use crate::sub_agent_manager::tests::build_test_manager;

    #[test]
    fn build_delegation_category_returns_none_without_children() {
        let manager = build_test_manager();
        assert!(manager
            .build_delegation_tooling(vec![], DelegationContext::default(), None)
            .is_none());
    }

    #[test]
    fn build_delegation_category_returns_none_without_bind_self() {
        let manager = build_test_manager();
        assert!(manager
            .build_delegation_tooling(
                vec!["child-a".to_string()],
                DelegationContext::default(),
                None,
            )
            .is_none());
    }

    #[test]
    fn build_delegation_category_builds_scoped_tools_after_bind_self() {
        let manager = Arc::new(build_test_manager());
        manager.bind_self();
        let (category, _handler) = manager
            .build_delegation_tooling(
                vec!["child-a".to_string()],
                DelegationContext::default(),
                None,
            )
            .expect("bind_self 后应能构建委派分类");
        assert_eq!(category.category_id, "subAgentWork");
        let names: Vec<&str> = category.tools.iter().map(|t| t.tool_name.as_str()).collect();
        assert_eq!(names, vec!["callSubAgent", "searchContext"]);
    }
}