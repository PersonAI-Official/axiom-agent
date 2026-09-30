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
///
/// 词典加载失败时降级放行（返回 Ok，仅记录错误日志）：当前所有 FTS 表均使用
/// trigram 分词器，运行期不依赖 jieba_query；若返回 Err 会让 `DbPool::initialize`
/// 跳过全部迁移，影响远大于缺少 jieba 分词本身。降级后运行期也不得再调用
/// jieba_query——DLL 内会以默认词典路径构造 cppjieba，打开失败将 abort 整个进程。
pub fn load_libsimple(conn: &Connection, resource_root: &Path) -> Result<()> {
    let lib_path = resolve_libsimple_path(resource_root)?;
    let dict_path = resolve_dict_path(resource_root)?;
    load_libsimple_with_dict(conn, &lib_path, &dict_path)
}

/// 按给定路径加载 libsimple 扩展和 jieba 词典（`load_libsimple` 的可测试形态）
pub fn load_libsimple_with_dict(conn: &Connection, lib_path: &Path, dict_path: &Path) -> Result<()> {
    // 加载 libsimple 扩展（DLL/SO 本身经 SQLite 宽字符 API 加载，非 ASCII 路径安全）
    unsafe { conn.load_extension(lib_path, Some("sqlite3_simple_init")) }.map_err(|e| {
        StorageError::Ffi(format!(
            "加载 libsimple 扩展失败，路径: {}，错误: {}",
            lib_path.display(),
            e
        ))
    })?;

    // 加载 jieba 词典
    #[cfg(windows)]
    let dict_result = load_jieba_dict_windows(conn, dict_path);
    #[cfg(not(windows))]
    let dict_result = load_jieba_dict_utf8(conn, dict_path);

    if let Err(e) = dict_result {
        tracing::error!("{}，已跳过 jieba 分词（降级放行，不影响 trigram 检索）", e);
        return Ok(());
    }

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

/// 非 Windows：路径即 UTF-8 字节，原样以 TEXT 传入
#[cfg(not(windows))]
fn load_jieba_dict_utf8(conn: &Connection, dict_path: &Path) -> Result<()> {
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
    })
}

/// Windows：jieba 词典路径编码适配
///
/// libsimple 内部的 cppjieba 用窄字符 `std::ifstream` 打开词典，路径字节按
/// 系统 ANSI 代码页（ACP）解释；而 SQLite 传出的文本是 UTF-8，安装目录含中文
/// 等非 ASCII 字符时会被解码成乱码导致打不开，且 cppjieba 加载失败会直接
/// FATAL abort 崩溃整个进程（表现为启动白屏后闪退）。
///
/// 处理策略：
/// - ASCII 路径：原样以 TEXT 传入（与历史行为一致，所有代码页下都正确）；
/// - 非 ASCII 路径：把路径转为系统 ANSI 代码页字节后以 BLOB 传入
///   （`sqlite3_value_text` 对 BLOB 原样返回字节，cppjieba 拿到的即 ACP 字节，
///   与其 `ifstream` 的解释方式一致）；
/// - 转换失败（路径含当前代码页无法编码的字符，如 GBK 下的 emoji）或词典
///   文件预检不可读：返回 Err，由调用方降级跳过，绝不把打不开的路径交给
///   cppjieba（否则进程会被 abort）。
#[cfg(windows)]
fn load_jieba_dict_windows(conn: &Connection, dict_path: &Path) -> Result<()> {
    let normalized = dict_path.to_string_lossy().replace('\\', "/");
    if normalized.is_ascii() {
        return conn
            .query_row(
                "SELECT jieba_dict(?)",
                rusqlite::params![normalized.as_str()],
                |_| Ok(()),
            )
            .map_err(|e| {
                StorageError::Ffi(format!(
                    "加载 jieba 词典失败，路径: {}，错误: {}",
                    dict_path.display(),
                    e
                ))
            });
    }

    // 非 ASCII 路径：先用 Rust 宽字符 API 预检词典文件全部可读
    preflight_dict_files(dict_path).map_err(|e| {
        StorageError::Ffi(format!(
            "jieba 词典预检失败，路径: {}，错误: {}",
            dict_path.display(),
            e
        ))
    })?;

    let dict_bytes = dict_path_acp_bytes(&normalized)?;
    conn.query_row(
        "SELECT jieba_dict(?)",
        rusqlite::params![dict_bytes.as_slice()],
        |_| Ok(()),
    )
    .map_err(|e| {
        StorageError::Ffi(format!(
            "加载 jieba 词典失败，路径: {}，错误: {}",
            dict_path.display(),
            e
        ))
    })
}

