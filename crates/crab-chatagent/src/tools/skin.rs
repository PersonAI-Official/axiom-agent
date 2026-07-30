//! 皮肤工具模块
//!
//! 提供皮肤生成/安装/激活/查询的专用工具，
//! 皮肤数据操作由 `crab_skin::SkinManager` 完成（含完整校验），
//! 安装/激活成功后通过 [`SkinEventHandler`] 通知前端热更新。
//!
//! 工作流：
//! 1. 用 listSkins 查看已安装皮肤，避免 id 冲突
//! 2. （可选）用 getSkin 获取现有皮肤的 skin.json 作为修改基础
//! 3. 用 applySkin 写入完整 skin.json 并激活，前端即时热更新生效

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use crab_skin::SkinManager;
use serde_json::Value;

use crate::handler::SkinEventHandler;
use crate::tools::ToolBuildContext;

/// 皮肤工具执行器标识
const EXECUTOR_ID: &str = "skin";

// ─── applySkin 工具 ─────────────────────────────────────────

/// 应用皮肤工具
///
/// 将完整 skin.json 安装到皮肤目录（覆盖同 id 皮肤），
/// 可选设为当前皮肤并通知前端热更新。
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
        "生成或修改界面皮肤：传入完整 skin.json 内容（含 id/name/version/colors 等字段），安装到皮肤目录并可选设为当前皮肤，前端即时热更新生效；同 id 皮肤会被覆盖，生成前先用 listSkins 避免 id 冲突"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new(
                "skinJson",
                "string",
                Some(true),
                "完整 skin.json 内容（JSON 字符串），必填字段：id（字母/数字/下划线/中划线，1-64字符）、name、version；colors/layout 的键必须是以 -- 开头的 CSS 变量",
            ),
            FunctionToolParam::new(
                "activate",
                "boolean",
                Some(false),
                "是否设为当前皮肤（默认 true）",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let skin_json = match arguments["skinJson"].as_str() {
            Some(s) if !s.trim().is_empty() => s,
            _ => {
                return FunctionToolResult::failure(
                    "Missing required parameter: skinJson",
                    EXECUTOR_ID,
                )
            }
        };
        let activate = arguments["activate"].as_bool().unwrap_or(true);

        let info = match self.manager.install_files(skin_json, None) {
            Ok(info) => info,
            Err(e) => {
                return FunctionToolResult::failure(
                    &format!("皮肤校验失败: {}", e),
                    EXECUTOR_ID,
                )
            }
        };

        let activated = if activate {
            match self.manager.activate_skin(&info.id) {
                Ok(()) => true,
                Err(e) => {
                    return FunctionToolResult::failure(
                        &format!("皮肤已安装(id={})，但激活失败: {}", info.id, e),
                        EXECUTOR_ID,
                    )
                }
            }
        } else {
            false
        };

        if let Some(handler) = &self.event_handler {
            handler.notify_skin_changed();
        }

        if activated {
            FunctionToolResult::success(
                format!(
                    "皮肤应用成功：id={}，name={}，version={}，已设为当前皮肤并即时生效",
                    info.id, info.name, info.version
                ),
                EXECUTOR_ID,
            )
        } else {
            FunctionToolResult::success(
                format!(
                    "皮肤安装成功：id={}，name={}，version={}，未激活（当前皮肤不变）",
                    info.id, info.name, info.version
                ),
                EXECUTOR_ID,
            )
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
        "列出已安装的全部皮肤（id/name/version/是否为当前皮肤/是否内置）；生成皮肤前用于避免 id 冲突，或查找要修改的现有皮肤"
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
        "获取指定皮肤的完整 skin.json 内容；在现有皮肤基础上修改时使用，修改后用 applySkin 写回"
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
        Some(manager) => vec![
            Arc::new(ApplySkinTool::new(
                manager.clone(),
                ctx.skin_event_handler.clone(),
            )),
            Arc::new(ListSkinsTool::new(manager.clone())),
            Arc::new(GetSkinTool::new(manager.clone())),
        ],
        None => vec![],
    }
}
