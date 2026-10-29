//! 本地工具实现模块
//!
//! 对应 Java: `chatagent/agent/tools/local/` 包
//!
//! 包含本地文件操作、脚本执行、密钥列表等工具实现，
//! 委托 [`ToolLocalExecHandler`] 执行具体操作。

use std::sync::Arc;

use crab_chatmodel::FunctionTool;

use crate::tools::ToolBuildContext;

mod command;
mod file_query;
mod file_write;
mod key;

pub use command::{
    GetCurrentConsoleOutputTool, RunCommandTool, StopCurrentCommandTool, WaitCurrentCommandTool,
};
pub use file_query::{
    GetContentTreeTool, GetDirectoryTreeTool, GetFileStatTool, GlobTool, GrepTool,
    ReadFileRangeTool, ReadPictureTool, RecognizeImageTool, SearchCodeTool,
};
pub use file_write::{
    CopyFileTool, CreateFileTool, DeleteDirectoryTool, DeleteFileTool, EditFileByReplaceTool,
    MoveFileTool, RegexReplaceTool, SetFileContentTool,
};
pub use key::GetSecretKeyListTool;

/// 本地工具执行器标识
const EXECUTOR_ID: &str = "local";

// ─── 工具构建函数 ────────────────────────────────────────────

/// 构建本地文件读取/搜索工具列表
///
/// 包含内容树、目录树、localGlob、localGrep、文件读取、图片读取、代码搜索工具。
pub fn build_local_file_read_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    let h = ctx.local_tool_exec_handler.clone();
    let workspace = ctx.workspace.clone();
    vec![
        Arc::new(GetContentTreeTool::new(h.clone())),
        Arc::new(GetDirectoryTreeTool::new(h.clone(), workspace.clone())),
        Arc::new(GlobTool::new(h.clone(), workspace.clone())),
        Arc::new(GrepTool::new(h.clone(), workspace.clone())),
        Arc::new(ReadFileRangeTool::new(h.clone())),
        Arc::new(ReadPictureTool::new(h.clone())),
        Arc::new(RecognizeImageTool::new(h.clone(), ctx.chat_ai_model_config.clone())),
        Arc::new(SearchCodeTool::new(h.clone(), workspace.clone())),
        Arc::new(GetFileStatTool::new(h.clone())),
    ]
}

/// 构建本地文件写入/删除工具列表
///
/// 包含文件创建、整文件覆盖、精确匹配编辑、正则替换、删除、移动、复制工具。
pub fn build_local_file_write_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    let h = ctx.local_tool_exec_handler.clone();
    let workspace = ctx.workspace.clone();
    vec![
        Arc::new(CreateFileTool::new(h.clone())),
        Arc::new(SetFileContentTool::new(h.clone())),
        Arc::new(EditFileByReplaceTool::new(h.clone())),
        Arc::new(RegexReplaceTool::new(h.clone())),
        Arc::new(DeleteFileTool::new(h.clone(), workspace.clone())),
        Arc::new(DeleteDirectoryTool::new(h.clone(), workspace.clone())),
        Arc::new(MoveFileTool::new(h.clone())),
        Arc::new(CopyFileTool::new(h.clone())),
    ]
}

/// 构建脚本执行工具列表
///
/// 包含命令执行、后台命令等待、控制台输出获取、命令停止工具。
pub fn build_script_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    let h = ctx.local_tool_exec_handler.clone();
    let exec_permission = ctx
        .tool_permissions
        .get("localRunCommand")
        .cloned()
        .unwrap_or_else(|| "ALLOW".to_string());
    vec![
        Arc::new(RunCommandTool::new(h.clone(), ctx.chat_ai_model_config.clone(), exec_permission)),
        Arc::new(WaitCurrentCommandTool::new(h.clone())),
        Arc::new(GetCurrentConsoleOutputTool::new(h.clone())),
        Arc::new(StopCurrentCommandTool::new(h.clone())),
    ]
}

/// 构建密钥列表工具列表
///
/// 包含密钥列表获取工具。
pub fn build_key_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    let h = ctx.local_tool_exec_handler.clone();
    vec![Arc::new(GetSecretKeyListTool::new(h.clone()))]
}