/// 递归预检词典目录下所有文件可读（Rust 走宽字符 API，非 ASCII 路径安全）
#[cfg(windows)]
fn preflight_dict_files(dir: &Path) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            preflight_dict_files(&path)?;
        } else {
            std::fs::File::open(&path)?;
        }
    }
    Ok(())
}

/// 把 UTF-8 路径转为系统 ANSI 代码页字节，供 cppjieba 的窄字符 ifstream 使用
///
/// 转换过程包含双向校验：UTF-16 → ACP 字节 →（回转）UTF-16 必须与原路径一致，
/// 且不允许任何字符被替换为默认字符（'?'），确保 ifstream 按同一代码页解码后
/// 打开的正是原路径。
#[cfg(windows)]
fn dict_path_acp_bytes(normalized: &str) -> Result<Vec<u8>> {
    let wide: Vec<u16> = normalized.encode_utf16().collect();
    let mut wide_nul = wide.clone();
    wide_nul.push(0); // NUL 结尾

    unsafe {
        // 估算 ACP 字节长度（含结尾 NUL）
        let needed = WideCharToMultiByte(
            CP_ACP,
            0,
            wide_nul.as_ptr(),
            -1,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
            std::ptr::null_mut(),
        );
        if needed <= 0 {
            return Err(StorageError::Ffi(
                "词典路径无法转换为系统 ANSI 代码页编码".into(),
            ));
        }
        let mut buf = vec![0u8; needed as usize];
        let mut used_default: i32 = 0;
        let written = WideCharToMultiByte(
            CP_ACP,
            0,
            wide_nul.as_ptr(),
            -1,
            buf.as_mut_ptr(),
            buf.len() as i32,
            std::ptr::null(),
            &mut used_default,
        );
        if written <= 0 || used_default != 0 {
            return Err(StorageError::Ffi(format!(
                "词典路径含系统 ANSI 代码页({})无法编码的字符",
                GetACP()
            )));
        }
        if buf.last() == Some(&0) {
            buf.pop();
        }

        // 回转校验：ACP 字节 → UTF-16 必须还原出原路径，否则 ifstream 会打开错误路径
        let roundtrip_len = MultiByteToWideChar(
            CP_ACP,
            MB_ERR_INVALID_CHARS,
            buf.as_ptr().cast(),
            buf.len() as i32,
            std::ptr::null_mut(),
            0,
        );
        if roundtrip_len <= 0 {
            return Err(StorageError::Ffi("词典路径 ANSI 编码回转校验失败".into()));
        }
        let mut roundtrip = vec![0u16; roundtrip_len as usize];
        let written_wide = MultiByteToWideChar(
            CP_ACP,
            MB_ERR_INVALID_CHARS,
            buf.as_ptr().cast(),
            buf.len() as i32,
            roundtrip.as_mut_ptr(),
            roundtrip_len,
        );
        if written_wide <= 0 || roundtrip != wide {
            return Err(StorageError::Ffi("词典路径 ANSI 编码回转校验不一致".into()));
        }
        Ok(buf)
    }
}

#[cfg(windows)]
const CP_ACP: u32 = 0;
#[cfg(windows)]
const MB_ERR_INVALID_CHARS: u32 = 0x0008;

