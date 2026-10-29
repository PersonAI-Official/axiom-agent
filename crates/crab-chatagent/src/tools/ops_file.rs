//! 远程文件工具模块（运维模式）
//!
//! 本工具集全部作用于**远程服务器**（经 SSH 连接目标服务器执行，每个工具
//! 必须传 serverId 指定目标服务器），与本机文件工具（localFileRead /
//! localFileWrite）相区分；仅用于服务器运维场景。
//!
//! 对应设计文档 §5.2.4。写/删操作的自动备份（4.6）、人工确认流与审计
//! 在 src-tauri 侧 handler 实现内部完成；path/grep 注入校验同样在服务端完成。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde::Serialize;
use serde_json::{json, Value};

use crate::handler::OpsFileHandler;
use crate::tools::{require_str, ToolBuildContext};
use crate::util::edit_engine::FileEdit;

/// 执行器标识
const EXECUTOR_ID: &str = "opsFile";

fn to_json_text<T: Serialize>(v: &T) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|e| format!("序列化失败: {}", e))
}

// ─── remoteReadFile ──────────────────────────────────────────

/// 读取远程文本文件工具
pub struct ReadRemoteFileTool {
    handler: Arc<dyn OpsFileHandler>,
}

impl ReadRemoteFileTool {
    pub fn new(handler: Arc<dyn OpsFileHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ReadRemoteFileTool {
    fn name(&self) -> &str {
        "remoteReadFile"
    }

    fn description(&self) -> &str {
        "读取远程服务器文本文件内容（单次最大返回 64KB，超出截断），输出头部含总行数/字节数/hash；hash 可作为 remoteEditFileByReplace 的 expectedHash（仅 ≤64KB 文件可编辑；>64KB 文件的 hash 为头/中/尾采样 hash，仅供信息展示）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("serverId", "string", Some(true), "服务器 ID"),
            FunctionToolParam::new(
                "path",
                "string",
                Some(true),
                "文件绝对路径，禁止含 `;` `|` 反引号等拼接符",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let server_id = match require_str(&arguments, "serverId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let path = match require_str(&arguments, "path", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self.handler.read_remote_file(server_id, path) {
            Ok(outcome) => {
                let lines_part = outcome
                    .total_lines
                    .map(|n| format!("总行数: {}，", n))
                    .unwrap_or_default();
                let sampled_note = if outcome.truncated {
                    "（文件 >64KB，为头/中/尾各 8KB 的采样 hash，仅供信息展示）"
                } else {
                    ""
                };
                let mut out = format!(
                    "{}字节数: {}，hash: {}{}\n",
                    lines_part, outcome.size_bytes, outcome.hash, sampled_note
                );
                if outcome.truncated {
                    out.push_str("...[内容已截断，仅显示前 64KB]\n");
                }
                out.push_str(&outcome.content);
                FunctionToolResult::success(out, EXECUTOR_ID)
            }
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── remoteQueryLogs ───────────────────────────────────────────────

/// 读取远程日志工具
pub struct QueryLogsTool {
    handler: Arc<dyn OpsFileHandler>,
}

impl QueryLogsTool {
    pub fn new(handler: Arc<dyn OpsFileHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for QueryLogsTool {
    fn name(&self) -> &str {
        "remoteQueryLogs"
    }

    fn description(&self) -> &str {
        "读取远程服务器上日志文件的末尾 N 行（tail 语义），排查服务器日志时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("serverId", "string", Some(true), "服务器 ID"),
            FunctionToolParam::new("path", "string", Some(true), "日志文件绝对路径"),
            FunctionToolParam::new(
                "lines",
                "integer",
                Some(false),
                "行数，默认 100，最大 1000",
            ),
            FunctionToolParam::new(
                "grep",
                "string",
                Some(false),
                "按关键字过滤（在远程侧过滤，减少传输）",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let server_id = match require_str(&arguments, "serverId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let path = match require_str(&arguments, "path", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let lines = arguments["lines"].as_u64().map(|l| l as u32);
        let grep = arguments["grep"].as_str();

        match self.handler.query_logs(server_id, path, lines, grep) {
            Ok(content) => FunctionToolResult::success(content, EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── remoteListDir ───────────────────────────────────────────

/// 列出远程目录内容工具
pub struct ListRemoteDirTool {
    handler: Arc<dyn OpsFileHandler>,
}

impl ListRemoteDirTool {
    pub fn new(handler: Arc<dyn OpsFileHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ListRemoteDirTool {
    fn name(&self) -> &str {
        "remoteListDir"
    }

    fn description(&self) -> &str {
        "列出远程服务器上的目录内容（名称/类型/大小/修改时间）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("serverId", "string", Some(true), "服务器 ID"),
            FunctionToolParam::new("path", "string", Some(true), "目录绝对路径"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let server_id = match require_str(&arguments, "serverId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let path = match require_str(&arguments, "path", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self.handler.list_remote_dir(server_id, path) {
            Ok(entries) if entries.is_empty() => {
                FunctionToolResult::success("目录为空或不存在", EXECUTOR_ID)
            }
            Ok(entries) => FunctionToolResult::success(to_json_text(&entries), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── remoteFindFiles ─────────────────────────────────────────

/// 远程目录下正则匹配文件名称工具
pub struct FindRemoteFilesTool {
    handler: Arc<dyn OpsFileHandler>,
}

impl FindRemoteFilesTool {
    pub fn new(handler: Arc<dyn OpsFileHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for FindRemoteFilesTool {
    fn name(&self) -> &str {
        "remoteFindFiles"
    }

    fn description(&self) -> &str {
        "在远程服务器的目录下递归查找文件：按正则匹配文件名（也匹配完整路径），返回匹配的完整路径列表；定位远程配置文件、日志文件时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("serverId", "string", Some(true), "服务器 ID"),
            FunctionToolParam::new("path", "string", Some(true), "目录绝对路径"),
            FunctionToolParam::new(
                "pattern",
                "string",
                Some(true),
                "正则表达式（匹配文件名或完整路径），如 .*\\.log$",
            ),
            FunctionToolParam::new(
                "maxDepth",
                "integer",
                Some(false),
                "递归深度，默认 5，最大 20",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let server_id = match require_str(&arguments, "serverId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let path = match require_str(&arguments, "path", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let pattern = match require_str(&arguments, "pattern", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let max_depth = arguments["maxDepth"].as_u64().map(|l| l as u32);

        match self.handler.find_remote_files(server_id, path, pattern, max_depth) {
            Ok(files) if files.is_empty() => {
                FunctionToolResult::success("未匹配到任何文件", EXECUTOR_ID)
            }
            Ok(files) => FunctionToolResult::success(
                format!("共匹配 {} 个文件:\n{}", files.len(), files.join("\n")),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── remoteGrepFile ──────────────────────────────────────────

/// 远程文件内容正则搜索工具
pub struct GrepRemoteFileTool {
    handler: Arc<dyn OpsFileHandler>,
}

impl GrepRemoteFileTool {
    pub fn new(handler: Arc<dyn OpsFileHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GrepRemoteFileTool {
    fn name(&self) -> &str {
        "remoteGrepFile"
    }

    fn description(&self) -> &str {
        "在远程服务器的文件或目录内容中按正则搜索（grep -rn -E），返回 path:line:content 格式；pattern 禁止含 `;` `|` 反引号等拼接符"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("serverId", "string", Some(true), "服务器 ID"),
            FunctionToolParam::new(
                "path",
                "string",
                Some(true),
                "文件或目录绝对路径，禁止含 `;` `|` 反引号等拼接符",
            ),
            FunctionToolParam::new(
                "pattern",
                "string",
                Some(true),
                "正则表达式，禁止含 `;` `|` 反引号等拼接符",
            ),
            FunctionToolParam::new(
                "include",
                "string",
                Some(false),
                "文件名过滤模式（如 *.conf），仅目录搜索时生效",
            ),
            FunctionToolParam::new(
                "maxResults",
                "integer",
                Some(false),
                "最大返回条数，默认 200，最大 1000",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let server_id = match require_str(&arguments, "serverId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let path = match require_str(&arguments, "path", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let pattern = match require_str(&arguments, "pattern", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let include = arguments["include"].as_str();
        let max_results = arguments["maxResults"].as_u64().map(|l| l as u32);

        match self
            .handler
            .grep_remote_file(server_id, path, pattern, include, max_results)
        {
            Ok(content) => FunctionToolResult::success(content, EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── remoteDownloadFile ──────────────────────────────────────

/// 下载远程文件到本地工具
pub struct DownloadRemoteFileTool {
    handler: Arc<dyn OpsFileHandler>,
}

impl DownloadRemoteFileTool {
    pub fn new(handler: Arc<dyn OpsFileHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for DownloadRemoteFileTool {
    fn name(&self) -> &str {
        "remoteDownloadFile"
    }

    fn description(&self) -> &str {
        "将远程服务器上的单个文件下载到本地应用数据区（downloads/<serverId>/ 目录，保留原文件名，同名自动重命名不覆盖），远端只读不改动，返回本地保存路径；需要在本地留存/分析远程文件（日志包、证书、配置备份等）时使用，单文件上限 100MB"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("serverId", "string", Some(true), "服务器 ID"),
            FunctionToolParam::new(
                "path",
                "string",
                Some(true),
                "远程文件绝对路径（仅单文件，目录不支持），禁止含 `;` `|` 反引号等拼接符",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let server_id = match require_str(&arguments, "serverId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let path = match require_str(&arguments, "path", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self.handler.download_remote_file(server_id, path) {
            Ok(outcome) => FunctionToolResult::success(
                format!(
                    "已下载到本地: {}（{} 字节）",
                    outcome.local_path, outcome.size_bytes
                ),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── remoteUploadFile ────────────────────────────────────────

/// 上传本地文件到远程服务器工具
pub struct UploadRemoteFileTool {
    handler: Arc<dyn OpsFileHandler>,
}

impl UploadRemoteFileTool {
    pub fn new(handler: Arc<dyn OpsFileHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for UploadRemoteFileTool {
    fn name(&self) -> &str {
        "remoteUploadFile"
    }

    fn description(&self) -> &str {
        "将本地单个文件上传到远程服务器的指定路径（SFTP 传输，支持二进制，单文件上限 100MB），返回本地路径/远程路径/字节数；远端已存在同路径文件时先备份原文件再覆盖（原文件超过 1MB 备份上限则拒绝覆盖），目录路径拒绝。部署本地安装包/配置文件/脚本到服务器，或把 remoteDownloadFile 下载的文件传回服务器时使用；localPath 是本机（智能体运行所在机器）的文件绝对路径"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("serverId", "string", Some(true), "服务器 ID"),
            FunctionToolParam::new(
                "path",
                "string",
                Some(true),
                "远程目标文件绝对路径，禁止含 `;` `|` 反引号等拼接符",
            ),
            FunctionToolParam::new(
                "localPath",
                "string",
                Some(true),
                "本地源文件绝对路径（仅单文件，目录不支持）",
            ),
            FunctionToolParam::new(
                "intent",
                "string",
                Some(true),
                "变更意图说明，写入审计与确认卡片",
            ),
        ]
    }

    async fn enrich_start_args(&self, arguments: &Value) -> Option<Value> {
        // 用与执行路径一致的判定器预评估风险（判定串为语义化工具命令，与执行路径
        // 共享判定缓存），随 TOOL_CALL_START 推送并供引擎按 confirmLevel 门槛判定
        let server_id = arguments["serverId"].as_str()?;
        let path = arguments["path"].as_str()?;
        let intent = arguments["intent"].as_str().unwrap_or("");
        let tool_command = format!("remoteUploadFile {path}");
        let verdict = self.handler.assess_mutation_risk(server_id, &tool_command, intent);
        Some(serde_json::json!({
            "riskLevel": verdict.level,
            "riskLevelDesc": verdict.explanation,
            "riskImpact": verdict.impact,
        }))
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let server_id = match require_str(&arguments, "serverId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let path = match require_str(&arguments, "path", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let local_path = match require_str(&arguments, "localPath", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let intent = match require_str(&arguments, "intent", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self
            .handler
            .upload_remote_file(server_id, &local_path, &path, &intent)
        {
            Ok(outcome) => FunctionToolResult::success(
                format!(
                    "已上传到远程: {}（本地源文件 {}，{} 字节）",
                    outcome.remote_path, outcome.local_path, outcome.size_bytes
                ),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── remoteWriteFile ─────────────────────────────────────────

/// 写入远程文件工具
pub struct WriteRemoteFileTool {
    handler: Arc<dyn OpsFileHandler>,
}

impl WriteRemoteFileTool {
    pub fn new(handler: Arc<dyn OpsFileHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for WriteRemoteFileTool {
    fn name(&self) -> &str {
        "remoteWriteFile"
    }

    fn description(&self) -> &str {
        "写入远程服务器上的文本文件内容（全量覆盖，单次最大 64KB）；写入前自动备份原文件到本地备份区，备份失败中止写入"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("serverId", "string", Some(true), "服务器 ID"),
            FunctionToolParam::new(
                "path",
                "string",
                Some(true),
                "文件绝对路径，禁止含 `;` `|` 反引号等拼接符",
            ),
            FunctionToolParam::new("content", "string", Some(true), "写入的完整内容"),
            FunctionToolParam::new(
                "intent",
                "string",
                Some(true),
                "变更意图说明，写入审计与确认卡片",
            ),
        ]
    }

    async fn enrich_start_args(&self, arguments: &Value) -> Option<Value> {
        // 用与执行路径一致的判定器预评估风险（判定串为语义化工具命令，与执行路径
        // 共享判定缓存），随 TOOL_CALL_START 推送并供引擎按 confirmLevel 门槛判定
        let server_id = arguments["serverId"].as_str()?;
        let path = arguments["path"].as_str()?;
        let intent = arguments["intent"].as_str().unwrap_or("");
        let tool_command = format!("remoteWriteFile {}", path);
        let verdict = self.handler.assess_mutation_risk(server_id, &tool_command, intent);
        Some(serde_json::json!({
            "riskLevel": verdict.level,
            "riskLevelDesc": verdict.explanation,
            "riskImpact": verdict.impact,
        }))
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let server_id = match require_str(&arguments, "serverId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let path = match require_str(&arguments, "path", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let content = match arguments.get("content").and_then(|v| v.as_str()) {
            Some(s) => s,
            None => {
                return FunctionToolResult::failure(
                    "Missing required parameter: content",
                    EXECUTOR_ID,
                )
            }
        };
        let intent = match require_str(&arguments, "intent", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self.handler.write_remote_file(server_id, path, content, intent) {
            Ok(()) => FunctionToolResult::success(
                format!("远程文件写入成功: {}", path),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── remoteCreateFile ────────────────────────────────────────

/// 创建远程新文件工具
///
/// 仅创建（远端已存在报错，无 overwrite），内容 ≤64KB；
/// 写前自动备份、风险预评估与确认流在 handler 内完成。
pub struct CreateRemoteFileTool {
    handler: Arc<dyn OpsFileHandler>,
}

impl CreateRemoteFileTool {
    pub fn new(handler: Arc<dyn OpsFileHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for CreateRemoteFileTool {
    fn name(&self) -> &str {
        "remoteCreateFile"
    }

    fn description(&self) -> &str {
        "在远程服务器创建新文件并一次性写入完整内容（仅创建，文件已存在时报错不覆盖；内容不超过 64KB；写前自动备份），返回路径/行数/字节数/hash。需要突破单次输出长度限制时：先写入占位符骨架（每段一个 <<<<SECTION_N>>>>，N 从 1 起全局唯一），再按编号用 remoteEditFileByReplace 逐段填充——每段的 expectedHash 直接用上一次编辑返回的新 hash，无需重新读取；全部填充后用 remoteGrepFile 搜索 \"<<<<\" 确认无残留占位符（不要读全文确认）；成品文件仍不得超过 64KB"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("serverId", "string", Some(true), "服务器 ID"),
            FunctionToolParam::new(
                "path",
                "string",
                Some(true),
                "文件绝对路径，禁止含 `;` `|` 反引号等拼接符；已存在时报错",
            ),
            FunctionToolParam::new(
                "content",
                "string",
                Some(true),
                "完整文件内容（允许空字符串；不超过 64KB）",
            )
            .with_allow_empty(),
            FunctionToolParam::new(
                "intent",
                "string",
                Some(true),
                "变更意图说明，写入审计与确认卡片",
            ),
        ]
    }

    async fn enrich_start_args(&self, arguments: &Value) -> Option<Value> {
        let server_id = arguments["serverId"].as_str()?;
        let path = arguments["path"].as_str()?;
        let intent = arguments["intent"].as_str().unwrap_or("");
        let tool_command = format!("remoteCreateFile {}", path);
        let verdict = self.handler.assess_mutation_risk(server_id, &tool_command, intent);
        Some(serde_json::json!({
            "riskLevel": verdict.level,
            "riskLevelDesc": verdict.explanation,
            "riskImpact": verdict.impact,
        }))
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let server_id = match require_str(&arguments, "serverId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let path = match require_str(&arguments, "path", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let content = match arguments.get("content").and_then(|v| v.as_str()) {
            Some(s) => s,
            None => {
                return FunctionToolResult::failure(
                    "Missing required parameter: content",
                    EXECUTOR_ID,
                )
            }
        };
        let intent = match require_str(&arguments, "intent", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self.handler.create_remote_file(server_id, path, content, intent) {
            Ok(w) => FunctionToolResult::success(
                format!(
                    "远程文件已创建: {}，{} 行 / {} 字节，hash: {}（后续编辑请用 remoteEditFileByReplace 并携带该 hash 作为 expectedHash）",
                    w.path, w.line_count, w.size_bytes, w.hash
                ),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── remoteEditFileByReplace ─────────────────────────────────

/// 精确匹配编辑远程文件工具
///
/// edits[] 顺序执行、原子写回；`expectedHash` 必填，强制"先读取拿 hash → 再编辑"流程。
pub struct EditRemoteFileByReplaceTool {
    handler: Arc<dyn OpsFileHandler>,
}

impl EditRemoteFileByReplaceTool {
    pub fn new(handler: Arc<dyn OpsFileHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for EditRemoteFileByReplaceTool {
    fn name(&self) -> &str {
        "remoteEditFileByReplace"
    }

    fn description(&self) -> &str {
        "精确匹配编辑远程服务器上已存在文件：edits[] 顺序执行、原子写回（任一失败全部不生效）；oldString 逐字符精确匹配、默认要求唯一（多处匹配报错并列出所在行号，确认全替换时设 replaceAll=true）；expectedHash 必填——取最近一次 remoteReadFile/remoteCreateFile/remoteEditFileByReplace 返回的 hash，不匹配即拒绝并返回当前 hash（此时须重新 remoteReadFile）；hash 是防过期编辑的防呆机制；文件或编辑结果不得超过 64KB；编辑前自动备份原文件；成功返回新 hash，链式编辑可直接复用为下一次的 expectedHash"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("serverId", "string", Some(true), "服务器 ID"),
            FunctionToolParam::new(
                "path",
                "string",
                Some(true),
                "文件绝对路径，禁止含 `;` `|` 反引号等拼接符；文件必须已存在",
            ),
            FunctionToolParam::new(
                "edits",
                "array",
                Some(true),
                "编辑列表，顺序执行；每条含 oldString（待匹配文本，逐字符精确匹配）、newString（替换后文本，不得含 \"<<<<\"）、replaceAll（可选，默认 false：要求 oldString 唯一匹配，true：替换全部匹配处）",
            )
            .with_schema(json!({
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "oldString": { "type": "string", "description": "待匹配文本，逐字符精确匹配" },
                        "newString": { "type": "string", "description": "替换后的文本" },
                        "replaceAll": { "type": "boolean", "description": "是否替换全部匹配处（默认 false，要求唯一匹配）" }
                    },
                    "required": ["oldString", "newString"]
                }
            })),
            FunctionToolParam::new(
                "expectedHash",
                "string",
                Some(true),
                "文件当前内容的 hash（16 位十六进制，取自最近一次 remoteReadFile/remoteCreateFile/remoteEditFileByReplace 的返回）；不匹配即拒绝并返回当前 hash",
            ),
            FunctionToolParam::new(
                "intent",
                "string",
                Some(true),
                "变更意图说明，写入审计与确认卡片",
            ),
        ]
    }

    async fn enrich_start_args(&self, arguments: &Value) -> Option<Value> {
        let server_id = arguments["serverId"].as_str()?;
        let path = arguments["path"].as_str()?;
        let intent = arguments["intent"].as_str().unwrap_or("");
        let tool_command = format!("remoteEditFileByReplace {}", path);
        let verdict = self.handler.assess_mutation_risk(server_id, &tool_command, intent);
        Some(serde_json::json!({
            "riskLevel": verdict.level,
            "riskLevelDesc": verdict.explanation,
            "riskImpact": verdict.impact,
        }))
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let server_id = match require_str(&arguments, "serverId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let path = match require_str(&arguments, "path", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let expected_hash = match arguments["expectedHash"].as_str() {
            Some(s) if !s.is_empty() => s,
            _ => {
                return FunctionToolResult::failure(
                    "Missing required parameter: expectedHash（先用 remoteReadFile 读取文件获取 hash，再携带该 hash 编辑）",
                    EXECUTOR_ID,
                )
            }
        };
        let edits: Vec<FileEdit> = match arguments.get("edits") {
            Some(v) => match serde_json::from_value(v.clone()) {
                Ok(e) => e,
                Err(e) => {
                    return FunctionToolResult::failure(
                        format!("参数 edits 格式错误（应为 [{{oldString, newString, replaceAll?}}] 数组）: {}", e),
                        EXECUTOR_ID,
                    )
                }
            },
            None => {
                return FunctionToolResult::failure(
                    "Missing required parameter: edits",
                    EXECUTOR_ID,
                )
            }
        };
        let intent = match require_str(&arguments, "intent", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self
            .handler
            .edit_remote_file_by_replace(server_id, path, edits, expected_hash, intent)
        {
            Ok(outcome) => FunctionToolResult::success(
                format!(
                    "编辑完成: {}，应用 {} 条编辑、替换 {} 处，行数 {} -> {}，新 hash: {}（链式编辑可直接复用为下一次 expectedHash）",
                    path,
                    outcome.applied_edits,
                    outcome.replaced,
                    outcome.old_line_count,
                    outcome.new_line_count,
                    outcome.new_hash
                ),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── remoteDeleteFile ────────────────────────────────────────

/// 删除远程文件工具
pub struct DeleteRemoteFileTool {
    handler: Arc<dyn OpsFileHandler>,
}

impl DeleteRemoteFileTool {
    pub fn new(handler: Arc<dyn OpsFileHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for DeleteRemoteFileTool {
    fn name(&self) -> &str {
        "remoteDeleteFile"
    }

    fn description(&self) -> &str {
        "删除远程服务器上的单个文件（目录删除走 remoteRunCommand）；删除前自动备份原文件到本地备份区，备份失败中止删除"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("serverId", "string", Some(true), "服务器 ID"),
            FunctionToolParam::new(
                "path",
                "string",
                Some(true),
                "文件绝对路径，禁止含 `;` `|` 反引号等拼接符",
            ),
            FunctionToolParam::new(
                "intent",
                "string",
                Some(true),
                "删除意图说明，写入审计与确认卡片",
            ),
        ]
    }

    async fn enrich_start_args(&self, arguments: &Value) -> Option<Value> {
        let server_id = arguments["serverId"].as_str()?;
        let path = arguments["path"].as_str()?;
        let intent = arguments["intent"].as_str().unwrap_or("");
        let tool_command = format!("remoteDeleteFile {}", path);
        let verdict = self.handler.assess_mutation_risk(server_id, &tool_command, intent);
        Some(serde_json::json!({
            "riskLevel": verdict.level,
            "riskLevelDesc": verdict.explanation,
            "riskImpact": verdict.impact,
        }))
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let server_id = match require_str(&arguments, "serverId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let path = match require_str(&arguments, "path", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let intent = match require_str(&arguments, "intent", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self.handler.delete_remote_file(server_id, path, intent) {
            Ok(()) => FunctionToolResult::success(
                format!("远程文件已删除: {}", path),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── remoteRegexReplaceFile ──────────────────────────────────

/// 远程文件内容正则替换工具
pub struct RegexReplaceRemoteFileTool {
    handler: Arc<dyn OpsFileHandler>,
}

impl RegexReplaceRemoteFileTool {
    pub fn new(handler: Arc<dyn OpsFileHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for RegexReplaceRemoteFileTool {
    fn name(&self) -> &str {
        "remoteRegexReplaceFile"
    }

    fn description(&self) -> &str {
        "按正则表达式替换远程服务器上单文件的内容（替换全部匹配，^/$ 为行首/行尾锚、按行匹配；replacement 支持 $1/$2 或 ${name} 引用捕获组）；替换前自动备份原文件到本地备份区"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("serverId", "string", Some(true), "服务器 ID"),
            FunctionToolParam::new(
                "path",
                "string",
                Some(true),
                "文件绝对路径，禁止含 `;` `|` 反引号等拼接符",
            ),
            FunctionToolParam::new(
                "pattern",
                "string",
                Some(true),
                "正则表达式（用于匹配待替换的内容）",
            ),
            FunctionToolParam::new(
                "replacement",
                "string",
                Some(true),
                "替换后的文本，可用 $1/$2 或 ${name} 引用捕获组",
            ),
            FunctionToolParam::new(
                "intent",
                "string",
                Some(true),
                "变更意图说明，写入审计与确认卡片",
            ),
        ]
    }

    async fn enrich_start_args(&self, arguments: &Value) -> Option<Value> {
        let server_id = arguments["serverId"].as_str()?;
        let path = arguments["path"].as_str()?;
        let intent = arguments["intent"].as_str().unwrap_or("");
        let tool_command = format!("remoteRegexReplaceFile {}", path);
        let verdict = self.handler.assess_mutation_risk(server_id, &tool_command, intent);
        Some(serde_json::json!({
            "riskLevel": verdict.level,
            "riskLevelDesc": verdict.explanation,
            "riskImpact": verdict.impact,
        }))
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let server_id = match require_str(&arguments, "serverId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let path = match require_str(&arguments, "path", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let pattern = match require_str(&arguments, "pattern", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let replacement = match require_str(&arguments, "replacement", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let intent = match require_str(&arguments, "intent", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self
            .handler
            .regex_replace_remote_file(server_id, path, pattern, replacement, intent)
        {
            Ok(0) => FunctionToolResult::success(
                "正则替换完成，未匹配到任何内容，文件未变更".to_string(),
                EXECUTOR_ID,
            ),
            Ok(count) => FunctionToolResult::success(
                format!("正则替换完成，共替换 {} 处: {}", count, path),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── 工具构建 ────────────────────────────────────────────────

/// 构建远程文件分类的全部工具；handler 缺失时返回空（分类由外层隐藏）
pub fn build_ops_file_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    match &ctx.ops_file_handler {
        Some(handler) => vec![
            Arc::new(ReadRemoteFileTool::new(handler.clone())),
            Arc::new(QueryLogsTool::new(handler.clone())),
            Arc::new(ListRemoteDirTool::new(handler.clone())),
            Arc::new(FindRemoteFilesTool::new(handler.clone())),
            Arc::new(GrepRemoteFileTool::new(handler.clone())),
            Arc::new(DownloadRemoteFileTool::new(handler.clone())),
            Arc::new(UploadRemoteFileTool::new(handler.clone())),
            Arc::new(WriteRemoteFileTool::new(handler.clone())),
            Arc::new(CreateRemoteFileTool::new(handler.clone())),
            Arc::new(EditRemoteFileByReplaceTool::new(handler.clone())),
            Arc::new(DeleteRemoteFileTool::new(handler.clone())),
            Arc::new(RegexReplaceRemoteFileTool::new(handler.clone())),
        ],
        None => vec![],
    }
}
