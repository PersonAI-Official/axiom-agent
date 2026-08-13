use std::sync::Arc;

use super::console_utils::kill_process_tree;

// ==================== 常量 ====================

/// 前台等待上限：超过后命令转入后台执行并返回执行 ID。
/// 必须低于 ReAct 引擎的工具执行超时（10 分钟，crab-reactmodel MAX_ASYNC_TOOL_EXECUTION_MILLIS），
/// 否则结果会先被引擎取消，执行 ID 无法回传给模型
pub(crate) const FOREGROUND_MAX_WAIT: std::time::Duration = std::time::Duration::from_secs(570);

/// 后台执行记录容量上限，超出时优先淘汰已结束的记录，其次淘汰最老的记录
pub(super) const MAX_EXECUTION_RECORDS: usize = 32;

/// 单条执行的输出缓冲上限（超出保留尾部），防止长时间运行的命令输出无限增长
pub(super) const EXECUTION_OUTPUT_MAX_BYTES: usize = 256 * 1024;

/// 控制台输出查询返回的最大字符数（保留尾部），避免撑爆模型上下文
pub(super) const CONSOLE_OUTPUT_MAX_CHARS: usize = 6000;

// ==================== CommandStatus ====================

/// 命令执行状态
#[derive(Clone, Copy, PartialEq)]
pub(super) enum CommandStatus {
    Running,
    Exited(i32),
    Stopped,
}

// ==================== CommandExecution ====================

/// 一条命令执行记录：前台等待超时后转入后台，供按执行 ID 查询输出或停止
pub(crate) struct CommandExecution {
    pub(super) command: String,
    pub(super) pid: u32,
    pub(super) child: std::sync::Mutex<std::process::Child>,
    pub(super) stdout: Arc<std::sync::Mutex<String>>,
    pub(super) stderr: Arc<std::sync::Mutex<String>>,
    pub(super) status: std::sync::Mutex<CommandStatus>,
    pub(super) started_at: std::time::Instant,
}

impl CommandExecution {
    pub(super) fn is_running(&self) -> bool {
        matches!(*self.status.lock().unwrap(), CommandStatus::Running)
    }

    /// 轮询进程是否已退出；退出时更新状态（已标记停止的保持停止状态）
    pub(super) fn poll_exit(&self) -> Option<i32> {
        let mut child = self.child.lock().unwrap();
        match child.try_wait() {
            Ok(Some(s)) => {
                let code = s.code().unwrap_or(-1);
                let mut status = self.status.lock().unwrap();
                if matches!(*status, CommandStatus::Running) {
                    *status = CommandStatus::Exited(code);
                }
                Some(code)
            }
            _ => None,
        }
    }

    /// 阻塞等待进程退出并更新状态（后台看护线程使用）
    pub(super) fn wait_for_exit(&self) {
        let code = {
            let mut child = self.child.lock().unwrap();
            match child.wait() {
                Ok(s) => s.code().unwrap_or(-1),
                Err(_) => -1,
            }
        };
        let mut status = self.status.lock().unwrap();
        if matches!(*status, CommandStatus::Running) {
            *status = CommandStatus::Exited(code);
        }
    }

    /// 停止进程（Windows 按进程树终止），仅运行中可停止
    pub(super) fn stop(&self) -> bool {
        {
            let status = self.status.lock().unwrap();
            if !matches!(*status, CommandStatus::Running) {
                return false;
            }
        }
        kill_process_tree(self.pid);
        *self.status.lock().unwrap() = CommandStatus::Stopped;
        true
    }

    /// 状态与已累计输出的快照，供 getCurrentConsoleOutput 返回
    pub(super) fn snapshot(&self) -> String {
        let mut out = match *self.status.lock().unwrap() {
            CommandStatus::Running => {
                format!("[执行中] 已运行 {} 秒", self.started_at.elapsed().as_secs())
            }
            CommandStatus::Exited(code) => format!(
                "[已完成] 退出码: {}, 耗时 {} 秒",
                code,
                self.started_at.elapsed().as_secs()
            ),
            CommandStatus::Stopped => "[已停止] 命令已被手动停止".to_string(),
        };
        out.push_str(&format!("\n命令: {}", self.command));
        let stdout = self.stdout.lock().unwrap();
        out.push_str("\n--- stdout ---\n");
        out.push_str(&tail_capped(&stdout, CONSOLE_OUTPUT_MAX_CHARS));
        let stderr = self.stderr.lock().unwrap();
        if !stderr.is_empty() {
            out.push_str("\n--- stderr ---\n");
            out.push_str(&tail_capped(&stderr, CONSOLE_OUTPUT_MAX_CHARS));
        }
        out
    }

    /// 原始输出（stdout + stderr），供 shell_session_pool 外部会话代理给前端轮询
    pub(super) fn raw_output(&self) -> String {
        let stdout = self.stdout.lock().unwrap().clone();
        let stderr = self.stderr.lock().unwrap().clone();
        if stderr.is_empty() {
            stdout
        } else if stdout.is_empty() {
            stderr
        } else {
            format!("{}\n{}", stdout, stderr)
        }
    }

    /// 会话池状态（先轮询进程刷新退出状态），供 shell_session_pool 外部会话代理
    pub(super) fn pool_status(&self) -> crate::config::shell_session_pool::CommandStatus {
        use crate::config::shell_session_pool::CommandStatus as PoolStatus;
        self.poll_exit();
        match *self.status.lock().unwrap() {
            CommandStatus::Running => PoolStatus::Running,
            CommandStatus::Exited(code) => PoolStatus::Completed(code),
            CommandStatus::Stopped => PoolStatus::Failed("命令已被手动停止".to_string()),
        }
    }
}

// ==================== 辅助函数 ====================

/// 追加输出到缓冲并封顶（保留尾部，按字符边界截断）
pub(super) fn push_capped(buf: &mut String, text: &str) {
    buf.push_str(text);
    if buf.len() > EXECUTION_OUTPUT_MAX_BYTES {
        let mut start = buf.len() - EXECUTION_OUTPUT_MAX_BYTES;
        while !buf.is_char_boundary(start) {
            start += 1;
        }
        buf.drain(..start);
    }
}

/// 取字符串尾部（按字符数封顶），截断时加省略前缀
pub(super) fn tail_capped(s: &str, max_chars: usize) -> String {
    let total = s.chars().count();
    if total <= max_chars {
        return s.to_string();
    }
    let skip = total - max_chars;
    let tail = s
        .char_indices()
        .nth(skip)
        .map(|(i, _)| &s[i..])
        .unwrap_or(s);
    format!("...(仅显示尾部 {} 字符)...\n{}", max_chars, tail)
}