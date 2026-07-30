//! 脚本执行器
//!
//! 对应 Java: `agent.util.sccriptExec.CommandExecutor`
//!
//! 提供跨平台的命令执行能力，支持 Shell 会话、超时控制、编码处理等。

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command as TokioCommand;

// ─── 执行结果 ────────────────────────────────────────────────

/// 命令执行结果
///
/// 对应 Java: `CommandExecutor.ExecResult`
#[derive(Debug, Clone)]
pub struct ExecResult {
    /// 执行的命令
    pub command: Vec<String>,
    /// 退出码
    pub exit_code: i32,
    /// 标准输出
    pub stdout: String,
    /// 标准错误
    pub stderr: String,
    /// 执行耗时（毫秒）
    pub duration_millis: u64,
    /// 是否超时
    pub timeout: bool,
}

impl ExecResult {
    /// 创建新的执行结果
    pub fn new(
        command: Vec<String>,
        exit_code: i32,
        stdout: String,
        stderr: String,
        duration_millis: u64,
        timeout: bool,
    ) -> Self {
        Self {
            command,
            exit_code,
            stdout,
            stderr,
            duration_millis,
            timeout,
        }
    }

    /// 是否执行成功
    pub fn is_success(&self) -> bool {
        !self.timeout && self.exit_code == 0
    }
}

// ─── Shell 会话 ──────────────────────────────────────────────

/// Shell 会话
///
/// 对应 Java: `CommandExecutor.ShellSession`
///
/// 维护一个持久的 Shell 会话，支持连续执行命令。
pub struct ShellSession {
    default_working_directory: Option<PathBuf>,
    extra_environment: HashMap<String, String>,
}

impl ShellSession {
    /// 创建 Shell 会话
    pub fn new(default_working_directory: Option<PathBuf>, extra_environment: HashMap<String, String>) -> Self {
        Self {
            default_working_directory,
            extra_environment,
        }
    }

    /// 执行命令并返回结果
    pub async fn run(&self, command: &str, working_directory: Option<&PathBuf>) -> String {
        if command.trim().is_empty() {
            return "命令不能为空".to_string();
        }

        let effective_wd = working_directory
            .or(self.default_working_directory.as_ref())
            .cloned();

        let cmd_str = command.to_string();
        match execute_shell(&cmd_str, effective_wd.as_ref(), &self.extra_environment, Some(Duration::from_secs(30))).await {
            Ok(result) => {
                if result.is_success() {
                    if result.stdout.is_empty() {
                        "(无输出)".to_string()
                    } else {
                        result.stdout.trim().to_string()
                    }
                } else {
                    format!("命令执行失败 (退出码: {}):\n{}", result.exit_code, result.stdout)
                }
            }
            Err(e) => {
                format!("命令执行异常: {}", e)
            }
        }
    }
}

// ─── 命令执行器 ──────────────────────────────────────────────

/// 命令执行器
///
/// 对应 Java: `CommandExecutor`
///
/// 提供跨平台的命令执行能力，支持 Shell 会话、超时控制、编码处理等。
#[derive(Debug, Clone, Default)]
pub struct CommandExecutor {
    working_directory: Option<PathBuf>,
    extra_environment: HashMap<String, String>,
    timeout: Option<Duration>,
    redirect_error_stream: bool,
}

impl CommandExecutor {
    /// 创建命令执行器
    pub fn new() -> Self {
        Self::default()
    }

    /// 设置工作目录
    pub fn working_directory(mut self, dir: PathBuf) -> Self {
        self.working_directory = Some(dir);
        self
    }

    /// 设置超时
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// 设置是否重定向错误流
    pub fn redirect_error_stream(mut self, redirect: bool) -> Self {
        self.redirect_error_stream = redirect;
        self
    }

