use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;

use crate::error::McpError;

pub const NPM_VERSION: &str = "11.6.2";
pub const UV_VERSION: &str = "0.9.0";

pub const MIRROR_ENVS: [(&str, &str); 4] = [
    ("NPM_CONFIG_REGISTRY", "https://registry.npmmirror.com"),
    ("PIP_INDEX_URL", "https://pypi.tuna.tsinghua.edu.cn/simple"),
    ("UV_INDEX_URL", "https://pypi.tuna.tsinghua.edu.cn/simple"),
    ("UV_DEFAULT_INDEX", "https://pypi.tuna.tsinghua.edu.cn/simple"),
];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeStatus {
    pub node_version: Option<String>,
    pub npm_ready: bool,
    pub python_version: Option<String>,
    pub uv_version: Option<String>,
}

pub fn node_dir(runtime_dir: &Path) -> PathBuf {
    runtime_dir.join("node")
}

pub fn python_dir(runtime_dir: &Path) -> PathBuf {
    runtime_dir.join("python")
}

pub fn uv_dir(runtime_dir: &Path) -> PathBuf {
    runtime_dir.join("uv")
}

fn exe_path(dir: &Path, name: &str) -> PathBuf {
    let with_ext = dir.join(format!("{name}.exe"));
    if with_ext.exists() {
        with_ext
    } else {
        dir.join(name)
    }
}

fn npm_cli_path(runtime_dir: &Path, cli: &str) -> PathBuf {
    node_dir(runtime_dir)
        .join("node_modules")
        .join("npm")
        .join("bin")
        .join(cli)
}

fn npm_ready(runtime_dir: &Path) -> bool {
    npm_cli_path(runtime_dir, "npx-cli.js").exists()
}

fn uv_bin_names() -> [&'static str; 2] {
    if cfg!(windows) {
        ["uv.exe", "uvx.exe"]
    } else {
        ["uv", "uvx"]
    }
}

fn uv_ready(runtime_dir: &Path) -> bool {
    uv_dir(runtime_dir).join(uv_bin_names()[1]).exists()
}

fn probe_version(program: &Path) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.arg("--version")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let version = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if version.is_empty() {
        None
    } else {
        Some(version)
    }
}

pub fn check_runtime(runtime_dir: &Path) -> RuntimeStatus {
    let node = exe_path(&node_dir(runtime_dir), "node");
    let python = exe_path(&python_dir(runtime_dir), "python");
    let uv = uv_dir(runtime_dir).join(uv_bin_names()[0]);
    RuntimeStatus {
        node_version: if node.exists() { probe_version(&node) } else { None },
        npm_ready: npm_ready(runtime_dir),
        python_version: if python.exists() { probe_version(&python) } else { None },
        uv_version: if uv_ready(runtime_dir) { probe_version(&uv) } else { None },
    }
}

fn normalize_basename(command: &str) -> String {
    let name = Path::new(command)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(command)
        .to_lowercase();
    for ext in [".exe", ".cmd", ".bat"] {
        if let Some(base) = name.strip_suffix(ext) {
            return base.to_string();
        }
    }
    name
}

