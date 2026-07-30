use std::sync::Arc;

use crab_chatagent::handler::*;
use crab_storage::*;

use crate::config::file_backup::{self, FileBackupManager};
use crate::config::shell_session_pool::ShellSessionPool;

use super::block_on_async;

// ==================== ToolLocalExecHandler ====================

pub(super) struct TauriToolLocalExecHandler {
    pub(super) agent_id: String,
    pub(super) workspace: String,
    pub(super) backup_manager: Option<Arc<FileBackupManager>>,
    pub(super) secret_key_mapper: Arc<dyn SecretKeyMapper>,
    #[allow(dead_code)]
    pub(super) shell_session_pool: Arc<ShellSessionPool>,
    pub(super) executions: Arc<std::sync::Mutex<std::collections::HashMap<String, Arc<CommandExecution>>>>,
    pub(super) foreground_timeout: std::time::Duration,
}

/// 前台等待上限：超过后命令转入后台执行并返回执行 ID。
/// 必须低于 ReAct 引擎的工具执行超时（10 分钟，crab-reactmodel MAX_ASYNC_TOOL_EXECUTION_MILLIS），
/// 否则结果会先被引擎取消，执行 ID 无法回传给模型
pub(super) const FOREGROUND_MAX_WAIT: std::time::Duration = std::time::Duration::from_secs(570);

/// 后台执行记录容量上限，超出时优先淘汰已结束的记录，其次淘汰最老的记录
const MAX_EXECUTION_RECORDS: usize = 32;

/// 单条执行的输出缓冲上限（超出保留尾部），防止长时间运行的命令输出无限增长
const EXECUTION_OUTPUT_MAX_BYTES: usize = 256 * 1024;

/// 控制台输出查询返回的最大字符数（保留尾部），避免撑爆模型上下文
const CONSOLE_OUTPUT_MAX_CHARS: usize = 6000;

/// 命令执行状态
#[derive(Clone, Copy, PartialEq)]
pub(super) enum CommandStatus {
    Running,
    Exited(i32),
    Stopped,
}

/// 一条命令执行记录：前台等待超时后转入后台，供按执行 ID 查询输出或停止
pub(super) struct CommandExecution {
    command: String,
    pid: u32,
    child: std::sync::Mutex<std::process::Child>,
    stdout: Arc<std::sync::Mutex<String>>,
    stderr: Arc<std::sync::Mutex<String>>,
    status: std::sync::Mutex<CommandStatus>,
    started_at: std::time::Instant,
}

impl CommandExecution {
    fn is_running(&self) -> bool {
        matches!(*self.status.lock().unwrap(), CommandStatus::Running)
    }

