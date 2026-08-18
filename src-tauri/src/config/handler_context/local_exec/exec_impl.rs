use std::sync::Arc;

use crab_chatagent::handler::*;
use crab_storage::*;

use crate::config::file_backup::{self, FileBackupManager};
use crate::config::shell_session_pool::ShellSessionPool;

use super::super::block_on_async;
use super::super::ops_handlers::{
    confirmed_local_mutation, truncate_chars, LOCAL_SERVER_ID, OpsRiskVerdict, OpsSharedDeps,
};
use super::command_types::{tail_capped, CommandExecution, CommandStatus};
use super::console_utils::{new_shell_command, spawn_output_reader};
use super::file_ops::{collect_files, resolve_path, slice_lines};
use super::search_ops::{glob_recursive, grep_recursive, search_code_recursive, GrepMatcher};
use super::tree_ops::{build_content_tree, build_directory_tree};

// ==================== TauriToolLocalExecHandler ====================

pub(crate) struct TauriToolLocalExecHandler {
    pub(crate) quest_id: String,
    pub(crate) workspace: String,
    pub(crate) backup_manager: Option<Arc<FileBackupManager>>,
    pub(crate) secret_key_mapper: Arc<dyn SecretKeyMapper>,
    pub(crate) script_exec_record_mapper: Arc<dyn ScriptExecRecordMapper>,
    pub(crate) shell_session_pool: Arc<ShellSessionPool>,
    pub(crate) executions: Arc<std::sync::Mutex<std::collections::HashMap<String, Arc<CommandExecution>>>>,
    pub(crate) foreground_timeout: std::time::Duration,
    pub(crate) resource_dir: Option<std::path::PathBuf>,
    /// 运维确认流共享依赖（五级风险判定 + 人工确认 + 审计）；
    /// None 时（测试 / 无 ops 场景）本地工具维持无确认的旧行为
    pub(crate) ops_deps: Option<Arc<OpsSharedDeps>>,
}

/// 将运行时目录注入到 PATH 环境变量中
fn inject_runtime_path(resource_dir: Option<&std::path::Path>, process: &mut std::process::Command) {
    let Some(resource_dir) = resource_dir else { return };
    let node_dir = resource_dir.join("runtime").join("node");
    let python_dir = resource_dir.join("runtime").join("python");
    let uv_dir = resource_dir.join("runtime").join("uv");
    let mut runtime_dirs = Vec::new();
    if node_dir.exists() {
        runtime_dirs.push(node_dir.to_string_lossy().to_string());
    }
    if python_dir.exists() {
        runtime_dirs.push(python_dir.to_string_lossy().to_string());
    }
    if uv_dir.exists() {
        runtime_dirs.push(uv_dir.to_string_lossy().to_string());
    }
    if runtime_dirs.is_empty() {
        return;
    }
    let original_path = std::env::var("PATH").unwrap_or_default();
    let mut new_path = runtime_dirs.join(";");
    new_path.push_str(&original_path);
    process.env("PATH", new_path);
}

