//! 工具执行处理器模块
//!
//! 对应 Java: `handler/tool/` 包
//!
//! 本地文件/脚本执行等工具已随非运维功能移除，
//! 仅保留主智能体背景知识检索（[`crate::agent::ChatAgent`] 前置检索）
//! 所需的工作空间语义搜索接口。

use serde::{Deserialize, Serialize};

// ─── 本地工具执行处理器 ──────────────────────────────────────

/// 本地工具执行处理器
///
/// 对应 Java: `ToolLocalExecHandler` / `AbstractLocalToolExecHandler`
///
/// 原本地文件操作、命令执行等能力已随本地工具整体移除；
/// 当前仅保留工作空间语义搜索，供主智能体收到用户问题后的
/// 背景知识前置检索（`ChatAgent::build_background_knowledge`）使用。
pub trait ToolLocalExecHandler: Send + Sync {
    /// 代码语义搜索
    ///
    /// 对应 Java: `CodeSearchService`
    ///
    /// # 参数
    /// - `query` - 搜索查询
    /// - `path` - 搜索路径
    ///
    /// # 返回
    /// 代码搜索结果列表
    fn search_code(&self, query: &str, path: &str) -> Vec<CodeSearchResult>;
}

/// 代码语义搜索结果
///
/// 对应 Java: `CodeSearchService` 的搜索结果项。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodeSearchResult {
    /// 匹配的文件路径
    pub file_path: String,
    /// 匹配起始行号
    pub line_start: usize,
    /// 匹配结束行号
    pub line_end: usize,
    /// 相关性得分
    pub score: f32,
    /// 代码片段
    pub snippet: String,
}
