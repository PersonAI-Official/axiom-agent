//! 皮肤工具模块
//!
//! 提供皮肤新增/修改/删除/激活/查询的专用工具，
//! 皮肤数据操作由 `crab_skin::SkinManager` 完成（含完整校验），
//! 激活或变更后通过 [`SkinEventHandler`] 通知前端热更新。
//!
//! 工作流：
//! 1. 用 listSkins 查看已安装皮肤
//! 2. 用 createSkin 新建皮肤（传入名称与可选的初始 skin.json）
//! 3. （可选）用 getSkin 获取现有皮肤内容作为修改基础
//! 4. 用 updateSkin 修改皮肤内容
//! 5. 用 applySkin 激活指定皮肤，前端即时热更新生效
//! 6. 用 deleteSkin 删除皮肤（内置皮肤不可删除）

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use crab_skin::SkinManager;
use serde_json::Value;

use crate::handler::SkinEventHandler;
use crate::tools::ToolBuildContext;

/// 皮肤工具执行器标识
const EXECUTOR_ID: &str = "skin";

// ─── applySkin 工具 ─────────────────────────────────────────

/// 激活皮肤工具
///
/// 将指定皮肤设为当前皮肤，前端即时热更新生效。
pub struct ApplySkinTool {
    manager: Arc<SkinManager>,
    event_handler: Option<Arc<dyn SkinEventHandler>>,
}

