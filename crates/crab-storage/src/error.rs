//! 统一错误类型

use thiserror::Error;

/// 数据层错误类型
#[derive(Debug, Error)]
pub enum StorageError {
    /// 数据库错误
    #[error("数据库错误: {0}")]
    Database(#[from] rusqlite::Error),

    /// IO 错误
    #[error("IO错误: {0}")]
    Io(#[from] std::io::Error),

    /// JSON 序列化/反序列化错误
    #[error("JSON错误: {0}")]
    Json(#[from] serde_json::Error),

    /// FFI 扩展加载错误
    #[error("FFI扩展加载错误: {0}")]
    Ffi(String),

    /// 互斥锁获取失败
    #[error("互斥锁错误: {0}")]
    Lock(String),

    /// 其他内部错误
    #[error("{0}")]
    Other(String),
}

impl StorageError {
    /// 创建 FFI 错误
    pub fn ffi(msg: impl Into<String>) -> Self {
        Self::Ffi(msg.into())
    }

    /// 创建其他错误
    pub fn other(msg: impl Into<String>) -> Self {
        Self::Other(msg.into())
    }
}

/// 数据层 Result 别名
pub type Result<T> = std::result::Result<T, StorageError>;