    /// 轮询进程是否已退出；退出时更新状态（已标记停止的保持停止状态）
    fn poll_exit(&self) -> Option<i32> {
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
    fn wait_for_exit(&self) {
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
    fn stop(&self) -> bool {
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
    fn snapshot(&self) -> String {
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
}

/// 停止指定 PID 的进程
///
/// Windows 用 taskkill /T 终止整个进程树（cmd /C 启动的子孙进程一并结束）；
/// 其他平台只能终止 shell 自身，其子孙进程可能存活
#[cfg(target_os = "windows")]
fn kill_process_tree(pid: u32) {
    let _ = std::process::Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

#[cfg(not(target_os = "windows"))]
fn kill_process_tree(pid: u32) {
    let _ = std::process::Command::new("kill")
        .args(["-9", &pid.to_string()])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

/// 追加输出到缓冲并封顶（保留尾部，按字符边界截断）
fn push_capped(buf: &mut String, text: &str) {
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
fn tail_capped(s: &str, max_chars: usize) -> String {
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

impl TauriToolLocalExecHandler {
    /// 记录一次文件变更备份，备份失败不阻断文件操作本身
    fn backup(&self, path: &std::path::Path, old: Option<&[u8]>, new: Option<&[u8]>, change_type: &str) {
        if let Some(mgr) = &self.backup_manager {
            if let Err(e) = mgr.backup_change(path, old, new, change_type) {
                tracing::warn!("[backup] 备份失败 {}: {}", path.display(), e);
            }
        }
    }

    /// 校验目标路径位于工作空间内（删除操作专用），返回规范化后的路径
    fn ensure_in_workspace(&self, path: &std::path::Path) -> std::result::Result<std::path::PathBuf, String> {
        let ws = std::fs::canonicalize(&self.workspace)
            .map_err(|e| format!("工作空间不可访问: {}", e))?;
        let target = std::fs::canonicalize(path)
            .map_err(|e| format!("目标路径不可访问: {}", e))?;
        if !target.starts_with(&ws) {
            return Err(format!("目标路径不在工作空间内，禁止删除: {}", target.display()));
        }
        Ok(target)
    }

    /// 校验写入目标位于工作空间内（写入操作专用，目标文件允许尚不存在）
    fn ensure_write_in_workspace(&self, path: &std::path::Path) -> std::result::Result<(), String> {
        let ws = std::fs::canonicalize(&self.workspace)
            .map_err(|e| format!("工作空间不可访问: {}", e))?;
        let mut ancestor = Some(path);
        while let Some(p) = ancestor {
            if p.exists() {
                let canon = std::fs::canonicalize(p)
                    .map_err(|e| format!("目标路径不可访问: {}", e))?;
                if !canon.starts_with(&ws) {
                    return Err(format!("目标路径不在工作空间内，禁止写入: {}", path.display()));
                }
                return Ok(());
            }
            ancestor = p.parent();
        }
        Err(format!("无法确定目标路径位置: {}", path.display()))
    }

    /// 注册命令执行记录；超出容量上限时优先淘汰已结束的记录，其次淘汰最老的记录
    fn register_execution(&self, execution_id: &str, execution: Arc<CommandExecution>) {
        let mut map = self.executions.lock().unwrap();
        if map.len() >= MAX_EXECUTION_RECORDS {
            map.retain(|_, e| e.is_running());
        }
        while map.len() >= MAX_EXECUTION_RECORDS {
            let oldest = map
                .iter()
                .min_by_key(|(_, e)| e.started_at)
                .map(|(k, _)| k.clone());
            match oldest {
                Some(k) => {
                    map.remove(&k);
                }
                None => break,
            }
        }
        map.insert(execution_id.to_string(), execution);
    }
}

// Windows 中文系统 cmd 内置命令按 GBK (CP936) 输出，而 git/node 等工具输出 UTF-8；
// 优先按 UTF-8 解码，非法 UTF-8 时回退 GBK
#[cfg(target_os = "windows")]
fn decode_console_output(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => encoding_rs::GBK.decode(bytes).0.into_owned(),
    }
}

#[cfg(not(target_os = "windows"))]
fn decode_console_output(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).to_string()
}

#[cfg(target_os = "windows")]
fn new_shell_command(command: &str, dir: std::path::PathBuf) -> std::process::Command {
    let mut process = std::process::Command::new("cmd");
    process
        .args(["/C", command])
        .current_dir(dir)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    process
}

#[cfg(not(target_os = "windows"))]
fn new_shell_command(command: &str, dir: std::path::PathBuf) -> std::process::Command {
    let mut process = std::process::Command::new("sh");
    process
        .args(["-c", command])
        .current_dir(dir)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    process
}

/// 增量流解码器
///
/// 按块读取进程输出时，多字节字符可能横跨两个块；
/// 优先按 UTF-8 解码并暂存不完整尾部序列，
/// 遇到确定非法的 UTF-8 字节（Windows 中文系统 cmd 内置命令按 GBK 输出）时
/// 切换为 GBK 流式解码（`encoding_rs` 解码器内部处理跨块边界）。
struct StreamDecoder {
    pending: Vec<u8>,
    #[cfg(target_os = "windows")]
    gbk: Option<encoding_rs::Decoder>,
}

/// GBK 流式解码：`decode_to_string` 不会自动扩容，
/// 输出缓冲满时返回 `OutputFull` 且只消费部分输入，需扩容后循环调用直至输入耗尽
#[cfg(target_os = "windows")]
fn gbk_decode(decoder: &mut encoding_rs::Decoder, bytes: &[u8], last: bool) -> String {
    let mut s = String::with_capacity(bytes.len() + bytes.len() / 2 + 8);
    let mut consumed = 0;
    loop {
        let (result, read, _) = decoder.decode_to_string(&bytes[consumed..], &mut s, last);
        consumed += read;
        match result {
            encoding_rs::CoderResult::InputEmpty => break,
            encoding_rs::CoderResult::OutputFull => {
                s.reserve(std::cmp::max(bytes.len() - consumed, 32));
            }
        }
    }
    s
}

impl StreamDecoder {
    fn new() -> Self {
        Self {
            pending: Vec::new(),
            #[cfg(target_os = "windows")]
            gbk: None,
        }
    }

    /// 追加一段字节，返回本次可解码出的文本（不完整的尾部序列暂存等待后续字节）
    fn push(&mut self, bytes: &[u8]) -> String {
        #[cfg(target_os = "windows")]
        if let Some(decoder) = self.gbk.as_mut() {
            return gbk_decode(decoder, bytes, false);
        }

        self.pending.extend_from_slice(bytes);
        match std::str::from_utf8(&self.pending) {
            Ok(s) => {
                let text = s.to_string();
                self.pending.clear();
                text
            }
            Err(e) => {
                let valid_up_to = e.valid_up_to();
                if e.error_len().is_none() {
                    // 末尾是不完整的多字节序列，先解码已完整的部分
                    let text = String::from_utf8_lossy(&self.pending[..valid_up_to]).into_owned();
                    self.pending.drain(..valid_up_to);
                    text
                } else {
                    #[cfg(target_os = "windows")]
                    {
                        let mut decoder = encoding_rs::GBK.new_decoder();
                        let text = gbk_decode(&mut decoder, &self.pending, false);
                        self.pending.clear();
                        self.gbk = Some(decoder);
                        return text;
                    }
                    #[cfg(not(target_os = "windows"))]
                    {
                        let text = String::from_utf8_lossy(&self.pending).into_owned();
                        self.pending.clear();
                        text
                    }
                }
            }
        }
    }

    /// 冲刷剩余未解码字节
    fn finish(&mut self) -> String {
        #[cfg(target_os = "windows")]
        if let Some(decoder) = self.gbk.as_mut() {
            return gbk_decode(decoder, &[], true);
        }
        decode_console_output(&self.pending)
    }
}

/// 启动输出读取线程：增量读取进程输出管道，每读到一段即解码、
/// 追加到共享缓冲并通过回调上报
fn spawn_output_reader<R: std::io::Read + Send + 'static>(
    mut reader: R,
    stream_type: &'static str,
    sink: Arc<std::sync::Mutex<String>>,
    on_output: Option<crab_chatmodel::ToolOutputEmitter>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut decoder = StreamDecoder::new();
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let text = decoder.push(&buf[..n]);
                    if !text.is_empty() {
                        push_capped(&mut sink.lock().unwrap(), &text);
                        if let Some(cb) = &on_output {
                            cb(&text, stream_type);
                        }
                    }
                }
                Err(_) => break,
            }
        }
        let tail = decoder.finish();
        if !tail.is_empty() {
            push_capped(&mut sink.lock().unwrap(), &tail);
            if let Some(cb) = &on_output {
                cb(&tail, stream_type);
            }
        }
    })
}

