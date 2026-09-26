//! 看板工具模块
//!
//! 提供看板（整页自包含 HTML，可含多个卡片区块）创建/修改/删除/查询的专用工具，
//! 数据操作由 [`WidgetHandler`] 完成，
//! 变更后通过 [`WidgetEventHandler`] 通知前端看板刷新。
//!
//! 工作流：
//! 1. 用 listBoards 查看已有看板（不含 HTML 正文，避免上下文膨胀）
//! 2. 用 createBoard 创建新看板（整页 HTML，可网格布局多个卡片区块；规范见 widget-designer 技能）
//! 3. 用 getBoard 获取现有看板完整 HTML，修改后用 updateBoard 写回（局部迭代）
//! 4. 用 deleteBoard 删除不再需要的看板

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde_json::Value;

use crate::handler::{WidgetEventHandler, WidgetHandler, WidgetSaveDto};
use crate::tools::ToolBuildContext;

/// 看板组件工具执行器标识
const EXECUTOR_ID: &str = "widget";

/// 单组件 HTML 大小上限（512KB），防止上下文与存储膨胀
const MAX_HTML_BYTES: usize = 512 * 1024;

// ─── HTML 校验 ───────────────────────────────────────────────

/// 校验组件 HTML：非空、大小上限、完整文档结构、禁止外部资源引用。
/// 校验失败返回给模型的修正提示。
fn validate_widget_html(html: &str) -> Result<(), String> {
    let trimmed = html.trim();
    if trimmed.is_empty() {
        return Err("html 不能为空：请传入完整的自包含 HTML 文档".to_string());
    }
    if trimmed.len() > MAX_HTML_BYTES {
        return Err(format!(
            "html 过大（{} 字节），上限 512KB；请精简样式与脚本后重试",
            trimmed.len()
        ));
    }
    if !trimmed.to_lowercase().contains("</html>") {
        return Err(
            "html 缺少 </html> 结束标签：必须传入完整文档（<!doctype html> 开头，</html> 结尾）"
                .to_string(),
        );
    }
    // 禁止外部资源引用：组件运行在无网络依赖的沙箱 iframe 中，脚本/样式/图片一律内联
    let lower = trimmed.to_lowercase();
    for tag in ["script", "link", "iframe", "img", "source", "video", "audio"] {
        if external_ref_in(&lower, tag) {
            return Err(format!(
                "检测到 <{tag}> 引用外部 http(s) 资源：组件禁止外部网络依赖，\
                 脚本与样式必须内联，图标用内联 SVG 或 emoji，图片用 data: URL"
            ));
        }
    }
    Ok(())
}

/// 检查某标签是否存在外部 http(s) 的 src/href 引用
fn external_ref_in(html_lower: &str, tag: &str) -> bool {
    let mut search_from = 0;
    while let Some(start) = html_lower[search_from..].find(&format!("<{tag}")) {
        let abs_start = search_from + start;
        let Some(end) = html_lower[abs_start..].find('>') else {
            break;
        };
        let tag_body = &html_lower[abs_start..abs_start + end];
        if tag_body.contains("src=\"http") || tag_body.contains("src='http") {
            return true;
        }
        if tag_body.contains("href=\"http") || tag_body.contains("href='http") {
            return true;
        }
        search_from = abs_start + end;
    }
    false
}

// ─── createBoard 工具 ───────────────────────────────────────

/// 创建看板组件工具
pub struct CreateWidgetTool {
    handler: Arc<dyn WidgetHandler>,
    event_handler: Option<Arc<dyn WidgetEventHandler>>,
}

impl CreateWidgetTool {
    pub fn new(
        handler: Arc<dyn WidgetHandler>,
        event_handler: Option<Arc<dyn WidgetEventHandler>>,
    ) -> Self {
        Self {
            handler,
            event_handler,
        }
    }
}

#[async_trait::async_trait]
impl FunctionTool for CreateWidgetTool {
    fn name(&self) -> &str {
        "createBoard"
    }

