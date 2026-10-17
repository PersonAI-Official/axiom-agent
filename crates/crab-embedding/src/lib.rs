//! # crab-embedding
//!
//! 向量嵌入模型，对应 Java 模块 `crab-ai-engine-embeddingmodel`。
//!
//! 支持两种工作模式:
//! - **直连模式** (Direct): 直接调用 OpenAI 标准嵌入 API（设置页「自定义」，服务地址支持 base 或完整 `/embeddings`）
//! - **远程服务模式** (ServerRemote): 通过加密网关中转调用（设置页「远程」，默认）
//!
//! 远程模式下模型编码为空或为占位值 `default` 时省略请求体 `model` 字段，
//! 由服务端在启用中的嵌入模型间路由（服务端契约：客户端无需指定模型编码）。

pub mod builder;
pub mod config;
pub mod model;
pub mod vendor;

pub use builder::EmbeddingModelBuilder;
pub use config::EmbeddingConfig;
pub use model::EmbeddingModel;
pub use vendor::EmbeddingVendor;