impl ToolLocalExecHandler for TauriToolLocalExecHandler {
    fn run_command(&self, command: &str, working_dir: Option<&str>) -> String {
        self.run_command_streaming(command, working_dir, None)
    }

    fn run_command_streaming(
        &self,
        command: &str,
        working_dir: Option<&str>,
        on_output: Option<crab_chatmodel::ToolOutputEmitter>,
    ) -> String {
        let dir = working_dir
            .map(|d| std::path::PathBuf::from(d))
            .or_else(|| {
                if self.workspace.is_empty() {
                    None
                } else {
                    Some(std::path::PathBuf::from(&self.workspace))
                }
            });

        let dir = dir.map(|p| {
            if !p.exists() {
                let _ = std::fs::create_dir_all(&p);
            }
            p
        });

        let mut process = new_shell_command(command, dir.unwrap_or_else(|| std::path::PathBuf::from(".")));

        let child = match process.spawn() {
            Ok(c) => c,
            Err(e) => return format!("命令执行失败: {}", e),
        };

        let execution_id = uuid::Uuid::new_v4().to_string();
        let execution = Arc::new(CommandExecution {
            command: command.to_string(),
            pid: child.id(),
            child: std::sync::Mutex::new(child),
            stdout: Arc::new(std::sync::Mutex::new(String::new())),
            stderr: Arc::new(std::sync::Mutex::new(String::new())),
            status: std::sync::Mutex::new(CommandStatus::Running),
            started_at: std::time::Instant::now(),
        });

        // stdout/stderr 各起一个读取线程，增量解码写入共享缓冲并回调，避免管道写满导致子进程阻塞
        let stdout_reader = {
            let mut child = execution.child.lock().unwrap();
            child.stdout.take().map(|pipe| {
                spawn_output_reader(pipe, "stdout", execution.stdout.clone(), on_output.clone())
            })
        };
        let stderr_reader = {
            let mut child = execution.child.lock().unwrap();
            child.stderr.take().map(|pipe| {
                spawn_output_reader(pipe, "stderr", execution.stderr.clone(), on_output.clone())
            })
        };

        self.register_execution(&execution_id, execution.clone());

        // 前台等待：进程在等待上限内退出则同步返回完整结果；
        // 超过上限转入后台，由看护线程继续等待退出，返回执行 ID 供查询/停止
        let deadline = std::time::Instant::now() + self.foreground_timeout;
        loop {
            if let Some(code) = execution.poll_exit() {
                if let Some(h) = stdout_reader {
                    let _ = h.join();
                }
                if let Some(h) = stderr_reader {
                    let _ = h.join();
                }
                self.executions.lock().unwrap().remove(&execution_id);
                let stdout = execution.stdout.lock().unwrap().clone();
                let stderr = execution.stderr.lock().unwrap().clone();
                return if code == 0 {
                    if stdout.is_empty() { "(无输出)".to_string() } else { stdout }
                } else {
                    format!("退出码: {}\nstdout: {}\nstderr: {}", code, stdout, stderr)
                };
            }
            if std::time::Instant::now() >= deadline {
                let exec = execution.clone();
                std::thread::spawn(move || {
                    exec.wait_for_exit();
                    if let Some(h) = stdout_reader {
                        let _ = h.join();
                    }
                    if let Some(h) = stderr_reader {
                        let _ = h.join();
                    }
                });
                let tail = tail_capped(&execution.stdout.lock().unwrap(), 2000);
                return format!(
                    "命令执行超过前台等待上限（约10分钟），已转入后台继续执行。\n执行ID: {}\n可通过 getCurrentConsoleOutput(executorId=\"{}\") 查看最新输出，或 stopCurrentCommand(executorId=\"{}\") 停止执行。\n--- 目前已产生的输出(尾部) ---\n{}",
                    execution_id, execution_id, execution_id, tail
                );
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }

    fn stop_current_command(&self, execution_id: &str) -> bool {
        let execution = {
            let map = self.executions.lock().unwrap();
            map.get(execution_id).cloned()
        };
        match execution {
            Some(exec) => exec.stop(),
            None => false,
        }
    }

    fn get_current_console_output(&self, execution_id: &str) -> String {
        let map = self.executions.lock().unwrap();
        match map.get(execution_id) {
            Some(exec) => exec.snapshot(),
            None => {
                if map.is_empty() {
                    return "当前没有任何命令执行记录".to_string();
                }
                let known: Vec<String> = map
                    .iter()
                    .map(|(id, e)| {
                        let label = match *e.status.lock().unwrap() {
                            CommandStatus::Running => "执行中",
                            CommandStatus::Exited(_) => "已完成",
                            CommandStatus::Stopped => "已停止",
                        };
                        format!("{} ({})", id, label)
                    })
                    .collect();
                format!(
                    "未找到执行ID '{}' 对应的命令。已知执行记录: {}",
                    execution_id,
                    known.join(", ")
                )
            }
        }
    }

    fn read_file_range(&self, path: &str, start: usize, end: usize) -> String {
        let full_path = resolve_path(&self.workspace, path);
        match std::fs::read_to_string(&full_path) {
            Ok(content) => slice_lines(&content, start, end),
            Err(e) => format!("读取文件失败: {}", e),
        }
    }

    fn read_picture(&self, path: &str) -> std::result::Result<String, String> {
        let full_path = resolve_path(&self.workspace, path);
        crab_chatagent::handler::read_picture_as_data_url(&full_path)
    }

    fn set_file_content(&self, path: &str, content: &str) -> bool {
        let full_path = resolve_path(&self.workspace, path);
        if let Err(e) = self.ensure_write_in_workspace(&full_path) {
            tracing::warn!("[local-tool] {}", e);
            return false;
        }
        let old = std::fs::read(&full_path).ok();
        if let Some(parent) = full_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if std::fs::write(&full_path, content).is_err() {
            return false;
        }
        let change_type = if old.is_some() {
            file_backup::CHANGE_MODIFIED
        } else {
            file_backup::CHANGE_ADDED
        };
        self.backup(&full_path, old.as_deref(), Some(content.as_bytes()), change_type);
        true
    }

    fn replace_file_content(&self, path: &str, old_text: &str, new_text: &str) -> bool {
        let full_path = resolve_path(&self.workspace, path);
        if let Err(e) = self.ensure_write_in_workspace(&full_path) {
            tracing::warn!("[local-tool] {}", e);
            return false;
        }
        match std::fs::read_to_string(&full_path) {
            Ok(content) => {
                if !content.contains(old_text) {
                    return false;
                }
                let new_content = content.replacen(old_text, new_text, 1);
                if std::fs::write(&full_path, &new_content).is_err() {
                    return false;
                }
                self.backup(
                    &full_path,
                    Some(content.as_bytes()),
                    Some(new_content.as_bytes()),
                    file_backup::CHANGE_MODIFIED,
                );
                true
            }
            Err(_) => false,
        }
    }

    fn write_file_range(&self, path: &str, start_line: usize, end_line: usize, content: &str) -> bool {
        let full_path = resolve_path(&self.workspace, path);
        if let Err(e) = self.ensure_write_in_workspace(&full_path) {
            tracing::warn!("[local-tool] {}", e);
            return false;
        }
        let old_bytes = std::fs::read(&full_path).ok();
        let old_content = match old_bytes.as_deref() {
            Some(bytes) => match std::str::from_utf8(bytes) {
                Ok(s) => s.to_string(),
                Err(_) => return false,
            },
            None => {
                if let Some(parent) = full_path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                if std::fs::write(&full_path, content).is_err() {
                    return false;
                }
                self.backup(&full_path, None, Some(content.as_bytes()), file_backup::CHANGE_ADDED);
                return true;
            }
        };
        let lines: Vec<&str> = old_content.lines().collect();
        let total = lines.len();
        let s = start_line.saturating_sub(1).min(total);
        let e = end_line.min(total).max(s);
        let mut result = String::new();
        if s > 0 {
            result.push_str(&lines[..s].join("\n"));
            result.push('\n');
        }
        result.push_str(content);
        if e < total {
            result.push('\n');
            result.push_str(&lines[e..].join("\n"));
        }
        if std::fs::write(&full_path, &result).is_err() {
            return false;
        }
        self.backup(
            &full_path,
            Some(old_content.as_bytes()),
            Some(result.as_bytes()),
            file_backup::CHANGE_MODIFIED,
        );
        true
    }

    fn delete_file(&self, path: &str) -> std::result::Result<(), String> {
        let full_path = resolve_path(&self.workspace, path);
        let target = self.ensure_in_workspace(&full_path)?;
        if target.is_dir() {
            return Err(format!("目标是目录，请使用 deleteDirectory: {}", target.display()));
        }
        let old = std::fs::read(&target).map_err(|e| format!("读取文件失败: {}", e))?;
        std::fs::remove_file(&target).map_err(|e| format!("删除失败: {}", e))?;
        self.backup(&target, Some(&old), None, file_backup::CHANGE_DELETED);
        Ok(())
    }

    fn delete_directory(&self, path: &str, recursive: bool) -> std::result::Result<(), String> {
        let full_path = resolve_path(&self.workspace, path);
        let target = self.ensure_in_workspace(&full_path)?;
        if !target.is_dir() {
            return Err(format!("目标不是目录: {}", target.display()));
        }
        let ws = std::fs::canonicalize(&self.workspace)
            .map_err(|e| format!("工作空间不可访问: {}", e))?;
        if target == ws {
            return Err("禁止删除工作空间根目录".to_string());
        }
        if !recursive {
            return std::fs::remove_dir(&target).map_err(|e| format!("删除失败: {}", e));
        }

        let mut files = Vec::new();
        collect_files(&target, &mut files);
        const MAX_BACKUP_FILES: usize = 200;
        if files.len() > MAX_BACKUP_FILES {
            return Err(format!(
                "目录包含 {} 个文件，超过单次删除上限 {}，请拆分删除或使用 runCommand",
                files.len(),
                MAX_BACKUP_FILES
            ));
        }
        for f in &files {
            if let Ok(content) = std::fs::read(f) {
                self.backup(f, Some(&content), None, file_backup::CHANGE_DELETED);
            }
        }
        std::fs::remove_dir_all(&target).map_err(|e| format!("删除失败: {}", e))
    }

    fn grep(&self, pattern: &str, path: &str, options: Option<GrepOptions>) -> Vec<GrepResult> {
        let full_path = resolve_path(&self.workspace, path);
        let options = options.unwrap_or_default();
        let matcher = GrepMatcher::new(pattern, &options);
        let mut results = Vec::new();
        grep_recursive(&full_path, &matcher, options.file_pattern.as_deref(), &mut results);
        results
    }

    fn glob(&self, pattern: &str, path: &str) -> Vec<String> {
        let full_path = resolve_path(&self.workspace, path);
        let mut results = Vec::new();
        glob_recursive(&full_path, &full_path, pattern, &mut results, 0);
        results
    }

    fn search_code(&self, query: &str, path: &str) -> Vec<CodeSearchResult> {
        let full_path = resolve_path(&self.workspace, path);
        let mut results = Vec::new();
        search_code_recursive(&full_path, query, &mut results);
        results
    }

    fn get_directory_tree(&self, path: &str, max_depth: Option<usize>) -> String {
        let full_path = resolve_path(&self.workspace, path);
        let depth = max_depth.unwrap_or(3);
        build_directory_tree(&full_path, 0, depth)
    }

    fn get_content_tree(&self, path: &str) -> String {
        let full_path = resolve_path(&self.workspace, path);
        build_content_tree(&full_path, 0, 2)
    }

    fn secret_key_list(&self) -> Vec<SecretKeyInfo> {
        block_on_async(self.secret_key_mapper.list(&self.agent_id, 100))
            .unwrap_or_default()
            .into_iter()
            .map(|po| SecretKeyInfo {
                id: po.id,
                name: po.name,
                content: po.content,
                description: po.description,
            })
            .collect()
    }
}

// ==================== 辅助函数 ====================

fn resolve_path(workspace: &str, path: &str) -> std::path::PathBuf {
    let p = std::path::PathBuf::from(path);
    if p.is_absolute() {
        p
    } else {
        std::path::PathBuf::from(workspace).join(path)
    }
}

/// 按 1-based 行号（含首尾）截取文件内容，越界自动收敛，start > end 时返回空串而不 panic
fn slice_lines(content: &str, start: usize, end: usize) -> String {
    let lines: Vec<&str> = content.lines().collect();
    let s = start.saturating_sub(1).min(lines.len());
    let e = end.min(lines.len()).max(s);
    let width = e.to_string().len();
    lines[s..e]
        .iter()
        .enumerate()
        .map(|(i, line)| format!("{:>width$} | {}", s + i + 1, line, width = width))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 递归收集目录下全部文件路径（跳过隐藏目录、node_modules、target）
fn collect_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    if name.starts_with('.') || name == "node_modules" || name == "target" {
                        continue;
                    }
                }
                collect_files(&p, out);
            } else {
                out.push(p);
            }
        }
    }
}

