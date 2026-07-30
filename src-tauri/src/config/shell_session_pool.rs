//! Shell 会话池
//!
//! 对应 Java: `CommandExecutorSessionPoolUtils`
//!
//! 全局管理正在运行的 Shell 命令会话，支持按 `executor_id` 查询输出和停止命令。

use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tokio::io::AsyncReadExt;
use tokio::process::Command as TokioCommand;
use tokio::sync::Mutex;

/// 命令运行状态
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum CommandStatus {
    Running,
    Completed(i32),
    Failed(String),
}

impl CommandStatus {
    pub fn status_str(&self) -> &str {
        match self {
            Self::Running => "RUNNING",
            Self::Completed(_) => "COMPLETED",
            Self::Failed(_) => "COMPLETED",
        }
    }

    pub fn exit_code(&self) -> Option<i32> {
        match self {
            Self::Completed(code) => Some(*code),
            _ => None,
        }
    }
}

/// Shell 会话持有器
struct ShellSessionHolder {
    output: Arc<Mutex<String>>,
    status: Arc<Mutex<CommandStatus>>,
    stop_flag: Arc<AtomicBool>,
    child: Arc<Mutex<Option<tokio::process::Child>>>,
}

/// Shell 会话池
///
/// 按 `executor_id` 管理正在运行的 Shell 命令会话。
pub struct ShellSessionPool {
    sessions: Arc<Mutex<HashMap<String, ShellSessionHolder>>>,
}

impl ShellSessionPool {
    pub fn new() -> Self {
        Self {
            sessions: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// 执行命令并注册到会话池
    ///
    /// 命令在后台异步执行，输出累积到共享缓冲区。
    #[allow(dead_code)]
    pub async fn execute_command(
        &self,
        executor_id: String,
        command: String,
        working_dir: Option<String>,
    ) -> Result<(), String> {
        let shell_cmd = if cfg!(target_os = "windows") {
            vec![
                "powershell.exe".to_string(),
                "-NoLogo".into(),
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-ExecutionPolicy".into(),
                "Bypass".into(),
                "-Command".into(),
                command,
            ]
        } else {
            vec!["sh".into(), "-c".into(), command]
        };

        let mut cmd = TokioCommand::new(&shell_cmd[0]);
        if shell_cmd.len() > 1 {
            cmd.args(&shell_cmd[1..]);
        }
        if let Some(wd) = &working_dir {
            cmd.current_dir(wd);
        }
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());
        cmd.stdin(Stdio::null());

        let mut child = cmd.spawn().map_err(|e| format!("启动命令失败: {e}"))?;

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let output = Arc::new(Mutex::new(String::new()));
        let status = Arc::new(Mutex::new(CommandStatus::Running));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let child_arc = Arc::new(Mutex::new(Some(child)));

        let holder = ShellSessionHolder {
            output: output.clone(),
            status: status.clone(),
            stop_flag: stop_flag.clone(),
            child: child_arc.clone(),
        };

        {
            let mut sessions = self.sessions.lock().await;
            sessions.insert(executor_id.clone(), holder);
        }

        let output_clone = output.clone();
        let status_clone = status.clone();
        let stop_clone = stop_flag.clone();
        let child_clone = child_arc.clone();
        let executor_id_clone = executor_id.clone();

        tokio::spawn(async move {
            let stdout_task = async {
                if let Some(mut stdout) = stdout {
                    let mut buf = vec![0u8; 4096];
                    loop {
                        if stop_clone.load(Ordering::Relaxed) {
                            break;
                        }
                        match stdout.read(&mut buf).await {
                            Ok(0) => break,
                            Ok(n) => {
                                let s = String::from_utf8_lossy(&buf[..n]).to_string();
                                let mut out = output_clone.lock().await;
                                out.push_str(&s);
                            }
                            Err(_) => break,
                        }
                    }
                }
            };

            let stderr_output = output_clone.clone();
            let stderr_stop = stop_clone.clone();
            let stderr_task = async {
                if let Some(mut stderr) = stderr {
                    let mut buf = vec![0u8; 4096];
                    loop {
                        if stderr_stop.load(Ordering::Relaxed) {
                            break;
                        }
                        match stderr.read(&mut buf).await {
                            Ok(0) => break,
                            Ok(n) => {
                                let s = String::from_utf8_lossy(&buf[..n]).to_string();
                                let mut out = stderr_output.lock().await;
                                out.push_str(&s);
                            }
                            Err(_) => break,
                        }
                    }
                }
            };

            tokio::join!(stdout_task, stderr_task);

            let mut child_guard = child_clone.lock().await;
            if let Some(mut child) = child_guard.take() {
                let result = child.wait().await;
                let mut st = status_clone.lock().await;
                match result {
                    Ok(exit_status) => {
                        let code = exit_status.code().unwrap_or(-1);
                        if stop_clone.load(Ordering::Relaxed) {
                            *st = CommandStatus::Failed("命令已被手动停止".into());
                        } else {
                            *st = CommandStatus::Completed(code);
                        }
                    }
                    Err(e) => {
                        *st = CommandStatus::Failed(format!("{e}"));
                    }
                }
            }

            tracing::info!("[shell] 命令执行完成: executor_id={}", executor_id_clone);
        });

        Ok(())
    }

    /// 获取指定执行器的输出和状态
    pub async fn get_output(&self, executor_id: &str) -> Option<(CommandStatus, String)> {
        let sessions = self.sessions.lock().await;
        if let Some(holder) = sessions.get(executor_id) {
            let status = holder.status.lock().await.clone();
            let output = holder.output.lock().await.clone();
            Some((status, output))
        } else {
            None
        }
    }

    /// 停止指定执行器的命令
    pub async fn stop_command(&self, executor_id: &str) -> Result<bool, String> {
        {
            let sessions = self.sessions.lock().await;
            if let Some(holder) = sessions.get(executor_id) {
                holder.stop_flag.store(true, Ordering::Relaxed);
            } else {
                return Ok(false);
            }
        }

        let sessions = self.sessions.lock().await;
        if let Some(holder) = sessions.get(executor_id) {
            let mut child_guard = holder.child.lock().await;
            if let Some(mut child) = child_guard.take() {
                match child.kill().await {
                    Ok(_) => {
                        let _ = child.wait().await;
                        let mut st = holder.status.lock().await;
                        *st = CommandStatus::Failed("命令已被手动停止".into());
                        Ok(true)
                    }
                    Err(e) => Err(format!("停止命令失败: {e}")),
                }
            } else {
                Ok(false)
            }
        } else {
            Ok(false)
        }
    }

    /// 移除已完成的会话
    #[allow(dead_code)]
    pub async fn remove_session(&self, executor_id: &str) {
        let mut sessions = self.sessions.lock().await;
        sessions.remove(executor_id);
    }
}

impl Default for ShellSessionPool {
    fn default() -> Self {
        Self::new()
    }
}
