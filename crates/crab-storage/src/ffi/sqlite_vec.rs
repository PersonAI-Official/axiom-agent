//! sqlite-vec 扩展加载
//!
//! 加载 vec0 虚拟表扩展，用于向量检索（KNN 搜索）。
//! 对应 Java: `VecHikariCustomizer`

use std::path::{Path, PathBuf};

use rusqlite::Connection;

use crate::error::{Result, StorageError};

/// 加载 sqlite-vec 扩展
///
/// 尝试多个入口函数名，直到成功加载。
/// 对应 Java: `SqliteExtensionDataSourceConfiguration.resolveVecLoadSql`
pub fn load_sqlite_vec(conn: &Connection, resource_root: &Path) -> Result<()> {
    let lib_path = resolve_vec_lib_path(resource_root)?;

    // 尝试多个入口点名称
    let entry_points: &[Option<&str>] = &[
        None, // 自动检测
        Some("sqlite3_vec_init"),
        Some("sqlite3_extension_init"),
        Some("sqlite3_vec0_init"),
    ];

    let mut errors = Vec::new();
    for entry_point in entry_points {
        match unsafe { conn.load_extension(&lib_path, *entry_point) } {
            Ok(()) => {
                // 验证 vec 模块可用
                if is_vec_module_available(conn) {
                    tracing::info!(
                        "成功加载 sqlite-vec 扩展，路径: {}，入口: {}",
                        lib_path.display(),
                        entry_point.unwrap_or("auto")
                    );
                    return Ok(());
                } else {
                    errors.push(format!(
                        "入口={} 扩展加载成功但 vec_f32 函数不可用",
                        entry_point.unwrap_or("auto")
                    ));
                }
            }
            Err(e) => {
                errors.push(format!(
                    "入口={} 错误={}",
                    entry_point.unwrap_or("auto"),
                    e
                ));
            }
        }
    }

    Err(StorageError::Ffi(format!(
        "加载 sqlite-vec 扩展失败，尝试详情: {}",
        errors.join(" | ")
    )))
}

/// 验证 vec 模块是否可用
fn is_vec_module_available(conn: &Connection) -> bool {
    // 尝试调用 vec_f32 函数
    match conn.query_row("SELECT vec_f32('[0.0]')", [], |_| Ok(())) {
        Ok(()) => true,
        Err(_) => false,
    }
}

/// 解析 sqlite-vec 扩展库路径
///
/// 根据当前操作系统和架构返回对应的预编译库文件路径。
/// 路径位于 `resources/vec/` 目录下。
pub fn resolve_vec_lib_path(resource_root: &Path) -> Result<PathBuf> {
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;

    let relative_path = match (os, arch) {
        ("windows", "x86_64") => {
            "vec/sqlite-vec-0.1.7-alpha.8-loadable-windows-x86_64/vec0.dll"
        }
        ("linux", "x86_64") => {
            "vec/sqlite-vec-0.1.7-alpha.8-loadable-linux-x86_64/vec0.so"
        }
        ("macos", "aarch64") => {
            "vec/sqlite-vec-0.1.7-loadable-macos-aarch64/vec0.dylib"
        }
        ("macos", "x86_64") => {
            "vec/sqlite-vec-0.1.7-alpha.8-loadable-macos-x86_64/vec0.dylib"
        }
        ("linux", "aarch64") => {
            "vec/sqlite-vec-0.1.7-loadable-linux-aarch64/vec0.so"
        }
        _ => {
            return Err(StorageError::Ffi(format!(
                "不支持的操作系统/架构: os={}, arch={}",
                os, arch
            )));
        }
    };

    crate::ffi::resolve_resources_path(resource_root, relative_path)
}
