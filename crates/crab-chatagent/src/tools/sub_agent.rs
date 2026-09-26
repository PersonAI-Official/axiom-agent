//! 子智能体工具模块
//!
//! 对应 Java: `tools/instance/subAgent/` 包
//!
//! 提供子智能体调用和上下文检索能力。

use std::collections::HashMap;
use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use crab_reactmodel::ToolPermissionType;
use serde_json::Value;

use crate::handler::{SubAgentChatHandler, SubAgentHandler, SubAgentInfo};
use crate::tools::{SessionMemoryScope, ToolBuildContext, ToolCategoryType};

const EXECUTOR_ID: &str = "subAgent";

/// 构建子智能体工具列表
pub fn build_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    let mut tools: Vec<Arc<dyn FunctionTool>> = Vec::new();

    tools.push(Arc::new(AddVirtualSubAgentTool::new(
        ctx.sub_agent_handler.clone(),
        ctx.permission_map.clone(),
    )));
    tools.push(Arc::new(DeleteVirtualSubAgentTool::new(ctx.sub_agent_handler.clone())));

    if let Some(ref chat_handler) = ctx.sub_agent_chat_handler {
        tools.push(Arc::new(CallSubAgentTool::new(chat_handler.clone())));
        tools.push(Arc::new(SearchContextTool::new(chat_handler.clone()).with_session_scope(ctx.session_scope.clone())));
    }

    tools
}

/// 计算当前主智能体可分配给虚拟子智能体的工具分类编码
///
/// 排除虚拟子智能体黑名单分类，以及全部工具均被主智能体权限配置为 No 的分类。
fn assignable_tool_categories(permission_map: &HashMap<String, ToolPermissionType>) -> Vec<&'static str> {
    crate::tools::get_tool_categories_metadata()
        .into_iter()
        .filter(|meta| !ToolCategoryType::SUB_AGENT_FORBIDDEN.contains(&meta.category_id))
        .filter(|meta| {
            meta.tools
                .iter()
                .any(|tool| permission_map.get(tool.name) != Some(&ToolPermissionType::No))
        })
        .map(|meta| meta.category_id)
        .collect()
}

// ─── callSubAgent 工具 ───────────────────────────────────────

pub struct CallSubAgentTool {
    chat_handler: Arc<dyn SubAgentChatHandler>,
}

impl CallSubAgentTool {
    pub fn new(chat_handler: Arc<dyn SubAgentChatHandler>) -> Self {
        Self { chat_handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for CallSubAgentTool {
    fn name(&self) -> &str { "callSubAgent" }
    fn description(&self) -> &str {
        "调用子智能体来处理特定任务。子智能体是拥有特定技能和角色的专用智能体。"
    }
    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("subAgentId", "string", Some(true), "目标子智能体 ID"),
            FunctionToolParam::new("content", "string", Some(true), "发送给子智能体的任务内容"),
        ]
    }
    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let sub_agent_id = arguments.get("sub_agent_id").or_else(|| arguments.get("subAgentId"))
            .and_then(|v| v.as_str()).unwrap_or("");
        let content = arguments.get("content").and_then(|v| v.as_str()).unwrap_or("");

        if sub_agent_id.is_empty() {
            return FunctionToolResult::failure("subAgentId 不能为空", EXECUTOR_ID);
        }
        if content.is_empty() {
            return FunctionToolResult::failure("content 不能为空", EXECUTOR_ID);
        }

        // react 引擎执行工具时注入的当前会话 ID（_conversationId），作为子智能体的父级会话贯通下去
        let context = crate::handler::DelegationContext {
            parent_conversation_id: arguments
                .get(crab_reactmodel::react::INTERNAL_CONVERSATION_ID_PARAM)
                .and_then(|v| v.as_str())
                .map(String::from),
            ..Default::default()
        };
        let reply = self
            .chat_handler
            .chat_with_sub_agent_with_context(sub_agent_id, content, context)
            .await;
        FunctionToolResult::success(reply, EXECUTOR_ID)
    }
}

