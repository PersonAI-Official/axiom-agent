//! 待办事项工具模块
//!
//! 提供待办事项的增删改查工具实现。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde_json::Value;

use crate::handler::todo::{TodoItemSaveDto, TodoItemVo};
use crate::handler::TodoHandler;
use crate::tools::ToolBuildContext;

/// 执行器标识
const EXECUTOR_ID: &str = "todo";

// ─── 添加待办事项 ────────────────────────────────────────────

/// 添加待办事项工具
pub struct AddTodoItemTool {
    handler: Arc<dyn TodoHandler>,
}

impl AddTodoItemTool {
    pub fn new(handler: Arc<dyn TodoHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for AddTodoItemTool {
    fn name(&self) -> &str {
        "addTodoItem"
    }

    fn description(&self) -> &str {
        "新增一条待办事项；开始执行多步骤任务前，用它拆分并记录待办步骤"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "title",
                "string",
                Some(true),
                "待办事项的标题",
            ),
            FunctionToolParam::new(
                "description",
                "string",
                Some(true),
                "待办事项的描述/内容",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let title = arguments
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let description = arguments
            .get("description")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        if title.is_empty() {
            return FunctionToolResult::failure("title is required", EXECUTOR_ID);
        }

        let dto = TodoItemSaveDto {
            title,
            content: description,
            priority: "normal".to_string(),
        };
        let id = self.handler.add(dto);
        FunctionToolResult::success(
            format!("Todo item created successfully, ID: {}", id),
            EXECUTOR_ID,
        )
    }
}

// ─── 更新待办事项 ────────────────────────────────────────────

/// 更新待办事项工具
pub struct UpdateTodoItemTool {
    handler: Arc<dyn TodoHandler>,
}

impl UpdateTodoItemTool {
    pub fn new(handler: Arc<dyn TodoHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for UpdateTodoItemTool {
    fn name(&self) -> &str {
        "updateTodoItem"
    }

    fn description(&self) -> &str {
        "根据 ID 更新待办事项的标题和内容"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "id",
                "string",
                Some(true),
                "要更新的待办事项 ID",
            ),
            FunctionToolParam::new(
                "title",
                "string",
                Some(true),
                "待办事项的新标题",
            ),
            FunctionToolParam::new(
                "description",
                "string",
                Some(true),
                "待办事项的新描述/内容",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let id = arguments
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let title = arguments
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let description = arguments
            .get("description")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        if id.is_empty() {
            return FunctionToolResult::failure("id is required", EXECUTOR_ID);
        }

        let dto = TodoItemSaveDto {
            title,
            content: description,
            priority: "normal".to_string(),
        };
        if self.handler.update(&id, dto) {
            FunctionToolResult::success(
                format!("Todo item {} updated successfully", id),
                EXECUTOR_ID,
            )
        } else {
            FunctionToolResult::failure(
                format!("Failed to update todo item {}", id),
                EXECUTOR_ID,
            )
        }
    }
}

// ─── 删除待办事项 ────────────────────────────────────────────

/// 删除待办事项工具
pub struct DeleteTodoItemTool {
    handler: Arc<dyn TodoHandler>,
}

impl DeleteTodoItemTool {
    pub fn new(handler: Arc<dyn TodoHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for DeleteTodoItemTool {
    fn name(&self) -> &str {
        "deleteTodoItem"
    }

    fn description(&self) -> &str {
        "根据 ID 删除待办事项"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "id",
            "string",
            Some(true),
            "要删除的待办事项 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let id = arguments
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        if id.is_empty() {
            return FunctionToolResult::failure("id is required", EXECUTOR_ID);
        }

        if self.handler.delete(&id) {
            FunctionToolResult::success(
                format!("Todo item {} deleted successfully", id),
                EXECUTOR_ID,
            )
        } else {
            FunctionToolResult::failure(
                format!("Failed to delete todo item {}", id),
                EXECUTOR_ID,
            )
        }
    }
}

// ─── 查询待办事项详情 ────────────────────────────────────────

/// 查询待办事项详情工具
pub struct GetTodoItemTool {
    handler: Arc<dyn TodoHandler>,
}

impl GetTodoItemTool {
    pub fn new(handler: Arc<dyn TodoHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GetTodoItemTool {
    fn name(&self) -> &str {
        "getTodoItem"
    }

    fn description(&self) -> &str {
        "根据 ID 获取待办事项详情"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "id",
            "string",
            Some(true),
            "要获取的待办事项 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let id = arguments
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        match self.handler.get_by_id(id) {
            Some(item) => {
                let json = serde_json::to_string_pretty(&item).unwrap_or_default();
                FunctionToolResult::success(json, EXECUTOR_ID)
            }
            None => FunctionToolResult::success(
                format!("Todo item {} not found", id),
                EXECUTOR_ID,
            ),
        }
    }
}

// ─── 查询待办事项列表 ────────────────────────────────────────

/// 查询待办事项列表工具
pub struct ListTodoItemTool {
    handler: Arc<dyn TodoHandler>,
}

impl ListTodoItemTool {
    pub fn new(handler: Arc<dyn TodoHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ListTodoItemTool {
    fn name(&self) -> &str {
        "listTodoItem"
    }

    fn description(&self) -> &str {
        "列出全部待办事项；安排工作或核对进度时先调用它了解当前待办"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![]
    }

    async fn execute(&self, _arguments: Value) -> FunctionToolResult {
        let items = self.handler.list();
        if items.is_empty() {
            return FunctionToolResult::success("No todo items found", EXECUTOR_ID);
        }
        let lines: Vec<String> = items
            .iter()
            .map(|item: &TodoItemVo| {
                let status = if item.completed { "completed" } else { "pending" };
                format!("{}: {} [{}]", item.id, item.title, status)
            })
            .collect();
        FunctionToolResult::success(lines.join("\n"), EXECUTOR_ID)
    }
}

// ─── 完成待办事项 ────────────────────────────────────────────

/// 完成待办事项工具
pub struct CompleteTodoItemTool {
    handler: Arc<dyn TodoHandler>,
}

impl CompleteTodoItemTool {
    pub fn new(handler: Arc<dyn TodoHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for CompleteTodoItemTool {
    fn name(&self) -> &str {
        "completeTodoItem"
    }

    fn description(&self) -> &str {
        "将指定待办标记为完成；任务收尾前先用 listTodoItem 核对是否全部完成"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "id",
            "string",
            Some(true),
            "要标记为完成的待办事项 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let id = arguments
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        if id.is_empty() {
            return FunctionToolResult::failure("id is required", EXECUTOR_ID);
        }

        if self.handler.complete(&id) {
            FunctionToolResult::success(
                format!("Todo item {} marked as completed", id),
                EXECUTOR_ID,
            )
        } else {
            FunctionToolResult::failure(
                format!("Failed to complete todo item {}", id),
                EXECUTOR_ID,
            )
        }
    }
}

// ─── 工具构建入口 ────────────────────────────────────────────

/// 构建待办事项工具集合
pub fn build_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    let h = ctx.todo_handler.clone();
    vec![
        Arc::new(AddTodoItemTool::new(h.clone())),
        Arc::new(UpdateTodoItemTool::new(h.clone())),
        Arc::new(DeleteTodoItemTool::new(h.clone())),
        Arc::new(GetTodoItemTool::new(h.clone())),
        Arc::new(ListTodoItemTool::new(h.clone())),
        Arc::new(CompleteTodoItemTool::new(h)),
    ]
}
