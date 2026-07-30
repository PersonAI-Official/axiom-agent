//! 子智能体处理器模块
//!
//! 对应 Java: `handler/subAgent/` 包
//!
//! 提供子智能体的管理能力，包括增删查等操作，
//! 以及子智能体标识和基本信息数据模型。

use serde::{Deserialize, Serialize};

// ─── 子智能体标识 ────────────────────────────────────────────

/// 子智能体标识
///
/// 对应 Java: `SubAgentRef` (Java record)
///
/// 用于在事件中标识事件来源的子智能体，前端据此区分主智能体与子智能体的事件消息。
/// 为 None 表示主智能体事件。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubAgentRef {
    /// 子智能体标识
    pub sub_agent_id: String,
    /// 子智能体名称
    pub sub_agent_name: String,
    /// 调用唯一标识，每次子智能体调用生成新 UUID
    pub invocation_id: String,
    /// 父级调用的 invocationId（多级委派场景由父级传入；主智能体直接委派时为 None）
    #[serde(default)]
    pub parent_invocation_id: Option<String>,
}

impl SubAgentRef {
    /// 创建子智能体标识（自动生成 invocation_id）
    ///
    /// 对应 Java: `new SubAgentRef(subAgentId, subAgentName)`
    pub fn new(sub_agent_id: impl Into<String>, sub_agent_name: impl Into<String>) -> Self {
        Self {
            sub_agent_id: sub_agent_id.into(),
            sub_agent_name: sub_agent_name.into(),
            invocation_id: uuid::Uuid::new_v4().to_string(),
            parent_invocation_id: None,
        }
    }

    /// 创建子智能体标识（指定 invocation_id）
    ///
    /// 对应 Java: `new SubAgentRef(subAgentId, subAgentName, invocationId)`
    pub fn with_invocation_id(
        sub_agent_id: impl Into<String>,
        sub_agent_name: impl Into<String>,
        invocation_id: impl Into<String>,
    ) -> Self {
        Self {
            sub_agent_id: sub_agent_id.into(),
            sub_agent_name: sub_agent_name.into(),
            invocation_id: invocation_id.into(),
            parent_invocation_id: None,
        }
    }

    /// 设置父级调用标识（多级委派场景：父级把自己的 invocation_id 传给下级）
    pub fn with_parent_invocation_id(mut self, parent_invocation_id: impl Into<String>) -> Self {
        self.parent_invocation_id = Some(parent_invocation_id.into());
        self
    }
}

// ─── 委派调用上下文 ──────────────────────────────────────────

/// 委派调用上下文
///
/// 携带调用方（父级）会话信息，沿委派工具链路向下传递：
/// 交互式子智能体据此写 short_term_memory（parent_conversation_id）并构造多级调用链 ref。
/// 后台调用路径（前置检索、后置维护链）不经过本上下文。
#[derive(Debug, Clone, Default)]
pub struct DelegationContext {
    /// 父级会话 ID（主智能体/父级子智能体的 conversation_id）
    pub parent_conversation_id: Option<String>,
    /// 父级调用的 invocationId（主智能体直接委派为 None；多级场景由父级填入）
    pub parent_invocation_id: Option<String>,
    /// 调用链祖先 ID 序列（含主 agent_id 与链上各级子智能体 ID），用于循环委派防护
    pub ancestor_sub_agent_ids: Vec<String>,
    /// 调用方所处的委派深度（主智能体为 0，每级子智能体 +1）
    pub depth: u32,
}

// ─── 子智能体信息 ────────────────────────────────────────────

/// 子智能体基本信息
///
/// 对应 Java: `SubAgentInfo`
///
/// 用于工具注册时获取子智能体元数据，生成动态工具名称和描述。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SubAgentInfo {
    /// 子智能体标识（对应 sub_agent 表的 id）
    pub sub_agent_id: String,
    /// 子智能体名称
    pub sub_agent_name: String,
    /// 子智能体角色
    pub sub_agent_role: String,
    /// 子智能体描述
    pub sub_agent_description: String,
    /// 子智能体类型（local / remote / virtual）
    pub r#type: String,
    /// 工具集编码（JSON 数组格式，如 ["SKILL_READ", "GRAPH_READ"]）
    pub tool_categories: String,
    /// 系统提示词（来自 ai_agent_config 的 soulContent 配置项，agent_id = 子智能体 ID，仅 local 类型子智能体使用）
    pub system_prompt: Option<String>,
}

// ─── 子智能体处理器 ──────────────────────────────────────────

/// 子智能体处理器
///
/// 对应 Java: `SubAgentHandler`
///
/// 提供子智能体的管理能力，包括增删查等操作。
pub trait SubAgentHandler: Send + Sync {
    /// 查询子智能体列表（用于工具注册）
    ///
    /// 对应 Java: `listForTools`
    ///
    /// # 返回
    /// 子智能体基本信息列表
    fn list_sub_agents(&self) -> Vec<SubAgentInfo>;

    /// 根据 ID 查询单个子智能体信息（含系统提示词）
    ///
    /// 对应 Java: `getSubAgentInfo`
    ///
    /// # 参数
    /// - `id` - 子智能体标识
    ///
    /// # 返回
    /// 子智能体信息，未找到时返回 None
    fn get_sub_agent(&self, id: &str) -> Option<SubAgentInfo>;

    /// 查询指定智能体配置的下级子智能体 ID 列表
    ///
    /// 数据来自 ai_agent_relation 表（source_agent_id → target_agent_id）。
    /// 返回空列表表示未配置下级，调用方据此不注入委派工具（callSubAgent）。
    fn list_configured_children(&self, source_agent_id: &str) -> Vec<String>;

