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

pub use command::{GetCurrentConsoleOutputTool, RunCommandTool, StopCurrentCommandTool};
pub use file_query::{
    GetContentTreeTool, GetDirectoryTreeTool, GlobTool, GrepTool, ReadFileRangeTool,
    ReadPictureTool, SearchCodeTool,
};
pub use file_write::{
    DeleteDirectoryTool, DeleteFileTool, ReplaceFileContentTool, SetFileContentTool,
};
pub use key::GetSecretKeyListTool;

/// 本地工具执行器标识
const EXECUTOR_ID: &str = "local";

// ─── 工具构建函数 ────────────────────────────────────────────

/// 构建本地文件操作工具列表
///
/// 包含内容树、目录树、glob、grep、文件读取、代码搜索、文件写入、文件替换、文件删除、目录删除工具。
pub fn build_local_file_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    let h = ctx.local_tool_exec_handler.clone();
    let workspace = ctx.workspace.clone();
    vec![
        Arc::new(GetContentTreeTool::new(h.clone())),
        Arc::new(GetDirectoryTreeTool::new(h.clone(), workspace.clone())),
        Arc::new(GlobTool::new(h.clone(), workspace.clone())),
        Arc::new(GrepTool::new(h.clone(), workspace.clone())),
        Arc::new(ReadFileRangeTool::new(h.clone())),
        Arc::new(ReadPictureTool::new(h.clone())),
        Arc::new(SearchCodeTool::new(h.clone(), workspace.clone())),
        Arc::new(SetFileContentTool::new(h.clone())),
        Arc::new(ReplaceFileContentTool::new(h.clone())),
        Arc::new(DeleteFileTool::new(h.clone(), workspace.clone())),
        Arc::new(DeleteDirectoryTool::new(h.clone(), workspace.clone())),
    ]
}

/// 构建脚本执行工具列表
///
/// 包含命令执行、控制台输出获取、命令停止工具。
pub fn build_script_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    let h = ctx.local_tool_exec_handler.clone();
    vec![
        Arc::new(RunCommandTool::new(
            h.clone(),
            ctx.command_safety_judge.clone(),
        )),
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
