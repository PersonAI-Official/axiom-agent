//! 智能体配置处理器模块
//!
//! 对应 Java: `handler/agentConfig/` 包
//!
//! 提供灵魂内容和智能体基本信息的读写操作。

use serde::{Deserialize, Serialize};

// ─── 智能体配置处理器 ────────────────────────────────────────

/// 智能体配置处理器
///
/// 对应 Java: `AgentConfigHandler`
///
/// 提供灵魂内容和智能体基本信息的读写操作。
pub trait AgentConfigHandler: Send + Sync {
    /// 获取灵魂内容
    ///
    /// 对应 Java: `getSoulContent`
    ///
    /// # 返回
    /// 灵魂内容文本，未配置时返回空字符串
    fn get_soul_content(&self) -> String;

    /// 更新灵魂内容
    ///
    /// 对应 Java: `updateSoulContent`
    ///
    /// # 参数
    /// - `content` - 新的灵魂内容
    ///
    /// # 返回
    /// 更新是否成功
    fn update_soul_content(&self, content: &str) -> bool;

    /// 获取当前智能体信息
    ///
    /// 对应 Java: `getAgentInfo`
    ///
    /// # 返回
    /// 智能体信息
    fn get_agent_info(&self) -> AgentInfoVo;

    /// 更新智能体基本信息
    ///
    /// 对应 Java: `updateAgentInfo`
    ///
    /// # 参数
    /// - `name` - 智能体名称（可选，为 None 则不更新）
    /// - `description` - 智能体描述（可选，为 None 则不更新）
    ///
    /// # 返回
    /// 更新是否成功
    fn update_agent_info(&self, name: Option<&str>, description: Option<&str>) -> bool;
}

// ─── 智能体信息 VO ───────────────────────────────────────────

/// 智能体信息 VO
///
/// 对应 Java: `AgentConfigHandler.AgentInfoVo`
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AgentInfoVo {
    /// 智能体唯一标识
    pub agent_id: String,
    /// 智能体名称
    pub agent_name: String,
    /// 角色名称
    pub role_name: String,
    /// 智能体描述
    pub description: String,
    /// 系统提示词
    pub system_prompt: Option<String>,
}
