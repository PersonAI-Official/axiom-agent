//! 记忆图谱工具模块
//!
//! 对应 Java: `chatagent/agent/tools/graph/` 包
//!
//! 提供记忆图谱的只读检索工具：节点检索、按 ID 查看节点详情/内容/子节点列表、
//! 对话摘要原文回溯。图谱写入由记忆系统内部维护链直接走 handler 完成，不对模型开放工具。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde_json::Value;

use crate::handler::memory::GraphQueryDto;
use crate::handler::{EmbeddingProvider, MemoryGraphHandler, MemoryOriHandler};
use crate::tools::ToolBuildContext;
use crate::util::memory_text;

const READ_EXECUTOR_ID: &str = "graphRead";
const RAW_MEMORY_CHAR_BUDGET: usize = 6000;

// ─── 参数提取辅助函数 ────────────────────────────────────────

/// 从 JSON 参数中提取可选字符串字段
fn get_str(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

/// 从 JSON 参数中提取必填字符串字段，缺失时返回错误结果
fn require_str(args: &Value, key: &str, executor_id: &str) -> Result<String, FunctionToolResult> {
    match get_str(args, key) {
        Some(v) => Ok(v),
        None => Err(FunctionToolResult::failure(
            format!("缺少必填参数: {}", key),
            executor_id,
        )),
    }
}

// ─── 读取工具 ────────────────────────────────────────────────

/// 混合检索图谱节点（分词检索 + 向量检索）
pub struct GraphQueryTool {
    handler: Arc<dyn MemoryGraphHandler>,
    embedding_provider: Option<Arc<dyn EmbeddingProvider>>,
}

#[async_trait::async_trait]
impl FunctionTool for GraphQueryTool {
    fn name(&self) -> &str {
        "graphQuery"
    }

    fn description(&self) -> &str {
        "混合检索（分词+向量）长期记忆知识图谱中的节点，回忆与当前任务相关的历史信息"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("query", "string", Some(true), "检索关键词"),
            FunctionToolParam::new(
                "parentNodeId",
                "string",
                Some(false),
                "父节点 ID，传入则只检索该节点的子节点",
            ),
            FunctionToolParam::new(
                "expandNeighbors",
                "boolean",
                Some(false),
                "是否对每个命中节点扩展同父节点的 ±1 相邻兄弟节点；当命中摘要的内容可能不完整、需要前后时间相邻的对话摘要作为上下文时开启（默认 false）",
            ),
            FunctionToolParam::new(
                "asOf",
                "string",
                Some(false),
                "时间点查询（RFC3339，如 2026-07-24T00:00:00+00:00），传入则只返回该时间点有效（未失效）的节点，用于回溯历史事实",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let query = match require_str(&arguments, "query", READ_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let parent_id = get_str(&arguments, "parentNodeId");
        let expand_neighbors = arguments
            .get("expandNeighbors")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        // 生成查询向量供 query_nodes 向量召回使用；embed 失败降级为纯 FTS
        let query_embedding = match &self.embedding_provider {
            Some(provider) => match provider.embed(&query).await {
                Ok(v) => Some(v),
                Err(e) => {
                    tracing::warn!("查询向量生成失败，降级为纯 FTS 检索: {}", e);
                    None
                }
            },
            None => None,
        };

        let dto = GraphQueryDto {
            parent_id,
            query: Some(query),
            query_embedding,
            limit: None,
            expand_neighbors: Some(expand_neighbors),
            include_expired: None,
            as_of: get_str(&arguments, "asOf"),
        };
        let results = self.handler.query_nodes(&dto);

        if results.is_empty() {
            return FunctionToolResult::success(
                "未找到匹配的图谱节点".to_string(),
                READ_EXECUTOR_ID,
            );
        }

        let mut output = format!("找到 {} 个图谱节点:\n", results.len());
        for node in &results {
            output.push_str(&format!(
                "- id: {}\n  name: {}\n  type: {}\n  content: {}\n",
                node.id, node.name, node.r#type, node.content
            ));
        }
        FunctionToolResult::success(output, READ_EXECUTOR_ID)
    }
}

/// 根据 ID 获取图谱节点详情
pub struct GraphGetNodeByIdTool {
    handler: Arc<dyn MemoryGraphHandler>,
}

#[async_trait::async_trait]
impl FunctionTool for GraphGetNodeByIdTool {
    fn name(&self) -> &str {
        "graphGetNodeById"
    }

    fn description(&self) -> &str {
        "根据 ID 获取长期记忆中的节点详情，查看某条历史记忆的完整信息"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "nodeId",
            "string",
            Some(true),
            "节点 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let node_id = match require_str(&arguments, "nodeId", READ_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        match self.handler.get_node_by_id(&node_id) {
            Some(node) => {
                let output = format!(
                    "id: {}\nname: {}\ntype: {}\ncontent: {}\nparent_id: {}",
                    node.id,
                    node.name,
                    node.r#type,
                    node.content,
                    node.parent_id.unwrap_or_default()
                );
                FunctionToolResult::success(output, READ_EXECUTOR_ID)
            }
            None => FunctionToolResult::failure(
                format!("未找到图谱节点，ID: {}", node_id),
                READ_EXECUTOR_ID,
            ),
        }
    }
}

/// 根据 ID 获取节点内容字段
pub struct GraphGetNodeContentByIdTool {
    handler: Arc<dyn MemoryGraphHandler>,
}

#[async_trait::async_trait]
impl FunctionTool for GraphGetNodeContentByIdTool {
    fn name(&self) -> &str {
        "graphGetNodeContentById"
    }

    fn description(&self) -> &str {
        "根据 ID 获取长期记忆节点的内容字段，快速查看某条记忆的具体内容"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "nodeId",
            "string",
            Some(true),
            "节点 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let node_id = match require_str(&arguments, "nodeId", READ_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        match self.handler.get_node_by_id(&node_id) {
            Some(node) => FunctionToolResult::success(node.content, READ_EXECUTOR_ID),
            None => FunctionToolResult::failure(
                format!("未找到图谱节点，ID: {}", node_id),
                READ_EXECUTOR_ID,
            ),
        }
    }
}

/// 获取直接子节点列表
pub struct GraphGetChildNodeListTool {
    handler: Arc<dyn MemoryGraphHandler>,
}

#[async_trait::async_trait]
impl FunctionTool for GraphGetChildNodeListTool {
    fn name(&self) -> &str {
        "graphGetChildNodeList"
    }

    fn description(&self) -> &str {
        "获取长期记忆中某节点的直接子节点列表，浏览分类下的子记忆"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "nodeId",
            "string",
            Some(true),
            "父节点 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let node_id = match require_str(&arguments, "nodeId", READ_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let dto = GraphQueryDto {
            parent_id: Some(node_id),
            query: None,
            query_embedding: None,
            limit: None,
            expand_neighbors: None,
            include_expired: None,
            as_of: None,
        };
        let results = self.handler.query_nodes(&dto);
        if results.is_empty() {
            return FunctionToolResult::success(
                "该节点没有子节点".to_string(),
                READ_EXECUTOR_ID,
            );
        }
        let mut output = format!("找到 {} 个子节点:\n", results.len());
        for node in &results {
            output.push_str(&format!(
                "- id: {}\n  name: {}\n  type: {}\n",
                node.id, node.name, node.r#type
            ));
        }
        FunctionToolResult::success(output, READ_EXECUTOR_ID)
    }
}

