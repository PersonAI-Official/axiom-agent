//! 代码知识图谱工具模块
//!
//! 提供代码符号检索与索引构建能力，
//! 由 `CodeGraphHandler` 注入实现（src-tauri 侧基于 `code_graph_*` 存储）。
//! handler 缺失时 build 返回空，分类由外层隐藏。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde_json::Value;

use crate::handler::{CodeGraphHandler, CodeGraphSymbolVo};
use crate::tools::ToolBuildContext;

/// 工具结果 executor_id（分类级标识，对齐 graph 分类惯例）
const EXECUTOR_ID: &str = "codeGraph";

/// `codeSearchSymbols` 默认返回条数
const DEFAULT_SEARCH_LIMIT: usize = 20;

/// 从 JSON 参数中提取可选字符串字段
fn get_str(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

/// 从 JSON 参数中提取必填字符串字段，缺失时返回错误结果
fn require_str(args: &Value, key: &str) -> Result<String, FunctionToolResult> {
    match get_str(args, key) {
        Some(v) => Ok(v),
        None => Err(FunctionToolResult::failure(
            format!("缺少必填参数: {}", key),
            EXECUTOR_ID,
        )),
    }
}

/// 格式化单个符号为模型可读的文本行
fn format_symbol(s: &CodeGraphSymbolVo) -> String {
    let mut out = format!(
        "- id: {}\n  type: {}\n  name: {}\n  qualifiedName: {}\n  filePath: {}\n  lines: {}-{}",
        s.id, s.symbol_type, s.name, s.qualified_name, s.file_path, s.start_line, s.end_line
    );
    if let Some(sig) = &s.signature {
        out.push_str(&format!("\n  signature: {}", sig));
    }
    if let Some(doc) = &s.doc {
        out.push_str(&format!("\n  doc: {}", doc));
    }
    out
}

// ─── codeSearchSymbols 工具 ──────────────────────────────────

/// 符号级代码检索工具（Phase 1 仅 FTS；vec/RRF 混合检索为 Phase 2）
pub struct CodeSearchSymbolsTool {
    handler: Arc<dyn CodeGraphHandler>,
    workspace_id: String,
}

impl CodeSearchSymbolsTool {
    pub fn new(handler: Arc<dyn CodeGraphHandler>, workspace_id: String) -> Self {
        Self {
            handler,
            workspace_id,
        }
    }
}

#[async_trait::async_trait]
impl FunctionTool for CodeSearchSymbolsTool {
    fn name(&self) -> &str {
        "codeSearchSymbols"
    }

    fn description(&self) -> &str {
        "符号级代码检索：按关键词搜索代码知识图谱中的函数/类/方法等符号（匹配名称、全限定名、签名、文档）；已知符号大致名称、需要定位定义位置与签名时使用，模糊文本搜索请用 searchCode"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("query", "string", Some(true), "检索关键词（符号名/全限定名/签名/文档）"),
            FunctionToolParam::new(
                "symbolType",
                "string",
                Some(false),
                "符号类型过滤：file/module/class/function/method/field",
            ),
            FunctionToolParam::new(
                "limit",
                "number",
                Some(false),
                "返回结果数量上限，默认 20",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let query = match require_str(&arguments, "query") {
            Ok(v) => v,
            Err(r) => return r,
        };
        let symbol_type = get_str(&arguments, "symbolType");
        let limit = arguments["limit"]
            .as_u64()
            .map(|v| v as usize)
            .filter(|v| *v > 0)
            .unwrap_or(DEFAULT_SEARCH_LIMIT);

        let results = self.handler.search_symbols_fts(
            &self.workspace_id,
            &query,
            symbol_type.as_deref(),
            limit,
        );

        if results.is_empty() {
            return FunctionToolResult::success(
                "未找到匹配的代码符号。当前工作区可能尚未建立代码索引，可先用 codeRebuildGraph 构建代码知识图谱后再检索"
                    .to_string(),
                EXECUTOR_ID,
            );
        }

        let mut output = format!("找到 {} 个代码符号:\n", results.len());
        for s in &results {
            output.push_str(&format_symbol(s));
            output.push('\n');
        }
        FunctionToolResult::success(output, EXECUTOR_ID)
    }
}

// ─── codeGetSymbol 工具 ──────────────────────────────────────

/// 按 ID 获取符号详情工具
pub struct CodeGetSymbolTool {
    handler: Arc<dyn CodeGraphHandler>,
    workspace_id: String,
}

impl CodeGetSymbolTool {
    pub fn new(handler: Arc<dyn CodeGraphHandler>, workspace_id: String) -> Self {
        Self {
            handler,
            workspace_id,
        }
    }
}

#[async_trait::async_trait]
impl FunctionTool for CodeGetSymbolTool {
    fn name(&self) -> &str {
        "codeGetSymbol"
    }

    fn description(&self) -> &str {
        "根据符号 ID 获取符号详情（含签名、文档、源位置）；codeSearchSymbols 返回符号 ID 后查看完整信息时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "symbolId",
            "string",
            Some(true),
            "符号 ID（来自 codeSearchSymbols / codeGetFileSymbols 的返回）",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let symbol_id = match require_str(&arguments, "symbolId") {
            Ok(v) => v,
            Err(r) => return r,
        };

        match self.handler.get_symbol(&self.workspace_id, &symbol_id) {
            Some(s) => FunctionToolResult::success(format_symbol(&s), EXECUTOR_ID),
            None => FunctionToolResult::failure(
                format!("符号不存在: {}", symbol_id),
                EXECUTOR_ID,
            ),
        }
    }
}

// ─── codeGetFileSymbols 工具 ─────────────────────────────────

/// 获取文件内符号列表工具
pub struct CodeGetFileSymbolsTool {
    handler: Arc<dyn CodeGraphHandler>,
    workspace_id: String,
}

impl CodeGetFileSymbolsTool {
    pub fn new(handler: Arc<dyn CodeGraphHandler>, workspace_id: String) -> Self {
        Self {
            handler,
            workspace_id,
        }
    }
}

#[async_trait::async_trait]
impl FunctionTool for CodeGetFileSymbolsTool {
    fn name(&self) -> &str {
        "codeGetFileSymbols"
    }

    fn description(&self) -> &str {
        "获取指定文件内的全部代码符号（按行号有序输出，含类型/名称/签名/行范围）；快速了解文件结构、定位函数或类定义时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "filePath",
            "string",
            Some(true),
            "文件路径（相对工作区，如 src/main.rs）",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let file_path = match require_str(&arguments, "filePath") {
            Ok(v) => v,
            Err(r) => return r,
        };

        let mut symbols = self.handler.get_file_symbols(&self.workspace_id, &file_path);

        if symbols.is_empty() {
            return FunctionToolResult::success(
                format!(
                    "文件 {} 无已索引的代码符号。该工作区可能尚未建立代码索引，或该文件不在索引范围内",
                    file_path
                ),
                EXECUTOR_ID,
            );
        }

        symbols.sort_by_key(|s| (s.start_line, s.end_line));

        let mut output = format!("文件 {} 共 {} 个符号（按行号有序）:\n", file_path, symbols.len());
        for s in &symbols {
            output.push_str(&format_symbol(s));
            output.push('\n');
        }
        FunctionToolResult::success(output, EXECUTOR_ID)
    }
}

// ─── codeRebuildGraph 工具 ───────────────────────────────────

/// 重建代码知识图谱工具
pub struct CodeRebuildGraphTool {
    handler: Arc<dyn CodeGraphHandler>,
    workspace_id: String,
}

impl CodeRebuildGraphTool {
    pub fn new(handler: Arc<dyn CodeGraphHandler>, workspace_id: String) -> Self {
        Self {
            handler,
            workspace_id,
        }
    }
}

#[async_trait::async_trait]
impl FunctionTool for CodeRebuildGraphTool {
    fn name(&self) -> &str {
        "codeRebuildGraph"
    }

    fn description(&self) -> &str {
        "重新生成代码知识图谱：清空并全量重建当前工作区的代码索引，用户要求重建/重新生成 codegraph 时使用；耗时操作"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "workspaceId",
            "string",
            Some(false),
            "工作区 ID，缺省为当前工作区",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let workspace_id =
            get_str(&arguments, "workspaceId").unwrap_or_else(|| self.workspace_id.clone());

        match self.handler.rebuild_graph(&workspace_id) {
            Ok(()) => FunctionToolResult::success(
                format!(
                    "已触发工作区 {} 的代码知识图谱全量重建，索引在后台异步构建，完成后即可使用符号检索",
                    workspace_id
                ),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(
                format!("触发代码知识图谱重建失败: {}", e),
                EXECUTOR_ID,
            ),
        }
    }
}

// ─── 工具构建 ────────────────────────────────────────────────

/// 构建代码图谱分类的全部工具；handler 缺失时返回空（分类由外层隐藏）
pub fn build_code_graph_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    match &ctx.code_graph_handler {
        Some(handler) => vec![
            Arc::new(CodeSearchSymbolsTool::new(
                handler.clone(),
                ctx.workspace_id.clone(),
            )),
            Arc::new(CodeGetSymbolTool::new(
                handler.clone(),
                ctx.workspace_id.clone(),
            )),
            Arc::new(CodeGetFileSymbolsTool::new(
                handler.clone(),
                ctx.workspace_id.clone(),
            )),
            Arc::new(CodeRebuildGraphTool::new(
                handler.clone(),
                ctx.workspace_id.clone(),
            )),
        ],
        None => vec![],
    }
}
