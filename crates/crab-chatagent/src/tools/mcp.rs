//! MCP 工具模块
//!
//! 将 MCP Server 提供的远端工具包装为 [`FunctionTool`] 代理，
//! 每个已连接的 MCP Server 生成一个独立的工具分类（category_id = `mcp:<serverId>`），
//! 接入渐进式加载与权限控制体系。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use crab_reactmodel::ToolCategory;
use serde_json::Value;

use crate::handler::{McpHandler, McpToolMeta};
use crate::tools::{ToolBuildContext, build_dynamic_category};

const EXECUTOR_ID: &str = "mcp";

const RESULT_CHAR_BUDGET: usize = 8000;
const RESULT_TRUNCATED_HINT: &str = "结果已截断，可缩小查询范围或分次获取";

/// 构建所有已连接 MCP Server 的工具分类
pub fn build_categories(ctx: &ToolBuildContext) -> Vec<ToolCategory> {
    let Some(ref handler) = ctx.mcp_handler else {
        return Vec::new();
    };

    let mut seen_names = std::collections::HashSet::new();
    let mut categories = Vec::new();
    for server in handler.list_connected_servers() {
        let tools: Vec<Arc<dyn FunctionTool>> = handler
            .list_server_tools(&server.id)
            .into_iter()
            .map(|meta| {
                let mut proxy = McpToolProxy::new(
                    handler.clone(),
                    server.id.clone(),
                    &server.name,
                    meta,
                );
                proxy.display_name =
                    dedup_display_name(&mut seen_names, &server.id, proxy.display_name.clone());
                Arc::new(proxy) as Arc<dyn FunctionTool>
            })
            .collect();

        let description = server
            .description
            .clone()
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| format!("MCP 服务器 {} 提供的工具", server.name));
        categories.push(build_dynamic_category(
            &format!("mcp:{}", server.id),
            &format!("MCP: {}", server.name),
            &description,
            tools,
            &ctx.permission_map,
        ));
    }
    categories
}

/// MCP 远端工具代理
///
/// 工具名按 `mcp_<清洗后的server名>_<原工具名>` 生成，避免与其他工具冲突。
pub struct McpToolProxy {
    handler: Arc<dyn McpHandler>,
    server_id: String,
    tool_name: String,
    display_name: String,
    description: String,
    parameters: Vec<FunctionToolParam>,
}

impl McpToolProxy {
    pub fn new(
        handler: Arc<dyn McpHandler>,
        server_id: String,
        server_name: &str,
        meta: McpToolMeta,
    ) -> Self {
        let display_name = sanitize_tool_name(&server_id, server_name, &meta.name);
        let description = meta
            .description
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| format!("MCP 服务器 {} 的工具 {}", server_name, meta.name));
        let parameters = parse_input_schema(&meta.input_schema);
        Self {
            handler,
            server_id,
            tool_name: meta.name,
            display_name,
            description,
            parameters,
        }
    }
}

#[async_trait::async_trait]
impl FunctionTool for McpToolProxy {
    fn name(&self) -> &str {
        &self.display_name
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        self.parameters.clone()
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        match self
            .handler
            .call_tool(&self.server_id, &self.tool_name, arguments)
            .await
        {
            Ok(result) => FunctionToolResult::success(
                crate::util::memory_text::truncate_with_hint(
                    &result,
                    RESULT_CHAR_BUDGET,
                    RESULT_TRUNCATED_HINT,
                ),
                EXECUTOR_ID,
            ),
            Err(e) => FunctionToolResult::failure(
                format!("MCP 工具调用失败: {e}"),
                EXECUTOR_ID,
            ),
        }
    }
}

/// 生成符合 function call 命名规范（`^[a-zA-Z0-9_-]{1,64}$`）的工具名
pub fn mcp_display_name(server_id: &str, server_name: &str, tool_name: &str) -> String {
    sanitize_tool_name(server_id, server_name, tool_name)
}

/// 跨 server 去重：display_name 已存在时追加 4 位 server 哈希后缀，
/// 与权限树（src-tauri 侧）生成工具名使用同一逻辑，保证 DENY/ASK 配置对得上实际工具
pub fn dedup_display_name(
    seen: &mut std::collections::HashSet<String>,
    server_id: &str,
    display_name: String,
) -> String {
    if seen.insert(display_name.clone()) {
        return display_name;
    }
    let suffix = fnv1a64(server_id.as_bytes()) & 0xffff;
    tracing::warn!(
        server_id = %server_id,
        display_name = %display_name,
        "MCP 工具名重复，追加 server 哈希后缀"
    );
    let name = format!("{display_name}_{suffix:04x}");
    seen.insert(name.clone());
    name
}