    /// 添加虚拟子智能体
    ///
    /// 对应 Java: `addVirtualSubAgent`
    ///
    /// # 参数
    /// - `info` - 子智能体信息
    ///
    /// # 返回
    /// 创建的子智能体 ID
    fn add_virtual_sub_agent(&self, info: SubAgentInfo) -> String;

    /// 删除虚拟子智能体
    ///
    /// 对应 Java: `deleteVirtualSubAgent`
    ///
    /// # 参数
    /// - `id` - 子智能体 ID
    ///
    /// # 返回
    /// 删除是否成功
    fn delete_virtual_sub_agent(&self, id: &str) -> bool;

    /// 获取子智能体技能内容
    ///
    /// 对应 Java: `getSubAgentSkill`
    ///
    /// # 参数
    /// - `id` - 子智能体 ID
    ///
    /// # 返回
    /// 技能内容，未找到时返回 None
    fn get_sub_agent_skill(&self, id: &str) -> Option<String>;

    /// 获取子智能体好友印象
    ///
    /// 对应 Java: `getSubAgentImpression`
    ///
    /// # 参数
    /// - `id` - 子智能体 ID
    ///
    /// # 返回
    /// 好友印象，未找到时返回 None
    fn get_sub_agent_impression(&self, id: &str) -> Option<String>;

    /// 获取子智能体自己的工具权限 map（ai_agent_config 的 toolPermissions 配置项，
    /// agent_id = 子智能体 ID；local 子智能体的生效权限来源，不继承主智能体）
    ///
    /// 配置缺失或解析失败时返回空 map（默认全部允许）。
    fn tool_permission_map(
        &self,
        sub_agent_id: &str,
    ) -> std::collections::HashMap<String, crab_reactmodel::ToolPermissionType>;
}

// ─── 子智能体对话处理器 ──────────────────────────────────────

/// 子智能体对话处理器
///
/// 对应 Java: `SubAgentHandler.chat()` / `SubAgentSearchContextHandler.searchHelpfulContext()`
///
/// 提供子智能体对话和上下文检索能力。
/// 由上层模块提供具体实现并注入，因为子智能体执行需要完整的 Agent 运行时。
#[async_trait::async_trait]
pub trait SubAgentChatHandler: Send + Sync {
    /// 与子智能体对话
    ///
    /// # 参数
    /// - `sub_agent_id` - 子智能体 ID
    /// - `content` - 对话内容
    ///
    /// # 返回
    /// 子智能体回复内容
    async fn chat_with_sub_agent(&self, sub_agent_id: &str, content: &str) -> String;

    /// 校验委派目标合法性（委派即挂起的派生前过滤）
    ///
    /// 默认实现不校验（直接通过）；配置驱动委派 handler 覆盖此方法做
    /// 循环/深度/配置集合校验。返回 Err 时该调用不派生、不触发挂起，
    /// 由工具同步执行产出错误文本走正常结果落库路径。
    ///
    /// # 参数
    /// - `sub_agent_id` - 目标子智能体 ID
    fn validate_delegation(&self, sub_agent_id: &str) -> Result<(), String> {
        let _ = sub_agent_id;
        Ok(())
    }

    /// 携带委派上下文的子智能体对话（委派工具链路入口）
    ///
    /// 默认实现忽略上下文，回退到 `chat_with_sub_agent`；
    /// 委派路由器与配置驱动委派 handler 覆盖此方法以贯通父级会话信息。
    ///
    /// # 参数
    /// - `sub_agent_id` - 子智能体 ID
    /// - `content` - 对话内容
    /// - `context` - 委派调用上下文（父级会话信息）
    ///
    /// # 返回
    /// 子智能体回复内容
    async fn chat_with_sub_agent_with_context(
        &self,
        sub_agent_id: &str,
        content: &str,
        context: DelegationContext,
    ) -> String {
        let _ = context;
        self.chat_with_sub_agent(sub_agent_id, content).await
    }

    /// 搜索有帮助的上下文信息
    ///
    /// 搜索长期记忆、技能、待办事项、定时任务和本地文件中的背景信息。
    ///
    /// # 参数
    /// - `task_content` - 任务内容
    ///
    /// # 返回
    /// 搜索到的上下文信息
    async fn search_context(&self, task_content: &str) -> String;
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sub_agent_ref_serializes_parent_invocation_id_camel_case() {
        let sub_agent_ref = SubAgentRef::with_invocation_id("sub-1", "子智能体", "inv-1")
            .with_parent_invocation_id("inv-parent");
        let value = serde_json::to_value(&sub_agent_ref).unwrap();
        assert_eq!(value["subAgentId"], "sub-1");
        assert_eq!(value["subAgentName"], "子智能体");
        assert_eq!(value["invocationId"], "inv-1");
        assert_eq!(value["parentInvocationId"], "inv-parent");
    }

    #[test]
    fn sub_agent_ref_defaults_parent_invocation_id_to_none() {
        let sub_agent_ref = SubAgentRef::new("sub-1", "子智能体");
        assert!(sub_agent_ref.parent_invocation_id.is_none());
        let value = serde_json::to_value(&sub_agent_ref).unwrap();
        assert!(value["parentInvocationId"].is_null());
    }

    #[test]
    fn sub_agent_ref_deserializes_legacy_payload_without_parent() {
        let json = serde_json::json!({
            "subAgentId": "sub-1",
            "subAgentName": "子智能体",
            "invocationId": "inv-1",
        });
        let sub_agent_ref: SubAgentRef = serde_json::from_value(json).unwrap();
        assert!(sub_agent_ref.parent_invocation_id.is_none());
    }
}