    /// 设置环境变量
    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.extra_environment.insert(key.into(), value.into());
        self
    }

    /// 执行命令
    pub async fn execute(&self, command: &[String]) -> std::io::Result<ExecResult> {
        execute_command(command, self.working_directory.as_ref(), &self.extra_environment, self.timeout, self.redirect_error_stream).await
    }

    /// 执行 Shell 命令
    pub async fn execute_shell(&self, command: &str) -> std::io::Result<ExecResult> {
        execute_shell(command, self.working_directory.as_ref(), &self.extra_environment, self.timeout).await
    }

    /// 打开 Shell 会话
    pub fn open_shell_session(&self) -> ShellSession {
        ShellSession::new(self.working_directory.clone(), self.extra_environment.clone())
    }
}

// ─── 内部实现 ───────────────────────────────────────────────

/// 执行命令
async fn execute_command(
    command: &[String],
    working_directory: Option<&PathBuf>,
    extra_environment: &HashMap<String, String>,
    timeout: Option<Duration>,
    redirect_error_stream: bool,
) -> std::io::Result<ExecResult> {
    if command.is_empty() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "command is empty"));
    }

    let start = std::time::Instant::now();

    let mut cmd = TokioCommand::new(&command[0]);
    if command.len() > 1 {
        cmd.args(&command[1..]);
    }

    if let Some(wd) = working_directory {
        cmd.current_dir(wd);
    }

    for (key, value) in extra_environment {
        cmd.env(key, value);
    }

    if redirect_error_stream {
        cmd.stderr(Stdio::null());
    }

    let output = if let Some(t) = timeout {
        match tokio::time::timeout(t, cmd.output()).await {
            Ok(result) => result?,
            Err(_) => {
                return Ok(ExecResult::new(
                    command.to_vec(),
                    -1,
                    String::new(),
                    String::new(),
                    start.elapsed().as_millis() as u64,
                    true,
                ));
            }
        }
    } else {
        cmd.output().await?
    };

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let exit_code = output.status.code().unwrap_or(-1);
    let duration_millis = start.elapsed().as_millis() as u64;

    Ok(ExecResult::new(
        command.to_vec(),
        exit_code,
        stdout,
        stderr,
        duration_millis,
        false,
    ))
}

/// 执行 Shell 命令
async fn execute_shell(
    command: &str,
    working_directory: Option<&PathBuf>,
    extra_environment: &HashMap<String, String>,
    timeout: Option<Duration>,
) -> std::io::Result<ExecResult> {
    let shell_cmd = if cfg!(target_os = "windows") {
        let utf8_prefix = "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; $OutputEncoding = [System.Text.Encoding]::UTF8; ";
        vec![
            "powershell.exe".to_string(),
            "-NoLogo".to_string(),
            "-NoProfile".to_string(),
            "-NonInteractive".to_string(),
            "-ExecutionPolicy".to_string(),
            "Bypass".to_string(),
            "-Command".to_string(),
            format!("{}{}", utf8_prefix, command),
        ]
    } else {
        vec!["sh".to_string(), "-c".to_string(), command.to_string()]
    };

    let mut cmd = TokioCommand::new(&shell_cmd[0]);
    if shell_cmd.len() > 1 {
        cmd.args(&shell_cmd[1..]);
    }

    if let Some(wd) = working_directory {
        cmd.current_dir(wd);
    }

    for (key, value) in extra_environment {
        cmd.env(key, value);
    }

    let start = std::time::Instant::now();
    let output = if let Some(t) = timeout {
        match tokio::time::timeout(t, cmd.output()).await {
            Ok(result) => result?,
            Err(_) => {
                return Ok(ExecResult::new(
                    shell_cmd,
                    -1,
                    String::new(),
                    String::new(),
                    start.elapsed().as_millis() as u64,
                    true,
                ));
            }
        }
    } else {
        cmd.output().await?
    };

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let exit_code = output.status.code().unwrap_or(-1);
    let duration_millis = start.elapsed().as_millis() as u64;

    Ok(ExecResult::new(
        shell_cmd,
        exit_code,
        stdout,
        stderr,
        duration_millis,
        false,
    ))
}
