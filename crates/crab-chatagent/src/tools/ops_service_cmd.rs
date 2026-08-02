//! 常用系统命令工具模块（运维模式）
//!
//! 提供常用只读系统命令的直接执行能力（ls/ps/top/df/free/uptime/ss），
//! 命令在目标服务器上通过 SSH 执行，直接返回输出，不走 execCommand 的风险分级与确认流。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde_json::Value;

use crate::handler::OpsServiceCmdHandler;
use crate::tools::{require_str, ToolBuildContext};

/// 执行器标识
const EXECUTOR_ID: &str = "opsServiceCmd";

/// 路径参数注入校验：禁 `;` `|` `` ` `` `$()` `>` `<` `"` 换行
fn validate_path_param(path: &str) -> Result<(), String> {
    for bad in [";", "|", "`", "$(", ">", "<", "\"", "\n", "\r"] {
        if path.contains(bad) {
            return Err(format!("路径含非法字符 {:?}", bad));
        }
    }
    Ok(())
}

/// 固定命令工具的公共执行逻辑：校验 serverId -> 调用 handler 执行
async fn exec_fixed_command(
    handler: &Arc<dyn OpsServiceCmdHandler>,
    arguments: &Value,
    command: &str,
) -> FunctionToolResult {
    let server_id = match require_str(arguments, "serverId", EXECUTOR_ID) {
        Ok(s) => s,
        Err(e) => return e,
    };
    match handler.exec_readonly_command(server_id, command) {
        Ok(text) => FunctionToolResult::success(text, EXECUTOR_ID),
        Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
    }
}

// ─── ls ─────────────────────────────────────────────────────

/// 列出远程目录内容
pub struct LsTool {
    handler: Arc<dyn OpsServiceCmdHandler>,
}

impl LsTool {
    pub fn new(handler: Arc<dyn OpsServiceCmdHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for LsTool {
    fn name(&self) -> &str {
        "ls"
    }

    fn description(&self) -> &str {
        "列出远程服务器指定目录的内容（ls -la），查看文件与子目录列表"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "serverId",
                "string",
                Some(true),
                "目标服务器 ID",
            ),
            FunctionToolParam::new(
                "path",
                "string",
                Some(false),
                "要列出的目录路径，默认 /",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let server_id = match require_str(&arguments, "serverId", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let path = arguments["path"].as_str().unwrap_or("/");
        if let Err(e) = validate_path_param(path) {
            return FunctionToolResult::failure(e, EXECUTOR_ID);
        }
        let cmd = format!("ls -la -- \"{}\"", path);
        match self.handler.exec_readonly_command(server_id, &cmd) {
            Ok(text) => FunctionToolResult::success(text, EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── ps ─────────────────────────────────────────────────────

/// 查看进程列表
pub struct PsTool {
    handler: Arc<dyn OpsServiceCmdHandler>,
}

impl PsTool {
    pub fn new(handler: Arc<dyn OpsServiceCmdHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for PsTool {
    fn name(&self) -> &str {
        "ps"
    }

    fn description(&self) -> &str {
        "查看远程服务器进程列表（按 CPU 占用降序，前 30 条）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "serverId",
            "string",
            Some(true),
            "目标服务器 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        exec_fixed_command(&self.handler, &arguments, "ps aux --sort=-%cpu | head -30").await
    }
}

// ─── top ────────────────────────────────────────────────────

/// 查看进程资源占用快照
pub struct TopTool {
    handler: Arc<dyn OpsServiceCmdHandler>,
}

impl TopTool {
    pub fn new(handler: Arc<dyn OpsServiceCmdHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for TopTool {
    fn name(&self) -> &str {
        "top"
    }

    fn description(&self) -> &str {
        "查看远程服务器进程资源占用快照（top 快照模式前 20 行）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "serverId",
            "string",
            Some(true),
            "目标服务器 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        exec_fixed_command(&self.handler, &arguments, "top -bn1 | head -20").await
    }
}

// ─── df ─────────────────────────────────────────────────────

/// 查看磁盘使用情况
pub struct DfTool {
    handler: Arc<dyn OpsServiceCmdHandler>,
}

impl DfTool {
    pub fn new(handler: Arc<dyn OpsServiceCmdHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for DfTool {
    fn name(&self) -> &str {
        "df"
    }

    fn description(&self) -> &str {
        "查看远程服务器各挂载点磁盘使用情况（df -h）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "serverId",
            "string",
            Some(true),
            "目标服务器 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        exec_fixed_command(&self.handler, &arguments, "df -h").await
    }
}

// ─── free ───────────────────────────────────────────────────

/// 查看内存使用情况
pub struct FreeTool {
    handler: Arc<dyn OpsServiceCmdHandler>,
}

impl FreeTool {
    pub fn new(handler: Arc<dyn OpsServiceCmdHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for FreeTool {
    fn name(&self) -> &str {
        "free"
    }

    fn description(&self) -> &str {
        "查看远程服务器内存与交换分区使用情况（free -h）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "serverId",
            "string",
            Some(true),
            "目标服务器 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        exec_fixed_command(&self.handler, &arguments, "free -h").await
    }
}

// ─── uptime ─────────────────────────────────────────────────

/// 查看系统运行时间与负载
pub struct UptimeTool {
    handler: Arc<dyn OpsServiceCmdHandler>,
}

impl UptimeTool {
    pub fn new(handler: Arc<dyn OpsServiceCmdHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for UptimeTool {
    fn name(&self) -> &str {
        "uptime"
    }

    fn description(&self) -> &str {
        "查看远程服务器运行时间与平均负载"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "serverId",
            "string",
            Some(true),
            "目标服务器 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        exec_fixed_command(&self.handler, &arguments, "uptime").await
    }
}

// ─── ss ─────────────────────────────────────────────────────

/// 查看网络监听端口
pub struct SsTool {
    handler: Arc<dyn OpsServiceCmdHandler>,
}

impl SsTool {
    pub fn new(handler: Arc<dyn OpsServiceCmdHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for SsTool {
    fn name(&self) -> &str {
        "ss"
    }

    fn description(&self) -> &str {
        "查看远程服务器 TCP 监听端口及所属进程（ss -tlnp）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "serverId",
            "string",
            Some(true),
            "目标服务器 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        exec_fixed_command(&self.handler, &arguments, "ss -tlnp").await
    }
}

// ─── 工具构建 ────────────────────────────────────────────────

/// 构建常用系统命令分类的全部工具；handler 缺失时返回空（分类由外层隐藏）
pub fn build_ops_service_cmd_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    match &ctx.ops_service_cmd_handler {
        Some(handler) => vec![
            Arc::new(LsTool::new(handler.clone())),
            Arc::new(PsTool::new(handler.clone())),
            Arc::new(TopTool::new(handler.clone())),
            Arc::new(DfTool::new(handler.clone())),
            Arc::new(FreeTool::new(handler.clone())),
            Arc::new(UptimeTool::new(handler.clone())),
            Arc::new(SsTool::new(handler.clone())),
        ],
        None => vec![],
    }
}
