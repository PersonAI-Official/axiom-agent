//! 远程备份管理工具模块（运维模式）
//!
//! 对应设计文档 §5.2.5。备份数据由 4.6 的自动备份产生；
//! 恢复操作的人工确认流与审计在 src-tauri 侧 handler 实现内部完成。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde::Serialize;
use serde_json::Value;

use crate::handler::OpsBackupHandler;
use crate::tools::{require_str, ToolBuildContext};

/// 执行器标识
const EXECUTOR_ID: &str = "opsBackup";

/// `remoteGetBackupContent` 单次返回行数上限（对齐 `localReadFileRange` 约定）
const MAX_CONTENT_LINES: usize = 200;

fn to_json_text<T: Serialize>(v: &T) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|e| format!("序列化失败: {}", e))
}

/// 校验 version 参数（仅 old/new），非法时返回失败结果
fn check_version(version: Option<&str>) -> Result<&str, FunctionToolResult> {
    match version {
        Some(v @ ("old" | "new")) => Ok(v),
        _ => Err(FunctionToolResult::failure(
            "error: version 参数非法或缺失，仅支持 old（变更前）或 new（变更后）",
            EXECUTOR_ID,
        )),
    }
}

// ─── remoteListBackups ───────────────────────────────────────

/// 查询远程文件备份历史工具
pub struct ListRemoteBackupsTool {
    handler: Arc<dyn OpsBackupHandler>,
}

impl ListRemoteBackupsTool {
    pub fn new(handler: Arc<dyn OpsBackupHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ListRemoteBackupsTool {
    fn name(&self) -> &str {
        "remoteListBackups"
    }

    fn description(&self) -> &str {
        "查询远程文件备份历史（变更类型/时间/累计修改次数）；回答「这个文件之前改过吗、改过几次」类问题时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("serverId", "string", Some(false), "按服务器过滤"),
            FunctionToolParam::new("filePath", "string", Some(false), "按远程路径子串过滤"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let server_id = arguments["serverId"].as_str();
        let file_path = arguments["filePath"].as_str();

        match self.handler.list_remote_backups(server_id, file_path) {
            Ok(entries) if entries.is_empty() => {
                FunctionToolResult::success("无远程备份记录", EXECUTOR_ID)
            }
            Ok(entries) => FunctionToolResult::success(to_json_text(&entries), EXECUTOR_ID),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── remoteGetBackupContent ──────────────────────────────────

/// 读取远程备份版本内容工具
pub struct GetRemoteBackupContentTool {
    handler: Arc<dyn OpsBackupHandler>,
}

impl GetRemoteBackupContentTool {
    pub fn new(handler: Arc<dyn OpsBackupHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GetRemoteBackupContentTool {
    fn name(&self) -> &str {
        "remoteGetBackupContent"
    }

    fn description(&self) -> &str {
        "读取指定备份版本的内容（old = 变更前，new = 变更后；超过 200 行截断）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "fileUuid",
                "string",
                Some(true),
                "备份条目 ID（来自 remoteListBackups）",
            ),
            FunctionToolParam::new(
                "version",
                "string",
                Some(true),
                "old / new",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let file_uuid = match require_str(&arguments, "fileUuid", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let version = match check_version(arguments["version"].as_str()) {
            Ok(v) => v,
            Err(e) => return e,
        };

        match self.handler.get_remote_backup_content(file_uuid, version) {
            Ok(content) => {
                let lines: Vec<&str> = content.lines().collect();
                if lines.len() > MAX_CONTENT_LINES {
                    let mut output = lines[..MAX_CONTENT_LINES].join("\n");
                    output.push_str(&format!(
                        "\n... 共 {} 行，已截断（仅显示前 {} 行）",
                        lines.len(),
                        MAX_CONTENT_LINES
                    ));
                    FunctionToolResult::success(output, EXECUTOR_ID)
                } else {
                    FunctionToolResult::success(content, EXECUTOR_ID)
                }
            }
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── remoteRestoreBackup ─────────────────────────────────────

/// 恢复远程备份工具
pub struct RestoreRemoteBackupTool {
    handler: Arc<dyn OpsBackupHandler>,
}

impl RestoreRemoteBackupTool {
    pub fn new(handler: Arc<dyn OpsBackupHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for RestoreRemoteBackupTool {
    fn name(&self) -> &str {
        "remoteRestoreBackup"
    }

    fn description(&self) -> &str {
        "将备份版本恢复写回来源服务器的原路径；恢复前先把远程当前内容再备份一次（保证可逆）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("fileUuid", "string", Some(true), "备份条目 ID"),
            FunctionToolParam::new(
                "version",
                "string",
                Some(true),
                "要恢复的版本，old / new",
            ),
            FunctionToolParam::new(
                "intent",
                "string",
                Some(true),
                "恢复意图说明，写入审计与确认卡片",
            ),
        ]
    }

    async fn enrich_start_args(&self, arguments: &Value) -> Option<Value> {
        // 用与执行路径一致的判定器预评估风险（实现方解析备份条目后按语义化工具命令
        // 判定，与执行路径共享判定缓存），随 TOOL_CALL_START 推送并供引擎按 confirmLevel 门槛判定
        let file_uuid = arguments["fileUuid"].as_str()?;
        let version = arguments["version"].as_str().unwrap_or("");
        let intent = arguments["intent"].as_str().unwrap_or("");
        let verdict = self.handler.assess_restore_risk(file_uuid, version, intent);
        Some(serde_json::json!({
            "riskLevel": verdict.level,
            "riskLevelDesc": verdict.explanation,
            "riskImpact": verdict.impact,
        }))
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let file_uuid = match require_str(&arguments, "fileUuid", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };
        let version = match check_version(arguments["version"].as_str()) {
            Ok(v) => v,
            Err(e) => return e,
        };
        let intent = match require_str(&arguments, "intent", EXECUTOR_ID) {
            Ok(s) => s,
            Err(e) => return e,
        };

        match self.handler.restore_remote_backup(file_uuid, version, intent) {
            Ok(()) => FunctionToolResult::success(
                "恢复成功（恢复前已再次备份远程当前内容，可二次撤销）".to_string(),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(e, EXECUTOR_ID),
        }
    }
}

// ─── 工具构建 ────────────────────────────────────────────────

/// 构建远程备份管理分类的全部工具；handler 缺失时返回空（分类由外层隐藏）
pub fn build_ops_backup_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    match &ctx.ops_backup_handler {
        Some(handler) => vec![
            Arc::new(ListRemoteBackupsTool::new(handler.clone())),
            Arc::new(GetRemoteBackupContentTool::new(handler.clone())),
            Arc::new(RestoreRemoteBackupTool::new(handler.clone())),
        ],
        None => vec![],
    }
}
