//! 记忆图谱写入工具模块
//!
//! 提供记忆图谱的写入工具：新增节点/边、更新节点、替代节点（事实变更关闭时效）、
//! 逻辑删除节点。仅作为**内部工具分类**挂载到记忆维护链子智能体
//! （长期记忆维护、本体运维维护），不挂载主智能体与虚拟子智能体。
//!
//! 底层写能力全部由 `MemoryGraphHandler` 提供（embedding 自动生成、FTS 同步、
//! 固定骨架节点保护、supersede 事务），本模块只负责参数校验与结果包装。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde_json::Value;

use crate::handler::{GraphNodeSaveDto, GraphNodeUpdateDto, MemoryGraphHandler};

const WRITE_EXECUTOR_ID: &str = "graphWrite";

// ─── 参数提取辅助函数 ────────────────────────────────────────

/// 从 JSON 参数中提取可选字符串字段
fn get_str(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

/// 从 JSON 参数中提取必填字符串字段，缺失或为空时返回错误结果
fn require_str(args: &Value, key: &str) -> Result<String, FunctionToolResult> {
    match get_str(args, key).filter(|s| !s.trim().is_empty()) {
        Some(v) => Ok(v),
        None => Err(FunctionToolResult::failure(
            format!("缺少必填参数: {}", key),
            WRITE_EXECUTOR_ID,
        )),
    }
}

/// 从参数组装节点保存 DTO（type 缺失时给空串，由 supersede 继承旧节点类型）
fn build_save_dto(args: &Value, r#type: String, name: String) -> GraphNodeSaveDto {
    GraphNodeSaveDto {
        name,
        content: get_str(args, "content").unwrap_or_default(),
        description: get_str(args, "description"),
        attributes: get_str(args, "attributes"),
        parent_id: None,
        r#type,
        source_ref: get_str(args, "sourceRef"),
    }
}

// ─── 写入工具 ────────────────────────────────────────────────

/// 新增图谱节点
pub struct GraphAddNodeTool {
    handler: Arc<dyn MemoryGraphHandler>,
}

#[async_trait::async_trait]
impl FunctionTool for GraphAddNodeTool {
    fn name(&self) -> &str {
        "graphAddNode"
    }

    fn description(&self) -> &str {
        "在长期记忆知识图谱中新增节点；创建后需用 graphAddEdge（包含）挂到父分类节点下"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("name", "string", Some(true), "节点名称/标签"),
            FunctionToolParam::new("type", "string", Some(true), "节点类型"),
            FunctionToolParam::new(
                "content",
                "string",
                Some(false),
                "节点完整内容（写入内容表；未传时仅保留名称与描述）",
            ),
            FunctionToolParam::new(
                "description",
                "string",
                Some(false),
                "节点描述摘要（未传时回退为 content）",
            ),
            FunctionToolParam::new(
                "attributes",
                "string",
                Some(false),
                "节点扩展属性（JSON 对象字符串，如 {\"source\":\"...\",\"confidence\":\"high\"}）",
            ),
            FunctionToolParam::new(
                "sourceRef",
                "string",
                Some(false),
                "原文回溯指针（如对话摘要节点记录 raw_memory id 列表，格式 raw:id1,id2）",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let name = match require_str(&arguments, "name") {
            Ok(v) => v,
            Err(r) => return r,
        };
        let r#type = match require_str(&arguments, "type") {
            Ok(v) => v,
            Err(r) => return r,
        };
        if let Some(ref attrs) = get_str(&arguments, "attributes") {
            if serde_json::from_str::<Value>(attrs).is_err() {
                return FunctionToolResult::failure(
                    "attributes 不是合法的 JSON 字符串".to_string(),
                    WRITE_EXECUTOR_ID,
                );
            }
        }
        let dto = build_save_dto(&arguments, r#type, name);
        let id = self.handler.add_node(dto);
        FunctionToolResult::success(format!("节点创建成功，id: {}", id), WRITE_EXECUTOR_ID)
    }
}

/// 新增图谱边（关系）
pub struct GraphAddEdgeTool {
    handler: Arc<dyn MemoryGraphHandler>,
}

#[async_trait::async_trait]
impl FunctionTool for GraphAddEdgeTool {
    fn name(&self) -> &str {
        "graphAddEdge"
    }

    fn description(&self) -> &str {
        "在长期记忆知识图谱中新增两个节点之间的关系边（如 包含 / 替代 / runs_on）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("sourceId", "string", Some(true), "源节点 ID"),
            FunctionToolParam::new("targetId", "string", Some(true), "目标节点 ID"),
            FunctionToolParam::new(
                "relationLabel",
                "string",
                Some(true),
                "关系标签（优先复用已有关系名）",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let source_id = match require_str(&arguments, "sourceId") {
            Ok(v) => v,
            Err(r) => return r,
        };
        let target_id = match require_str(&arguments, "targetId") {
            Ok(v) => v,
            Err(r) => return r,
        };
        let relation_label = match require_str(&arguments, "relationLabel") {
            Ok(v) => v,
            Err(r) => return r,
        };
        let dto = crate::handler::GraphEdgeSaveDto {
            source_id,
            target_id,
            relation_label,
        };
        let id = self.handler.add_edge(dto);
        FunctionToolResult::success(format!("关系边创建成功，id: {}", id), WRITE_EXECUTOR_ID)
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
        "更新长期记忆图谱节点的名称/内容/类型（同步更新内容表与检索向量）；仅补充细节时使用，事实性修正请用 graphSupersedeNode"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("nodeId", "string", Some(true), "要更新的节点 ID"),
            FunctionToolParam::new("name", "string", Some(false), "新的节点名称"),
            FunctionToolParam::new(
                "content",
                "string",
                Some(false),
                "新的节点内容（同步更新描述与内容表）",
            ),
            FunctionToolParam::new("type", "string", Some(false), "新的节点类型"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let node_id = match require_str(&arguments, "nodeId") {
            Ok(v) => v,
            Err(r) => return r,
        };
        let dto = GraphNodeUpdateDto {
            name: get_str(&arguments, "name"),
            content: get_str(&arguments, "content"),
            parent_id: None,
            r#type: get_str(&arguments, "type"),
        };
        if dto.name.is_none() && dto.content.is_none() && dto.r#type.is_none() {
            return FunctionToolResult::failure(
                "至少提供一个待更新字段（name / content / type）".to_string(),
                WRITE_EXECUTOR_ID,
            );
        }
        if self.handler.update_node(&node_id, dto) {
            FunctionToolResult::success(
                format!("节点更新成功，id: {}", node_id),
                WRITE_EXECUTOR_ID,
            )
        } else {
            FunctionToolResult::failure(
                format!("节点更新失败（节点不存在或为固定骨架节点），id: {}", node_id),
                WRITE_EXECUTOR_ID,
            )
        }
    }
}

/// 替代图谱节点（事实变更：关闭旧节点时效 + 写入新节点 + 建立「替代」边）
pub struct GraphSupersedeNodeTool {
    handler: Arc<dyn MemoryGraphHandler>,
}

#[async_trait::async_trait]
impl FunctionTool for GraphSupersedeNodeTool {
    fn name(&self) -> &str {
        "graphSupersedeNode"
    }

    fn description(&self) -> &str {
        "用事实变更后的新节点替代旧节点：旧节点自动标记失效（保留历史可回溯），新节点挂在同一父节点下并建立「替代」关系；修正过期事实/画像时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("oldNodeId", "string", Some(true), "被替代的旧节点 ID"),
            FunctionToolParam::new("name", "string", Some(true), "新节点名称/标签"),
            FunctionToolParam::new(
                "type",
                "string",
                Some(false),
                "新节点类型（未传时继承旧节点类型）",
            ),
            FunctionToolParam::new("content", "string", Some(false), "新节点完整内容"),
            FunctionToolParam::new("description", "string", Some(false), "新节点描述摘要"),
            FunctionToolParam::new(
                "attributes",
                "string",
                Some(false),
                "新节点扩展属性（JSON 对象字符串）",
            ),
            FunctionToolParam::new("sourceRef", "string", Some(false), "原文回溯指针"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let old_node_id = match require_str(&arguments, "oldNodeId") {
            Ok(v) => v,
            Err(r) => return r,
        };
        let name = match require_str(&arguments, "name") {
            Ok(v) => v,
            Err(r) => return r,
        };
        if let Some(ref attrs) = get_str(&arguments, "attributes") {
            if serde_json::from_str::<Value>(attrs).is_err() {
                return FunctionToolResult::failure(
                    "attributes 不是合法的 JSON 字符串".to_string(),
                    WRITE_EXECUTOR_ID,
                );
            }
        }
        let r#type = get_str(&arguments, "type").unwrap_or_default();
        let dto = build_save_dto(&arguments, r#type, name);
        match self.handler.supersede_node(&old_node_id, dto) {
            Ok(new_id) => FunctionToolResult::success(
                format!("节点替代成功，新节点 id: {}", new_id),
                WRITE_EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(
                format!("节点替代失败: {}", e),
                WRITE_EXECUTOR_ID,
            ),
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
        "逻辑删除长期记忆图谱节点（标记 deleted_at，节点保留历史可审计，不再参与检索）；仅彻底不再需要的节点使用，事实修正优先 graphSupersedeNode"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "nodeId",
            "string",
            Some(true),
            "要逻辑删除的节点 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let node_id = match require_str(&arguments, "nodeId") {
            Ok(v) => v,
            Err(r) => return r,
        };
        if self.handler.logic_delete_node(&node_id) {
            FunctionToolResult::success(
                format!("节点逻辑删除成功，id: {}", node_id),
                WRITE_EXECUTOR_ID,
            )
        } else {
            FunctionToolResult::failure(
                format!("节点逻辑删除失败（节点不存在或为固定骨架节点），id: {}", node_id),
                WRITE_EXECUTOR_ID,
            )
        }
    }
}

// ─── 工具构建函数 ────────────────────────────────────────────

/// 构建图谱写入工具（仅记忆维护链内部使用）
pub fn build_write_tools(handler: Arc<dyn MemoryGraphHandler>) -> Vec<Arc<dyn FunctionTool>> {
    vec![
        Arc::new(GraphAddNodeTool {
            handler: handler.clone(),
        }),
        Arc::new(GraphAddEdgeTool {
            handler: handler.clone(),
        }),
        Arc::new(GraphUpdateNodeTool {
            handler: handler.clone(),
        }),
        Arc::new(GraphSupersedeNodeTool {
            handler: handler.clone(),
        }),
        Arc::new(GraphLogicDeleteNodeTool { handler }),
    ]
}
