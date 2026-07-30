//! FFI 扩展加载模块
//!
//! 负责加载 SQLite 的两个 C 扩展：
//! - **sqlite-vec**: 向量检索扩展（vec0 虚拟表）
//! - **libsimple**: 中文分词扩展（jieba 分词器，用于 FTS5）

use std::path::PathBuf;

pub mod libsimple;
pub mod sqlite_vec;

/// 解析 resources 目录下的资源路径
///
/// 依次尝试以下位置查找 `resources/` 目录：
/// 1. 当前工作目录
/// 2. 可执行文件所在目录
/// 3. 可执行文件所在目录的父目录（开发环境）
/// 4. CARGO_MANIFEST_DIR 向上逐级查找（编译时回退）
pub(crate) fn resolve_resources_path(relative: &str) -> Result<PathBuf, crate::error::StorageError> {
    // 1. 当前工作目录
    if let Ok(cwd) = std::env::current_dir() {
        let p = cwd.join("resources").join(relative);
        if p.exists() {
            return Ok(p);
        }
    }

    // 2. 可执行文件所在目录
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            let p = exe_dir.join("resources").join(relative);
            if p.exists() {
                return Ok(p);
            }
            // 3. 可执行文件父目录（开发环境常见）
            if let Some(exe_parent) = exe_dir.parent() {
                let p = exe_parent.join("resources").join(relative);
                if p.exists() {
                    return Ok(p);
                }
            }
        }
    }

    // 4. 从 CARGO_MANIFEST_DIR 向上逐级查找 resources 目录
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut current = manifest_dir.as_path();
    while let Some(parent) = current.parent() {
        let p = parent.join("resources").join(relative);
        if p.exists() {
            return Ok(p);
        }
        current = parent;
    }

    Err(crate::error::StorageError::Ffi(format!(
        "找不到资源文件: resources/{}",
        relative
    )))
}