pub fn resolve_stdio_command(
    command: &str,
    args: &[String],
    runtime_dir: Option<&Path>,
) -> Result<(String, Vec<String>), McpError> {
    let base = normalize_basename(command);
    if let Some(runtime_dir) = runtime_dir {
        let node = exe_path(&node_dir(runtime_dir), "node");
        match base.as_str() {
            "npx" | "npm" if node.exists() => {
                let cli = format!("{base}-cli.js");
                let cli_js = npm_cli_path(runtime_dir, &cli);
                if cli_js.exists() {
                    let mut final_args = vec![cli_js.to_string_lossy().into_owned()];
                    final_args.extend(args.iter().cloned());
                    return Ok((node.to_string_lossy().into_owned(), final_args));
                }
            }
            "node" if node.exists() => {
                return Ok((node.to_string_lossy().into_owned(), args.to_vec()));
            }
            "python" | "python3" => {
                let python = exe_path(&python_dir(runtime_dir), "python");
                if python.exists() {
                    return Ok((python.to_string_lossy().into_owned(), args.to_vec()));
                }
            }
            "uv" | "uvx" => {
                let bundled = uv_dir(runtime_dir).join(uv_bin_names()[if base == "uv" { 0 } else { 1 }]);
                if bundled.exists() {
                    return Ok((bundled.to_string_lossy().into_owned(), args.to_vec()));
                }
            }
            _ => {}
        }
    }

    let mut paths: Vec<PathBuf> = Vec::new();
    if let Some(runtime_dir) = runtime_dir {
        for dir in [node_dir(runtime_dir), python_dir(runtime_dir), uv_dir(runtime_dir)] {
            if dir.exists() {
                paths.push(dir);
            }
        }
    }
    if let Some(original) = std::env::var_os("PATH") {
        paths.extend(std::env::split_paths(&original));
    }
    let joined = if paths.is_empty() {
        None
    } else {
        std::env::join_paths(&paths).ok()
    };
    if let Ok(resolved) = which::which_in(command, joined, ".") {
        let resolved_str = resolved.to_string_lossy().into_owned();
        #[cfg(windows)]
        {
            let lower = resolved_str.to_lowercase();
            if lower.ends_with(".cmd") || lower.ends_with(".bat") {
                let mut final_args = vec!["/c".to_string(), resolved_str];
                final_args.extend(args.iter().cloned());
                return Ok(("cmd".to_string(), final_args));
            }
        }
        return Ok((resolved_str, args.to_vec()));
    }

    let is_npm = matches!(base.as_str(), "npx" | "npm");
    let is_uv = matches!(base.as_str(), "uv" | "uvx");
    let message = if is_npm && runtime_dir.is_some() {
        format!(
            "命令 {command} 无法解析：内置 node 运行时不完整（缺少 npm），请先安装 npm 运行时（npm {NPM_VERSION}）"
        )
    } else if is_uv && runtime_dir.is_some() {
        format!("命令 {command} 无法解析：内置 uv 运行时未安装，请先安装 uv 运行时（uv {UV_VERSION}）")
    } else {
        format!("命令 {command} 无法解析：未在内置运行时目录或系统 PATH 中找到")
    };
    Err(McpError::Connect(message))
}

pub async fn ensure_npm(runtime_dir: &Path) -> Result<(), McpError> {
    if npm_ready(runtime_dir) {
        return Ok(());
    }
    if !exe_path(&node_dir(runtime_dir), "node").exists() {
        return Err(McpError::Connect("内置 node 运行时缺失，无法安装 npm".into()));
    }
    let urls = [
        format!("https://registry.npmjs.org/npm/-/npm-{NPM_VERSION}.tgz"),
        format!("https://registry.npmmirror.com/npm/-/npm-{NPM_VERSION}.tgz"),
    ];
    let bytes = download_bytes(&urls, &format!("npm {NPM_VERSION}")).await?;
    let runtime_dir = runtime_dir.to_path_buf();
    tokio::task::spawn_blocking(move || install_npm_from_tgz(&runtime_dir, &bytes))
        .await
        .map_err(|e| McpError::Connect(format!("npm 安装任务失败: {e}")))??;
    Ok(())
}

async fn download_bytes(urls: &[String], label: &str) -> Result<Vec<u8>, McpError> {
    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(15))
        .timeout(std::time::Duration::from_secs(120))
        .user_agent(concat!("axiom-agent/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| McpError::Connect(format!("HTTP 客户端构建失败: {e}")))?;
    let mut last_error = String::new();
    for url in urls {
        match client.get(url).send().await {
            Ok(resp) if resp.status().is_success() => match resp.bytes().await {
                Ok(b) => return Ok(b.to_vec()),
                Err(e) => last_error = format!("{url}: 响应读取失败: {e}"),
            },
            Ok(resp) => last_error = format!("{url}: HTTP {}", resp.status()),
            Err(e) => last_error = format!("{url}: {e}"),
        }
    }
    Err(McpError::Connect(format!("{label} 下载失败: {last_error}")))
}

fn uv_asset_name() -> Result<&'static str, McpError> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Ok("uv-x86_64-pc-windows-msvc.zip"),
        ("macos", "x86_64") => Ok("uv-x86_64-apple-darwin.tar.gz"),
        ("macos", "aarch64") => Ok("uv-aarch64-apple-darwin.tar.gz"),
        ("linux", "x86_64") => Ok("uv-x86_64-unknown-linux-gnu.tar.gz"),
        (os, arch) => Err(McpError::Connect(format!(
            "当前平台 {os}/{arch} 暂不支持自动安装 uv，请手动安装"
        ))),
    }
}

