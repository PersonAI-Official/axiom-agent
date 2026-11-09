use std::sync::Arc;

use crab_chatagent::handler::*;
use crab_storage::*;

use crate::config::shell_session_pool::{runtime_prepended_path, ShellSessionPool};

use super::super::block_on_async;
use super::super::ops_handlers::{
    confirmed_local_mutation, truncate_chars, LOCAL_SERVER_ID, OpsRiskVerdict, OpsSharedDeps,
};
use super::command_types::{tail_capped, CommandExecution, CommandStatus, CONSOLE_OUTPUT_MAX_CHARS};
use super::console_utils::{new_shell_command, spawn_output_reader};
use super::file_ops::{collect_files, resolve_path, slice_lines};
use super::search_ops::{glob_recursive, grep_recursive, search_code_in_file, search_code_recursive, GrepMatcher};
use super::tree_ops::{build_content_tree, build_directory_tree};

/// localReadFileRange/localGetContentTree 文件内容返回给模型的最大字符数（保留头部）
const FILE_CONTENT_MAX_CHARS: usize = 30_000;

/// localGetDirectoryTree 目录树返回给模型的最大字符数（保留头部）
const DIRECTORY_TREE_MAX_CHARS: usize = 30_000;

/// 按字符数保留头部截断，返回截断结果与是否发生截断
fn head_capped(s: &str, max_chars: usize) -> (String, bool) {
    let total = s.chars().count();
    if total <= max_chars {
        return (s.to_string(), false);
    }
    (s.chars().take(max_chars).collect(), true)
}

// ==================== TauriToolLocalExecHandler ====================

pub(crate) struct TauriToolLocalExecHandler {
    pub(crate) quest_id: String,
    pub(crate) workspace: String,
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
    if let Some(new_path) = runtime_prepended_path(resource_dir) {
        process.env("PATH", new_path);
    }
}

impl TauriToolLocalExecHandler {
    /// 本地变更确认门：注入 ops_deps 时走五级风险判定 + 执行门 + 审计；
    /// 未注入时直接执行（旧行为）。执行门在闭包执行前完成，拒绝时闭包不会运行，
    /// 因此不会产生任何变更。
    ///
    /// `tool_name` 用于按该工具的权限配置判定确认（非交互流程命中阈值即拒绝执行；
    /// 交互式 agent 的确认已由引擎权限卡承担，见 OpsSharedDeps::needs_confirm）。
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

