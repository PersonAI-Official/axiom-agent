//! 待办事项处理器模块
//!
//! 对应 Java: `handler/todo/` 包
//!
//! 提供待办事项的增删改查操作，支持 AI 自主维护备忘录。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

// ─── 待办事项处理器 ──────────────────────────────────────────

/// 待办事项处理器
///
/// 对应 Java: `TodoHandler`
///
/// 提供对待办事项的增删改查操作，支持 AI 自主维护备忘录。
pub trait TodoHandler: Send + Sync {
    /// 添加待办事项
    ///
    /// 对应 Java: `add`
    ///
    /// # 参数
    /// - `request` - 待办事项创建请求
    ///
    /// # 返回
    /// 创建的待办事项 ID
    fn add(&self, request: TodoItemSaveDto) -> String;

    /// 根据 ID 获取待办事项
    ///
    /// 对应 Java: `getById`
    ///
    /// # 参数
    /// - `id` - 待办事项 ID
    ///
    /// # 返回
    /// 待办事项详情，未找到时返回 None
    fn get_by_id(&self, id: &str) -> Option<TodoItemVo>;

    /// 查询待办事项列表
    ///
    /// 对应 Java: `list`
    ///
    /// # 返回
    /// 待办事项列表
    fn list(&self) -> Vec<TodoItemVo>;

    /// 更新待办事项
    ///
    /// 对应 Java: `update`
    ///
    /// # 参数
    /// - `id` - 待办事项 ID
    /// - `request` - 更新请求
    ///
    /// # 返回
    /// 更新是否成功
    fn update(&self, id: &str, request: TodoItemSaveDto) -> bool;

    /// 删除待办事项
    ///
    /// 对应 Java: `delete`
    ///
    /// # 参数
    /// - `id` - 待办事项 ID
    ///
    /// # 返回
    /// 删除是否成功
    fn delete(&self, id: &str) -> bool;

    /// 完成待办事项
    ///
    /// 对应 Java: `complete`
    ///
    /// # 参数
    /// - `id` - 待办事项 ID
    ///
    /// # 返回
    /// 完成是否成功
    fn complete(&self, id: &str) -> bool;
}

// ─── 待办事项 DTO ────────────────────────────────────────────

/// 待办事项创建/更新请求 DTO
///
/// 对应 Java: `TodoHandler.TodoItemSaveDto`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TodoItemSaveDto {
    /// 标题
    pub title: String,
    /// 内容
    pub content: String,
    /// 优先级
    pub priority: String,
}

/// 待办事项视图 VO
///
/// 对应 Java: `TodoHandler.TodoItemVo`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TodoItemVo {
    /// 待办事项唯一标识
    pub id: String,
    /// 标题
    pub title: String,
    /// 内容
    pub content: String,
    /// 优先级
    pub priority: String,
    /// 是否已完成
    pub completed: bool,
    /// 创建时间
    pub create_time: DateTime<Utc>,
    /// 更新时间
    pub update_time: DateTime<Utc>,
}
