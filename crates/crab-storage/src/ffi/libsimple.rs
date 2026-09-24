//! libsimple 扩展加载
//!
//! 加载 libsimple 中文分词扩展（jieba 分词器），用于 FTS5 全文检索。
//! 对应 Java: `SimpleHikariCustomizer`

use std::path::{Path, PathBuf};

use rusqlite::Connection;

use crate::error::{Result, StorageError};

/// 加载 libsimple 扩展和 jieba 词典
///
/// 对应 Java: `SqliteExtensionDataSourceConfiguration.resolveSimpleLoadSql`
pub fn load_libsimple(conn: &Connection, resource_root: &Path) -> Result<()> {
    let lib_path = resolve_libsimple_path(resource_root)?;
    let dict_path = resolve_dict_path(resource_root)?;

    // 加载 libsimple 扩展
    unsafe {
        conn.load_extension(&lib_path, Some("sqlite3_simple_init"))
    }
    .map_err(|e| {
            StorageError::Ffi(format!(
                "加载 libsimple 扩展失败，路径: {}，错误: {}",
                lib_path.display(),
                e
            ))
        })?;

    // 加载 jieba 词典
    let dict_path_str = dict_path.to_string_lossy().replace('\\', "/");
    conn.query_row(
        "SELECT jieba_dict(?)",
        rusqlite::params![dict_path_str],
        |_| Ok(()),
    )
    .map_err(|e| {
        StorageError::Ffi(format!(
            "加载 jieba 词典失败，路径: {}，错误: {}",
            dict_path.display(),
            e
        ))
    })?;

    // 验证 jieba_query 可用
    match conn.query_row("SELECT jieba_query('测试')", [], |_| Ok(())) {
        Ok(()) => {
            tracing::info!(
                "成功加载 libsimple 扩展，路径: {}，词典路径: {}",
                lib_path.display(),
                dict_path.display()
            );
            Ok(())
        }
        Err(e) => Err(StorageError::Ffi(format!(
            "libsimple 初始化后仍无法使用 jieba_query: {}",
            e
        ))),
    }
}

/// 解析 libsimple 扩展库路径
///
/// 根据当前操作系统和架构返回对应的预编译库文件路径。
/// 路径位于 `resources/libsimple/` 目录下。
pub fn resolve_libsimple_path(resource_root: &Path) -> Result<PathBuf> {
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;

    let relative_path = match (os, arch) {
        ("windows", "x86_64") => "libsimple/libsimple-windows-x64/simple.dll",
        ("windows", "x86") => "libsimple/libsimple-windows-x86/simple.dll",
        ("windows", "aarch64") => "libsimple/libsimple-windows-arm64/simple.dll",
        ("linux", "x86_64") => "libsimple/libsimple-linux-ubuntu-latest/libsimple.so",
        ("linux", "aarch64") => "libsimple/libsimple-linux-arm64/libsimple.so",
        ("macos", "aarch64") => "libsimple/libsimple-osx-arm64/libsimple.dylib",
        ("macos", "x86_64") => "libsimple/libsimple-osx-x64/libsimple.dylib",
        _ => {
            return Err(StorageError::Ffi(format!(
                "不支持的操作系统/架构: os={}, arch={}",
                os, arch
            )));
        }
    };

    crate::ffi::resolve_resources_path(resource_root, relative_path)
}

/// 解析 jieba 词典目录路径
///
/// 路径位于 `resources/libsimple/dict/` 目录下。
pub fn resolve_dict_path(resource_root: &Path) -> Result<PathBuf> {
    crate::ffi::resolve_resources_path(resource_root, "libsimple/dict")
}