#[cfg(windows)]
extern "system" {
    #[link_name = "WideCharToMultiByte"]
    fn WideCharToMultiByte(
        codepage: u32,
        dw_flags: u32,
        wide_char_str: *const u16,
        cch_wide_char: i32,
        multi_byte_str: *mut u8,
        cb_multi_byte: i32,
        default_char: *const u8,
        used_default_char: *mut i32,
    ) -> i32;

    #[link_name = "MultiByteToWideChar"]
    fn MultiByteToWideChar(
        codepage: u32,
        dw_flags: u32,
        multi_byte_str: *const u8,
        cb_multi_byte: i32,
        wide_char_str: *mut u16,
        cch_wide_char: i32,
    ) -> i32;

    #[link_name = "GetACP"]
    fn GetACP() -> u32;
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

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// 测试用资源根：仓库根目录下的 resources/
    fn test_resource_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .map(|p| p.join("resources"))
            .expect("定位仓库根 resources 目录")
    }

    /// 把目录递归复制到目标路径
    fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dst)?;
        for entry in std::fs::read_dir(src)? {
            let entry = entry?;
            let ty = entry.file_type()?;
            let target = dst.join(entry.file_name());
            if ty.is_dir() {
                copy_dir_recursive(&entry.path(), &target)?;
            } else {
                std::fs::copy(entry.path(), &target)?;
            }
        }
        Ok(())
    }

    /// 中文安装路径下的端到端验证：cppjieba 收到打不开的路径会直接 FATAL
    /// abort 崩溃整个测试进程，因此"测试能跑完"本身就证明修复生效。
    #[test]
    fn chinese_dict_path_does_not_abort_and_loads_on_gbk() {
        let lib_path = resolve_libsimple_path(&test_resource_root()).expect("定位 simple.dll");
        let src_dict = resolve_dict_path(&test_resource_root()).expect("定位词典目录");

        // 复制词典到带中文的临时目录，模拟中文安装路径
        let dict_dir =
            std::env::temp_dir().join(format!("crab-storage-中文路径-{}", uuid::Uuid::new_v4()));
        copy_dir_recursive(&src_dict, &dict_dir).expect("复制词典到中文临时目录");

        // 第一步：手动加载扩展后，单独验证中文路径词典加载（核心断言）
        let conn = Connection::open_in_memory().expect("打开内存库");
        unsafe { conn.load_extension(&lib_path, Some("sqlite3_simple_init")) }
            .expect("加载 simple.dll");
        let dict_result = load_jieba_dict_windows(&conn, &dict_dir);

        // 第二步：全新连接走完整 load_libsimple_with_dict 流程，验证不崩溃、不返回 Err
        let conn2 = Connection::open_in_memory().expect("打开内存库");
        let full_result = load_libsimple_with_dict(&conn2, &lib_path, &dict_dir);

        let _ = std::fs::remove_dir_all(&dict_dir);

        // 端到端流程不允许 Err（失败应降级为 Ok），且进程必须存活
        assert!(
            full_result.is_ok(),
            "中文路径加载 libsimple 不应失败（应降级放行）: {:?}",
            full_result.err()
        );

        // ACP=936(GBK)/65001(UTF-8)/950(Big5)/949(EUC-KR) 等中文可编码的代码页下，
        // 词典必须真正加载成功；其他代码页（如 1252）中文不可编码，降级是预期行为
        let acp = unsafe { GetACP() };
        if acp == 936 || acp == 65001 || acp == 950 || acp == 949 {
            assert!(
                dict_result.is_ok(),
                "ACP={} 下中文路径词典应加载成功: {:?}",
                acp,
                dict_result.err()
            );
            conn.query_row("SELECT jieba_query('测试')", [], |_| Ok(()))
                .expect("中文路径下 jieba_query 应可用");
        } else {
            // 不可编码时必须优雅降级而非崩溃
            assert!(
                dict_result.is_err(),
                "ACP={} 无法编码中文路径，预期降级 Err",
                acp
            );
        }
    }

    /// dict_path_acp_bytes 对 ASCII 路径应与原路径字节一致
    #[test]
    fn acp_bytes_ascii_path_identity() {
        let bytes = dict_path_acp_bytes("C:/Program Files/axiom-agent/resources/libsimple/dict")
            .expect("ASCII 路径应可转换");
        assert_eq!(
            bytes,
            b"C:/Program Files/axiom-agent/resources/libsimple/dict".to_vec()
        );
    }
}