        // 注入当前智能体的密钥为环境变量（变量名=密钥名称），供脚本按名引用；
        // 密钥值仅存在于子进程环境中，不写入日志与输出；无 Tokio 运行时上下文时跳过注入
        let mut keys = Vec::new();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            if let Ok(loaded) = tokio::task::block_in_place(|| {
                handle.block_on(self.secret_key_mapper.list(100))
            }) {
                keys = loaded;
            }
        }

        // Linux 的图形进程没有终端，sudo 无法交互输入密码。仅处理以 sudo 开头的
        // 命令；先通过 stdin 验证，再清除 shell 变量并关闭 stdin 后执行原命令。
        #[cfg(target_os = "linux")]
        let sudo_password = keys.iter().find(|key| key.name == "SUDO_PASSWORD")
            .map(|key| key.content.clone())
            .filter(|password| !password.is_empty() && !password.contains(['\n', '\r']));
        #[cfg(target_os = "linux")]
        let use_sudo_password = sudo_password.is_some()
            && command.trim_start().strip_prefix("sudo").is_some_and(|rest| rest.starts_with(char::is_whitespace))
            && !command.trim_start().split_whitespace().skip(1).next().is_some_and(|arg| arg == "-n" || arg == "--non-interactive");
        #[cfg(target_os = "linux")]
        let shell_command = if use_sudo_password {
            format!("IFS= read -r AXIOM_SUDO_INPUT || exit 1; printf '%s\\n' \"$AXIOM_SUDO_INPUT\" | sudo -S -p '' -v || exit $?; unset AXIOM_SUDO_INPUT; exec </dev/null;\n{command}\nAXIOM_SUDO_STATUS=$?; exit \"$AXIOM_SUDO_STATUS\"")
        } else { command.to_string() };
        #[cfg(not(target_os = "linux"))]
        let shell_command = command.to_string();
        let mut process = new_shell_command(&shell_command, dir.unwrap_or_else(|| std::path::PathBuf::from(".")));
        #[cfg(target_os = "linux")]
        process.env_remove("SUDO_PASSWORD");
        for key in keys {
            #[cfg(target_os = "linux")]
            if key.name == "SUDO_PASSWORD" { continue; }
            process.env(key.name, key.content);
        }
        #[cfg(target_os = "linux")]
        if use_sudo_password {
            process.stdin(std::process::Stdio::piped());
        }

        // 注入 bundled 运行时（node/python）到 PATH，使脚本可直接使用 node/python 命令
        inject_runtime_path(self.resource_dir.as_deref(), &mut process);
        for (k, v) in crab_mcp::MIRROR_ENVS {
            if std::env::var_os(k).is_none() {
                process.env(k, v);
            }
        }

        #[allow(unused_mut)] // Linux 需要写入 sudo stdin
        let mut child = match process.spawn() {
            Ok(c) => c,
            Err(e) => return Err(format!("命令执行失败: {}", e)),
        };
        #[cfg(target_os = "linux")]
        if use_sudo_password {
            use std::io::Write;
            if let Some(mut stdin) = child.stdin.take() {
                if let Err(e) = writeln!(stdin, "{}", sudo_password.as_deref().unwrap_or_default()) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("向 sudo 提供密码失败: {e}"));
                }
            }
        }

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
                "命令已转入后台异步执行。\n执行ID: {}\n可通过 localWaitCommand(executorId=\"{}\") 阻塞等待命令执行完成（等待后台命令结束时必须用它，不要反复调用 localGetConsoleOutput 轮询），localGetConsoleOutput(executorId=\"{}\") 仅用于查看一次当前输出快照，localStopCommand(executorId=\"{}\") 停止执行。",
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
                    Ok(if stdout.is_empty() {
                        "(无输出)".to_string()
                    } else {
                        tail_capped(&stdout, CONSOLE_OUTPUT_MAX_CHARS)
                    })
                } else {
                    Err(format!(
                        "退出码: {}\nstdout: {}\nstderr: {}",
                        code,
                        tail_capped(&stdout, CONSOLE_OUTPUT_MAX_CHARS),
                        tail_capped(&stderr, 2000)
                    ))
                };
            }
            if std::time::Instant::now() >= deadline {
                self.register_pool_session(&execution_id, &execution);
                let tail = tail_capped(&execution.stdout.lock().unwrap(), 2000);
                self.spawn_exec_watcher(&execution_id, &execution, has_record, stdout_reader, stderr_reader);
                return Ok(format!(
                    "命令执行超过前台等待上限（约10分钟），已转入后台继续执行。\n执行ID: {}\n可通过 localWaitCommand(executorId=\"{}\") 阻塞等待命令执行完成（等待后台命令结束时必须用它，不要反复调用 localGetConsoleOutput 轮询），localGetConsoleOutput(executorId=\"{}\") 仅用于查看一次当前输出快照，localStopCommand(executorId=\"{}\") 停止执行。\n--- 目前已产生的输出(尾部) ---\n{}",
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

    fn assess_local_risk(
        &self,
        tool_command: &str,
        intent: &str,
    ) -> Option<OpsRiskAssessVo> {
        // 与执行路径 confirm_gate 同一判定器、同一判定串（命中判定缓存）；
        // 无 ops_deps（测试 / 无 ops 场景）时返回 None，调用方保守按需确认处理
        let deps = self.ops_deps.as_ref()?;
        let v = deps.judge_risk(&[LOCAL_SERVER_ID.to_string()], tool_command, intent);
        Some(OpsRiskAssessVo {
            level: v.level,
            explanation: v.explanation,
            impact: v.impact,
        })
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
        let tool_command = format!("localRunCommand {}", truncate_chars(command, 500));
        match self.confirm_gate("localRunCommand", &tool_command, &intent, || {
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

    fn get_current_console_output(&self, execution_id: &str) -> std::result::Result<String, String> {
        let map = self.executions.lock().unwrap();
        match map.get(execution_id) {
            Some(exec) => Ok(exec.snapshot()),
            None => {
                if map.is_empty() {
                    return Err(format!(
                        "未找到执行ID '{}'：当前没有任何命令执行记录。只能使用 localRunCommand 返回的执行ID；不要猜测或遍历其他字符串。",
                        execution_id
                    ));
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
                Err(format!(
                    "未找到执行ID '{}' 对应的命令。只能使用 localRunCommand 返回的执行ID；不要猜测或遍历其他字符串。已知执行记录: {}",
                    execution_id,
                    known.join(", ")
                ))
            }
        }
    }

    fn wait_current_command(
        &self,
        execution_id: &str,
        timeout_secs: u64,
    ) -> std::result::Result<String, String> {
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
                return Ok(exec.snapshot());
            }
            if std::time::Instant::now() >= deadline {
                return Ok(format!(
                    "等待超时（{} 秒），命令仍在执行中，可再次调用 localWaitCommand 继续等待。\n{}",
                    timeout_secs,
                    exec.snapshot()
                ));
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }

    fn read_file_range(&self, path: &str, start: usize, end: usize) -> std::result::Result<ReadRangeOutcome, String> {
        let full_path = resolve_path(&self.workspace, path);
        let content = std::fs::read_to_string(&full_path)
            .map_err(|e| format!("读取文件失败: {}", e))?;
        let total = content.lines().count();
        let size_bytes = content.len() as u64;
        // ≤64KB 直接复用已读全文算全量 hash；>64KB 走采样 hash（O(24KB)，不做全文扫描之外的额外读盘）
        let hash = if size_bytes <= crab_chatagent::util::file_hash::MAX_WRITE_BYTES as u64 {
            crab_chatagent::util::file_hash::hash_bytes(content.as_bytes())
        } else {
            crab_chatagent::util::file_hash::hash_file(&full_path)?
        };
        if total == 0 {
            return Ok(ReadRangeOutcome {
                content: "（文件为空，共 0 行）".to_string(),
                total_lines: 0,
                size_bytes,
                hash,
                truncated: false,
            });
        }
        if start > total {
            return Err(format!(
                "起始行 {} 超出文件范围，文件共 {} 行；请调整行号后重试",
                start, total
            ));
        }
        let body = slice_lines(&content, start, end);
        let (body, content_truncated) = head_capped(&body, FILE_CONTENT_MAX_CHARS);
        Ok(ReadRangeOutcome {
            content: if content_truncated {
                format!(
                    "{}\n[提示] 文件内容过长，已截断；续读请使用 startLine={}",
                    body,
                    start + body.lines().count()
                )
            } else {
                body
            },
            total_lines: total,
            size_bytes,
            hash,
            truncated: end > total,
        })
    }

    fn read_picture(&self, path: &str) -> std::result::Result<String, String> {
        let full_path = resolve_path(&self.workspace, path);
        crab_chatagent::handler::read_picture_as_data_url(&full_path)
    }

    fn set_file_content(&self, path: &str, content: &str) -> std::result::Result<(), String> {
        let full_path = resolve_path(&self.workspace, path);
        if content.len() > crab_chatagent::util::file_hash::MAX_WRITE_BYTES {
            return Err(format!(
                "内容 {} 字节，超过单次写入上限 {} 字节（64KB），请拆分写入",
                content.len(),
                crab_chatagent::util::file_hash::MAX_WRITE_BYTES
            ));
        }
        let intent = format!("write file {}", full_path.display());
        // 判定串用工具入参原始路径，与 enrich_start_args 预评估同串以命中判定缓存
        let tool_command = format!("localSetFileContent {}", path);
        self.confirm_gate("localSetFileContent", &tool_command, &intent, || {
            if let Some(parent) = full_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Err(e) = std::fs::write(&full_path, content) {
                return Err(format!("写入文件失败: {} ({})", full_path.display(), e));
            }
            Ok(())
        })
    }

    fn create_file(&self, path: &str, content: &str) -> std::result::Result<WriteOutcome, String> {
        let full_path = resolve_path(&self.workspace, path);
        if full_path.exists() {
            return Err(format!(
                "文件已存在（localCreateFile 仅创建不覆盖，如需修改请用 localEditFileByReplace 或 localSetFileContent）: {}",
                full_path.display()
            ));
        }
        if content.len() > crab_chatagent::util::file_hash::MAX_WRITE_BYTES {
            return Err(format!(
                "内容 {} 字节，超过单次写入上限 {} 字节（64KB），请拆分写入",
                content.len(),
                crab_chatagent::util::file_hash::MAX_WRITE_BYTES
            ));
        }
        let intent = format!("create file {}", full_path.display());
        // 判定串用工具入参原始路径，与 enrich_start_args 预评估同串以命中判定缓存
        let tool_command = format!("localCreateFile {}", path);
        self.confirm_gate("localCreateFile", &tool_command, &intent, || {
            if let Some(parent) = full_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            std::fs::write(&full_path, content)
                .map_err(|e| format!("写入文件失败: {} ({})", full_path.display(), e))?;
            Ok(WriteOutcome {
                path: full_path.to_string_lossy().to_string(),
                line_count: content.lines().count(),
                size_bytes: content.len(),
                hash: crab_chatagent::util::file_hash::hash_bytes(content.as_bytes()),
            })
        })
    }

    fn edit_file_by_replace(
        &self,
        path: &str,
        edits: Vec<crab_chatagent::util::edit_engine::FileEdit>,
        expected_hash: &str,
    ) -> std::result::Result<EditOutcome, String> {
        let full_path = resolve_path(&self.workspace, path);
        // 读全文（文件不存在 → Err）；hash 校验与编辑合成在确认门之前完成，
        // 确认门内只负责把合成好的新全文落盘（hash 不匹配时不消耗确认）
        let content = std::fs::read_to_string(&full_path)
            .map_err(|e| format!("读取文件失败: {} ({})", full_path.display(), e))?;
        if content.len() > crab_chatagent::util::file_hash::MAX_WRITE_BYTES {
            return Err(format!(
                "文件过大（{} 字节），超出可编辑上限 {} 字节（64KB）；请用 localReadFileRange 分段查看后用 localRunCommand 等方式处理",
                content.len(),
                crab_chatagent::util::file_hash::MAX_WRITE_BYTES
            ));
        }
        // 先校验 expected_hash，防止基于过期内容编辑（≤64KB 文件 hash 即全量 hash）
        let current_hash = crab_chatagent::util::file_hash::hash_bytes(content.as_bytes());
        if current_hash != expected_hash {
            return Err(format!(
                "hash 不匹配（当前 hash: {}，期望: {}），文件内容可能已变化，请用 localReadFileRange 重新读取拿到新 hash 后再编辑",
                current_hash, expected_hash
            ));
        }
        let old_line_count = content.lines().count();
        // 纯函数合成新全文（唯一匹配/多匹配报错/相似提示/超限拒绝均在此处理，错误透传）
        let outcome = crab_chatagent::util::edit_engine::apply_edits(&content, &edits)?;
        let intent = format!("edit file {}", full_path.display());
        // 判定串用工具入参原始路径，与 enrich_start_args 预评估同串以命中判定缓存
        let tool_command = format!("localEditFileByReplace {}", path);
        self.confirm_gate("localEditFileByReplace", &tool_command, &intent, || {
            std::fs::write(&full_path, &outcome.new_content)
                .map_err(|e| format!("写入文件失败: {} ({})", full_path.display(), e))?;
            Ok(EditOutcome {
                applied_edits: outcome.applied_edits,
                replaced: outcome.replaced,
                old_line_count,
                new_line_count: outcome.new_content.lines().count(),
                // 新 hash 从合成缓冲算（不再读盘），可直接作为下一次编辑的 expectedHash 链式复用
                new_hash: crab_chatagent::util::file_hash::hash_bytes(
                    outcome.new_content.as_bytes(),
                ),
            })
        })
    }

    fn regex_replace_in_path(
        &self,
        path: &str,
        pattern: &str,
        replacement: &str,
    ) -> Vec<RegexReplaceResult> {
        // 按行匹配语义（与 sed/grep 一致）：(?m) 下 ^/$ 为行首/行尾锚；
        // 默认模式 $ 只匹配整个内容的末尾，带换行的文件上行尾锚会全部落空
        let re = match regex::Regex::new(&format!("(?m){pattern}")) {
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
        // 判定串与 enrich_start_args 预评估同串（工具名 localRegexReplace + 原始路径）以命中判定缓存
        let tool_command = format!("localRegexReplace {}", path);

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

        let gated = self.confirm_gate("localRegexReplace", &tool_command, &intent, || {
            let mut results = Vec::new();
            for file in files {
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

    fn delete_file(&self, path: &str) -> std::result::Result<(), String> {
        let target = resolve_path(&self.workspace, path);
        if target.is_dir() {
            return Err(format!("目标是目录，请使用 localDeleteDirectory: {}", target.display()));
        }
        let intent = format!("delete file {}", target.display());
        let tool_command = format!("localDeleteFile {}", path);
        self.confirm_gate("localDeleteFile", &tool_command, &intent, || {
            std::fs::remove_file(&target).map_err(|e| format!("删除失败: {}", e))
        })
    }

    fn delete_directory(&self, path: &str, recursive: bool) -> std::result::Result<(), String> {
        let target = resolve_path(&self.workspace, path);
        if !target.is_dir() {
            return Err(format!("目标不是目录: {}", target.display()));
        }
        // 自保护栏：工作空间是运行期临时脚本等产物的根目录，不允许被整目录删除
        if let Ok(canon) = std::fs::canonicalize(&target) {
            if std::fs::canonicalize(&self.workspace)
                .map(|ws| ws == canon)
                .unwrap_or(false)
            {
                return Err("禁止删除工作空间根目录".to_string());
            }
        }
        let intent = format!("delete directory {}", target.display());
        let tool_command = format!("localDeleteDirectory {}", path);
        self.confirm_gate("localDeleteDirectory", &tool_command, &intent, || {
            if !recursive {
                return std::fs::remove_dir(&target).map_err(|e| format!("删除失败: {}", e));
            }

            let mut files = Vec::new();
            collect_files(&target, &mut files);
            const MAX_DELETE_FILES: usize = 200;
            if files.len() > MAX_DELETE_FILES {
                return Err(format!(
                    "目录包含 {} 个文件，超过单次删除上限 {}，请拆分删除或使用 localRunCommand",
                    files.len(),
                    MAX_DELETE_FILES
                ));
            }
            std::fs::remove_dir_all(&target).map_err(|e| format!("删除失败: {}", e))
        })
    }

    fn move_file(&self, source: &str, target: &str) -> std::result::Result<(), String> {
        let src = resolve_path(&self.workspace, source);
        if src.is_dir() {
            return Err(format!("源路径是目录，localMoveFile 仅支持文件: {}", src.display()));
        }
        let dst = resolve_path(&self.workspace, target);
        if dst.exists() {
            return Err(format!("目标路径已存在，未执行移动: {}", dst.display()));
        }
        let intent = format!("move file {} to {}", src.display(), dst.display());
        let tool_command = format!("localMoveFile {} -> {}", source, target);
        self.confirm_gate("localMoveFile", &tool_command, &intent, || {
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent).map_err(|e| format!("创建目标目录失败: {}", e))?;
            }
            std::fs::rename(&src, &dst).map_err(|e| format!("移动文件失败: {}", e))?;
            Ok(())
        })
    }

    fn copy_file(&self, source: &str, target: &str) -> std::result::Result<(), String> {
        // 复制为无损读取，源路径允许在工作空间外，仅目标受工作空间写入校验
        let src = resolve_path(&self.workspace, source);
        if !src.exists() {
            return Err(format!("源文件不存在: {}", src.display()));
        }
        if src.is_dir() {
            return Err(format!("源路径是目录，localCopyFile 仅支持文件: {}", src.display()));
        }
        let dst = resolve_path(&self.workspace, target);
        if dst.exists() {
            return Err(format!("目标路径已存在，未执行复制: {}", dst.display()));
        }
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建目标目录失败: {}", e))?;
        }
        std::fs::copy(&src, &dst).map_err(|e| format!("复制文件失败: {}", e))?;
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
        if full_path.is_file() {
            search_code_in_file(&full_path, query, &mut results);
        } else {
            search_code_recursive(&full_path, query, &mut results);
        }
        results
    }

    fn get_directory_tree(&self, path: &str, max_depth: Option<usize>) -> String {
        let full_path = resolve_path(&self.workspace, path);
        let depth = max_depth.unwrap_or(3);
        let (tree, truncated) = head_capped(&build_directory_tree(&full_path, 0, depth), DIRECTORY_TREE_MAX_CHARS);
        if truncated {
            return format!("{}\n[提示] 目录树过大，已截断；可用 rootPath 收窄范围或减小 maxDepth", tree);
        }
        tree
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
                        let (capped, truncated) = head_capped(&tree, FILE_CONTENT_MAX_CHARS);
                        if truncated {
                            format!("{}\n[提示] 内容树过长，已截断", capped)
                        } else {
                            capped
                        }
                    }
                }
                Err(e) => format!("读取文件失败: {}", e),
            };
        }
        let (tree, truncated) = head_capped(&build_content_tree(&full_path, &extractor, 0, 2), DIRECTORY_TREE_MAX_CHARS);
        if truncated {
            return format!("{}\n[提示] 内容树过大，已截断；请缩小 rootPath 范围", tree);
        }
        tree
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