    fn description(&self) -> &str {
        "创建新看板并保存：传入名称、用途描述与完整的自包含 HTML **页面**——看板即整页，\
         可在页面里用网格布局编排多个卡片区块（如监控卡+告警卡+待办卡组成的运维看板）；\
         支持维护多个看板。动态数据用 window.axiom.getData('数据源') 获取\
         （规范先用 getSkill 加载 widget-designer 技能）。创建后可在对话中继续要求修改"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("name", "string", Some(true), "看板显示名称（如「运维总览」）"),
            FunctionToolParam::new(
                "description",
                "string",
                Some(true),
                "看板用途一句话描述（如「服务器 CPU/内存/告警一屏总览」）",
            ),
            FunctionToolParam::new(
                "html",
                "string",
                Some(true),
                "完整的自包含 HTML 页面（<!doctype html> 开头、</html> 结尾，内联 CSS/JS，禁止引用外部 http(s) 资源），页面内可网格布局多个卡片区块",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let name = arguments["name"].as_str().unwrap_or_default().trim().to_string();
        let description = arguments["description"].as_str().unwrap_or_default().trim().to_string();
        let html = arguments["html"].as_str().unwrap_or_default();

        if name.is_empty() {
            return FunctionToolResult::failure("Missing required parameter: name", EXECUTOR_ID);
        }
        if let Err(msg) = validate_widget_html(html) {
            return FunctionToolResult::failure(&msg, EXECUTOR_ID);
        }

        match self
            .handler
            .create(WidgetSaveDto { name, description, html: html.to_string() }, None)
        {
            Ok(vo) => {
                if let Some(handler) = &self.event_handler {
                    handler.notify_widget_changed();
                }
                FunctionToolResult::success(
                    format!(
                        "看板创建成功：id={}，name={}，已保存；用户可在看板管理页查看，\
                         需要调整时用 getBoard 获取后 updateBoard 修改",
                        vo.id, vo.name
                    ),
                    EXECUTOR_ID,
                )
            }
            Err(e) => FunctionToolResult::failure(&format!("看板创建失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── updateBoard 工具 ───────────────────────────────────────

/// 修改看板组件工具
pub struct UpdateWidgetTool {
    handler: Arc<dyn WidgetHandler>,
    event_handler: Option<Arc<dyn WidgetEventHandler>>,
}

impl UpdateWidgetTool {
    pub fn new(
        handler: Arc<dyn WidgetHandler>,
        event_handler: Option<Arc<dyn WidgetEventHandler>>,
    ) -> Self {
        Self {
            handler,
            event_handler,
        }
    }
}

#[async_trait::async_trait]
impl FunctionTool for UpdateWidgetTool {
    fn name(&self) -> &str {
        "updateBoard"
    }

    fn description(&self) -> &str {
        "修改看板的 HTML 内容（名称与描述保持不变）：先用 getBoard 获取现有整页 HTML，\
         在其基础上做局部修改后整体传入；用户要求调整已有看板的样式、布局或数据展示时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("id", "string", Some(true), "看板 ID（可用 listBoards 查询）"),
            FunctionToolParam::new(
                "html",
                "string",
                Some(true),
                "修改后的完整自包含 HTML 页面（整体覆盖，内联 CSS/JS，禁止外部资源引用）",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let id = match arguments["id"].as_str() {
            Some(s) if !s.trim().is_empty() => s,
            _ => return FunctionToolResult::failure("Missing required parameter: id", EXECUTOR_ID),
        };
        let html = match arguments["html"].as_str() {
            Some(s) if !s.trim().is_empty() => s,
            _ => {
                return FunctionToolResult::failure(
                    "Missing required parameter: html",
                    EXECUTOR_ID,
                )
            }
        };
        if let Err(msg) = validate_widget_html(html) {
            return FunctionToolResult::failure(&msg, EXECUTOR_ID);
        }

        match self.handler.update_html(id, html) {
            Ok(vo) => {
                if let Some(handler) = &self.event_handler {
                    handler.notify_widget_changed();
                }
                FunctionToolResult::success(
                    format!("看板修改成功：id={}，name={}，看板内容已更新", vo.id, vo.name),
                    EXECUTOR_ID,
                )
            }
            Err(e) => FunctionToolResult::failure(&format!("看板修改失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── deleteBoard 工具 ───────────────────────────────────────

/// 删除看板组件工具
pub struct DeleteWidgetTool {
    handler: Arc<dyn WidgetHandler>,
    event_handler: Option<Arc<dyn WidgetEventHandler>>,
}

impl DeleteWidgetTool {
    pub fn new(
        handler: Arc<dyn WidgetHandler>,
        event_handler: Option<Arc<dyn WidgetEventHandler>>,
    ) -> Self {
        Self {
            handler,
            event_handler,
        }
    }
}

#[async_trait::async_trait]
impl FunctionTool for DeleteWidgetTool {
    fn name(&self) -> &str {
        "deleteBoard"
    }

    fn description(&self) -> &str {
        "删除看板：传入看板 id 删除该看板（固定在桌面的窗口与桌面快捷方式一并失效）；用户明确要求删除看板时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "id",
            "string",
            Some(true),
            "要删除的看板 ID（可用 listBoards 查询）",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let id = match arguments["id"].as_str() {
            Some(s) if !s.trim().is_empty() => s,
            _ => return FunctionToolResult::failure("Missing required parameter: id", EXECUTOR_ID),
        };

        match self.handler.delete(id) {
            Ok(()) => {
                if let Some(handler) = &self.event_handler {
                    handler.notify_widget_changed();
                }
                FunctionToolResult::success(format!("组件已删除：id={}", id), EXECUTOR_ID)
            }
            Err(e) => FunctionToolResult::failure(&format!("组件删除失败: {}", e), EXECUTOR_ID),
        }
    }
}

// ─── listBoards 工具 ────────────────────────────────────────

/// 列出看板组件工具
pub struct ListWidgetsTool {
    handler: Arc<dyn WidgetHandler>,
}

impl ListWidgetsTool {
    pub fn new(handler: Arc<dyn WidgetHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for ListWidgetsTool {
    fn name(&self) -> &str {
        "listBoards"
    }

    fn description(&self) -> &str {
        "列出全部看板（id/name/描述/是否固定/排序，不含 HTML 正文）；查找目标看板或核对已有看板时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![]
    }

    async fn execute(&self, _arguments: Value) -> FunctionToolResult {
        let items: Vec<Value> = self
            .handler
            .list()
            .iter()
            .map(|w| {
                serde_json::json!({
                    "id": w.id,
                    "name": w.name,
                    "description": w.description,
                    "pinned": w.pinned,
                    "sortOrder": w.sort_order,
                })
            })
            .collect();
        FunctionToolResult::success(
            serde_json::to_string(&items).unwrap_or_else(|_| "[]".to_string()),
            EXECUTOR_ID,
        )
    }
}

// ─── getBoard 工具 ──────────────────────────────────────────

/// 获取看板组件工具
pub struct GetWidgetTool {
    handler: Arc<dyn WidgetHandler>,
}

impl GetWidgetTool {
    pub fn new(handler: Arc<dyn WidgetHandler>) -> Self {
        Self { handler }
    }
}

#[async_trait::async_trait]
impl FunctionTool for GetWidgetTool {
    fn name(&self) -> &str {
        "getBoard"
    }

    fn description(&self) -> &str {
        "获取指定看板的完整信息（含整页 HTML 源码）；在现有看板基础上修改时使用，修改后用 updateBoard 写回"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "id",
            "string",
            Some(true),
            "看板 ID（可用 listBoards 查询）",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let id = match arguments["id"].as_str() {
            Some(s) if !s.trim().is_empty() => s,
            _ => return FunctionToolResult::failure("Missing required parameter: id", EXECUTOR_ID),
        };

        match self.handler.get(id) {
            Some(vo) => FunctionToolResult::success(
                serde_json::to_string(&serde_json::json!({
                    "id": vo.id,
                    "name": vo.name,
                    "description": vo.description,
                    "html": vo.html,
                }))
                .unwrap_or_default(),
                EXECUTOR_ID,
            ),
            None => FunctionToolResult::failure(
                &format!("未找到组件 id={id}，可用 listBoards 查询"),
                EXECUTOR_ID,
            ),
        }
    }
}

// ─── 工具构建 ────────────────────────────────────────────────

/// 构建看板组件分类的全部工具；WidgetHandler 缺失时返回空（分类由外层隐藏）
pub fn build_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    match &ctx.widget_handler {
        Some(handler) => {
            let event = ctx.widget_event_handler.clone();
            vec![
                Arc::new(CreateWidgetTool::new(handler.clone(), event.clone())),
                Arc::new(UpdateWidgetTool::new(handler.clone(), event.clone())),
                Arc::new(DeleteWidgetTool::new(handler.clone(), event.clone())),
                Arc::new(ListWidgetsTool::new(handler.clone())),
                Arc::new(GetWidgetTool::new(handler.clone())),
            ]
        }
        None => vec![],
    }
}