impl TauriToolLocalExecHandler {
    /// 本地变更确认门：注入 ops_deps 时走五级风险判定 + 人工确认 + 审计；
    /// 未注入时直接执行（旧行为）。确认在闭包执行前完成，取消时闭包不会运行，
    /// 因此不会产生任何变更与备份。
    ///
    /// `tool_name` 用于把用户对工具配置的「每次询问」以「或」关系并入确认判定
    /// （引擎层已对该类工具强制 Run，见 stream_chat::read_tool_permissions）。
    fn confirm_gate<T, F>(
        &self,
        tool_name: &str,
        tool_command: &str,
        intent: &str,
        execute: F,
    ) -> std::result::Result<T, String>
    where
        F: FnOnce() -> std::result::Result<T, String>,
    {
        let Some(deps) = &self.ops_deps else {
            return execute();
        };
        // 本地操作审计均以虚拟服务器 "local" 落库，按该 ID 查询历史命令上下文供风险判定
        let judged = deps.judge_risk(&[LOCAL_SERVER_ID.to_string()], tool_command, intent);
        let verdict = OpsRiskVerdict {
            level: judged.level.clone(),
            explanation: if intent.is_empty() {
                judged.explanation.clone()
            } else {
                intent.to_string()
            },
            impact: judged.impact.clone(),
        };
        confirmed_local_mutation(deps, tool_command, intent, &verdict, execute, tool_name)
    }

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
        if map.len() >= super::command_types::MAX_EXECUTION_RECORDS {
            map.retain(|_, e| e.is_running());
        }
        while map.len() >= super::command_types::MAX_EXECUTION_RECORDS {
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

    /// 命令转入后台时同步注册到共享 shell_session_pool（与 AppState 同一实例），
    /// 使前端经 get_console_output / stop_command 命令可按执行 ID 轮询输出与停止；
    /// 无 Tokio 运行时上下文时跳过（仅影响前端轮询，不影响工具内查询/停止）
    fn register_pool_session(&self, execution_id: &str, execution: &Arc<CommandExecution>) {
        use crate::config::shell_session_pool::ExternalSession;
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let output_exec = execution.clone();
        let status_exec = execution.clone();
        let stop_exec = execution.clone();
        let session = ExternalSession {
            output: Arc::new(move || output_exec.raw_output()),
            status: Arc::new(move || status_exec.pool_status()),
            stop: Arc::new(move || stop_exec.stop()),
        };
        let pool = self.shell_session_pool.clone();
        let id = execution_id.to_string();
        tokio::task::block_in_place(|| handle.block_on(pool.register_external(id, session)));
    }

    /// 落一条 running 状态的脚本执行记录；无 Tokio 运行时上下文时跳过（仅影响记录展示）
    fn insert_script_record(&self, execution_id: &str, record: &ScriptExecRecordMeta) {
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let po = ScriptExecRecordPo {
            id: execution_id.to_string(),
            quest_id: self.quest_id.clone(),
            script_content: record.script_content.clone(),
            script_desc: record.script_desc.clone(),
            risk_level: record.risk_level.clone(),
            exec_status: "running".to_string(),
            exec_permission: record.exec_permission.clone(),
            error_content: String::new(),
            cancel_reason: String::new(),
            create_time: None,
        };
        let mapper = self.script_exec_record_mapper.clone();
        if let Err(e) = tokio::task::block_in_place(|| handle.block_on(mapper.insert(&po))) {
            tracing::warn!("[local-tool] 脚本执行记录写入失败 {}: {}", execution_id, e);
        }
    }

    /// 回写脚本执行记录终态；无运行时句柄（记录缺失）时跳过。
    /// 看护线程等运行时外线程用捕获的句柄直接 block_on，运行时线程内用 block_in_place 包裹
    fn finalize_script_record(
        runtime: Option<tokio::runtime::Handle>,
        mapper: Arc<dyn ScriptExecRecordMapper>,
        record_id: String,
        exec_status: &str,
        error_content: String,
    ) {
        let Some(handle) = runtime else { return };
        let fut = mapper.update_terminal(&record_id, exec_status, &error_content, "");
        let result = if tokio::runtime::Handle::try_current().is_ok() {
            tokio::task::block_in_place(|| handle.block_on(fut))
        } else {
            handle.block_on(fut)
        };
        if let Err(e) = result {
            tracing::warn!("[local-tool] 脚本执行记录终态回写失败 {}: {}", record_id, e);
        }
    }

    /// 启动后台看护线程：等待进程退出、收拢输出读取线程，并按需回写脚本执行记录终态
    fn spawn_exec_watcher(
        &self,
        execution_id: &str,
        execution: &Arc<CommandExecution>,
        has_record: bool,
        stdout_reader: Option<std::thread::JoinHandle<()>>,
        stderr_reader: Option<std::thread::JoinHandle<()>>,
    ) {
        let exec = execution.clone();
        let runtime = tokio::runtime::Handle::try_current().ok();
        let mapper = self.script_exec_record_mapper.clone();
        let record_id = has_record.then(|| execution_id.to_string());
        std::thread::spawn(move || {
            exec.wait_for_exit();
            if let Some(h) = stdout_reader {
                let _ = h.join();
            }
            if let Some(h) = stderr_reader {
                let _ = h.join();
            }
            if let Some(id) = record_id {
                let (status, error) = match *exec.status.lock().unwrap() {
                    CommandStatus::Exited(0) => ("success", String::new()),
                    CommandStatus::Stopped => ("cancelled", String::new()),
                    _ => ("failed", tail_capped(&exec.stderr.lock().unwrap(), 2000)),
                };
                Self::finalize_script_record(runtime, mapper, id, status, error);
            }
        });
    }

    /// run_command_streaming 的执行体（确认门通过后才调用）；
    /// 退出码非 0 / 进程启动失败返回 Err，由确认门记 failed 审计，
    /// 外层 trait 方法把 Err 文本原样作为工具结果返回给智能体
    fn run_command_streaming_exec(
        &self,
        command: &str,
        working_dir: Option<&str>,
        on_output: Option<crab_chatmodel::ToolOutputEmitter>,
        background: bool,
        record: Option<ScriptExecRecordMeta>,
    ) -> std::result::Result<String, String> {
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

        // 注入当前智能体的密钥为环境变量（变量名=密钥名称），供脚本按名引用；
        // 密钥值仅存在于子进程环境中，不写入日志与输出；无 Tokio 运行时上下文时跳过注入
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            if let Ok(keys) = tokio::task::block_in_place(|| {
                handle.block_on(self.secret_key_mapper.list(100))
            }) {
                for key in keys {
                    process.env(key.name, key.content);
                }
            }
        }

        // 注入 bundled 运行时（node/python）到 PATH，使脚本可直接使用 node/python 命令
        inject_runtime_path(self.resource_dir.as_deref(), &mut process);
        for (k, v) in crab_mcp::MIRROR_ENVS {
            if std::env::var_os(k).is_none() {
                process.env(k, v);
            }
        }

        let child = match process.spawn() {
            Ok(c) => c,
            Err(e) => return Err(format!("命令执行失败: {}", e)),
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
        if let Some(record) = &record {
            self.insert_script_record(&execution_id, record);
        }
        let has_record = record.is_some();

        // 调用方明确要求异步执行：不做前台等待，立即转入后台，
        // 由看护线程等待退出，直接返回执行 ID 供查询/停止
        if background {
            self.register_pool_session(&execution_id, &execution);
            self.spawn_exec_watcher(&execution_id, &execution, has_record, stdout_reader, stderr_reader);
            return Ok(format!(
                "命令已转入后台异步执行。\n执行ID: {}\n可通过 waitCurrentCommand(executorId=\"{}\") 阻塞等待命令执行完成（等待后台命令结束时必须用它，不要反复调用 getCurrentConsoleOutput 轮询），getCurrentConsoleOutput(executorId=\"{}\") 仅用于查看一次当前输出快照，stopCurrentCommand(executorId=\"{}\") 停止执行。",
                execution_id, execution_id, execution_id, execution_id
            ));
        }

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
                if has_record {
                    let (status, error) = if code == 0 {
                        ("success", String::new())
                    } else {
                        ("failed", tail_capped(&stderr, 2000))
                    };
                    Self::finalize_script_record(
                        tokio::runtime::Handle::try_current().ok(),
                        self.script_exec_record_mapper.clone(),
                        execution_id.clone(),
                        status,
                        error,
                    );
                }
                return if code == 0 {
                    Ok(if stdout.is_empty() { "(无输出)".to_string() } else { stdout })
                } else {
                    Err(format!("退出码: {}\nstdout: {}\nstderr: {}", code, stdout, stderr))
                };
            }
            if std::time::Instant::now() >= deadline {
                self.register_pool_session(&execution_id, &execution);
                let tail = tail_capped(&execution.stdout.lock().unwrap(), 2000);
                self.spawn_exec_watcher(&execution_id, &execution, has_record, stdout_reader, stderr_reader);
                return Ok(format!(
                    "命令执行超过前台等待上限（约10分钟），已转入后台继续执行。\n执行ID: {}\n可通过 waitCurrentCommand(executorId=\"{}\") 阻塞等待命令执行完成（等待后台命令结束时必须用它，不要反复调用 getCurrentConsoleOutput 轮询），getCurrentConsoleOutput(executorId=\"{}\") 仅用于查看一次当前输出快照，stopCurrentCommand(executorId=\"{}\") 停止执行。\n--- 目前已产生的输出(尾部) ---\n{}",
                    execution_id, execution_id, execution_id, execution_id, tail
                ));
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }
}

// ==================== ToolLocalExecHandler trait ====================

impl ToolLocalExecHandler for TauriToolLocalExecHandler {
    fn run_command(&self, command: &str, working_dir: Option<&str>) -> String {
        self.run_command_streaming(command, working_dir, None, false, None)
    }

