//! FFI 扩展加载模块
//!
//! 负责加载 SQLite 的两个 C 扩展：
//! - **sqlite-vec**: 向量检索扩展（vec0 虚拟表）
//! - **libsimple**: 中文分词扩展（jieba 分词器，用于 FTS5）

use std::path::{Path, PathBuf};

pub mod libsimple;
pub mod sqlite_vec;

/// 仅从调用方明确提供的资源根目录解析资源；禁止 cwd、可执行文件和编译源码回退。
pub(crate) fn resolve_resources_path(
    resource_root: &Path,
    relative: &str,
) -> Result<PathBuf, crate::error::StorageError> {
    let path = resource_root.join(relative);
    if path.exists() {
        Ok(path)
    } else {
        Err(crate::error::StorageError::Ffi(format!(
            "资源文件不存在: {}",
            path.display()
        )))
    }
}
