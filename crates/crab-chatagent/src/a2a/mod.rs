//! A2A (Agent-to-Agent) 协议实现
//!
//! 对应 Java: `a2a-java-sdk` + `A2aManager` + `A2aController`
//!
//! 自行实现 JSON-RPC 2.0 协议处理，包含:
//! - JSON-RPC 请求/响应类型
//! - A2A 协议类型 (Message, Task, Artifact 等)
//! - 有界内存 TaskStore / QueueManager / PushNotificationStore
//! - AgentExecutor 桥接到 ChatAgent
//! - JSON-RPC 请求路由处理器

pub mod agent_executor;
pub mod jsonrpc;
pub mod push_notification;
pub mod queue_manager;
pub mod request_handler;
pub mod task_store;
pub mod types;

pub use agent_executor::A2aAgentExecutor;
pub use jsonrpc::{JsonRpcError, JsonRpcRequest, JsonRpcResponse, RpcError};
pub use queue_manager::A2aQueueManager;
pub use request_handler::A2aRequestHandler;
pub use task_store::BoundedTaskStore;
pub use types::*;
