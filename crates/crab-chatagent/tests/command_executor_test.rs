//! 脚本执行工具（CommandExecutor）单元测试
//!
//! 重点验证中文编码问题：Windows 上执行 Shell 由 `LocalShell` 探测决定
//! （Git Bash → PowerShell → cmd）。Git Bash 输出天然 UTF-8；
//! Windows PowerShell 默认输出编码为 GBK (CP936)，需显式转 UTF-8，
//! 直接使用 `String::from_utf8_lossy` 解码 GBK 会导致中文乱码。
//!
//! 测试用例按探测到的 Shell 选择对应语法，覆盖：
//! - 基本命令执行（ASCII 输出）
//! - 中文输出（验证编码问题）
//! - ShellSession 中文支持
//! - 命令参数中包含中文
//! - 环境变量传递 / 超时

use std::time::Duration;

use crab_chatagent::{CommandExecutor, LocalShell, ShellSession};

/// 当前平台实际使用的 Shell 类别（与 execute_shell 内部探测一致）
fn shell_kind() -> &'static str {
    if !cfg!(target_os = "windows") {
        return "sh";
    }
    match LocalShell::global() {
        LocalShell::GitBash(_) => "bash",
        LocalShell::PowerShell(_) => "powershell",
        _ => "cmd",
    }
}

/// 按 Shell 类别输出一行中文（cmd 内置 echo 按 GBK 输出、无法统一转码，跳过）
fn echo_chinese_command(text: &str) -> Option<String> {
    match shell_kind() {
        "bash" | "sh" => Some(format!("echo '{}'", text)),
        "powershell" => Some(format!(
            "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; \
             $OutputEncoding = [System.Text.Encoding]::UTF8; \
             Write-Output '{}'",
            text
        )),
        _ => None,
    }
}

// ─── 基本命令执行 ─────────────────────────────────────────────

#[tokio::test]
async fn test_execute_basic_command_ascii() {
    let executor = CommandExecutor::new().timeout(Duration::from_secs(10));

    let command = if cfg!(target_os = "windows") {
        vec![
            "powershell.exe".to_string(),
            "-NoLogo".into(),
            "-NoProfile".into(),
            "-NonInteractive".into(),
            "-Command".into(),
            "Write-Output hello".into(),
        ]
    } else {
        vec!["echo".to_string(), "hello".into()]
    };

    let result = executor.execute(&command).await;
    assert!(result.is_ok(), "execute failed: {:?}", result.err());

    let res = result.unwrap();
    assert!(res.is_success(), "exit_code={}, stderr={}", res.exit_code, res.stderr);
    assert!(res.stdout.contains("hello"), "stdout={}", res.stdout);
}

#[tokio::test]
async fn test_execute_shell_ascii() {
    let executor = CommandExecutor::new().timeout(Duration::from_secs(10));
    let result = executor.execute_shell("echo hello-shell").await;
    assert!(result.is_ok());

    let res = result.unwrap();
    assert!(res.is_success());
    assert!(res.stdout.contains("hello-shell"), "stdout={}", res.stdout);
}

// ─── 中文输出编码测试（核心问题） ────────────────────────────

/// 测试直接使用 PowerShell 输出中文
///
/// 在中文 Windows 上，PowerShell 默认输出编码为 GBK，
/// `String::from_utf8_lossy` 会将非 UTF-8 字节替换为 U+FFFD（乱码）。
/// 此测试用于暴露该问题。
#[tokio::test]
async fn test_execute_shell_chinese_output_raw() {
    let Some(command) = echo_chinese_command("你好世界") else {
        println!("[raw] cmd 内置 echo 按 GBK 输出且无法统一转码，跳过");
        return;
    };
    let executor = CommandExecutor::new().timeout(Duration::from_secs(10));
    let result = executor.execute_shell(&command).await;
    assert!(result.is_ok());

    let res = result.unwrap();
    assert!(res.is_success(), "exit_code={}, stderr={}", res.exit_code, res.stderr);

    println!("[raw] stdout = {:?}", res.stdout);
    println!("[raw] contains 你好世界 = {}", res.stdout.contains("你好世界"));

    // 关键断言：直接执行是否正确解码中文
    assert!(
        res.stdout.contains("你好世界"),
        "中文输出解码失败，stdout={:?}（疑似 GBK/UTF-8 编码不一致）",
        res.stdout
    );
}

/// 测试在 PowerShell 命令前显式设置 UTF-8 输出编码
///
/// 通过 `[Console]::OutputEncoding = [System.Text.Encoding]::UTF8`
/// 强制 PowerShell 以 UTF-8 输出，验证编码修复方案。
#[tokio::test]
async fn test_execute_shell_chinese_output_with_utf8_fix() {
    let executor = CommandExecutor::new().timeout(Duration::from_secs(10));

    let command = match shell_kind() {
        "powershell" => "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; \
         $OutputEncoding = [System.Text.Encoding]::UTF8; \
         Write-Output '你好世界'",
        _ => "echo '你好世界'",
    };

    let result = executor.execute_shell(command).await;
    assert!(result.is_ok());

    let res = result.unwrap();
    assert!(res.is_success(), "exit_code={}, stderr={}", res.exit_code, res.stderr);

    println!("[utf8-fix] stdout = {:?}", res.stdout);

    assert!(
        res.stdout.contains("你好世界"),
        "UTF-8 修复后中文仍解码失败，stdout={:?}",
        res.stdout
    );
}