/// grep 行匹配器：优先按正则匹配，正则编译失败时回退为子串匹配
enum GrepMatcher {
    Regex(regex::Regex),
    Plain { pattern: String, case_insensitive: bool },
}

impl GrepMatcher {
    fn new(pattern: &str, options: &GrepOptions) -> Self {
        match regex::RegexBuilder::new(pattern)
            .case_insensitive(options.case_insensitive)
            .multi_line(options.multiline)
            .build()
        {
            Ok(re) => GrepMatcher::Regex(re),
            Err(e) => {
                tracing::warn!("[local-tool] grep 正则编译失败，回退子串匹配: {}", e);
                GrepMatcher::Plain {
                    pattern: if options.case_insensitive {
                        pattern.to_lowercase()
                    } else {
                        pattern.to_string()
                    },
                    case_insensitive: options.case_insensitive,
                }
            }
        }
    }

    fn is_match(&self, line: &str) -> bool {
        match self {
            GrepMatcher::Regex(re) => re.is_match(line),
            GrepMatcher::Plain { pattern, case_insensitive } => {
                if *case_insensitive {
                    line.to_lowercase().contains(pattern.as_str())
                } else {
                    line.contains(pattern.as_str())
                }
            }
        }
    }
}

fn grep_recursive(dir: &std::path::Path, matcher: &GrepMatcher, file_pattern: Option<&str>, results: &mut Vec<GrepResult>) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    if name.starts_with('.') || name == "node_modules" || name == "target" {
                        continue;
                    }
                }
                grep_recursive(&path, matcher, file_pattern, results);
            } else if path.is_file() {
                if let Some(fp) = file_pattern {
                    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    if !matches_glob(fp, name) {
                        continue;
                    }
                }
                if let Ok(content) = std::fs::read_to_string(&path) {
                    for (i, line) in content.lines().enumerate() {
                        if matcher.is_match(line) {
                            results.push(GrepResult {
                                file_path: path.to_string_lossy().to_string(),
                                line_number: i + 1,
                                line_content: line.to_string(),
                            });
                        }
                    }
                }
            }
        }
    }
}