// ─── addVirtualSubAgent 工具 ─────────────────────────────────

/// 创建临时（虚拟）子智能体
///
/// 对应 Java: `tools/instance/subAgent/AddVirtualSubAgentTool`
pub struct AddVirtualSubAgentTool {
    handler: Arc<dyn SubAgentHandler>,
    /// 主智能体工具权限 map（用于校验可分配的工具分类，与主智能体看齐）
    permission_map: HashMap<String, ToolPermissionType>,
}

impl AddVirtualSubAgentTool {
    pub fn new(
        handler: Arc<dyn SubAgentHandler>,
        permission_map: HashMap<String, ToolPermissionType>,
    ) -> Self {
        Self { handler, permission_map }
    }
}

#[async_trait::async_trait]
impl FunctionTool for AddVirtualSubAgentTool {
    fn name(&self) -> &str { "addVirtualSubAgent" }
    fn description(&self) -> &str {
        "创建一个临时（虚拟）子智能体，指定名称、角色、描述和可用的工具分类；创建后可通过 callSubAgent 委派任务给它，任务完成后用 deleteVirtualSubAgent 删除"
    }
    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("name", "string", Some(true), "子智能体名称"),
            FunctionToolParam::new("role", "string", Some(true), "子智能体角色（如：代码审查员、翻译专家）"),
            FunctionToolParam::new("description", "string", Some(true), "子智能体职责描述，用于委派时匹配任务"),
            FunctionToolParam::new("categories", "string", Some(false), "子智能体可用的工具分类编码 JSON 数组，如 [\"graphRead\"]；只能分配你当前可用的分类，缺省表示不限制（全部可用分类）"),
        ]
    }
    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let name = arguments.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let role = arguments.get("role").and_then(|v| v.as_str()).unwrap_or("");
        let description = arguments.get("description").and_then(|v| v.as_str()).unwrap_or("");

        if name.is_empty() {
            return FunctionToolResult::failure("name 不能为空", EXECUTOR_ID);
        }
        if role.is_empty() {
            return FunctionToolResult::failure("role 不能为空", EXECUTOR_ID);
        }

        // 工具分类：缺省/空 = 不限制；显式指定时校验必须在当前可分配范围内
        let raw_categories = arguments.get("categories");
        let requested: Vec<String> = match raw_categories {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::String(s)) if s.trim().is_empty() => Vec::new(),
            Some(Value::String(s)) => match serde_json::from_str::<Vec<String>>(s) {
                Ok(list) => list,
                Err(_) => {
                    return FunctionToolResult::failure(
                        "categories 必须是工具分类编码的 JSON 数组，如 [\"graphRead\"]",
                        EXECUTOR_ID,
                    )
                }
            },
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(|item| item.as_str().map(String::from))
                .collect(),
            _ => {
                return FunctionToolResult::failure(
                    "categories 必须是工具分类编码的 JSON 数组，如 [\"graphRead\"]",
                    EXECUTOR_ID,
                )
            }
        };

        let tool_categories = if requested.is_empty() {
            "[]".to_string()
        } else {
            let assignable = assignable_tool_categories(&self.permission_map);
            let invalid: Vec<&str> = requested
                .iter()
                .map(String::as_str)
                .filter(|id| !assignable.contains(id))
                .collect();
            if !invalid.is_empty() {
                return FunctionToolResult::failure(
                    format!(
                        "工具分类 [{}] 不可分配（不存在、不可分配给子智能体或你没有权限）；当前可分配的分类：[{}]",
                        invalid.join(", "),
                        assignable.join(", ")
                    ),
                    EXECUTOR_ID,
                );
            }
            serde_json::to_string(&requested).unwrap_or_else(|_| "[]".to_string())
        };

        let id = uuid::Uuid::new_v4().to_string().replace('-', "");
        let info = SubAgentInfo {
            sub_agent_id: id.clone(),
            sub_agent_name: name.to_string(),
            sub_agent_role: role.to_string(),
            sub_agent_description: description.to_string(),
            r#type: "virtual".to_string(),
            tool_categories,
            system_prompt: None,
        };
        let created_id = self.handler.add_virtual_sub_agent(info);
        FunctionToolResult::success(
            format!("已创建临时子智能体 {}（ID：{}）", name, created_id),
            EXECUTOR_ID,
        )
    }
}

