use thiserror::Error;

#[derive(Debug, Error)]
pub enum CodeGraphError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("walk error: {0}")]
    Walk(String),
    #[error("parse error: {0}")]
    Parse(String),
}