fn glob_recursive(dir: &std::path::Path, root: &std::path::Path, pattern: &str, results: &mut Vec<String>, depth: usize) {
    if depth > 5 {
        return;
    }
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if path.is_dir() {
                if name.starts_with('.') || name == "node_modules" || name == "target" {
                    continue;
                }
                glob_recursive(&path, root, pattern, results, depth + 1);
            } else {
                let rel = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                if matches_glob(pattern, &rel) {
                    results.push(path.to_string_lossy().to_string());
                }
            }
        }
    }
}

/// Glob 匹配：`*`/`?` 在路径段内生效且锚定首尾，`**` 段匹配任意层级目录；
/// 不含 `/` 的模式按文件名（路径最后一段）匹配
fn matches_glob(pattern: &str, rel_path: &str) -> bool {
    let pattern = pattern.replace('\\', "/");
    if pattern == "*" || pattern == "**" || pattern == "**/*" {
        return true;
    }
    if !pattern.contains('/') {
        let name = rel_path.rsplit('/').next().unwrap_or(rel_path);
        return match_glob_segment(&pattern, name);
    }
    let pat_segs: Vec<&str> = pattern.split('/').collect();
    let path_segs: Vec<&str> = rel_path.split('/').collect();
    match_glob_segments(&pat_segs, &path_segs)
}