/// 回溯对话摘要节点对应的原文记录
pub struct GraphGetRawMemoryTool {
    graph_handler: Arc<dyn MemoryGraphHandler>,
    ori_handler: Option<Arc<dyn MemoryOriHandler>>,
}

#[async_trait::async_trait]
impl FunctionTool for GraphGetRawMemoryTool {
    fn name(&self) -> &str {
        "graphGetRawMemory"
    }

    fn description(&self) -> &str {
        "根据节点 ID 拉取对话摘要节点对应的原始对话记录（摘要的原文回溯）；当摘要内容不够详细、需要核对原文细节时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "nodeId",
            "string",
            Some(true),
            "对话摘要节点 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let node_id = match require_str(&arguments, "nodeId", READ_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let node = match self.graph_handler.get_node_by_id(&node_id) {
            Some(n) => n,
            None => {
                return FunctionToolResult::failure(
                    format!("未找到图谱节点，ID: {}", node_id),
                    READ_EXECUTOR_ID,
                )
            }
        };
        let source_ref = node.source_ref.unwrap_or_default();
        let record_ids = memory_text::parse_raw_source_ref(&source_ref);
        if record_ids.is_empty() {
            return FunctionToolResult::success(
                "该节点没有关联的原文记录（可能不是对话摘要节点，或摘要生成于原文回溯功能上线前）".to_string(),
                READ_EXECUTOR_ID,
            );
        }
        let Some(ori_handler) = &self.ori_handler else {
            return FunctionToolResult::failure(
                "原始记忆处理器不可用，无法拉取原文".to_string(),
                READ_EXECUTOR_ID,
            );
        };
        let records = ori_handler.get_by_ids(&record_ids);
        if records.is_empty() {
            return FunctionToolResult::success(
                "未找到对应的原文记录（可能已被清理）".to_string(),
                READ_EXECUTOR_ID,
            );
        }

        let mut output = format!("该摘要节点关联 {} 条原文记录:\n", records.len());
        let mut truncated = false;
        for record in &records {
            let block = format!(
                "- [{}] {}：{}\n",
                record.create_time.format("%Y-%m-%d %H:%M"),
                record.role,
                record.content
            );
            if output.chars().count() + block.chars().count() > RAW_MEMORY_CHAR_BUDGET {
                truncated = true;
                break;
            }
            output.push_str(&block);
        }
        if truncated {
            output.push_str(memory_text::RAW_MEMORY_TRUNCATED_HINT);
        }
        FunctionToolResult::success(output, READ_EXECUTOR_ID)
    }
}

// ─── 工具构建函数 ────────────────────────────────────────────

/// 构建图谱读取工具
///
/// 对应 Java: `GraphReadToolCategory`
pub fn build_read_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    let h = ctx.memory_graph_handler.clone();
    let emb = ctx.embedding_provider.clone();
    vec![
        Arc::new(GraphQueryTool {
            handler: h.clone(),
            embedding_provider: emb,
        }),
        Arc::new(GraphGetNodeByIdTool { handler: h.clone() }),
        Arc::new(GraphGetNodeContentByIdTool { handler: h.clone() }),
        Arc::new(GraphGetChildNodeListTool { handler: h.clone() }),
        Arc::new(GraphGetRawMemoryTool {
            graph_handler: h,
            ori_handler: ctx.memory_ori_handler.clone(),
        }),
    ]
}