/// 生成符合 function call 命名规范（`^[a-zA-Z0-9_-]{1,64}$`）的工具名
///
/// 连续非法字符折叠为单个 `_`；发生过字符替换或超长时追加 8 位哈希后缀保证唯一
fn sanitize_tool_name(server_id: &str, server_name: &str, tool_name: &str) -> String {
    let (server_slug, server_replaced) = slug(server_name);
    let (tool_slug, tool_replaced) = slug(tool_name);
    let mut name = format!("mcp_{server_slug}_{tool_slug}");
    if server_replaced || tool_replaced || name.len() > 64 {
        let hash = fnv1a64(format!("{server_id}\0{server_name}\0{tool_name}").as_bytes());
        let suffix = format!("_{:08x}", hash & 0xffff_ffff);
        if name.len() + suffix.len() > 64 {
            name = name.chars().take(64 - suffix.len()).collect();
        }
        name.push_str(&suffix);
    }
    name
}

/// slug 化：非法字符（非 [a-zA-Z0-9_-]）连续折叠为单个 `_`，返回 (slug, 是否发生替换)
fn slug(s: &str) -> (String, bool) {
    let mut out = String::new();
    let mut replaced = false;
    let mut pending_underscore = false;
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            if pending_underscore {
                out.push('_');
                pending_underscore = false;
            }
            out.push(c);
        } else {
            replaced = true;
            if !out.is_empty() {
                pending_underscore = true;
            }
        }
    }
    if out.is_empty() {
        out.push('x');
    }
    (out, replaced)
}

/// FNV-1a 64bit 哈希
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in bytes {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// 将 MCP inputSchema（JSON Schema object）转换为函数参数列表
fn parse_input_schema(schema: &Value) -> Vec<FunctionToolParam> {
    let mut params = Vec::new();
    let Some(properties) = schema.get("properties").and_then(|v| v.as_object()) else {
        return params;
    };
    let required: Vec<&str> = schema
        .get("required")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter_map(|v| v.as_str()).collect())
        .unwrap_or_default();

    for (name, prop) in properties {
        let ty = match prop.get("type") {
            Some(Value::String(t)) => t.clone(),
            Some(Value::Array(arr)) => arr
                .iter()
                .filter_map(|v| v.as_str())
                .find(|t| *t != "null")
                .unwrap_or("string")
                .to_string(),
            _ => "string".to_string(),
        };
        let description = prop
            .get("description")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        params.push(
            FunctionToolParam::new(
                name.clone(),
                ty,
                Some(required.contains(&name.as_str())),
                description,
            )
            .with_schema(prop.clone()),
        );
    }
    params
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_tool_name() {
        assert_eq!(
            sanitize_tool_name("srv1", "filesystem", "read_file"),
            "mcp_filesystem_read_file"
        );
        // 纯中文 server 名：slug 为空回退为 x，替换发生时追加哈希后缀
        let chinese = sanitize_tool_name("srv1", "我的服务", "get.time");
        assert!(chinese.starts_with("mcp_x_get_time_"), "实际: {chinese}");
        assert_eq!(chinese.len(), "mcp_x_get_time_".len() + 8);
        // 相同输入输出稳定
        assert_eq!(chinese, sanitize_tool_name("srv1", "我的服务", "get.time"));
        // 不同 server_id 同名工具产生不同名字
        assert_ne!(
            sanitize_tool_name("srv2", "我的服务", "get.time"),
            chinese
        );
        // 长名字截断后不超过 64 且哈希后缀完整保留
        let long = sanitize_tool_name("srv1", &"s".repeat(60), &"t".repeat(60));
        assert_eq!(long.len(), 64);
        let (prefix, suffix) = long.rsplit_once('_').unwrap();
        assert_eq!(suffix.len(), 8);
        assert!(suffix.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(prefix, &long[..long.len() - 9]);
    }

    #[test]
    fn test_parse_input_schema() {
        let schema = serde_json::json!({
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "文件路径"},
                "count": {"type": "integer"},
                "mode": {"type": ["string", "null"]}
            },
            "required": ["path"]
        });
        let params = parse_input_schema(&schema);
        assert_eq!(params.len(), 3);
        let path = params.iter().find(|p| p.name == "path").unwrap();
        assert_eq!(path.r#type, "string");
        assert_eq!(path.required, Some(true));
        let count = params.iter().find(|p| p.name == "count").unwrap();
        assert_eq!(count.r#type, "integer");
        assert_eq!(count.required, Some(false));
        let mode = params.iter().find(|p| p.name == "mode").unwrap();
        assert_eq!(mode.r#type, "string");
        let path_schema = path.schema.as_ref().unwrap();
        assert_eq!(path_schema["type"], "string");
        assert_eq!(path_schema["description"], "文件路径");
        assert_eq!(mode.schema.as_ref().unwrap()["type"], serde_json::json!(["string", "null"]));
    }
}
