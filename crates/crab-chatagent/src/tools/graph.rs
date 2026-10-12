//! 记忆图谱工具模块
//!
//! 对应 Java: `chatagent/agent/tools/graph/` 包
//!
//! 提供记忆图谱的读取和写入工具，包括图谱节点的增删改查、边的增删、节点检索等操作。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde_json::Value;

use crate::handler::memory::{
    GraphEdgeSaveDto, GraphNodeSaveDto, GraphNodeUpdateDto, GraphQueryDto, GraphNodeVo,
};
use crate::handler::{EmbeddingProvider, MemoryGraphHandler, MemoryOriHandler};
use crate::tools::{SessionMemoryScope, ToolBuildContext};
use crate::util::memory_text;

const READ_EXECUTOR_ID: &str = "graphRead";
const WRITE_EXECUTOR_ID: &str = "graphWrite";
const RAW_MEMORY_CHAR_BUDGET: usize = 6000;
const GRAPH_QUERY_CHAR_BUDGET: usize = 6000;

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
    /// 会话记忆范围（可选）：命中节点按当前会话资源做出处标注
    session_scope: Option<Arc<SessionMemoryScope>>,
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
            server_ids: self.session_scope.as_ref().map(|s| s.server_ids.clone()),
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
                node.id,
                node.name,
                node.r#type,
                node.content
            ));
            output.push_str(&scope_annotation(node, self.session_scope.as_deref()));
            if node.valid_to.is_some() {
                output.push_str("  status: 已失效（已被替代，内容仅供历史参考）\n");
            }
        }
        FunctionToolResult::success(
            memory_text::truncate_with_hint(
                &output,
                GRAPH_QUERY_CHAR_BUDGET,
                memory_text::QUERY_RESULT_TRUNCATED_HINT,
            ),
            READ_EXECUTOR_ID,
        )
    }
}