// ─── deleteVirtualSubAgent 工具 ──────────────────────────────

/// 删除临时（虚拟）子智能体
///
/// 对应 Java: `tools/instance/subAgent/DeleteVirtualSubAgentTool`
pub struct DeleteVirtualSubAgentTool {
    handler: Arc<dyn SubAgentHandler>,
}

impl DeleteVirtualSubAgentTool {
    pub fn new(handler: Arc<dyn SubAgentHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for DeleteVirtualSubAgentTool {
    fn name(&self) -> &str { "deleteVirtualSubAgent" }
    fn description(&self) -> &str {
        "根据 ID 删除临时（虚拟）子智能体；任务完成后用于清理不再需要的子智能体"
    }
    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new("subAgentId", "string", Some(true), "要删除的子智能体 ID")]
    }
    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let sub_agent_id = arguments.get("sub_agent_id").or_else(|| arguments.get("subAgentId"))
            .and_then(|v| v.as_str()).unwrap_or("");

        if sub_agent_id.is_empty() {
            return FunctionToolResult::failure("subAgentId 不能为空", EXECUTOR_ID);
        }

        if self.handler.delete_virtual_sub_agent(sub_agent_id) {
            FunctionToolResult::success(
                format!("已删除子智能体（ID：{}）", sub_agent_id),
                EXECUTOR_ID,
            )
        } else {
            FunctionToolResult::failure(
                format!("删除子智能体失败（ID：{}）", sub_agent_id),
                EXECUTOR_ID,
            )
        }
    }
}

// ─── searchContext 工具 ──────────────────────────────────────

pub struct SearchContextTool {
    chat_handler: Arc<dyn SubAgentChatHandler>,
    /// 会话记忆范围（可选）：拼进检索任务头部，作为子智能体判定记忆归属的基准
    session_scope: Option<Arc<SessionMemoryScope>>,
}

impl SearchContextTool {
    pub fn new(chat_handler: Arc<dyn SubAgentChatHandler>) -> Self {
        Self {
            chat_handler,
            session_scope: None,
        }
    }

    /// 注入会话记忆范围（当前会话 ID + 绑定的主机资源）
    pub fn with_session_scope(mut self, scope: Option<Arc<SessionMemoryScope>>) -> Self {
        self.session_scope = scope;
        self
    }
}

#[async_trait::async_trait]
impl FunctionTool for SearchContextTool {
    fn name(&self) -> &str { "searchContext" }
    fn description(&self) -> &str {
        "从长期记忆和定时任务中搜索对当前任务有帮助的背景信息"
    }
    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "taskContent",
            "string",
            Some(true),
            "需要搜索背景信息的任务内容",
        )]
    }
    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let task_content = arguments.get("task_content").or_else(|| arguments.get("taskContent"))
            .and_then(|v| v.as_str()).unwrap_or("");

        if task_content.is_empty() {
            return FunctionToolResult::failure("taskContent 不能为空", EXECUTOR_ID);
        }

        let context = self.chat_handler.search_context(&self.with_session_header(task_content)).await;
        FunctionToolResult::success(context, EXECUTOR_ID)
    }
}

impl SearchContextTool {
    /// 在任务内容前拼接当前会话基准，供检索子智能体判定记忆归属：
    /// 与 serverIds 相交的为「本机记忆」，无出处的为「通用记忆」，
    /// 其余为「跨机记忆」（仅环境参考，不得作为本机证据）
    fn with_session_header(&self, task_content: &str) -> String {
        let Some(scope) = self.session_scope.as_ref() else {
            return task_content.to_string();
        };
        if scope.server_ids.is_empty() {
            return task_content.to_string();
        }
        format!(
            "【当前会话基准】会话ID: {}；绑定主机资源 serverIds: [{}]。\n\
             检索长期记忆时请以此判定每条记忆的归属：与本资源相交的是本机记忆；\
             未绑定资源的是通用记忆；属于其它资源的是跨机记忆（仅可作环境参考，不得作为本机证据）。\n\n任务内容：\n{}",
            scope.quest_id,
            scope.server_ids.join(","),
            task_content
        )
    }
}

