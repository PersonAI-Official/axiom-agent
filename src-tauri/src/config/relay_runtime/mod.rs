//! 移动端中继运行时
//!
//! 管理 WebSocket 长连接生命周期（连接 / register / 指数退避重连），
//! 将服务端转发的手机端指令桥接到本地智能体引擎：
//!
//! - `quest.new` -> 构建 ChatAgent 运行，AGUI 事件上行 `chat.event`
//! - `tool_confirm` -> 走现有 `ChatAgentRegistry` 恢复路径
//! - `quest.cancel` -> 停止标志 + 注册表停止
//! - `workspaces.list` / `quests.list` -> 查询本地 Mapper 透传
//! - `quest.messages` -> 读取本地 chatLog 分页返回历史消息

mod handlers;
mod helpers;
mod listener;
mod relay_loop;
mod types;

pub use types::RelayRuntime;