//! 代码知识图谱处理器模块
//!
//! 定义 [`CodeGraphHandler`] trait 与对外 DTO，
//! 由上层模块（如 src-tauri）基于 `code_graph_*` 存储实现并注入，
//! 为 codeGraph 工具分类提供符号检索与索引构建能力。

use serde::{Deserialize, Serialize};

/// 代码知识图谱符号视图对象
///
/// 对应 `CodeGraphSymbolPo` 的对外契约类型（camelCase 序列化，
/// 不含 `embedding`/`ftsContent` 等内部字段），供智能体工具返回给模型。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeGraphSymbolVo {
    /// 符号唯一标识（确定性哈希）
    pub id: String,
    /// 所属文件路径（相对 workspace）
    pub file_path: String,
    /// 符号类型：file/module/class/function/method/field
    pub symbol_type: String,
    /// 符号短名
    pub name: String,
    /// 全限定名（含模块/类路径）
    pub qualified_name: String,
    /// 起始行号
    pub start_line: i64,
    /// 结束行号
    pub end_line: i64,
    /// 函数签名 / 类声明头
    pub signature: Option<String>,
    /// 文档注释
    pub doc: Option<String>,
}

/// 代码知识图谱处理器
///
/// 提供代码符号检索与索引构建能力，
/// 由上层模块（如 src-tauri）基于 `code_graph_*` mapper 实现并注入。
pub trait CodeGraphHandler: Send + Sync {
    /// 全文检索代码符号（FTS）
    ///
    /// # 参数
    /// - `workspace_id` - 工作空间 ID
    /// - `query` - 检索关键词（匹配符号名/全限定名/签名/文档）
    /// - `symbol_type` - 符号类型过滤（可选，如 function/class/method）
    /// - `limit` - 返回结果数量上限
    ///
    /// # 返回
    /// 匹配的符号列表
    fn search_symbols_fts(
        &self,
        workspace_id: &str,
        query: &str,
        symbol_type: Option<&str>,
        limit: usize,
    ) -> Vec<CodeGraphSymbolVo>;

    /// 按符号 ID 获取符号详情
    ///
    /// # 参数
    /// - `workspace_id` - 工作空间 ID
    /// - `symbol_id` - 符号 ID
    ///
    /// # 返回
    /// 符号详情，未找到时返回 None
    fn get_symbol(&self, workspace_id: &str, symbol_id: &str) -> Option<CodeGraphSymbolVo>;

    /// 获取指定文件内的全部符号
    ///
    /// # 参数
    /// - `workspace_id` - 工作空间 ID
    /// - `file_path` - 文件路径（相对 workspace）
    ///
    /// # 返回
    /// 该文件的符号列表（按行号有序）
    fn get_file_symbols(&self, workspace_id: &str, file_path: &str) -> Vec<CodeGraphSymbolVo>;

    /// 触发全量重建代码图谱
    ///
    /// 清空并全量重建指定工作区的代码索引。
    /// 异步派发、立即返回；实现方负责同一 workspace 的并发互斥。
    ///
    /// # 参数
    /// - `workspace_id` - 工作空间 ID
    fn rebuild_graph(&self, workspace_id: &str) -> Result<(), String>;

    /// 触发增量索引
    ///
    /// 只处理 dirty/变更/删除的文件，不清空已有图谱。
    /// 异步派发、立即返回；实现方负责同一 workspace 的并发互斥。
    ///
    /// # 参数
    /// - `workspace_id` - 工作空间 ID
    fn index_workspace(&self, workspace_id: &str) -> Result<(), String>;
}