fn uv_wheel_tag() -> Result<&'static str, McpError> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Ok("win_amd64"),
        ("macos", "x86_64") => Ok("macosx_10_12_x86_64"),
        ("macos", "aarch64") => Ok("macosx_11_0_arm64"),
        ("linux", "x86_64") => Ok("manylinux_2_17_x86_64.manylinux2014_x86_64"),
        (os, arch) => Err(McpError::Connect(format!(
            "当前平台 {os}/{arch} 暂不支持自动安装 uv，请手动安装"
        ))),
    }
}

fn resolve_wheel_href(index_url: &str, href: &str) -> Option<String> {
    let href = href.split('#').next()?.trim();
    if href.is_empty() {
        return None;
    }
    if href.starts_with("http://") || href.starts_with("https://") {
        return Some(href.to_string());
    }
    let scheme_end = index_url.find("://")? + 3;
    let host_end = index_url[scheme_end..]
        .find('/')
        .map(|i| scheme_end + i)
        .unwrap_or(index_url.len());
    let origin = &index_url[..host_end];
    if href.starts_with('/') {
        return Some(format!("{origin}{href}"));
    }
    let base_path = &index_url[host_end..];
    let mut segments: Vec<&str> = base_path.split('/').filter(|s| !s.is_empty()).collect();
    if !base_path.ends_with('/') {
        segments.pop();
    }
    for seg in href.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            s => segments.push(s),
        }
    }
    Some(format!("{origin}/{}", segments.join("/")))
}

async fn download_uv_wheel() -> Result<Vec<u8>, McpError> {
    let tag = uv_wheel_tag()?;
    let file_name = format!("uv-{UV_VERSION}-py3-none-{tag}.whl");
    let indexes = [
        "https://pypi.org/simple/uv/",
        "https://mirrors.aliyun.com/pypi/simple/uv/",
    ];
    let mut last_error = String::new();
    for index_url in indexes {
        let html = match download_bytes(&[index_url.to_string()], "uv wheel 索引").await {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(e) => {
                last_error = e.to_string();
                continue;
            }
        };
        let href = html
            .split("href=\"")
            .skip(1)
            .filter_map(|seg| seg.split('"').next())
            .find(|href| {
                href.split('#')
                    .next()
                    .is_some_and(|path| path.ends_with(&file_name))
            });
        let Some(href) = href else {
            last_error = format!("{index_url}: 未找到 {file_name}");
            continue;
        };
        let Some(url) = resolve_wheel_href(index_url, href) else {
            last_error = format!("{index_url}: wheel 链接解析失败 {href}");
            continue;
        };
        return download_bytes(&[url], &format!("uv {UV_VERSION}")).await;
    }
    Err(McpError::Connect(format!(
        "uv {UV_VERSION} wheel 下载失败: {last_error}"
    )))
}

pub async fn ensure_uv(runtime_dir: &Path) -> Result<(), McpError> {
    if uv_ready(runtime_dir) {
        return Ok(());
    }
    let asset = uv_asset_name()?;
    let github_url =
        format!("https://github.com/astral-sh/uv/releases/download/{UV_VERSION}/{asset}");
    let bytes = match download_bytes(&[github_url], &format!("uv {UV_VERSION}")).await {
        Ok(bytes) => bytes,
        Err(e) => {
            tracing::warn!(error = %e, "uv GitHub 下载失败，改用 PyPI wheel");
            download_uv_wheel().await?
        }
    };
    let runtime_dir = runtime_dir.to_path_buf();
    tokio::task::spawn_blocking(move || install_uv_from_archive(&runtime_dir, &bytes))
        .await
        .map_err(|e| McpError::Connect(format!("uv 安装任务失败: {e}")))??;
    Ok(())
}

