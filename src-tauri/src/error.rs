//! 统一错误处理与响应类型
//!
//! 对应 Java 层的 `BusinessException` + `GlobalExceptionAdvice` + `Res`

use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};
use std::fmt;

// ==================== AppError ====================

/// 应用统一错误类型，对应 Java 的 BusinessException + GlobalExceptionAdvice
#[derive(Debug)]
#[allow(dead_code)]
pub enum AppError {
    /// 保留上游 HTTP 语义的错误（例如网关 403/404/429/502）
    Status { code: i32, message: String },
    /// 业务异常 (500)
    Business(String),
    /// 参数校验失败 (400)
    Validation(String),
    /// 未找到资源 (404)
    NotFound(String),
    /// 数据库错误
    Database(crab_storage::StorageError),
    /// IO 错误
    Io(std::io::Error),
    /// JSON 序列化错误
    Json(serde_json::Error),
    /// AI 模型错误
    AiModel(String),
    /// 内部错误
    Internal(String),
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AppError::Status { code, message } => write!(f, "请求失败({}): {}", code, message),
            AppError::Business(msg) => write!(f, "业务异常: {}", msg),
            AppError::Validation(msg) => write!(f, "参数校验失败: {}", msg),
            AppError::NotFound(msg) => write!(f, "未找到资源: {}", msg),
            AppError::Database(e) => write!(f, "数据库错误: {}", e),
            AppError::Io(e) => write!(f, "IO错误: {}", e),
            AppError::Json(e) => write!(f, "JSON序列化失败: {}", e),
            AppError::AiModel(msg) => write!(f, "AI模型错误: {}", msg),
            AppError::Internal(msg) => write!(f, "内部错误: {}", msg),
        }
    }
}

impl std::error::Error for AppError {}

impl Serialize for AppError {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let (code, message) = match self {
            AppError::Status { code, message } => (*code, message.clone()),
            AppError::Business(msg) => (500, msg.clone()),
            AppError::Validation(msg) => (400, msg.clone()),
            AppError::NotFound(msg) => (404, msg.clone()),
            AppError::Database(e) => (500, e.to_string()),
            AppError::Io(e) => (500, e.to_string()),
            AppError::Json(e) => (500, e.to_string()),
            AppError::AiModel(msg) => (500, msg.clone()),
            AppError::Internal(msg) => (500, msg.clone()),
        };
        let mut s = serializer.serialize_struct("AppError", 2)?;
        s.serialize_field("code", &code)?;
        s.serialize_field("msg", &message)?;
        s.end()
    }
}

impl From<crab_storage::StorageError> for AppError {
    fn from(e: crab_storage::StorageError) -> Self {
        AppError::Database(e)
    }
}

impl From<crab_serverapi::ServerApiError> for AppError {
    fn from(e: crab_serverapi::ServerApiError) -> Self {
        // SDK 0.2 将网关套餐路由错误结构化；保留其 HTTP 语义给前端，
        // 避免套餐外、无可用模型、积分不足被错误包装成普通 500。
        match e {
            crab_serverapi::ServerApiError::Gateway { status, message, .. } => {
                AppError::Status { code: status as i32, message }
            }
            other => AppError::Business(other.to_string()),
        }
    }
}

impl From<crab_skin::SkinError> for AppError {
    fn from(e: crab_skin::SkinError) -> Self {
        AppError::Business(e.to_string())
    }
}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        AppError::Io(e)
    }
}

impl From<serde_json::Error> for AppError {
    fn from(e: serde_json::Error) -> Self {
        AppError::Json(e)
    }
}

impl From<rust_xlsxwriter::XlsxError> for AppError {
    fn from(e: rust_xlsxwriter::XlsxError) -> Self {
        AppError::Business(format!("Excel 导出失败: {e}"))
    }
}

impl From<String> for AppError {
    fn from(s: String) -> Self {
        AppError::Business(s)
    }
}

impl From<&str> for AppError {
    fn from(s: &str) -> Self {
        AppError::Business(s.to_string())
    }
}

/// 应用统一 Result 类型
#[allow(dead_code)]
pub type Result<T> = std::result::Result<T, AppError>;

// ==================== Res ====================

/// 统一响应封装，对应 Java 的 `Res<T>`
///
/// 前端通过 `invoke()` 直接拿到此结构。
#[derive(Serialize, Clone)]
pub struct Res<T: Serialize> {
    pub code: i32,
    pub msg: String,
    pub data: Option<T>,
}

#[allow(dead_code)]
impl<T: Serialize> Res<T> {
    /// 成功响应
    pub fn ok(data: T) -> Self {
        Self {
            code: 200,
            msg: "success".into(),
            data: Some(data),
        }
    }

    /// 成功响应（无数据）
    pub fn ok_empty() -> Res<()> {
        Res {
            code: 200,
            msg: "success".into(),
            data: None,
        }
    }

    /// 错误响应
    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            code: 500,
            msg: msg.into(),
            data: None,
        }
    }

    /// 自定义响应
    pub fn custom(code: i32, msg: impl Into<String>, data: Option<T>) -> Self {
        Self {
            code,
            msg: msg.into(),
            data,
        }
    }
}
