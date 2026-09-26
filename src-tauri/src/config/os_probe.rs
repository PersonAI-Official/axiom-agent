//! 跨平台连接探测（`test_connection` 共用）
//!
//! 目标主机的操作系统事先未知，采用「Linux 优先、Windows 回退」两段式探测：
//!
//! 1. 先发 [`PROBE_LINUX`]（sh 语法），Linux/macOS/BSD 目标直接命中；
//! 2. exec 往返成功但命令非零退出（典型为 Windows 目标）时，回退
//!    [`PROBE_WINDOWS`]（cmd 语法）；exec 本身失败（连接/鉴权问题）不回退。
//!
//! Windows 探测按 cmd.exe 语法编写：插件端在 Windows 下以 `cmd.exe /C` 执行命令，
//! Windows OpenSSH 的默认 shell 也是 cmd.exe（目标机默认 shell 改为 PowerShell 时不适用）。

/// Linux 探测命令：`uname -sm` 给出架构，`/etc/os-release` 给出发行版
pub(crate) const PROBE_LINUX: &str = "uname -sm; cat /etc/os-release 2>/dev/null";

/// Windows 探测命令：架构回显行在前，`ver` 版本行在后
///
/// `ver` 的版本文本在非 UTF-8 代码页（如中文 GBK）下可能解码失败，
/// 纯 ASCII 的架构行前置可保证至少拿到架构信息。
pub(crate) const PROBE_WINDOWS: &str = "echo %PROCESSOR_ARCHITECTURE% & ver";

/// 主机名探测命令：`hostname` Windows/Linux 通用
pub(crate) const PROBE_HOSTNAME: &str = "hostname";

/// 判断连接测试回写的 `distro` 是否表示 Windows 目标
pub fn is_windows_distro(distro: &str) -> bool {
    distro.to_lowercase().contains("windows")
}

/// 判断 `distro` 是否只有架构标记而无系统名（如 `AMD64`、`x86_64`）
///
/// 这是 Windows 探测解析 `ver` 版本号失败时只回写架构的遗留形态，
/// 无法用于判定目标系统，调用方应现场重新探测而非按非 Windows 处理。
pub fn is_arch_only_distro(distro: &str) -> bool {
    matches!(
        distro.trim().to_ascii_uppercase().as_str(),
        "AMD64" | "ARM64" | "X86" | "X86_64" | "AARCH64"
    )
}

/// 构造 PowerShell 单行命令：非交互、不加载配置文件、强制 UTF-8 输出
///
/// 插件端在 Windows 下以 `cmd.exe /C` 执行，因此：
/// - `script` 内不得出现 `%`（cmd 会做 `%VAR%` 展开），需要环境变量时用 `$env:XXX`；
/// - 外层双引号由 cmd 与 PowerShell 各自解析一次，`script` 内只用单引号作字符串。
pub fn powershell(script: &str) -> String {
    format!(
        "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; {script}\""
    )
}

/// 从 Windows 探测输出解析「系统 + 版本 + 架构」（如 `Windows 10.0.26200 AMD64`）
///
/// - 架构取 `%PROCESSOR_ARCHITECTURE%` 回显行（AMD64 / ARM64 / x86）；
/// - 版本从 `ver` 输出的 `[Version 10.0.26200.9457]`（中文代码页为 `[版本 …]`）
///   中提取点分数字并截取前三段；GBK 乱码不影响 ASCII 数字与方括号的识别。
pub(crate) fn parse_windows_os_info(probe_output: &str) -> String {
    let mut arch = "";
    let mut version = String::new();
    for line in probe_output.lines() {
        let line = line.trim();
        if arch.is_empty() && matches!(line, "AMD64" | "ARM64" | "x86") {
            arch = line;
        }
        if version.is_empty() {
            if let Some(v) = extract_windows_version(line) {
                version = v;
            }
        }
    }
    let name = if version.is_empty() {
        String::new()
    } else {
        format!("Windows {version}")
    };
    match (name.is_empty(), arch.is_empty()) {
        (true, true) => String::new(),
        (false, true) => name,
        (true, false) => arch.to_string(),
        (false, false) => format!("{name} {arch}"),
    }
}

/// 从 `ver` 输出行提取点分版本号的前三段（如 `10.0.26200.9457` → `10.0.26200`）
fn extract_windows_version(line: &str) -> Option<String> {
    let start = line.find('[')? + 1;
    let end = line[start..].find(']')? + start;
    let token = line[start..end]
        .split_whitespace()
        .find(|t| t.contains('.') && t.chars().next().is_some_and(|c| c.is_ascii_digit()))?;
    let mut parts: Vec<&str> = token.split('.').collect();
    parts.truncate(3);
    Some(parts.join("."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_windows_os_info_full() {
        let output = "AMD64\r\nMicrosoft Windows [Version 10.0.26200.9457]\r\n";
        assert_eq!(parse_windows_os_info(output), "Windows 10.0.26200 AMD64");
    }

    #[test]
    fn test_parse_windows_os_info_gbk_lossy() {
        // 中文代码页下 ver 的「版本」二字经替换符乱码后仍能提取数字版本
        let output = "AMD64\r\nMicrosoft Windows [\u{FFFD}\u{FFFD} 10.0.26200.9457]\r\n";
        assert_eq!(parse_windows_os_info(output), "Windows 10.0.26200 AMD64");
    }

    #[test]
    fn test_parse_windows_os_info_arch_only() {
        assert_eq!(parse_windows_os_info("ARM64\r\n"), "ARM64");
        assert_eq!(parse_windows_os_info(""), "");
    }

    #[test]
    fn test_parse_windows_os_info_version_only() {
        let output = "Microsoft Windows [Version 10.0.19045.5011]";
        assert_eq!(parse_windows_os_info(output), "Windows 10.0.19045");
    }

    #[test]
    fn test_is_windows_distro() {
        assert!(is_windows_distro("Windows 10.0.26200 AMD64"));
        assert!(is_windows_distro("WINDOWS"));
        assert!(!is_windows_distro(""));
        assert!(!is_windows_distro("Ubuntu 22.04.3 LTS x86_64"));
        assert!(!is_windows_distro("Darwin arm64"));
    }

    #[test]
    fn test_is_arch_only_distro() {
        assert!(is_arch_only_distro("AMD64"));
        assert!(is_arch_only_distro("amd64"));
        assert!(is_arch_only_distro(" x86_64 "));
        assert!(is_arch_only_distro("AARCH64"));
        assert!(!is_arch_only_distro("Windows 10.0.26200 AMD64"));
        assert!(!is_arch_only_distro("CentOS Stream 9 x86_64"));
        assert!(!is_arch_only_distro(""));
    }

    #[test]
    fn test_powershell_wrapper_shape() {
        let cmd = powershell("Get-Date");
        assert!(cmd.starts_with("powershell -NoProfile -NonInteractive -Command \""));
        assert!(cmd.ends_with('"'));
        // cmd 会展开 %VAR%，命令模板中不得出现百分号
        assert!(!cmd.contains('%'));
    }
}