impl ApplySkinTool {
    pub fn new(manager: Arc<SkinManager>, event_handler: Option<Arc<dyn SkinEventHandler>>) -> Self {
        Self {
            manager,
            event_handler,
        }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ApplySkinTool {
    fn name(&self) -> &str {
        "applySkin"
    }

    fn description(&self) -> &str {
        "激活指定皮肤：传入皮肤 id 设为当前皮肤，前端即时热更新生效；先用 listSkins 查看可用皮肤 id"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "id",
            "string",
            Some(true),
            "要激活的皮肤 ID（可用 listSkins 查询）",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let id = match arguments["id"].as_str() {
            Some(s) if !s.trim().is_empty() => s,
            _ => {
                return FunctionToolResult::failure(
                    "Missing required parameter: id",
                    EXECUTOR_ID,
                )
            }
        };

        match self.manager.activate_skin(id) {
            Ok(()) => {
                if let Some(handler) = &self.event_handler {
                    handler.notify_skin_changed();
                }
                FunctionToolResult::success(
                    format!("皮肤已激活：id={}，前端已即时热更新生效", id),
                    EXECUTOR_ID,
                )
            }
            Err(e) => FunctionToolResult::failure(
                &format!("激活皮肤失败: {}", e),
                EXECUTOR_ID,
            ),
        }
    }
}

// ─── createSkin 工具 ────────────────────────────────────────

/// 新增皮肤工具
///
/// 创建一个新皮肤，自动生成唯一 id；可选传入初始 skin.json 内容。
pub struct CreateSkinTool {
    manager: Arc<SkinManager>,
    event_handler: Option<Arc<dyn SkinEventHandler>>,
}

impl CreateSkinTool {
    pub fn new(manager: Arc<SkinManager>, event_handler: Option<Arc<dyn SkinEventHandler>>) -> Self {
        Self {
            manager,
            event_handler,
        }
    }
}

#[async_trait::async_trait]
impl FunctionTool for CreateSkinTool {
    fn name(&self) -> &str {
        "createSkin"
    }

    fn description(&self) -> &str {
        "新增皮肤：传入名称创建新皮肤（id 自动生成），可选传入初始 skin.json 内容定义颜色/布局等样式；创建后用 applySkin 激活"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "name",
                "string",
                Some(true),
                "皮肤显示名称（支持中文）",
            ),
            FunctionToolParam::new(
                "skinJson",
                "string",
                Some(false),
                "初始 skin.json 内容（JSON 字符串）；可不传，创建空白皮肤后再用 updateSkin 修改。若传入，id 和 name 会由系统自动覆盖",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let name = match arguments["name"].as_str() {
            Some(s) if !s.trim().is_empty() => s,
            _ => {
                return FunctionToolResult::failure(
                    "Missing required parameter: name",
                    EXECUTOR_ID,
                )
            }
        };
        let skin_json = arguments["skinJson"].as_str().filter(|s| !s.trim().is_empty());

        match self.manager.create_skin(name, skin_json) {
            Ok(info) => {
                if let Some(handler) = &self.event_handler {
                    handler.notify_skin_changed();
                }
                FunctionToolResult::success(
                    format!(
                        "皮肤创建成功：id={}，name={}，version={}；用 applySkin 激活",
                        info.id, info.name, info.version
                    ),
                    EXECUTOR_ID,
                )
            }
            Err(e) => FunctionToolResult::failure(
                &format!("皮肤创建失败: {}", e),
                EXECUTOR_ID,
            ),
        }
    }
}

// ─── updateSkin 工具 ────────────────────────────────────────

/// 修改皮肤工具
///
/// 修改指定皮肤的 skin.json 内容，id 保持不变。
pub struct UpdateSkinTool {
    manager: Arc<SkinManager>,
    event_handler: Option<Arc<dyn SkinEventHandler>>,
}

impl UpdateSkinTool {
    pub fn new(manager: Arc<SkinManager>, event_handler: Option<Arc<dyn SkinEventHandler>>) -> Self {
        Self {
            manager,
            event_handler,
        }
    }
}

#[async_trait::async_trait]
impl FunctionTool for UpdateSkinTool {
    fn name(&self) -> &str {
        "updateSkin"
    }

    fn description(&self) -> &str {
        "修改皮肤：传入皮肤 id 与新的 skin.json 内容，覆盖该皮肤的样式配置（id 保持不变）；建议先用 getSkin 获取原内容再修改"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "id",
                "string",
                Some(true),
                "要修改的皮肤 ID（可用 listSkins 查询）",
            ),
            FunctionToolParam::new(
                "skinJson",
                "string",
                Some(true),
                "新的 skin.json 内容（JSON 字符串），必填字段：name、version；colors/layout 的键必须是以 -- 开头的 CSS 变量；id 会由系统强制保持不变",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let id = match arguments["id"].as_str() {
            Some(s) if !s.trim().is_empty() => s,
            _ => {
                return FunctionToolResult::failure(
                    "Missing required parameter: id",
                    EXECUTOR_ID,
                )
            }
        };
        let skin_json = match arguments["skinJson"].as_str() {
            Some(s) if !s.trim().is_empty() => s,
            _ => {
                return FunctionToolResult::failure(
                    "Missing required parameter: skinJson",
                    EXECUTOR_ID,
                )
            }
        };

        match self.manager.update_skin_json(id, skin_json) {
            Ok(info) => {
                if let Some(handler) = &self.event_handler {
                    handler.notify_skin_changed();
                }
                FunctionToolResult::success(
                    format!(
                        "皮肤修改成功：id={}，name={}，version={}",
                        info.id, info.name, info.version
                    ),
                    EXECUTOR_ID,
                )
            }
            Err(e) => FunctionToolResult::failure(
                &format!("皮肤修改失败: {}", e),
                EXECUTOR_ID,
            ),
        }
    }
}

// ─── deleteSkin 工具 ────────────────────────────────────────

/// 删除皮肤工具
///
/// 删除指定皮肤（内置皮肤不可删除）。
pub struct DeleteSkinTool {
    manager: Arc<SkinManager>,
    event_handler: Option<Arc<dyn SkinEventHandler>>,
}

impl DeleteSkinTool {
    pub fn new(manager: Arc<SkinManager>, event_handler: Option<Arc<dyn SkinEventHandler>>) -> Self {
        Self {
            manager,
            event_handler,
        }
    }
}

#[async_trait::async_trait]
impl FunctionTool for DeleteSkinTool {
    fn name(&self) -> &str {
        "deleteSkin"
    }

    fn description(&self) -> &str {
        "删除皮肤：传入皮肤 id 删除该皮肤（内置皮肤不可删除）；若删除的是当前激活皮肤，将自动回退到默认皮肤"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "id",
            "string",
            Some(true),
            "要删除的皮肤 ID（可用 listSkins 查询）",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let id = match arguments["id"].as_str() {
            Some(s) if !s.trim().is_empty() => s,
            _ => {
                return FunctionToolResult::failure(
                    "Missing required parameter: id",
                    EXECUTOR_ID,
                )
            }
        };

        match self.manager.uninstall(id) {
            Ok(()) => {
                if let Some(handler) = &self.event_handler {
                    handler.notify_skin_changed();
                }
                FunctionToolResult::success(
                    format!("皮肤已删除：id={}", id),
                    EXECUTOR_ID,
                )
            }
            Err(e) => FunctionToolResult::failure(
                &format!("删除皮肤失败: {}", e),
                EXECUTOR_ID,
            ),
        }
    }
}

// ─── listSkins 工具 ─────────────────────────────────────────

/// 列出皮肤工具
///
/// 返回已安装皮肤列表（含当前皮肤标记）。
pub struct ListSkinsTool {
    manager: Arc<SkinManager>,
}

impl ListSkinsTool {
    pub fn new(manager: Arc<SkinManager>) -> Self {
        Self { manager }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ListSkinsTool {
    fn name(&self) -> &str {
        "listSkins"
    }

    fn description(&self) -> &str {
        "列出已安装的全部皮肤（id/name/version/是否为当前皮肤/是否内置）；用于查找要激活、修改或删除的皮肤"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![]
    }

    async fn execute(&self, _arguments: Value) -> FunctionToolResult {
        let skins = match self.manager.list_skins() {
            Ok(skins) => skins,
            Err(e) => {
                return FunctionToolResult::failure(
                    &format!("获取皮肤列表失败: {}", e),
                    EXECUTOR_ID,
                )
            }
        };
        let active_id = self.manager.active_id();
        let items: Vec<Value> = skins
            .iter()
            .map(|s| {
                serde_json::json!({
                    "id": s.id,
                    "name": s.name,
                    "version": s.version,
                    "active": s.id == active_id,
                    "builtin": self.manager.is_builtin(&s.id),
                })
            })
            .collect();
        FunctionToolResult::success(
            serde_json::to_string(&serde_json::json!({
                "activeId": active_id,
                "skins": items,
            }))
            .unwrap_or_else(|_| "{}".to_string()),
            EXECUTOR_ID,
        )
    }
}

// ─── getSkin 工具 ───────────────────────────────────────────

/// 获取皮肤工具
///
/// 返回指定皮肤的完整 skin.json 内容。
pub struct GetSkinTool {
    manager: Arc<SkinManager>,
}

impl GetSkinTool {
    pub fn new(manager: Arc<SkinManager>) -> Self {
        Self { manager }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GetSkinTool {
    fn name(&self) -> &str {
        "getSkin"
    }

    fn description(&self) -> &str {
        "获取指定皮肤的完整 skin.json 内容；在现有皮肤基础上修改时使用，修改后用 updateSkin 写回"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "id",
            "string",
            Some(true),
            "皮肤 ID（可用 listSkins 查询）",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let id = match arguments["id"].as_str() {
            Some(s) if !s.trim().is_empty() => s,
            _ => {
                return FunctionToolResult::failure("Missing required parameter: id", EXECUTOR_ID)
            }
        };

        match self.manager.get_skin(id) {
            Ok((_, value)) => FunctionToolResult::success(
                serde_json::to_string_pretty(&value)
                    .unwrap_or_else(|_| value.to_string()),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(
                &format!("获取皮肤失败: {}", e),
                EXECUTOR_ID,
            ),
        }
    }
}

// ─── 工具构建 ────────────────────────────────────────────────

/// 构建皮肤分类的全部工具；SkinManager 缺失时返回空（分类由外层隐藏）
pub fn build_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    match &ctx.skin_manager {
        Some(manager) => {
            let handler = ctx.skin_event_handler.clone();
            vec![
                Arc::new(ApplySkinTool::new(manager.clone(), handler.clone())),
                Arc::new(CreateSkinTool::new(manager.clone(), handler.clone())),
                Arc::new(UpdateSkinTool::new(manager.clone(), handler.clone())),
                Arc::new(DeleteSkinTool::new(manager.clone(), handler.clone())),
                Arc::new(ListSkinsTool::new(manager.clone())),
                Arc::new(GetSkinTool::new(manager.clone())),
            ]
        }
        None => vec![],
    }
}