fn match_glob_segments(pat: &[&str], path: &[&str]) -> bool {
    if pat.is_empty() {
        return path.is_empty();
    }
    if pat[0] == "**" {
        for skip in 0..=path.len() {
            if match_glob_segments(&pat[1..], &path[skip..]) {
                return true;
            }
        }
        return false;
    }
    if path.is_empty() {
        return false;
    }
    match_glob_segment(pat[0], path[0]) && match_glob_segments(&pat[1..], &path[1..])
}

/// 单个路径段内的通配匹配：`*` 匹配任意字符序列，`?` 匹配单个字符，整体锚定
fn match_glob_segment(pat: &str, name: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    let n: Vec<char> = name.chars().collect();
    let (mut i, mut j) = (0usize, 0usize);
    let (mut star, mut mark) = (usize::MAX, 0usize);
    while j < n.len() {
        if i < p.len() && (p[i] == '?' || p[i] == n[j]) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = i;
            mark = j;
            i += 1;
        } else if star != usize::MAX {
            i = star + 1;
            mark += 1;
            j = mark;
        } else {
            return false;
        }
    }
    while i < p.len() && p[i] == '*' {
        i += 1;
    }
    i == p.len()
}

fn search_code_recursive(dir: &std::path::Path, query: &str, results: &mut Vec<CodeSearchResult>) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    if name.starts_with('.') || name == "node_modules" || name == "target" {
                        continue;
                    }
                }
                search_code_recursive(&path, query, results);
            } else if path.is_file() {
                if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                    if !["rs", "java", "py", "js", "ts", "go", "c", "cpp", "h", "vue", "jsx", "tsx"].contains(&ext) {
                        continue;
                    }
                    if let Ok(content) = std::fs::read_to_string(&path) {
                        let lines: Vec<&str> = content.lines().collect();
                        for (i, line) in lines.iter().enumerate() {
                            if line.to_lowercase().contains(&query.to_lowercase()) {
                                let start = i.saturating_sub(2);
                                let end = (i + 3).min(lines.len());
                                results.push(CodeSearchResult {
                                    file_path: path.to_string_lossy().to_string(),
                                    line_start: start + 1,
                                    line_end: end,
                                    score: 1.0,
                                    snippet: lines[start..end].join("\n"),
                                });
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
}

fn build_directory_tree(path: &std::path::Path, current_depth: usize, max_depth: usize) -> String {
    if current_depth >= max_depth {
        return String::new();
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or(".");
    let mut result = format!("{}{}/\n", "  ".repeat(current_depth), name);
    if let Ok(entries) = std::fs::read_dir(path) {
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let entry_path = entry.path();
            if entry_path.is_dir() {
                if let Some(dir_name) = entry_path.file_name().and_then(|n| n.to_str()) {
                    if dir_name.starts_with('.') || dir_name == "node_modules" || dir_name == "target" {
                        continue;
                    }
                }
                result.push_str(&build_directory_tree(&entry_path, current_depth + 1, max_depth));
            } else {
                let file_name = entry_path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                result.push_str(&format!("{}{}\n", "  ".repeat(current_depth + 1), file_name));
            }
        }
    }
    result
}

fn build_content_tree(path: &std::path::Path, current_depth: usize, max_depth: usize) -> String {
    if current_depth >= max_depth {
        return String::new();
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or(".");
    let mut result = format!("{}{}/\n", "  ".repeat(current_depth), name);
    if let Ok(entries) = std::fs::read_dir(path) {
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let entry_path = entry.path();
            if entry_path.is_dir() {
                if let Some(dir_name) = entry_path.file_name().and_then(|n| n.to_str()) {
                    if dir_name.starts_with('.') || dir_name == "node_modules" || dir_name == "target" {
                        continue;
                    }
                }
                result.push_str(&build_content_tree(&entry_path, current_depth + 1, max_depth));
            } else {
                let file_name = entry_path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                result.push_str(&format!("{}{}\n", "  ".repeat(current_depth + 1), file_name));
                if let Ok(content) = std::fs::read_to_string(&entry_path) {
                    for line in content.lines().take(20) {
                        result.push_str(&format!("{}  {}\n", "  ".repeat(current_depth + 1), line));
                    }
                }
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_workspace(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("person-ai-{}-{}", tag, uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn slice_lines_is_1_based_inclusive() {
        let content = "a\nb\nc\nd";
        assert_eq!(slice_lines(content, 1, 1), "1 | a");
        assert_eq!(slice_lines(content, 1, 2), "1 | a\n2 | b");
        assert_eq!(slice_lines(content, 2, 3), "2 | b\n3 | c");
        assert_eq!(slice_lines(content, 4, 4), "4 | d");
    }

    #[test]
    fn slice_lines_out_of_range_does_not_panic() {
        let content = "a\nb";
        assert_eq!(slice_lines(content, 1, 99), "1 | a\n2 | b");
        assert_eq!(slice_lines(content, 100, 200), "");
        assert_eq!(slice_lines(content, 100, 10), "");
        assert_eq!(slice_lines(content, 2, 1), "");
    }

    #[test]
    fn glob_name_pattern_anchored() {
        assert!(matches_glob("*.rs", "main.rs"));
        assert!(matches_glob("*.rs", "src/main.rs"));
        assert!(!matches_glob("*.rs", "foo.rs.bak"));
        assert!(!matches_glob("*.rs", "main.py"));
        assert!(matches_glob("mod?.rs", "mod1.rs"));
        assert!(!matches_glob("mod?.rs", "mod12.rs"));
    }

    #[test]
    fn glob_path_pattern() {
        assert!(matches_glob("src/*.rs", "src/main.rs"));
        assert!(!matches_glob("src/*.rs", "src/sub/main.rs"));
        assert!(!matches_glob("src/*.rs", "other/main.rs"));
    }

    #[test]
    fn glob_double_star() {
        assert!(matches_glob("**/*.rs", "main.rs"));
        assert!(matches_glob("**/*.rs", "src/a/b/main.rs"));
        assert!(!matches_glob("**/*.rs", "src/a/b/main.py"));
        assert!(matches_glob("src/**/*.rs", "src/main.rs"));
        assert!(matches_glob("src/**/*.rs", "src/a/b.rs"));
        assert!(!matches_glob("src/**/*.rs", "other/b.rs"));
        assert!(matches_glob("**", "any/path.rs"));
        assert!(matches_glob("**/*", "any/path.rs"));
    }

    #[test]
    fn glob_recursive_matches_relative_paths() {
        let root = temp_workspace("glob");
        std::fs::create_dir_all(root.join("src/sub")).unwrap();
        std::fs::write(root.join("src/main.rs"), "").unwrap();
        std::fs::write(root.join("src/sub/lib.rs"), "").unwrap();
        std::fs::write(root.join("src/sub/lib.rs.bak"), "").unwrap();

        let mut results = Vec::new();
        glob_recursive(&root, &root, "**/*.rs", &mut results, 0);
        assert_eq!(results.len(), 2);

        let mut results = Vec::new();
        glob_recursive(&root, &root, "src/*.rs", &mut results, 0);
        assert_eq!(results.len(), 1);

        let mut results = Vec::new();
        glob_recursive(&root, &root, "*.rs", &mut results, 0);
        assert_eq!(results.len(), 2);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn grep_supports_regex_and_include_filter() {
        let root = temp_workspace("grep");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/main.rs"), "fn main() {}\nlet value = 1;\n").unwrap();
        std::fs::write(root.join("src/readme.md"), "fn main() {}\n").unwrap();

        let options = GrepOptions {
            file_pattern: Some("*.rs".to_string()),
            ..Default::default()
        };
        let matcher = GrepMatcher::new(r"fn\s+main", &options);
        let mut results = Vec::new();
        grep_recursive(&root, &matcher, options.file_pattern.as_deref(), &mut results);
        assert_eq!(results.len(), 1);
        assert!(results[0].file_path.ends_with("main.rs"));
        assert_eq!(results[0].line_number, 1);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn grep_invalid_regex_falls_back_to_substring() {
        let root = temp_workspace("grep-fallback");
        std::fs::write(root.join("a.txt"), "a (b\n").unwrap();

        let matcher = GrepMatcher::new("a (b", &GrepOptions::default());
        let mut results = Vec::new();
        grep_recursive(&root, &matcher, None, &mut results);
        assert_eq!(results.len(), 1);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn grep_case_insensitive_option() {
        let root = temp_workspace("grep-ci");
        std::fs::write(root.join("a.txt"), "Hello World\n").unwrap();

        let options = GrepOptions {
            case_insensitive: true,
            ..Default::default()
        };
        let matcher = GrepMatcher::new("hello", &options);
        let mut results = Vec::new();
        grep_recursive(&root, &matcher, None, &mut results);
        assert_eq!(results.len(), 1);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn collect_files_skips_ignored_dirs() {
        let root = temp_workspace("collect");
        std::fs::create_dir_all(root.join("node_modules/dep")).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("node_modules/dep/a.js"), "").unwrap();
        std::fs::write(root.join(".git/HEAD"), "").unwrap();
        std::fs::write(root.join("src/main.rs"), "").unwrap();

        let mut files = Vec::new();
        collect_files(&root, &mut files);
        assert_eq!(files.len(), 1);
        assert!(files[0].ends_with("main.rs"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn stream_decoder_handles_split_multibyte_utf8() {
        let mut d = StreamDecoder::new();
        let bytes = "你好 world".as_bytes();
        // "你" 的 3 个字节拆到两个块
        assert_eq!(d.push(&bytes[..1]), "");
        assert_eq!(d.push(&bytes[1..3]), "你");
        assert_eq!(d.push(&bytes[3..]), "好 world");
        assert_eq!(d.finish(), "");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn stream_decoder_falls_back_to_gbk() {
        let (gbk_bytes, _, _) = encoding_rs::GBK.encode("中文输出");
        let mut d = StreamDecoder::new();
        assert_eq!(d.push(&gbk_bytes), "中文输出");
        assert_eq!(d.finish(), "");
    }

    #[test]
    fn spawn_output_reader_reports_chunks_and_fills_sink() {
        let chunks: Arc<std::sync::Mutex<Vec<(String, String)>>> = Arc::new(std::sync::Mutex::new(Vec::new()));
        let chunks_clone = chunks.clone();
        let cb: crab_chatmodel::ToolOutputEmitter = Arc::new(move |delta, stream_type| {
            chunks_clone
                .lock()
                .unwrap()
                .push((delta.to_string(), stream_type.to_string()));
        });

        let sink = Arc::new(std::sync::Mutex::new(String::new()));
        let data = "line1\nline2\n".as_bytes();
        let handle = spawn_output_reader(data, "stdout", sink.clone(), Some(cb));
        handle.join().unwrap();

        let full = sink.lock().unwrap().clone();
        assert_eq!(full, "line1\nline2\n");
        let chunks = chunks.lock().unwrap();
        assert!(!chunks.is_empty());
        assert!(chunks.iter().all(|(_, st)| st == "stdout"));
        assert_eq!(
            chunks.iter().map(|(d, _)| d.as_str()).collect::<String>(),
            full
        );
    }

    // ─── 命令后台执行 ─────────────────────────────────────────

    struct NoopSecretKeyMapper;

    #[async_trait::async_trait]
    impl SecretKeyMapper for NoopSecretKeyMapper {
        async fn get_content_by_name(&self, _agent_id: &str, _name: &str) -> Result<Option<String>> {
            Ok(None)
        }
        async fn get_content_by_id(&self, _id: &str) -> Result<Option<String>> {
            Ok(None)
        }
        async fn list(&self, _agent_id: &str, _limit: i64) -> Result<Vec<SecretKeyPo>> {
            Ok(vec![])
        }
        async fn insert(&self, _po: &SecretKeyPo) -> Result<()> {
            Ok(())
        }
        async fn update(&self, _po: &SecretKeyPo) -> Result<()> {
            Ok(())
        }
        async fn delete(&self, _id: &str) -> Result<()> {
            Ok(())
        }
        async fn delete_by_name(&self, _agent_id: &str, _name: &str) -> Result<()> {
            Ok(())
        }
    }

    fn test_handler(workspace: &std::path::Path, foreground_timeout: std::time::Duration) -> TauriToolLocalExecHandler {
        TauriToolLocalExecHandler {
            agent_id: "test-agent".to_string(),
            workspace: workspace.to_string_lossy().to_string(),
            backup_manager: None,
            secret_key_mapper: Arc::new(NoopSecretKeyMapper),
            shell_session_pool: Arc::new(ShellSessionPool::new()),
            executions: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            foreground_timeout,
        }
    }

    /// 长时间运行的命令：Windows 用 ping 约 30 秒，其他平台用 sleep
    #[cfg(target_os = "windows")]
    const LONG_RUNNING_CMD: &str = "ping -n 30 127.0.0.1 >nul";
    #[cfg(not(target_os = "windows"))]
    const LONG_RUNNING_CMD: &str = "sleep 30";

    #[test]
    fn run_command_quick_finish_returns_output_and_not_registered() {
        let root = temp_workspace("cmd-quick");
        let handler = test_handler(&root, std::time::Duration::from_secs(30));

        let out = handler.run_command_streaming("echo hello", Some(root.to_str().unwrap()), None);
        assert!(out.contains("hello"), "unexpected output: {}", out);
        assert!(handler.executions.lock().unwrap().is_empty());
        assert!(handler
            .get_current_console_output("nonexistent")
            .contains("没有任何命令执行记录"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn run_command_long_running_goes_background_then_query_and_stop() {
        let root = temp_workspace("cmd-bg");
        let handler = test_handler(&root, std::time::Duration::from_secs(1));

        let out = handler.run_command_streaming(LONG_RUNNING_CMD, Some(root.to_str().unwrap()), None);
        assert!(out.contains("已转入后台继续执行"), "unexpected output: {}", out);
        let execution_id = out
            .lines()
            .find_map(|l| l.strip_prefix("执行ID: "))
            .expect("应返回执行ID")
            .trim()
            .to_string();

        let console = handler.get_current_console_output(&execution_id);
        assert!(console.contains("[执行中]"), "unexpected console: {}", console);

        assert!(handler.stop_current_command(&execution_id));
        // 重复停止应失败（已不在运行状态）
        assert!(!handler.stop_current_command(&execution_id));

        let console = handler.get_current_console_output(&execution_id);
        assert!(console.contains("[已停止]"), "unexpected console: {}", console);

        let missing = handler.get_current_console_output("nonexistent");
        assert!(missing.contains("未找到执行ID"), "unexpected: {}", missing);

        let _ = std::fs::remove_dir_all(&root);
    }
}