// ─── 测试 ───────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct MockSubAgentChatHandler;

    #[async_trait::async_trait]
    impl SubAgentChatHandler for MockSubAgentChatHandler {
        async fn chat_with_sub_agent(&self, _sub_agent_id: &str, _content: &str) -> String {
            "reply".into()
        }
        async fn search_context(&self, _task_content: &str) -> String {
            "context".into()
        }
    }

    fn make_call_tool() -> CallSubAgentTool {
        CallSubAgentTool::new(Arc::new(MockSubAgentChatHandler))
    }

    fn make_search_tool() -> SearchContextTool {
        SearchContextTool::new(Arc::new(MockSubAgentChatHandler))
    }

    #[tokio::test]
    async fn test_call_sub_agent_success() {
        let tool = make_call_tool();
        let result = tool.execute(json!({"subAgentId": "agent1", "content": "hi"})).await;
        assert!(result.success);
    }

    #[tokio::test]
    async fn test_call_sub_agent_snake_case_compat() {
        let tool = make_call_tool();
        let result = tool.execute(json!({"sub_agent_id": "agent1", "content": "hi"})).await;
        assert!(result.success);
    }

    #[tokio::test]
    async fn test_call_sub_agent_empty_id() {
        let tool = make_call_tool();
        let result = tool.execute(json!({"content": "hi"})).await;
        assert!(!result.success);
        assert!(result.result.contains("subAgentId"));
    }

    #[tokio::test]
    async fn test_search_context_success() {
        let tool = make_search_tool();
        let result = tool.execute(json!({"taskContent": "task"})).await;
        assert!(result.success);
    }

    #[tokio::test]
    async fn test_search_context_snake_case_compat() {
        let tool = make_search_tool();
        let result = tool.execute(json!({"task_content": "task"})).await;
        assert!(result.success);
    }

    #[tokio::test]
    async fn test_search_context_empty_content() {
        let tool = make_search_tool();
        let result = tool.execute(json!({})).await;
        assert!(!result.success);
        assert!(result.result.contains("taskContent"));
    }

    struct CapturingHandler {
        captured: Arc<std::sync::Mutex<Option<crate::handler::DelegationContext>>>,
    }

    #[async_trait::async_trait]
    impl SubAgentChatHandler for CapturingHandler {
        async fn chat_with_sub_agent(&self, _sub_agent_id: &str, _content: &str) -> String {
            "reply".into()
        }
        async fn chat_with_sub_agent_with_context(
            &self,
            _sub_agent_id: &str,
            _content: &str,
            context: crate::handler::DelegationContext,
        ) -> String {
            *self.captured.lock().unwrap() = Some(context);
            "reply".into()
        }
        async fn search_context(&self, _task_content: &str) -> String {
            "context".into()
        }
    }

    #[tokio::test]
    async fn test_call_sub_agent_passes_parent_conversation_id() {
        let captured = Arc::new(std::sync::Mutex::new(None));
        let tool = CallSubAgentTool::new(Arc::new(CapturingHandler {
            captured: captured.clone(),
        }));
        let result = tool
            .execute(json!({"subAgentId": "agent1", "content": "hi", "_conversationId": "conv-parent-1"}))
            .await;
        assert!(result.success);
        let ctx = captured
            .lock()
            .unwrap()
            .take()
            .expect("应捕获委派上下文");
        assert_eq!(ctx.parent_conversation_id.as_deref(), Some("conv-parent-1"));
        assert!(ctx.parent_invocation_id.is_none());
    }

    struct MockSubAgentHandler {
        added: std::sync::Mutex<Vec<crate::handler::SubAgentInfo>>,
        deleted: std::sync::Mutex<Vec<String>>,
        delete_ok: bool,
    }

    impl SubAgentHandler for MockSubAgentHandler {
        fn list_sub_agents(&self) -> Vec<crate::handler::SubAgentInfo> {
            Vec::new()
        }
        fn get_sub_agent(&self, _id: &str) -> Option<crate::handler::SubAgentInfo> {
            None
        }
        fn list_configured_children(&self, _source_agent_id: &str) -> Vec<String> {
            Vec::new()
        }
        fn add_virtual_sub_agent(&self, info: crate::handler::SubAgentInfo) -> String {
            let id = info.sub_agent_id.clone();
            self.added.lock().unwrap().push(info);
            id
        }
        fn delete_virtual_sub_agent(&self, id: &str) -> bool {
            self.deleted.lock().unwrap().push(id.to_string());
            self.delete_ok
        }
        fn tool_permission_map(
            &self,
            _sub_agent_id: &str,
        ) -> std::collections::HashMap<String, crab_reactmodel::ToolPermissionType> {
            std::collections::HashMap::new()
        }
    }

    #[tokio::test]
    async fn test_add_virtual_sub_agent_success() {
        let handler = Arc::new(MockSubAgentHandler {
            added: std::sync::Mutex::new(Vec::new()),
            deleted: std::sync::Mutex::new(Vec::new()),
            delete_ok: true,
        });
        let tool = AddVirtualSubAgentTool::new(handler.clone(), HashMap::new());
        let result = tool
            .execute(json!({
                "name": "代码审查员",
                "role": "代码审查",
                "description": "审查代码质量",
                "categories": "[\"graphRead\"]"
            }))
            .await;
        assert!(result.success);
        let added = handler.added.lock().unwrap();
        assert_eq!(added.len(), 1);
        assert_eq!(added[0].r#type, "virtual");
        assert_eq!(added[0].sub_agent_name, "代码审查员");
        assert_eq!(added[0].tool_categories, "[\"graphRead\"]");
        assert!(!added[0].sub_agent_id.is_empty());
    }

    #[tokio::test]
    async fn test_add_virtual_sub_agent_default_tool_categories() {
        let handler = Arc::new(MockSubAgentHandler {
            added: std::sync::Mutex::new(Vec::new()),
            deleted: std::sync::Mutex::new(Vec::new()),
            delete_ok: true,
        });
        let tool = AddVirtualSubAgentTool::new(handler.clone(), HashMap::new());
        let result = tool
            .execute(json!({"name": "a", "role": "r"}))
            .await;
        assert!(result.success);
        assert_eq!(handler.added.lock().unwrap()[0].tool_categories, "[]");
    }

    #[tokio::test]
    async fn test_add_virtual_sub_agent_empty_name() {
        let handler = Arc::new(MockSubAgentHandler {
            added: std::sync::Mutex::new(Vec::new()),
            deleted: std::sync::Mutex::new(Vec::new()),
            delete_ok: true,
        });
        let tool = AddVirtualSubAgentTool::new(handler, HashMap::new());
        let result = tool.execute(json!({"role": "r"})).await;
        assert!(!result.success);
        assert!(result.result.contains("name"));
    }

    #[tokio::test]
    async fn test_add_virtual_sub_agent_rejects_unknown_category() {
        let handler = Arc::new(MockSubAgentHandler {
            added: std::sync::Mutex::new(Vec::new()),
            deleted: std::sync::Mutex::new(Vec::new()),
            delete_ok: true,
        });
        let tool = AddVirtualSubAgentTool::new(handler.clone(), HashMap::new());
        let result = tool
            .execute(json!({
                "name": "a",
                "role": "r",
                "categories": "[\"notExist\"]"
            }))
            .await;
        assert!(!result.success);
        assert!(result.result.contains("notExist"));
        assert!(result.result.contains("graphRead"), "错误信息应列出可分配分类");
        assert!(handler.added.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn test_add_virtual_sub_agent_rejects_forbidden_category() {
        let handler = Arc::new(MockSubAgentHandler {
            added: std::sync::Mutex::new(Vec::new()),
            deleted: std::sync::Mutex::new(Vec::new()),
            delete_ok: true,
        });
        let tool = AddVirtualSubAgentTool::new(handler.clone(), HashMap::new());
        let result = tool
            .execute(json!({
                "name": "a",
                "role": "r",
                "categories": ["subAgentWork"]
            }))
            .await;
        assert!(!result.success);
        assert!(result.result.contains("subAgentWork"));
        assert!(handler.added.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn test_add_virtual_sub_agent_rejects_category_without_main_permission() {
        let permission_map: HashMap<String, ToolPermissionType> = [
            "graphGetChildNodeList",
            "graphGetNodeById",
            "graphGetNodeContentById",
            "graphQuery",
            "graphGetRawMemory",
            "graphGetNodeEdges",
            "graphQueryEdges",
        ]
        .into_iter()
        .map(|name| (name.to_string(), ToolPermissionType::No))
        .collect();
        let handler = Arc::new(MockSubAgentHandler {
            added: std::sync::Mutex::new(Vec::new()),
            deleted: std::sync::Mutex::new(Vec::new()),
            delete_ok: true,
        });
        let tool = AddVirtualSubAgentTool::new(handler.clone(), permission_map);
        let result = tool
            .execute(json!({
                "name": "a",
                "role": "r",
                "categories": "[\"graphRead\"]"
            }))
            .await;
        assert!(!result.success, "全部工具被主智能体禁用（No）的分类不可分配");
        assert!(result.result.contains("graphRead"));
        assert!(handler.added.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn test_add_virtual_sub_agent_accepts_array_form_categories() {
        let handler = Arc::new(MockSubAgentHandler {
            added: std::sync::Mutex::new(Vec::new()),
            deleted: std::sync::Mutex::new(Vec::new()),
            delete_ok: true,
        });
        let tool = AddVirtualSubAgentTool::new(handler.clone(), HashMap::new());
        let result = tool
            .execute(json!({
                "name": "a",
                "role": "r",
                "categories": ["graphRead"]
            }))
            .await;
        assert!(result.success);
        assert_eq!(
            handler.added.lock().unwrap()[0].tool_categories,
            "[\"graphRead\"]"
        );
    }

    #[tokio::test]
    async fn test_delete_virtual_sub_agent_success() {
        let handler = Arc::new(MockSubAgentHandler {
            added: std::sync::Mutex::new(Vec::new()),
            deleted: std::sync::Mutex::new(Vec::new()),
            delete_ok: true,
        });
        let tool = DeleteVirtualSubAgentTool::new(handler.clone());
        let result = tool.execute(json!({"subAgentId": "agent1"})).await;
        assert!(result.success);
        assert_eq!(handler.deleted.lock().unwrap().as_slice(), ["agent1"]);
    }

    #[tokio::test]
    async fn test_delete_virtual_sub_agent_failure() {
        let handler = Arc::new(MockSubAgentHandler {
            added: std::sync::Mutex::new(Vec::new()),
            deleted: std::sync::Mutex::new(Vec::new()),
            delete_ok: false,
        });
        let tool = DeleteVirtualSubAgentTool::new(handler);
        let result = tool.execute(json!({"subAgentId": "agent1"})).await;
        assert!(!result.success);
    }

    #[tokio::test]
    async fn test_delete_virtual_sub_agent_empty_id() {
        let handler = Arc::new(MockSubAgentHandler {
            added: std::sync::Mutex::new(Vec::new()),
            deleted: std::sync::Mutex::new(Vec::new()),
            delete_ok: true,
        });
        let tool = DeleteVirtualSubAgentTool::new(handler);
        let result = tool.execute(json!({})).await;
        assert!(!result.success);
        assert!(result.result.contains("subAgentId"));
    }
}
