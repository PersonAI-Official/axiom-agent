//! 定时任务工具模块
//!
//! 提供定时任务的增删改查工具实现。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde_json::Value;

use crate::handler::schedule::{ScheduleTaskSaveDto, ScheduleTaskVo};
use crate::handler::ScheduleHandler;
use crate::tools::ToolBuildContext;

/// 执行器标识
const EXECUTOR_ID: &str = "schedule";

// ─── 添加定时任务 ────────────────────────────────────────────

/// 添加定时任务工具
pub struct AddScheduleTaskTool {
    handler: Arc<dyn ScheduleHandler>,
    workspace_id: String,
}

impl AddScheduleTaskTool {
    pub fn new(handler: Arc<dyn ScheduleHandler>, workspace_id: String) -> Self {
        Self { handler, workspace_id }
    }
}

#[async_trait::async_trait]
impl FunctionTool for AddScheduleTaskTool {
    fn name(&self) -> &str {
        "addScheduleTask"
    }

    fn description(&self) -> &str {
        "新增定时任务，按 cron 表达式周期触发执行；触发时 AI 会自动创建新对话(quest)并将任务内容作为指令发送给智能体执行；用户要求定时或周期性执行任务时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "name",
                "string",
                Some(true),
                "定时任务的名称",
            ),
            FunctionToolParam::new(
                "cronExpression",
                "string",
                Some(true),
                "5 段 cron 表达式『分 时 日 月 周』，不含秒，按本地时区触发；最小触发间隔 30 分钟，更高频的表达式会被系统拒绝；示例：0 9 * * 1-5（工作日 9 点）、*/30 * * * *（每 30 分钟）",
            ),
            FunctionToolParam::new(
                "taskContent",
                "string",
                Some(true),
                "要执行的任务内容/指令，触发定时任务时会作为新对话的输入消息发送给智能体",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let name = arguments
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let cron_expression = arguments
            .get("cronExpression")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let task_content = arguments
            .get("taskContent")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        if name.is_empty() || cron_expression.is_empty() || task_content.is_empty() {
            return FunctionToolResult::failure(
                "name, cronExpression and taskContent are all required",
                EXECUTOR_ID,
            );
        }

        // 语法 + 最小触发间隔（30 分钟）校验：拒绝高频任务
        if let Err(e) = crate::schedule::validate_cron_interval(&cron_expression) {
            return FunctionToolResult::failure(e, EXECUTOR_ID);
        }

        let dto = ScheduleTaskSaveDto {
            name,
            cron_expression,
            task_content,
            workspace_id: self.workspace_id.clone(),
        };
        let id = self.handler.add(dto);
        FunctionToolResult::success(
            format!("Schedule task created successfully, ID: {}", id),
            EXECUTOR_ID,
        )
    }
}

// ─── 更新定时任务基本信息 ────────────────────────────────────

/// 更新定时任务基本信息工具
pub struct UpdateScheduleTaskTool {
    handler: Arc<dyn ScheduleHandler>,
}

impl UpdateScheduleTaskTool {
    pub fn new(handler: Arc<dyn ScheduleHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for UpdateScheduleTaskTool {
    fn name(&self) -> &str {
        "updateScheduleTask"
    }

    fn description(&self) -> &str {
        "更新定时任务的基本信息（名称、任务内容），不涉及触发时间"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "id",
                "string",
                Some(true),
                "要更新的定时任务 ID",
            ),
            FunctionToolParam::new(
                "name",
                "string",
                Some(false),
                "任务的新名称",
            ),
            FunctionToolParam::new(
                "taskContent",
                "string",
                Some(false),
                "任务的新内容/指令",
            ),
        ]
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

        // 未提供的字段使用空字符串
        let name = arguments
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let task_content = arguments
            .get("taskContent")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        let dto = ScheduleTaskSaveDto {
            name,
            cron_expression: String::new(),
            task_content,
            workspace_id: String::new(),
        };
        if self.handler.update(&id, dto) {
            FunctionToolResult::success(
                format!("Schedule task {} updated successfully", id),
                EXECUTOR_ID,
            )
        } else {
            FunctionToolResult::failure(
                format!("Failed to update schedule task {}", id),
                EXECUTOR_ID,
            )
        }
    }
}

// ─── 更新定时任务 Cron 表达式 ────────────────────────────────

/// 更新定时任务 Cron 表达式工具
pub struct UpdateScheduleTaskCronTool {
    handler: Arc<dyn ScheduleHandler>,
}