    fn run_command_streaming(
        &self,
        command: &str,
        working_dir: Option<&str>,
        on_output: Option<crab_chatmodel::ToolOutputEmitter>,
        background: bool,
        record: Option<ScriptExecRecordMeta>,
    ) -> String {
        // 风险判定 + 人工确认门：取消/失败详情同样作为工具结果文本返回给智能体
        let intent = record
            .as_ref()
            .map(|r| r.script_desc.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "执行本地命令".to_string());
        let tool_command = format!("runCommand {}", truncate_chars(command, 500));
        match self.confirm_gate("runCommand", &tool_command, &intent, || {
            self.run_command_streaming_exec(command, working_dir, on_output, background, record)
        }) {
            Ok(s) => s,
            Err(e) => e,
        }
    }

    fn stop_current_command(&self, execution_id: &str) -> bool {
        let execution = {
            let map = self.executions.lock().unwrap();
            map.get(execution_id).cloned()
        };
        match execution {
            Some(exec) => {
                let stopped = exec.stop();
                if stopped {
                    Self::finalize_script_record(
                        tokio::runtime::Handle::try_current().ok(),
                        self.script_exec_record_mapper.clone(),
                        execution_id.to_string(),
                        "cancelled",
                        String::new(),
                    );
                }
                stopped
            }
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

    fn wait_current_command(&self, execution_id: &str, timeout_secs: u64) -> String {
        let execution = {
            let map = self.executions.lock().unwrap();
            map.get(execution_id).cloned()
        };
        let exec = match execution {
            Some(e) => e,
            None => return self.get_current_console_output(execution_id),
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(timeout_secs);
        // 只查 status，不调 poll_exit：转入后台的执行都有看护线程在
        // wait_for_exit 中阻塞持有 child 锁并负责更新退出状态，
        // 此处轮询 try_wait 会被该锁堵住直到进程自然结束
        loop {
            if !exec.is_running() {
                return exec.snapshot();
            }
            if std::time::Instant::now() >= deadline {
                return format!(
                    "等待超时（{} 秒），命令仍在执行中，可再次调用 waitCurrentCommand 继续等待。\n{}",
                    timeout_secs,
                    exec.snapshot()
                );
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }

    fn read_file_range(&self, path: &str, start: usize, end: usize) -> String {
        let full_path = resolve_path(&self.workspace, path);
        match std::fs::read_to_string(&full_path) {
            Ok(content) => {
                let total = content.lines().count();
                if total == 0 {
                    return "（文件为空，共 0 行）".to_string();
                }
                if start > total {
                    return format!(
                        "起始行 {} 超出文件范围，文件共 {} 行；请调整行号后重试",
                        start, total
                    );
                }
                slice_lines(&content, start, end)
            }
            Err(e) => format!("读取文件失败: {}", e),
        }
    }

    fn read_picture(&self, path: &str) -> std::result::Result<String, String> {
        let full_path = resolve_path(&self.workspace, path);
        crab_chatagent::handler::read_picture_as_data_url(&full_path)
    }

    fn set_file_content(&self, path: &str, content: &str) -> std::result::Result<(), String> {
        let full_path = resolve_path(&self.workspace, path);
        if let Err(e) = self.ensure_write_in_workspace(&full_path) {
            tracing::warn!("[local-tool] {}", e);
            return Err(e);
        }
        let intent = format!("write file {}", full_path.display());
        let tool_command = format!("setFileContent {}", full_path.display());
        self.confirm_gate("setFileContent", &tool_command, &intent, || {
            let old = std::fs::read(&full_path).ok();
            if let Some(parent) = full_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Err(e) = std::fs::write(&full_path, content) {
                return Err(format!("写入文件失败: {} ({})", full_path.display(), e));
            }
            let change_type = if old.is_some() {
                file_backup::CHANGE_MODIFIED
            } else {
                file_backup::CHANGE_ADDED
            };
            self.backup(&full_path, old.as_deref(), Some(content.as_bytes()), change_type);
            Ok(())
        })
    }

    fn replace_file_content(&self, path: &str, old_text: &str, new_text: &str) -> bool {
        let full_path = resolve_path(&self.workspace, path);
        if let Err(e) = self.ensure_write_in_workspace(&full_path) {
            tracing::warn!("[local-tool] {}", e);
            return false;
        }
        let intent = format!("edit file {}", full_path.display());
        let tool_command = format!("replaceFileContent {}", full_path.display());
        let gated = self.confirm_gate("replaceFileContent", &tool_command, &intent, || {
            Ok(match std::fs::read_to_string(&full_path) {
                Ok(content) => {
                    if !content.contains(old_text) {
                        false
                    } else {
                        let new_content = content.replacen(old_text, new_text, 1);
                        if std::fs::write(&full_path, &new_content).is_err() {
                            false
                        } else {
                            self.backup(
                                &full_path,
                                Some(content.as_bytes()),
                                Some(new_content.as_bytes()),
                                file_backup::CHANGE_MODIFIED,
                            );
                            true
                        }
                    }
                }
                Err(_) => false,
            })
        });
        match gated {
            Ok(b) => b,
            Err(e) => {
                tracing::warn!("[local-tool] replaceFileContent 未执行: {}", e);
                false
            }
        }
    }

    fn regex_replace_in_path(
        &self,
        path: &str,
        pattern: &str,
        replacement: &str,
    ) -> Vec<RegexReplaceResult> {
        let re = match regex::Regex::new(pattern) {
            Ok(re) => re,
            Err(e) => {
                return vec![RegexReplaceResult {
                    file_path: path.to_string(),
                    replace_count: 0,
                    success: false,
                    error: Some(format!("正则表达式编译失败: {}", e)),
                }];
            }
        };

        let full_path = resolve_path(&self.workspace, path);
        if !full_path.exists() {
            return vec![RegexReplaceResult {
                file_path: full_path.to_string_lossy().to_string(),
                replace_count: 0,
                success: false,
                error: Some(format!("路径不存在: {}", full_path.display())),
            }];
        }

        let intent = format!("regex replace in {}", full_path.display());
        let tool_command = format!("regexReplaceInPath {}", full_path.display());

        let mut files = Vec::new();
        if full_path.is_file() {
            files.push(full_path);
        } else {
            collect_files(&full_path, &mut files);
        }

        const MAX_FILES: usize = 200;
        if files.len() > MAX_FILES {
            return vec![RegexReplaceResult {
                file_path: path.to_string(),
                replace_count: 0,
                success: false,
                error: Some(format!(
                    "包含 {} 个文件，超过单次替换上限 {}，请缩小范围或拆分处理",
                    files.len(),
                    MAX_FILES
                )),
            }];
        }

        let gated = self.confirm_gate("regexReplace", &tool_command, &intent, || {
            let mut results = Vec::new();
            for file in files {
                if let Err(e) = self.ensure_write_in_workspace(&file) {
                    results.push(RegexReplaceResult {
                        file_path: file.to_string_lossy().to_string(),
                        replace_count: 0,
                        success: false,
                        error: Some(e),
                    });
                    continue;
                }
                let content = match std::fs::read_to_string(&file) {
                    Ok(c) => c,
                    Err(e) => {
                        results.push(RegexReplaceResult {
                            file_path: file.to_string_lossy().to_string(),
                            replace_count: 0,
                            success: false,
                            error: Some(format!("读取文件失败: {}", e)),
                        });
                        continue;
                    }
                };
                let count = re.find_iter(&content).count();
                if count == 0 {
                    results.push(RegexReplaceResult {
                        file_path: file.to_string_lossy().to_string(),
                        replace_count: 0,
                        success: true,
                        error: None,
                    });
                    continue;
                }
                let new_content = re.replace_all(&content, replacement);
                if std::fs::write(&file, new_content.as_bytes()).is_err() {
                    results.push(RegexReplaceResult {
                        file_path: file.to_string_lossy().to_string(),
                        replace_count: 0,
                        success: false,
                        error: Some("写入文件失败".to_string()),
                    });
                    continue;
                }
                self.backup(
                    &file,
                    Some(content.as_bytes()),
                    Some(new_content.as_bytes()),
                    file_backup::CHANGE_MODIFIED,
                );
                results.push(RegexReplaceResult {
                    file_path: file.to_string_lossy().to_string(),
                    replace_count: count,
                    success: true,
                    error: None,
                });
            }
            Ok(results)
        });
        match gated {
            Ok(results) => results,
            Err(e) => vec![RegexReplaceResult {
                file_path: path.to_string(),
                replace_count: 0,
                success: false,
                error: Some(e),
            }],
        }
    }

    fn write_file_range(&self, path: &str, start_line: usize, end_line: usize, content: &str) -> std::result::Result<(), String> {
        let full_path = resolve_path(&self.workspace, path);
        if let Err(e) = self.ensure_write_in_workspace(&full_path) {
            tracing::warn!("[local-tool] {}", e);
            return Err(e);
        }
        let intent = format!("write file {} lines {}-{}", full_path.display(), start_line, end_line);
        let tool_command = format!("writeFileRange {}", full_path.display());
        self.confirm_gate("setFileContent", &tool_command, &intent, || {
            let old_bytes = std::fs::read(&full_path).ok();
            let old_content = match old_bytes.as_deref() {
                Some(bytes) => match std::str::from_utf8(bytes) {
                    Ok(s) => s.to_string(),
                    Err(_) => return Err(format!("文件不是有效的 UTF-8 文本，无法按行写入: {}", full_path.display())),
                },
                None => {
                    if let Some(parent) = full_path.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    if let Err(e) = std::fs::write(&full_path, content) {
                        return Err(format!("写入文件失败: {}: {}", full_path.display(), e));
                    }
                    self.backup(&full_path, None, Some(content.as_bytes()), file_backup::CHANGE_ADDED);
                    return Ok(());
                }
            };
            let lines: Vec<&str> = old_content.lines().collect();
            let total = lines.len();
            // 允许 start_line == total + 1（等价于文件末尾追加），超出则报错，避免静默写到错误位置
            if start_line > total + 1 {
                return Err(format!(
                    "起始行 {} 超出文件范围（共 {} 行），未执行写入；追加到文件末尾请使用 startLine={}",
                    start_line,
                    total,
                    total + 1
                ));
            }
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
            if let Err(e) = std::fs::write(&full_path, &result) {
                return Err(format!("写入文件失败: {}: {}", full_path.display(), e));
            }
            self.backup(
                &full_path,
                Some(old_content.as_bytes()),
                Some(result.as_bytes()),
                file_backup::CHANGE_MODIFIED,
            );
            Ok(())
        })
    }

    fn delete_file(&self, path: &str) -> std::result::Result<(), String> {
        let full_path = resolve_path(&self.workspace, path);
        let target = self.ensure_in_workspace(&full_path)?;
        if target.is_dir() {
            return Err(format!("目标是目录，请使用 deleteDirectory: {}", target.display()));
        }
        let intent = format!("delete file {}", target.display());
        let tool_command = format!("deleteFile {}", target.display());
        self.confirm_gate("deleteFile", &tool_command, &intent, || {
            let old = std::fs::read(&target).map_err(|e| format!("读取文件失败: {}", e))?;
            std::fs::remove_file(&target).map_err(|e| format!("删除失败: {}", e))?;
            self.backup(&target, Some(&old), None, file_backup::CHANGE_DELETED);
            Ok(())
        })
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
        let intent = format!("delete directory {}", target.display());
        let tool_command = format!("deleteDirectory {}", target.display());
        self.confirm_gate("deleteDirectory", &tool_command, &intent, || {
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
        })
    }

    fn move_file(&self, source: &str, target: &str) -> std::result::Result<(), String> {
        let src = self.ensure_in_workspace(&resolve_path(&self.workspace, source))?;
        if src.is_dir() {
            return Err(format!("源路径是目录，moveFile 仅支持文件: {}", src.display()));
        }
        let dst = resolve_path(&self.workspace, target);
        self.ensure_write_in_workspace(&dst)?;
        if dst.exists() {
            return Err(format!("目标路径已存在，未执行移动: {}", dst.display()));
        }
        let intent = format!("move file {} to {}", src.display(), dst.display());
        let tool_command = format!("moveFile {} -> {}", src.display(), dst.display());
        self.confirm_gate("moveFile", &tool_command, &intent, || {
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent).map_err(|e| format!("创建目标目录失败: {}", e))?;
            }
            let content = std::fs::read(&src).map_err(|e| format!("读取源文件失败: {}", e))?;
            std::fs::rename(&src, &dst).map_err(|e| format!("移动文件失败: {}", e))?;
            self.backup(&src, Some(&content), None, file_backup::CHANGE_DELETED);
            self.backup(&dst, None, Some(&content), file_backup::CHANGE_ADDED);
            Ok(())
        })
    }

    fn copy_file(&self, source: &str, target: &str) -> std::result::Result<(), String> {
        let src = self.ensure_in_workspace(&resolve_path(&self.workspace, source))?;
        if src.is_dir() {
            return Err(format!("源路径是目录，copyFile 仅支持文件: {}", src.display()));
        }
        let dst = resolve_path(&self.workspace, target);
        self.ensure_write_in_workspace(&dst)?;
        if dst.exists() {
            return Err(format!("目标路径已存在，未执行复制: {}", dst.display()));
        }
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建目标目录失败: {}", e))?;
        }
        std::fs::copy(&src, &dst).map_err(|e| format!("复制文件失败: {}", e))?;
        let content = std::fs::read(&dst).ok();
        self.backup(&dst, None, content.as_deref(), file_backup::CHANGE_ADDED);
        Ok(())
    }

    fn get_file_stat(&self, path: &str) -> std::result::Result<FileStatInfo, String> {
        let full_path = resolve_path(&self.workspace, path);
        let meta = std::fs::metadata(&full_path)
            .map_err(|e| format!("获取文件信息失败: {}: {}", path, e))?;
        let line_count = if meta.is_file() {
            std::fs::read_to_string(&full_path)
                .ok()
                .map(|c| c.lines().count())
        } else {
            None
        };
        let modified = meta.modified().ok().map(|t| {
            chrono::DateTime::<chrono::Local>::from(t)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        });
        Ok(FileStatInfo {
            path: path.to_string(),
            is_dir: meta.is_dir(),
            size_bytes: meta.len(),
            line_count,
            modified,
        })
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
        let extractor = crab_chatagent::ContentTreeExtractor::new();
        if !full_path.exists() {
            return format!("路径不存在: {}", path);
        }
        if full_path.is_file() {
            return match std::fs::read_to_string(&full_path) {
                Ok(content) => {
                    let ext = full_path.extension().and_then(|e| e.to_str()).unwrap_or("");
                    let tree = extractor.extract_tree_and_render_by_extension(&content, ext);
                    if tree.is_empty() {
                        format!("无法从 {} 提取结构树（不支持的文件格式或文件中没有可识别的结构）", path)
                    } else {
                        tree
                    }
                }
                Err(e) => format!("读取文件失败: {}", e),
            };
        }
        build_content_tree(&full_path, &extractor, 0, 2)
    }

    fn secret_key_list(&self) -> Vec<SecretKeyInfo> {
        block_on_async(self.secret_key_mapper.list(100))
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