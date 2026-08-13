//! 定时任务处理器模块
//!
//! 对应 Java: `handler/schedule/` 包
//!
//! 提供定时任务的增删改查操作。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

// ─── 定时任务处理器 ──────────────────────────────────────────

/// 定时任务处理器
///
/// 对应 Java: `ScheduleHandler`
///
/// 提供对定时任务的增删改查操作，支持 AI 自定义定时任务。
pub trait ScheduleHandler: Send + Sync {
    /// 添加定时任务
    ///
    /// 对应 Java: `add`
    ///
    /// # 参数
    /// - `request` - 定时任务创建请求
    ///
    /// # 返回
    /// 创建的定时任务 ID
    fn add(&self, request: ScheduleTaskSaveDto) -> String;

    /// 根据 ID 获取定时任务
    ///
    /// 对应 Java: `getById`
    ///
    /// # 参数
    /// - `id` - 定时任务 ID
    ///
    /// # 返回
    /// 定时任务详情，未找到时返回 None
    fn get_by_id(&self, id: &str) -> Option<ScheduleTaskVo>;

    /// 查询定时任务列表
    ///
    /// 对应 Java: `list`
    ///
    /// # 返回
    /// 定时任务列表
    fn list(&self) -> Vec<ScheduleTaskVo>;

    /// 更新定时任务
    ///
    /// 对应 Java: `update`
    ///
    /// # 参数
    /// - `id` - 定时任务 ID
    /// - `request` - 更新请求
    ///
    /// # 返回
    /// 更新是否成功
    fn update(&self, id: &str, request: ScheduleTaskSaveDto) -> bool;

    /// 删除定时任务
    ///
    /// 对应 Java: `delete`
    ///
    /// # 参数
    /// - `id` - 定时任务 ID
    ///
    /// # 返回
    /// 删除是否成功
    fn delete(&self, id: &str) -> bool;
}

// ─── 定时任务 DTO ────────────────────────────────────────────

/// 定时任务创建/更新请求 DTO
///
/// 对应 Java: `ScheduleHandler.ScheduleTaskSaveDto`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleTaskSaveDto {
    /// 任务名称
    pub name: String,
    /// Cron 表达式
    pub cron_expression: String,
    /// 任务内容
    pub task_content: String,
    /// 工作空间 ID（创建任务时所在的工作空间，触发时往该工作空间发送消息）
    pub workspace_id: String,
}

/// 定时任务视图 VO
///
/// 对应 Java: `ScheduleHandler.ScheduleTaskVo`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleTaskVo {
    /// 任务唯一标识
    pub id: String,
    /// 任务名称
    pub name: String,
    /// Cron 表达式
    pub cron_expression: String,
    /// 任务内容
    pub task_content: String,
    /// 创建时间
    pub create_time: DateTime<Utc>,
    /// 更新时间
    pub update_time: DateTime<Utc>,
}