impl UpdateScheduleTaskCronTool {
    pub fn new(handler: Arc<dyn ScheduleHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for UpdateScheduleTaskCronTool {
    fn name(&self) -> &str {
        "updateScheduleTaskCron"
    }

    fn description(&self) -> &str {
        "仅更新定时任务的 cron 触发表达式，其余信息不变；只需调整触发时间时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "id",
                "string",
                Some(true),
                "要更新的定时任务 ID",
            ),
            FunctionToolParam::new(
                "cronExpression",
                "string",
                Some(true),
                "新的 cron 表达式（5 段『分 时 日 月 周』）；最小触发间隔 30 分钟，更高频的表达式会被系统拒绝",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let id = arguments
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let cron_expression = arguments
            .get("cronExpression")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        if id.is_empty() {
            return FunctionToolResult::failure("id is required", EXECUTOR_ID);
        }
        if cron_expression.is_empty() {
            return FunctionToolResult::failure("cronExpression is required", EXECUTOR_ID);
        }

        // 语法 + 最小触发间隔（30 分钟）校验：拒绝高频任务
        if let Err(e) = crate::schedule::validate_cron_interval(&cron_expression) {
            return FunctionToolResult::failure(e, EXECUTOR_ID);
        }

        // 仅更新 cron 表达式，其余字段留空
        let dto = ScheduleTaskSaveDto {
            name: String::new(),
            cron_expression,
            task_content: String::new(),
            workspace_id: String::new(),
        };
        if self.handler.update(&id, dto) {
            FunctionToolResult::success(
                format!(
                    "Schedule task {} cron expression updated successfully",
                    id
                ),
                EXECUTOR_ID,
            )
        } else {
            FunctionToolResult::failure(
                format!(
                    "Failed to update cron expression for schedule task {}",
                    id
                ),
                EXECUTOR_ID,
            )
        }
    }
}

// ─── 删除定时任务 ────────────────────────────────────────────

/// 删除定时任务工具
pub struct DeleteScheduleTaskTool {
    handler: Arc<dyn ScheduleHandler>,
}

impl DeleteScheduleTaskTool {
    pub fn new(handler: Arc<dyn ScheduleHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for DeleteScheduleTaskTool {
    fn name(&self) -> &str {
        "deleteScheduleTask"
    }

    fn description(&self) -> &str {
        "根据 ID 删除定时任务"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "id",
            "string",
            Some(true),
            "要删除的定时任务 ID",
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
                format!("Schedule task {} deleted successfully", id),
                EXECUTOR_ID,
            )
        } else {
            FunctionToolResult::failure(
                format!("Failed to delete schedule task {}", id),
                EXECUTOR_ID,
            )
        }
    }
}

// ─── 查询定时任务详情 ────────────────────────────────────────

/// 查询定时任务详情工具
pub struct GetScheduleTaskTool {
    handler: Arc<dyn ScheduleHandler>,
}

impl GetScheduleTaskTool {
    pub fn new(handler: Arc<dyn ScheduleHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GetScheduleTaskTool {
    fn name(&self) -> &str {
        "getScheduleTask"
    }

    fn description(&self) -> &str {
        "根据 ID 获取定时任务详情"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "id",
            "string",
            Some(true),
            "要获取的定时任务 ID",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let id = arguments
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        match self.handler.get_by_id(id) {
            Some(task) => {
                let json = serde_json::to_string_pretty(&task).unwrap_or_default();
                FunctionToolResult::success(json, EXECUTOR_ID)
            }
            None => FunctionToolResult::success(
                format!("Schedule task {} not found", id),
                EXECUTOR_ID,
            ),
        }
    }
}

// ─── 查询定时任务列表 ────────────────────────────────────────

/// 查询定时任务列表工具
pub struct ListScheduleTaskTool {
    handler: Arc<dyn ScheduleHandler>,
}

impl ListScheduleTaskTool {
    pub fn new(handler: Arc<dyn ScheduleHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ListScheduleTaskTool {
    fn name(&self) -> &str {
        "listScheduleTask"
    }

    fn description(&self) -> &str {
        "列出全部定时任务；新增或调整定时任务前先调用它核对已有任务，避免重复"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![]
    }

    async fn execute(&self, _arguments: Value) -> FunctionToolResult {
        let tasks = self.handler.list();
        if tasks.is_empty() {
            return FunctionToolResult::success("No schedule tasks found", EXECUTOR_ID);
        }
        let lines: Vec<String> = tasks
            .iter()
            .map(|task: &ScheduleTaskVo| {
                format!("{}: {} ({})", task.id, task.name, task.cron_expression)
            })
            .collect();
        FunctionToolResult::success(lines.join("\n"), EXECUTOR_ID)
    }
}

// ─── 工具构建入口 ────────────────────────────────────────────

/// 构建定时任务工具集合
pub fn build_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    let h = ctx.schedule_handler.clone();
    vec![
        Arc::new(AddScheduleTaskTool::new(h.clone(), ctx.workspace_id.clone())),
        Arc::new(UpdateScheduleTaskTool::new(h.clone())),
        Arc::new(UpdateScheduleTaskCronTool::new(h.clone())),
        Arc::new(DeleteScheduleTaskTool::new(h.clone())),
        Arc::new(GetScheduleTaskTool::new(h.clone())),
        Arc::new(ListScheduleTaskTool::new(h)),
    ]
}