fn install_npm_from_tgz(runtime_dir: &Path, bytes: &[u8]) -> Result<(), McpError> {
    use flate2::read::GzDecoder;

    let modules_dir = node_dir(runtime_dir).join("node_modules");
    std::fs::create_dir_all(&modules_dir)
        .map_err(|e| McpError::Connect(format!("npm 安装目录创建失败: {e}")))?;
    let temp_dir = modules_dir.join(format!(".npm-install-{}", uuid::Uuid::new_v4()));
    let target_dir = modules_dir.join("npm");

    let result = (|| -> Result<(), McpError> {
        std::fs::create_dir_all(&temp_dir)
            .map_err(|e| McpError::Connect(format!("npm 临时目录创建失败: {e}")))?;
        let decoder = GzDecoder::new(bytes);
        let mut archive = tar::Archive::new(decoder);
        archive
            .unpack(&temp_dir)
            .map_err(|e| McpError::Connect(format!("npm 安装包解压失败: {e}")))?;
        let package_dir = temp_dir.join("package");
        if !package_dir.join("bin").join("npx-cli.js").exists() {
            return Err(McpError::Connect(
                "npm 安装包结构异常，缺少 bin/npx-cli.js".into(),
            ));
        }
        if target_dir.exists() {
            std::fs::remove_dir_all(&target_dir)
                .map_err(|e| McpError::Connect(format!("旧 npm 目录清理失败: {e}")))?;
        }
        std::fs::rename(&package_dir, &target_dir)
            .map_err(|e| McpError::Connect(format!("npm 目录落位失败: {e}")))?;
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&temp_dir);
    result
}

fn find_file_recursive(dir: &Path, name: &str) -> Option<PathBuf> {
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_file_recursive(&path, name) {
                return Some(found);
            }
        } else if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case(name))
        {
            return Some(path);
        }
    }
    None
}

fn unpack_zip(bytes: &[u8], dest: &Path) -> Result<(), McpError> {
    use std::io::{Cursor, Read};

    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| McpError::Connect(format!("uv 安装包解析失败: {e}")))?;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| McpError::Connect(format!("uv 安装包读取失败: {e}")))?;
        if entry.is_dir() {
            continue;
        }
        let Some(name) = entry
            .name()
            .rsplit('/')
            .next()
            .filter(|n| !n.is_empty())
            .map(|n| n.to_string())
        else {
            continue;
        };
        let mut data = Vec::with_capacity(entry.size() as usize);
        entry
            .read_to_end(&mut data)
            .map_err(|e| McpError::Connect(format!("uv 安装包解压失败: {e}")))?;
        std::fs::write(dest.join(name), &data)
            .map_err(|e| McpError::Connect(format!("uv 安装包写入失败: {e}")))?;
    }
    Ok(())
}

