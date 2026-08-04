use thiserror::Error;

#[derive(Debug, Error)]
pub enum SkinError {
    #[error("皮肤ID不合法[{0}]，仅允许字母、数字、下划线、中划线，长度1-64")]
    InvalidId(String),
    #[error("皮肤不存在: {0}")]
    NotFound(String),
    #[error("皮肤已存在: {0}")]
    AlreadyExists(String),
    #[error("skin.json校验失败: {0}")]
    InvalidSkinJson(String),
    #[error("资源路径不合法: {0}")]
    InvalidResourcePath(String),
    #[error("文件超出大小限制: {0}")]
    TooLarge(String),
    #[error("操作被拒绝: {0}")]
    Forbidden(String),
    #[error("ZIP处理失败: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("IO错误: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON解析失败: {0}")]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, SkinError>;