//! 看板组件处理器模块
//!
//! 提供看板组件（AI 对话生成的自包含 HTML）的创建/修改/删除/查询，
//! 支持智能体在对话中生成组件并保存到看板，或固定到桌面独立窗口。

use serde::{Deserialize, Serialize};

// ─── 看板组件事件处理器 ──────────────────────────────────────

/// 看板组件事件处理器
///
/// 组件数据操作由上层（如 src-tauri）实现，本接口仅负责将组件
/// 变更事件桥接到前端（`ops-widget-changed`），触发看板页刷新。
pub trait WidgetEventHandler: Send + Sync {
    /// 通知前端看板组件已变更（创建/修改/删除/固定状态变化）
    fn notify_widget_changed(&self);
}

// ─── 看板组件处理器 ──────────────────────────────────────────

/// 看板组件处理器
///
/// 提供看板组件的增删改查操作，支持 AI 自主创建与迭代组件。
pub trait WidgetHandler: Send + Sync {
    /// 创建组件
    ///
    /// # 参数
    /// - `request` - 组件内容（名称/描述/HTML）
    /// - `quest_id` - 来源会话 ID（可选，用于溯源）
    ///
    /// # 返回
    /// 创建成功的组件详情；失败时返回错误信息
    fn create(&self, request: WidgetSaveDto, quest_id: Option<&str>) -> Result<WidgetVo, String>;

    /// 修改组件 HTML（名称与描述保持不变，用于对话式局部迭代）
    ///
    /// # 返回
    /// 修改后的组件详情；组件不存在或失败时返回错误信息
    fn update_html(&self, id: &str, html: &str) -> Result<WidgetVo, String>;

    /// 删除组件
    ///
    /// # 返回
    /// 删除是否成功
    fn delete(&self, id: &str) -> Result<(), String>;

    /// 查询组件列表（不含 HTML 正文，避免上下文膨胀）
    fn list(&self) -> Vec<WidgetBriefVo>;

    /// 根据 ID 获取组件详情（含完整 HTML，用于在现有组件上修改）
    fn get(&self, id: &str) -> Option<WidgetVo>;
}

// ─── 看板组件 DTO ────────────────────────────────────────────

/// 组件创建请求 DTO
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WidgetSaveDto {
    /// 组件显示名称（支持中文）
    pub name: String,
    /// 组件用途描述（可选）
    pub description: String,
    /// 自包含 HTML 内容（内联 CSS/JS）
    pub html: String,
}

/// 组件摘要 VO（列表用，不含 HTML 正文）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WidgetBriefVo {
    pub id: String,
    pub name: String,
    pub description: String,
    /// 0 看板内 / 1 固定到桌面
    pub pinned: bool,
    pub sort_order: i64,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}

/// 组件详情 VO（含完整 HTML）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WidgetVo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub html: String,
    pub pinned: bool,
    pub sort_order: i64,
    pub create_time: Option<String>,
    pub update_time: Option<String>,
}