fn install_uv_from_archive(runtime_dir: &Path, bytes: &[u8]) -> Result<(), McpError> {
    let target_dir = uv_dir(runtime_dir);
    std::fs::create_dir_all(&target_dir)
        .map_err(|e| McpError::Connect(format!("uv 安装目录创建失败: {e}")))?;
    let temp_dir = target_dir.join(format!(".uv-install-{}", uuid::Uuid::new_v4()));

    let result = (|| -> Result<(), McpError> {
        std::fs::create_dir_all(&temp_dir)
            .map_err(|e| McpError::Connect(format!("uv 临时目录创建失败: {e}")))?;
        if uv_asset_name()?.ends_with(".zip") {
            unpack_zip(bytes, &temp_dir)?;
        } else {
            use flate2::read::GzDecoder;
            let decoder = GzDecoder::new(bytes);
            let mut archive = tar::Archive::new(decoder);
            archive
                .unpack(&temp_dir)
                .map_err(|e| McpError::Connect(format!("uv 安装包解压失败: {e}")))?;
        }
        for name in uv_bin_names() {
            let extracted = find_file_recursive(&temp_dir, name).ok_or_else(|| {
                McpError::Connect(format!("uv 安装包结构异常，缺少 {name}"))
            })?;
            let dest = target_dir.join(name);
            if dest.exists() {
                std::fs::remove_file(&dest)
                    .map_err(|e| McpError::Connect(format!("旧 uv 文件清理失败: {e}")))?;
            }
            std::fs::rename(&extracted, &dest)
                .map_err(|e| McpError::Connect(format!("uv 文件落位失败: {e}")))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755))
                    .map_err(|e| McpError::Connect(format!("uv 文件权限设置失败: {e}")))?;
            }
        }
        if !uv_ready(runtime_dir) {
            return Err(McpError::Connect("uv 安装后校验失败，uvx 不存在".into()));
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&temp_dir);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const NPM_CLI_FILES: [&str; 2] = ["npx-cli.js", "npm-cli.js"];

    struct FakeRuntime(PathBuf);

    impl FakeRuntime {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("crab-mcp-env-test-{}", uuid::Uuid::new_v4()));
            let node = node_dir(&root);
            let bin = node.join("node_modules").join("npm").join("bin");
            std::fs::create_dir_all(&bin).unwrap();
            std::fs::create_dir_all(python_dir(&root)).unwrap();
            std::fs::create_dir_all(uv_dir(&root)).unwrap();
            std::fs::write(node.join("node.exe"), b"").unwrap();
            std::fs::write(node.join("node"), b"").unwrap();
            std::fs::write(python_dir(&root).join("python.exe"), b"").unwrap();
            std::fs::write(python_dir(&root).join("python"), b"").unwrap();
            for name in uv_bin_names() {
                std::fs::write(uv_dir(&root).join(name), b"").unwrap();
            }
            for cli in NPM_CLI_FILES {
                std::fs::write(bin.join(cli), b"").unwrap();
            }
            Self(root)
        }
    }

    impl Drop for FakeRuntime {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn test_resolve_npx_uses_bundled_node_and_cli_js() {
        let fake = FakeRuntime::new();
        let args = vec!["-y".to_string(), "some-mcp-server".to_string()];
        let (program, final_args) =
            resolve_stdio_command("npx.cmd", &args, Some(&fake.0)).expect("解析失败");
        let expected_node = exe_path(&node_dir(&fake.0), "node");
        assert_eq!(program, expected_node.to_string_lossy());
        assert_eq!(final_args.len(), 3);
        assert_eq!(
            final_args[0],
            npm_cli_path(&fake.0, "npx-cli.js").to_string_lossy()
        );
        assert_eq!(final_args[1..], args[..]);
    }

    #[test]
    fn test_resolve_npm_uses_npm_cli_js() {
        let fake = FakeRuntime::new();
        let (program, final_args) =
            resolve_stdio_command("NPM", &[], Some(&fake.0)).expect("解析失败");
        let expected_node = exe_path(&node_dir(&fake.0), "node");
        assert_eq!(program, expected_node.to_string_lossy());
        assert_eq!(
            final_args,
            vec![npm_cli_path(&fake.0, "npm-cli.js").to_string_lossy().into_owned()]
        );
    }

    #[test]
    fn test_resolve_node_and_python_use_bundled() {
        let fake = FakeRuntime::new();
        let (program, args) =
            resolve_stdio_command("node", &["-e".into(), "1".into()], Some(&fake.0)).unwrap();
        assert_eq!(program, exe_path(&node_dir(&fake.0), "node").to_string_lossy());
        assert_eq!(args, vec!["-e".to_string(), "1".to_string()]);

        let (program, _) =
            resolve_stdio_command("python3", &[], Some(&fake.0)).unwrap();
        assert_eq!(
            program,
            exe_path(&python_dir(&fake.0), "python").to_string_lossy()
        );
    }

    #[test]
    fn test_resolve_unknown_command_error_message() {
        let fake = FakeRuntime::new();
        let err = resolve_stdio_command("crab-nonexistent-cmd-9f8e7d", &[], Some(&fake.0))
            .expect_err("应当解析失败");
        let message = err.to_string();
        assert!(message.contains("crab-nonexistent-cmd-9f8e7d"), "实际消息: {message}");
        assert!(message.contains("无法解析"), "实际消息: {message}");
    }

    #[test]
    fn test_resolve_npx_without_npm_reports_missing_runtime() {
        let root = std::env::temp_dir().join(format!("crab-mcp-env-test-{}", uuid::Uuid::new_v4()));
        let node = node_dir(&root);
        std::fs::create_dir_all(&node).unwrap();
        std::fs::write(node.join("node.exe"), b"").unwrap();
        std::fs::write(node.join("node"), b"").unwrap();

        let err = match resolve_stdio_command("npx", &[], Some(&root)) {
            Ok(_) => {
                let _ = std::fs::remove_dir_all(&root);
                return;
            }
            Err(e) => e,
        };
        let _ = std::fs::remove_dir_all(&root);
        let message = err.to_string();
        assert!(message.contains("npx"), "实际消息: {message}");
        assert!(message.contains("缺少 npm"), "实际消息: {message}");
    }

    #[tokio::test]
    async fn test_ensure_npm_returns_ok_when_ready() {
        let fake = FakeRuntime::new();
        ensure_npm(&fake.0).await.expect("已就绪时应直接返回 Ok");
    }

    #[test]
    fn test_resolve_uvx_uses_bundled_binary() {
        let fake = FakeRuntime::new();
        let args = vec!["mcp-server-fetch".to_string()];
        let (program, final_args) =
            resolve_stdio_command("uvx", &args, Some(&fake.0)).expect("解析失败");
        assert_eq!(
            program,
            uv_dir(&fake.0).join(uv_bin_names()[1]).to_string_lossy()
        );
        assert_eq!(final_args, args);

        let (program, _) = resolve_stdio_command("UV", &[], Some(&fake.0)).expect("解析失败");
        assert_eq!(
            program,
            uv_dir(&fake.0).join(uv_bin_names()[0]).to_string_lossy()
        );
    }

    #[test]
    fn test_resolve_uvx_not_installed_error_message() {
        let root = std::env::temp_dir().join(format!("crab-mcp-env-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(node_dir(&root)).unwrap();

        let err = match resolve_stdio_command("uvx", &[], Some(&root)) {
            Ok(_) => {
                let _ = std::fs::remove_dir_all(&root);
                return;
            }
            Err(e) => e,
        };
        let _ = std::fs::remove_dir_all(&root);
        let message = err.to_string();
        assert!(message.contains("uvx"), "实际消息: {message}");
        assert!(message.contains("内置 uv 运行时未安装"), "实际消息: {message}");
    }

    #[tokio::test]
    async fn test_ensure_uv_returns_ok_when_ready() {
        let fake = FakeRuntime::new();
        ensure_uv(&fake.0).await.expect("已就绪时应直接返回 Ok");
    }

    #[test]
    fn test_resolve_wheel_href() {
        let index = "https://mirrors.aliyun.com/pypi/simple/uv/";
        assert_eq!(
            resolve_wheel_href(index, "../../packages/60/cd/abc/uv-0.9.0-py3-none-win_amd64.whl#sha256=ee59"),
            Some("https://mirrors.aliyun.com/pypi/packages/60/cd/abc/uv-0.9.0-py3-none-win_amd64.whl".to_string())
        );
        assert_eq!(
            resolve_wheel_href(
                "https://pypi.org/simple/uv/",
                "https://files.pythonhosted.org/packages/xx/uv-0.9.0-py3-none-win_amd64.whl#sha256=ee59"
            ),
            Some("https://files.pythonhosted.org/packages/xx/uv-0.9.0-py3-none-win_amd64.whl".to_string())
        );
        assert_eq!(resolve_wheel_href(index, ""), None);
    }

    #[tokio::test]
    async fn test_ensure_npm_fails_without_node() {
        let root = std::env::temp_dir().join(format!("crab-mcp-env-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let err = ensure_npm(&root).await.expect_err("缺少 node 应失败");
        let _ = std::fs::remove_dir_all(&root);
        assert!(err.to_string().contains("node"), "实际错误: {err}");
    }

    #[test]
    fn test_check_runtime_status() {
        let fake = FakeRuntime::new();
        let status = check_runtime(&fake.0);
        assert!(status.npm_ready);
        assert!(status.node_version.is_none());
        assert!(status.python_version.is_none());

        let json = serde_json::to_value(&status).unwrap();
        assert_eq!(json["npmReady"], true);
        assert!(json.get("nodeVersion").is_some());
        assert!(json.get("pythonVersion").is_some());
        assert!(json.get("uvVersion").is_some());
    }
}
