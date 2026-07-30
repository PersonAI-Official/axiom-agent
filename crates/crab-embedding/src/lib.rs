//! # crab-embedding
//!
//! 向量嵌入模型，对应 Java 模块 `crab-ai-engine-embeddingmodel`。
//!
//! 支持两种工作模式:
//! - **直连模式** (Direct): 直接调用 OpenAI 标准嵌入 API
//! - **远程服务模式** (ServerRemote): 通过加密网关中转调用

pub mod builder;
pub mod config;
pub mod model;
pub mod vendor;

pub use builder::EmbeddingModelBuilder;
pub use config::EmbeddingConfig;
pub use model::EmbeddingModel;
pub use vendor::EmbeddingVendor;
