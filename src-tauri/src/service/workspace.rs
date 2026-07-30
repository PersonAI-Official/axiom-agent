//! Workspace / Quest 共享业务逻辑
//!
//! 仅保留运维会话创建内部的 `create_quest`（ops 会话 = quest_info + ops_chat_session 绑定）；
//! free 模式的工作空间/任务命令已随非运维功能移除。

use crate::config::AppState;
use crate::error::AppError;

pub async fn create_quest(
    state: &AppState,
    workspace_id: String,
    name: String,
) -> Result<crab_storage::QuestInfoPo, AppError> {
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let po = crab_storage::QuestInfoPo {
        id: uuid::Uuid::new_v4().to_string().replace("-", ""),
        workspace_id,
        name,
        create_time: Some(now),
    };
    state.quest_info_mapper.insert(&po).await?;
    Ok(po)
}