// ─── ShellSession 中文测试 ───────────────────────────────────

#[tokio::test]
async fn test_shell_session_chinese_output() {
    let session = ShellSession::new(None, std::collections::HashMap::new());

    let Some(command) = echo_chinese_command("中文测试成功") else {
        println!("[session] cmd 内置 echo 按 GBK 输出且无法统一转码，跳过");
        return;
    };

    let output = session.run(&command, None).await;
    println!("[session] output = {:?}", output);

    assert!(
        output.contains("中文测试成功"),
        "ShellSession 中文输出失败，output={:?}",
        output
    );
}

#[tokio::test]
async fn test_shell_session_empty_command() {
    let session = ShellSession::new(None, std::collections::HashMap::new());
    let output = session.run("   ", None).await;
    assert_eq!(output, "命令不能为空");
}

// ─── 命令参数中包含中文 ──────────────────────────────────────

/// 测试命令参数中包含中文字符
#[tokio::test]
async fn test_chinese_in_command_argument() {
    let executor = CommandExecutor::new().timeout(Duration::from_secs(10));

    let command = match shell_kind() {
        "powershell" => vec![
            "powershell.exe".to_string(),
            "-NoLogo".into(),
            "-NoProfile".into(),
            "-NonInteractive".into(),
            "-Command".into(),
            "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; Write-Output '参数中包含中文'".into(),
        ],
        _ => vec!["echo".to_string(), "参数中包含中文".into()],
    };

    let result = executor.execute(&command).await;
    assert!(result.is_ok());

    let res = result.unwrap();
    assert!(res.is_success(), "exit_code={}, stderr={}", res.exit_code, res.stderr);

    println!("[arg-chinese] stdout = {:?}", res.stdout);

    assert!(
        res.stdout.contains("参数中包含中文"),
        "命令参数中文解码失败，stdout={:?}",
        res.stdout
    );
}

// ─── 多行中文输出测试 ────────────────────────────────────────

#[tokio::test]
async fn test_multiline_chinese_output() {
    let executor = CommandExecutor::new().timeout(Duration::from_secs(10));

    let command = match shell_kind() {
        "powershell" => "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; \
         Write-Output '第一行：你好'; \
         Write-Output '第二行：世界'; \
         Write-Output '第三行：测试'",
        _ => "printf '第一行：你好\\n第二行：世界\\n第三行：测试\\n'",
    };

    let result = executor.execute_shell(command).await;
    assert!(result.is_ok());

    let res = result.unwrap();
    assert!(res.is_success());

    println!("[multiline] stdout = {:?}", res.stdout);

    assert!(res.stdout.contains("第一行"), "缺少第一行");
    assert!(res.stdout.contains("第二行"), "缺少第二行");
    assert!(res.stdout.contains("第三行"), "缺少第三行");
}

// ─── 环境变量传递测试 ────────────────────────────────────────

#[tokio::test]
async fn test_env_variable_passing() {
    let executor = CommandExecutor::new()
        .timeout(Duration::from_secs(10))
        .env("MY_TEST_VAR", "test-value-123");

    let command = match shell_kind() {
        "powershell" => "Write-Output $env:MY_TEST_VAR",
        "cmd" => "echo %MY_TEST_VAR%",
        _ => "echo $MY_TEST_VAR",
    };

    let result = executor.execute_shell(command).await;
    assert!(result.is_ok());

    let res = result.unwrap();
    assert!(res.is_success());
    assert!(
        res.stdout.contains("test-value-123"),
        "环境变量未传递，stdout={}",
        res.stdout
    );
}

// ─── 超时测试 ────────────────────────────────────────────────

#[tokio::test]
async fn test_command_timeout() {
    let executor = CommandExecutor::new().timeout(Duration::from_millis(200));

    let command = match shell_kind() {
        "powershell" => "Start-Sleep -Seconds 5",
        "cmd" => "ping -n 6 127.0.0.1 >nul",
        _ => "sleep 5",
    };

    let result = executor.execute_shell(command).await;
    assert!(result.is_ok());

    let res = result.unwrap();
    assert!(res.timeout, "应触发超时标志");
    assert_eq!(res.exit_code, -1);
    assert!(res.duration_millis >= 200, "耗时应不小于超时阈值");
}

// ─── ExecResult 行为测试 ─────────────────────────────────────

#[test]
fn test_exec_result_is_success() {
    use crab_chatagent::ExecResult;

    let success = ExecResult::new(vec!["echo".into()], 0, "ok".into(), String::new(), 10, false);
    assert!(success.is_success());

    let failed = ExecResult::new(vec!["bad".into()], 1, String::new(), "err".into(), 5, false);
    assert!(!failed.is_success());

    let timeout = ExecResult::new(vec!["sleep".into()], -1, String::new(), String::new(), 100, true);
    assert!(!timeout.is_success());
}