/// 按当前会话资源为命中节点生成出处标注行
///
/// - 本机记忆：节点出处与当前会话资源相交；
/// - 通用记忆：节点未绑定资源（含全局经验/画像）；
/// - 跨机记忆：节点出处属于其它主机，仅可作环境参考。
fn scope_annotation(node: &GraphNodeVo, scope: Option<&SessionMemoryScope>) -> String {
    let Some(scope) = scope else {
        return String::new();
    };
    let mut lines = String::new();
    if !node.server_ids.is_empty() {
        let source = format!("  source: serverIds=[{}]", node.server_ids.join(","));
        let source = if node.quest_ids.is_empty() {
            source
        } else {
            format!("{source}, questIds=[{}]", node.quest_ids.join(","))
        };
        lines.push_str(&source);
        lines.push('\n');
    }
    if !scope.server_ids.is_empty() {
        let tag = if node.server_ids.is_empty() {
            "通用记忆（未绑定主机，可作背景参考）"
        } else if node.server_ids.iter().any(|s| scope.server_ids.contains(s)) {
            "本机记忆"
        } else {
            "跨机记忆（仅可作环境参考，不得作为本机证据）"
        };
        lines.push_str(&format!("  scope: {tag}\n"));
    }
    lines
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
                let status = if node.valid_to.is_some() {
                    "已失效（已被替代，内容仅供历史参考）"
                } else {
                    "有效"
                };
                let output = format!(
                    "id: {}\nname: {}\ntype: {}\ncontent: {}\nparent_id: {}\nstatus: {}\nvalid_from: {}\nvalid_to: {}",
                    node.id,
                    node.name,
                    node.r#type,
                    node.content,
                    node.parent_id.unwrap_or_default(),
                    status,
                    node.valid_from.unwrap_or_default(),
                    node.valid_to.unwrap_or_default()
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
            server_ids: None,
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
        vec![
            FunctionToolParam::new("nodeId", "string", Some(true), "对话摘要节点 ID"),
            FunctionToolParam::new(
                "offset",
                "number",
                Some(false),
                "起始记录偏移量（按记录条数，默认 0）；输出提示有剩余记录时用它继续翻页",
            ),
            FunctionToolParam::new(
                "limit",
                "number",
                Some(false),
                "本次读取的记录条数上限（默认 20）",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let node_id = match require_str(&arguments, "nodeId", READ_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let offset = arguments
            .get("offset")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize;
        let limit = arguments
            .get("limit")
            .and_then(|v| v.as_u64())
            .unwrap_or(20) as usize;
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
        let total = record_ids.len();
        if offset >= total {
            return FunctionToolResult::success(
                format!("该摘要节点共关联 {} 条原文记录，offset={} 已超出范围", total, offset),
                READ_EXECUTOR_ID,
            );
        }
        let page_ids: Vec<String> = record_ids
            .into_iter()
            .skip(offset)
            .take(limit)
            .collect();
        let page_end = offset + page_ids.len();
        let Some(ori_handler) = &self.ori_handler else {
            return FunctionToolResult::failure(
                "原始记忆处理器不可用，无法拉取原文".to_string(),
                READ_EXECUTOR_ID,
            );
        };
        let records = ori_handler.get_by_ids(&page_ids);
        if records.is_empty() {
            return FunctionToolResult::success(
                "未找到对应的原文记录（可能已被清理）".to_string(),
                READ_EXECUTOR_ID,
            );
        }

        let mut output = format!(
            "该摘要节点关联 {} 条原文记录（当前第 {}-{} 条）:\n",
            total,
            offset + 1,
            page_end
        );
        let mut truncated = false;
        let mut shown = 0usize;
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
            shown += 1;
        }
        let remaining = total - offset - shown;
        if truncated || remaining > 0 {
            output.push_str(&format!(
                "剩余 {} 条未显示，使用 offset={} 继续读取",
                remaining,
                offset + shown
            ));
        }
        FunctionToolResult::success(output, READ_EXECUTOR_ID)
    }
}

/// 查看节点的全部出入关系边
pub struct GraphGetNodeEdgesTool {
    handler: Arc<dyn MemoryGraphHandler>,
}

#[async_trait::async_trait]
impl FunctionTool for GraphGetNodeEdgesTool {
    fn name(&self) -> &str {
        "graphGetNodeEdges"
    }

    fn description(&self) -> &str {
        "查看长期记忆知识图谱中一个节点的全部出入关系边，梳理该记忆与其他记忆的关联"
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
        let edges = self.handler.get_node_edges(&node_id);
        if edges.is_empty() {
            return FunctionToolResult::success(
                "该节点没有任何关系边".to_string(),
                READ_EXECUTOR_ID,
            );
        }
        let mut output = format!("节点 {} 共 {} 条关系边:\n", node_id, edges.len());
        for edge in &edges {
            let direction = if edge.source_id == node_id {
                "出边"
            } else {
                "入边"
            };
            output.push_str(&format!(
                "- id: {}\n  direction: {}\n  relation: {}\n  source_id: {}\n  target_id: {}\n",
                edge.id, direction, edge.relation_label, edge.source_id, edge.target_id
            ));
        }
        FunctionToolResult::success(output, READ_EXECUTOR_ID)
    }
}

/// 按关系名检索边
pub struct GraphQueryEdgesTool {
    handler: Arc<dyn MemoryGraphHandler>,
}

#[async_trait::async_trait]
impl FunctionTool for GraphQueryEdgesTool {
    fn name(&self) -> &str {
        "graphQueryEdges"
    }

    fn description(&self) -> &str {
        "按关系名称检索长期记忆知识图谱中的边，如查找所有「依赖于」「替代」关系"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("relationName", "string", Some(true), "关系名称"),
            FunctionToolParam::new(
                "limit",
                "number",
                Some(false),
                "返回条数上限（默认 50）",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let relation_name = match require_str(&arguments, "relationName", READ_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let limit = arguments
            .get("limit")
            .and_then(|v| v.as_u64())
            .map(|v| v as usize);
        let edges = self.handler.query_edges(&relation_name, limit);
        if edges.is_empty() {
            return FunctionToolResult::success(
                format!("未找到关系为「{}」的边", relation_name),
                READ_EXECUTOR_ID,
            );
        }
        let mut output = format!("找到 {} 条「{}」关系边:\n", edges.len(), relation_name);
        for edge in &edges {
            output.push_str(&format!(
                "- id: {}\n  source_id: {}\n  target_id: {}\n",
                edge.id, edge.source_id, edge.target_id
            ));
        }
        FunctionToolResult::success(output, READ_EXECUTOR_ID)
    }
}

// ─── 写入工具 ────────────────────────────────────────────────
/// 添加新节点到图谱
pub struct GraphAddNodeTool {
    handler: Arc<dyn MemoryGraphHandler>,
}

#[async_trait::async_trait]
impl FunctionTool for GraphAddNodeTool {
    fn name(&self) -> &str {
        "graphAddNode"
    }

    fn description(&self) -> &str {
        "在长期记忆知识图谱中新增节点，用于记住用户偏好、重要事实、经验教训等需要跨会话保留的信息"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("name", "string", Some(true), "节点名称"),
            FunctionToolParam::new(
                "description",
                "string",
                Some(false),
                "节点描述（可选）",
            ),
            FunctionToolParam::new("type", "string", Some(true), "节点类型"),
            FunctionToolParam::new(
                "attributes",
                "object",
                Some(true),
                "节点属性（JSON 对象）",
            ),
            FunctionToolParam::new(
                "parentNodeId",
                "string",
                Some(false),
                "父节点 ID（可选）；传入后自动在父节点与新节点之间建立「包含」边，无需再调 graphAddEdge",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let name = match require_str(&arguments, "name", WRITE_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let description = get_str(&arguments, "description").unwrap_or_default();
        let r#type = match require_str(&arguments, "type", WRITE_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let attributes = match arguments.get("attributes") {
            Some(v) => v.clone(),
            None => {
                return FunctionToolResult::failure(
                    "缺少必填参数: attributes".to_string(),
                    WRITE_EXECUTOR_ID,
                )
            }
        };
        let parent_id = get_str(&arguments, "parentNodeId");

        // 将描述和属性组合为节点内容
        let content = if description.is_empty() {
            attributes.to_string()
        } else {
            format!("{}\n{}", description, attributes.to_string())
        };

        let dto = GraphNodeSaveDto {
            name,
            content,
            description: None,
            // 结构化属性持久化到实体 attributes 列（content 仍合并展示），
            // 写入层可从中解析 serverIds/questIds 出处
            attributes: Some(attributes.to_string()),
            parent_id,
            r#type,
            source_ref: None,
            server_ids: None,
            quest_ids: None,
        };
        let id = self.handler.add_node(dto);
        if id.is_empty() {
            return FunctionToolResult::failure(
                "图谱节点创建失败（父节点不存在或写入失败）".to_string(),
                WRITE_EXECUTOR_ID,
            );
        }
        FunctionToolResult::success(
            format!("图谱节点创建成功，ID: {}", id),
            WRITE_EXECUTOR_ID,
        )
    }
}

/// 更新图谱节点基础信息
pub struct GraphUpdateNodeTool {
    handler: Arc<dyn MemoryGraphHandler>,
}

#[async_trait::async_trait]
impl FunctionTool for GraphUpdateNodeTool {
    fn name(&self) -> &str {
        "graphUpdateNode"
    }

    fn description(&self) -> &str {
        "更新长期记忆中节点的基础信息（名称或描述），修改某条历史记忆的摘要"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("nodeId", "string", Some(true), "节点 ID"),
            FunctionToolParam::new("name", "string", Some(true), "节点名称"),
            FunctionToolParam::new(
                "description",
                "string",
                Some(false),
                "节点描述（可选）",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let node_id = match require_str(&arguments, "nodeId", WRITE_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let name = match require_str(&arguments, "name", WRITE_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let description = get_str(&arguments, "description");

        let dto = GraphNodeUpdateDto {
            name: Some(name),
            content: description,
            parent_id: None,
            r#type: None,
        };
        let success = self.handler.update_node(&node_id, dto);
        if success {
            FunctionToolResult::success("图谱节点更新成功".to_string(), WRITE_EXECUTOR_ID)
        } else {
            FunctionToolResult::failure(
                format!("图谱节点更新失败，ID: {}", node_id),
                WRITE_EXECUTOR_ID,
            )
        }
    }
}

/// 逻辑删除图谱节点
pub struct GraphLogicDeleteNodeTool {
    handler: Arc<dyn MemoryGraphHandler>,
}

#[async_trait::async_trait]
impl FunctionTool for GraphLogicDeleteNodeTool {
    fn name(&self) -> &str {
        "graphLogicDeleteNode"
    }

    fn description(&self) -> &str {
        "逻辑删除长期记忆中的节点，移除不再需要的历史记忆"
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
        let node_id = match require_str(&arguments, "nodeId", WRITE_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let success = self.handler.logic_delete_node(&node_id);
        if success {
            FunctionToolResult::success("图谱节点删除成功".to_string(), WRITE_EXECUTOR_ID)
        } else {
            FunctionToolResult::failure(
                format!("图谱节点删除失败（固定骨架节点不可删除），ID: {}", node_id),
                WRITE_EXECUTOR_ID,
            )
        }
    }
}

/// 替代图谱节点：关闭旧节点有效期并写入新节点（修正/更新事实用，不要删除重建）
pub struct GraphSupersedeNodeTool {
    handler: Arc<dyn MemoryGraphHandler>,
}

#[async_trait::async_trait]
impl FunctionTool for GraphSupersedeNodeTool {
    fn name(&self) -> &str {
        "graphSupersedeNode"
    }

    fn description(&self) -> &str {
        "用新内容替代长期记忆中的既有节点：旧节点自动标记失效并保留历史，新节点挂在同一父节点下并建立「替代」关系；修正或更新事实、偏好时使用，不要删除重建"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("oldNodeId", "string", Some(true), "被替代的旧节点 ID"),
            FunctionToolParam::new("name", "string", Some(true), "新节点名称"),
            FunctionToolParam::new(
                "description",
                "string",
                Some(false),
                "新节点描述（可选）",
            ),
            FunctionToolParam::new(
                "content",
                "string",
                Some(false),
                "新节点内容（可选，缺省时使用描述）",
            ),
            FunctionToolParam::new(
                "type",
                "string",
                Some(false),
                "新节点类型（可选，缺省时沿用旧节点类型）",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let old_node_id = match require_str(&arguments, "oldNodeId", WRITE_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let name = match require_str(&arguments, "name", WRITE_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let description = get_str(&arguments, "description");
        let content = get_str(&arguments, "content")
            .or_else(|| description.clone())
            .unwrap_or_default();

        let dto = GraphNodeSaveDto {
            name,
            content,
            description,
            attributes: None,
            parent_id: None,
            r#type: get_str(&arguments, "type").unwrap_or_default(),
            source_ref: None,
            server_ids: None,
            quest_ids: None,
        };
        match self.handler.supersede_node(&old_node_id, dto) {
            Ok(new_id) => FunctionToolResult::success(
                format!("节点替代成功，新节点 ID: {}（旧节点已标记失效并保留历史）", new_id),
                WRITE_EXECUTOR_ID,
            ),
            Err(message) => FunctionToolResult::failure(
                format!("节点替代失败: {}", message),
                WRITE_EXECUTOR_ID,
            ),
        }
    }
}

/// 添加两个节点之间的边（关系）
pub struct GraphAddEdgeTool {
    handler: Arc<dyn MemoryGraphHandler>,
}

#[async_trait::async_trait]
impl FunctionTool for GraphAddEdgeTool {
    fn name(&self) -> &str {
        "graphAddEdge"
    }

    fn description(&self) -> &str {
        "在长期记忆知识图谱中为两个节点添加边（关系），建立记忆之间的关联"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("sourceId", "string", Some(true), "源节点 ID"),
            FunctionToolParam::new("targetId", "string", Some(true), "目标节点 ID"),
            FunctionToolParam::new(
                "relationName",
                "string",
                Some(true),
                "关系名称",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let source_id = match require_str(&arguments, "sourceId", WRITE_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let target_id = match require_str(&arguments, "targetId", WRITE_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let relation_name = match require_str(&arguments, "relationName", WRITE_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };

        let dto = GraphEdgeSaveDto {
            source_id,
            target_id,
            relation_label: relation_name,
        };
        let id = self.handler.add_edge(dto);
        if id.is_empty() {
            return FunctionToolResult::failure(
                "图谱边创建失败（源节点或目标节点不存在/已删除）".to_string(),
                WRITE_EXECUTOR_ID,
            );
        }
        FunctionToolResult::success(
            format!("图谱边创建成功，ID: {}", id),
            WRITE_EXECUTOR_ID,
        )
    }
}

/// 删除图谱边
pub struct GraphDeleteEdgeTool {
    handler: Arc<dyn MemoryGraphHandler>,
}

#[async_trait::async_trait]
impl FunctionTool for GraphDeleteEdgeTool {
    fn name(&self) -> &str {
        "graphDeleteEdge"
    }

    fn description(&self) -> &str {
        "删除长期记忆中两个节点之间的边（关系），解除记忆关联"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "edgeId",
            "string",
            Some(true),
            "边 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let edge_id = match require_str(&arguments, "edgeId", WRITE_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let success = self.handler.delete_edge(&edge_id);
        if success {
            FunctionToolResult::success("图谱边删除成功".to_string(), WRITE_EXECUTOR_ID)
        } else {
            FunctionToolResult::failure(
                format!("图谱边删除失败，ID: {}", edge_id),
                WRITE_EXECUTOR_ID,
            )
        }
    }
}

/// 根据 ID 更新节点内容
pub struct GraphUpdateNodeContentByIdTool {
    handler: Arc<dyn MemoryGraphHandler>,
}

#[async_trait::async_trait]
impl FunctionTool for GraphUpdateNodeContentByIdTool {
    fn name(&self) -> &str {
        "graphUpdateNodeContentById"
    }

    fn description(&self) -> &str {
        "根据 ID 更新长期记忆节点的内容字段，修改某条记忆的具体内容"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("nodeId", "string", Some(true), "节点 ID"),
            FunctionToolParam::new("content", "string", Some(true), "节点内容"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let node_id = match require_str(&arguments, "nodeId", WRITE_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let content = match require_str(&arguments, "content", WRITE_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };

        let dto = GraphNodeUpdateDto {
            name: None,
            content: Some(content),
            parent_id: None,
            r#type: None,
        };
        let success = self.handler.update_node(&node_id, dto);
        if success {
            FunctionToolResult::success("图谱节点内容更新成功".to_string(), WRITE_EXECUTOR_ID)
        } else {
            FunctionToolResult::failure(
                format!("图谱节点内容更新失败，ID: {}", node_id),
                WRITE_EXECUTOR_ID,
            )
        }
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
            session_scope: ctx.session_scope.clone(),
        }),
        Arc::new(GraphGetNodeByIdTool { handler: h.clone() }),
        Arc::new(GraphGetNodeContentByIdTool { handler: h.clone() }),
        Arc::new(GraphGetChildNodeListTool { handler: h.clone() }),
        Arc::new(GraphGetRawMemoryTool {
            graph_handler: h.clone(),
            ori_handler: ctx.memory_ori_handler.clone(),
        }),
        Arc::new(GraphGetNodeEdgesTool { handler: h.clone() }),
        Arc::new(GraphQueryEdgesTool { handler: h }),
    ]
}

/// 构建图谱写入工具
///
/// 对应 Java: `GraphWriteToolCategory`
pub fn build_write_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    let h = ctx.memory_graph_handler.clone();
    vec![
        Arc::new(GraphAddNodeTool { handler: h.clone() }),
        Arc::new(GraphUpdateNodeTool { handler: h.clone() }),
        Arc::new(GraphLogicDeleteNodeTool { handler: h.clone() }),
        Arc::new(GraphSupersedeNodeTool { handler: h.clone() }),
        Arc::new(GraphAddEdgeTool { handler: h.clone() }),
        Arc::new(GraphDeleteEdgeTool { handler: h.clone() }),
        Arc::new(GraphUpdateNodeContentByIdTool { handler: h }),
    ]
}
