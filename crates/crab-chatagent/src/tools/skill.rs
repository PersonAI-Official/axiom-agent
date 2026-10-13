//! 技能管理工具模块
//!
//! 对应 Java: `chatagent/agent/tools/skill/` 包
//!
//! 提供技能的读取和写入工具，包括技能的增删改查、检索、远程技能安装等操作。

use std::sync::Arc;

use crab_chatmodel::{FunctionTool, FunctionToolParam, FunctionToolResult};
use serde_json::Value;

use crate::handler::skill::SkillSaveDto;
use crate::handler::{EmbeddingProvider, SkillHandler};
use crate::tools::ToolBuildContext;

const READ_EXECUTOR_ID: &str = "skillRead";
const WRITE_EXECUTOR_ID: &str = "skillWrite";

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

/// 将技能名称清洗为 `.skills/` 下的一级目录名
///
/// 非法（含路径分隔符/盘符/控制字符，或清洗后为空）时返回 None，防止落盘时逃出 `.skills` 目录
fn skill_dir_name(name: &str) -> Option<String> {
    // 去首尾空白与结尾的 `.`/空格（Windows 建目录时会吞掉，避免路径前后不一致）
    let name = name.trim().trim_end_matches(['.', ' ']);
    if name.is_empty() {
        return None;
    }
    if name
        .chars()
        .any(|c| matches!(c, '/' | '\\' | ':' | '\0') || c.is_control())
    {
        return None;
    }
    Some(name.to_string())
}

// ─── 读取工具 ────────────────────────────────────────────────

/// 将数据库技能资源同步到工作空间 `.skills/<技能名>/` 目录
pub struct LoadSkillToFilesTool {
    handler: Arc<dyn SkillHandler>,
    workspace: String,
}

#[async_trait::async_trait]
impl FunctionTool for LoadSkillToFilesTool {
    fn name(&self) -> &str {
        "loadSkillToFiles"
    }

    fn description(&self) -> &str {
        "将数据库中的技能资源同步到工作空间 `.skills/<技能名>/` 目录；需要直接在文件系统访问技能文件时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "name",
            "string",
            Some(true),
            "技能名称",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let name = match require_str(&arguments, "name", READ_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let detail = match self.handler.get_by_name(&name) {
            Some(d) => d,
            None => {
                return FunctionToolResult::failure(
                    format!("未找到技能，名称: {}", name),
                    READ_EXECUTOR_ID,
                )
            }
        };
        let dir_name = match skill_dir_name(&detail.name) {
            Some(d) => d,
            None => {
                return FunctionToolResult::failure(
                    format!("技能名称含非法路径字符，无法同步: {}", name),
                    READ_EXECUTOR_ID,
                )
            }
        };
        let target_dir = std::path::Path::new(&self.workspace)
            .join(".skills")
            .join(&dir_name);
        let target = target_dir.to_string_lossy().to_string();
        let success = self.handler.load_skill_to_files(&detail.id, &target);
        if success {
            FunctionToolResult::success(
                format!("技能资源已同步到目录: {}", target),
                READ_EXECUTOR_ID,
            )
        } else {
            FunctionToolResult::failure(
                format!("技能资源同步失败，技能名称: {}", name),
                READ_EXECUTOR_ID,
            )
        }
    }
}

/// 模糊查询远程技能仓库中的可用技能
pub struct QueryRemoteSkillsTool {
    handler: Arc<dyn SkillHandler>,
}

#[async_trait::async_trait]
impl FunctionTool for QueryRemoteSkillsTool {
    fn name(&self) -> &str {
        "queryRemoteSkills"
    }

    fn description(&self) -> &str {
        "按关键字模糊搜索远程技能仓库中的可用技能；需要引入新能力时先搜索是否已有现成技能"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "keyword",
            "string",
            Some(true),
            "搜索关键字",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let keyword = match require_str(&arguments, "keyword", READ_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let list = self.handler.query_remote_skills(&keyword);
        if list.is_empty() {
            return FunctionToolResult::success(
                "未找到匹配的远程技能".to_string(),
                READ_EXECUTOR_ID,
            );
        }
        let mut output = format!("共找到 {} 个远程技能:\n", list.len());
        for skill in &list {
            output.push_str(&format!(
                "- id: {}\n  name: {}\n  description: {}\n",
                skill.id, skill.skill_name, skill.description
            ));
        }
        FunctionToolResult::success(output, READ_EXECUTOR_ID)
    }
}

/// 根据名称获取技能详情
pub struct GetSkillTool {
    handler: Arc<dyn SkillHandler>,
}

#[async_trait::async_trait]
impl FunctionTool for GetSkillTool {
    fn name(&self) -> &str {
        "getSkill"
    }

    fn description(&self) -> &str {
        "根据技能名称获取技能详情，返回技能正文（SKILL.md）与资源文件清单；获取后按正文指导行动"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "name",
            "string",
            Some(true),
            "技能名称",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let name = match require_str(&arguments, "name", READ_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        match self.handler.get_by_name(&name) {
            Some(skill) => {
                let resources = skill.resources.join(", ");
                let mut output = format!(
                    "name: {}\ndescription: {}\nresources: {}",
                    skill.name, skill.description, resources
                );
                if !skill.content.is_empty() {
                    output.push_str("\n\n");
                    output.push_str(&skill.content);
                }
                FunctionToolResult::success(output, READ_EXECUTOR_ID)
            }
            None => FunctionToolResult::failure(
                format!("未找到技能，名称: {}", name),
                READ_EXECUTOR_ID,
            ),
        }
    }
}

/// 获取技能资源文件内容
pub struct GetSkillResourceTool {
    handler: Arc<dyn SkillHandler>,
}

#[async_trait::async_trait]
impl FunctionTool for GetSkillResourceTool {
    fn name(&self) -> &str {
        "getSkillResource"
    }

    fn description(&self) -> &str {
        "获取指定技能资源文件的内容；读取技能正文（SKILL.md）之外的资源文件（脚本、模板等）时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("name", "string", Some(true), "技能名称"),
            FunctionToolParam::new(
                "resourcePath",
                "string",
                Some(true),
                "资源文件相对路径",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let name = match require_str(&arguments, "name", READ_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let resource_path = match require_str(&arguments, "resourcePath", READ_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let detail = match self.handler.get_by_name(&name) {
            Some(d) => d,
            None => {
                return FunctionToolResult::failure(
                    format!("未找到技能，名称: {}", name),
                    READ_EXECUTOR_ID,
                )
            }
        };
        match self.handler.get_resource(&detail.id, &resource_path) {
            Some(content) => FunctionToolResult::success(content, READ_EXECUTOR_ID),
            None => FunctionToolResult::failure(
                format!(
                    "未找到技能资源，name: {}, resourcePath: {}",
                    name, resource_path
                ),
                READ_EXECUTOR_ID,
            ),
        }
    }
}

/// 下载并安装远程技能到本地
pub struct InstallRemoteSkillTool {
    handler: Arc<dyn SkillHandler>,
}

#[async_trait::async_trait]
impl FunctionTool for InstallRemoteSkillTool {
    fn name(&self) -> &str {
        "installRemoteSkill"
    }

    fn description(&self) -> &str {
        "下载并安装远程技能到本地；确认要使用某个远程技能后调用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "name",
            "string",
            Some(true),
            "远程技能名称",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let name = match require_str(&arguments, "name", READ_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let remote = self
            .handler
            .query_remote_skills(&name)
            .into_iter()
            .find(|s| s.skill_name == name);
        let remote = match remote {
            Some(s) => s,
            None => {
                return FunctionToolResult::failure(
                    format!("未找到远程技能，名称: {}", name),
                    READ_EXECUTOR_ID,
                )
            }
        };
        let result = self.handler.install_remote_skill(&remote.id);
        FunctionToolResult::success(result, READ_EXECUTOR_ID)
    }
}

/// 混合检索技能（分词检索 + 向量检索）
pub struct SearchSkillTool {
    handler: Arc<dyn SkillHandler>,
    embedding_provider: Option<Arc<dyn EmbeddingProvider>>,
}

#[async_trait::async_trait]
impl FunctionTool for SearchSkillTool {
    fn name(&self) -> &str {
        "searchSkill"
    }

    fn description(&self) -> &str {
        "混合检索本地技能（分词检索 + 向量检索）；不确定技能名称、按需求查找可用技能时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new(
            "query",
            "string",
            Some(true),
            "检索关键词",
        )]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let query = match require_str(&arguments, "query", READ_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };

        // 如果有向量嵌入处理器，先生成查询向量
        let embedding: Option<Vec<f32>> = if let Some(ref provider) = self.embedding_provider {
            match provider.embed(&query).await {
                Ok(emb) => Some(emb),
                Err(e) => {
                    return FunctionToolResult::failure(
                        format!("生成查询向量失败: {}", e),
                        READ_EXECUTOR_ID,
                    );
                }
            }
        } else {
            None
        };

        let results = self.handler.search(&query, embedding.as_deref());
        let count = self.handler.count();

        if results.is_empty() {
            return FunctionToolResult::success(
                format!("未找到匹配技能，当前技能总数: {}", count),
                READ_EXECUTOR_ID,
            );
        }

        let mut output = format!("找到 {} 个技能（总数: {}）:\n", results.len(), count);
        for skill in &results {
            output.push_str(&format!(
                "- id: {}\n  name: {}\n  description: {}\n  score: {:.4}\n",
                skill.id, skill.name, skill.description, skill.score
            ));
        }
        FunctionToolResult::success(output, READ_EXECUTOR_ID)
    }
}

// ─── 写入工具 ────────────────────────────────────────────────

/// 添加新技能
pub struct AddSkillTool {
    handler: Arc<dyn SkillHandler>,
}

#[async_trait::async_trait]
impl FunctionTool for AddSkillTool {
    fn name(&self) -> &str {
        "addSkill"
    }

    fn description(&self) -> &str {
        "创建新技能（名称、描述）；技能正文需再用 updateSkillContent 写入"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("name", "string", Some(true), "技能名称"),
            FunctionToolParam::new("description", "string", Some(false), "技能描述"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let name = match require_str(&arguments, "name", WRITE_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        if self.handler.get_by_name(&name).is_some() {
            return FunctionToolResult::failure(
                format!("技能名称已存在: {}", name),
                WRITE_EXECUTOR_ID,
            );
        }
        let description = get_str(&arguments, "description").unwrap_or_default();
        let dto = SkillSaveDto { name, description };
        let id = self.handler.add(dto);
        FunctionToolResult::success(format!("技能创建成功，ID: {}", id), WRITE_EXECUTOR_ID)
    }
}

/// 更新技能基本信息（名称和描述）
pub struct UpdateSkillInfoTool {
    handler: Arc<dyn SkillHandler>,
}

#[async_trait::async_trait]
impl FunctionTool for UpdateSkillInfoTool {
    fn name(&self) -> &str {
        "updateSkillInfo"
    }

    fn description(&self) -> &str {
        "更新技能基本信息（名称和描述）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("id", "string", Some(true), "技能 ID"),
            FunctionToolParam::new("name", "string", Some(true), "技能名称"),
            FunctionToolParam::new("description", "string", Some(true), "技能描述"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let id = match require_str(&arguments, "id", WRITE_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let name = match require_str(&arguments, "name", WRITE_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let description = match require_str(&arguments, "description", WRITE_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let dto = SkillSaveDto { name, description };
        let success = self.handler.update_basic_info(&id, dto);
        if success {
            FunctionToolResult::success("技能基本信息更新成功".to_string(), WRITE_EXECUTOR_ID)
        } else {
            FunctionToolResult::failure(
                format!("技能基本信息更新失败，ID: {}", id),
                WRITE_EXECUTOR_ID,
            )
        }
    }
}

/// 更新技能详情内容
pub struct UpdateSkillContentTool {
    handler: Arc<dyn SkillHandler>,
}

#[async_trait::async_trait]
impl FunctionTool for UpdateSkillContentTool {
    fn name(&self) -> &str {
        "updateSkillContent"
    }

    fn description(&self) -> &str {
        "更新技能正文内容（SKILL.md）"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("id", "string", Some(true), "技能 ID"),
            FunctionToolParam::new("content", "string", Some(true), "技能详情内容"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let id = match require_str(&arguments, "id", WRITE_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let content = match require_str(&arguments, "content", WRITE_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let success = self.handler.update_content(&id, &content);
        if success {
            FunctionToolResult::success("技能详情内容更新成功".to_string(), WRITE_EXECUTOR_ID)
        } else {
            FunctionToolResult::failure(
                format!("技能详情内容更新失败，ID: {}", id),
                WRITE_EXECUTOR_ID,
            )
        }
    }
}

/// 删除技能
pub struct DeleteSkillTool {
    handler: Arc<dyn SkillHandler>,
}

#[async_trait::async_trait]
impl FunctionTool for DeleteSkillTool {
    fn name(&self) -> &str {
        "deleteSkill"
    }

    fn description(&self) -> &str {
        "根据 ID 删除技能及其资源"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![FunctionToolParam::new("id", "string", Some(true), "技能 ID")]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let id = match require_str(&arguments, "id", WRITE_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let success = self.handler.delete(&id);
        if success {
            FunctionToolResult::success("技能删除成功".to_string(), WRITE_EXECUTOR_ID)
        } else {
            FunctionToolResult::failure(
                format!("技能删除失败，ID: {}", id),
                WRITE_EXECUTOR_ID,
            )
        }
    }
}

/// 更新技能资源文件内容
pub struct UpdateSkillResourceTool {
    handler: Arc<dyn SkillHandler>,
}

#[async_trait::async_trait]
impl FunctionTool for UpdateSkillResourceTool {
    fn name(&self) -> &str {
        "updateSkillResource"
    }

    fn description(&self) -> &str {
        "更新技能资源文件内容；修改技能内具体资源文件时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("skillId", "string", Some(true), "技能 ID"),
            FunctionToolParam::new(
                "resourcePath",
                "string",
                Some(true),
                "资源文件相对路径",
            ),
            FunctionToolParam::new("content", "string", Some(true), "资源文件内容"),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let skill_id = match require_str(&arguments, "skillId", WRITE_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let resource_path = match require_str(&arguments, "resourcePath", WRITE_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let content = match require_str(&arguments, "content", WRITE_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let success = self
            .handler
            .update_resource(&skill_id, &resource_path, &content);
        if success {
            FunctionToolResult::success("技能资源文件更新成功".to_string(), WRITE_EXECUTOR_ID)
        } else {
            FunctionToolResult::failure(
                format!(
                    "技能资源文件更新失败，skillId: {}, resourcePath: {}",
                    skill_id, resource_path
                ),
                WRITE_EXECUTOR_ID,
            )
        }
    }
}

/// 删除技能资源文件
pub struct DeleteSkillResourceTool {
    handler: Arc<dyn SkillHandler>,
}

#[async_trait::async_trait]
impl FunctionTool for DeleteSkillResourceTool {
    fn name(&self) -> &str {
        "deleteSkillResource"
    }

    fn description(&self) -> &str {
        "删除指定技能的资源文件；移除技能内不再需要的脚本、模板等资源时使用"
    }

    fn parameters(&self) -> Vec<FunctionToolParam> {
        vec![
            FunctionToolParam::new("skillId", "string", Some(true), "技能 ID"),
            FunctionToolParam::new(
                "resourcePath",
                "string",
                Some(true),
                "资源文件相对路径",
            ),
        ]
    }

    async fn execute(&self, arguments: Value) -> FunctionToolResult {
        let skill_id = match require_str(&arguments, "skillId", WRITE_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let resource_path = match require_str(&arguments, "resourcePath", WRITE_EXECUTOR_ID) {
            Ok(v) => v,
            Err(r) => return r,
        };
        let success = self.handler.delete_resource(&skill_id, &resource_path);
        if success {
            FunctionToolResult::success("技能资源文件删除成功".to_string(), WRITE_EXECUTOR_ID)
        } else {
            FunctionToolResult::failure(
                format!(
                    "技能资源文件删除失败，skillId: {}, resourcePath: {}",
                    skill_id, resource_path
                ),
                WRITE_EXECUTOR_ID,
            )
        }
    }
}

// ─── 工具构建函数 ────────────────────────────────────────────

/// 构建技能读取工具
///
/// 对应 Java: `SkillReadToolCategory`
pub fn build_read_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    let h = ctx.skill_handler.clone();
    let emb = ctx.embedding_provider.clone();
    let workspace = ctx.workspace.clone();
    vec![
        Arc::new(LoadSkillToFilesTool {
            handler: h.clone(),
            workspace,
        }),
        Arc::new(QueryRemoteSkillsTool { handler: h.clone() }),
        Arc::new(GetSkillTool { handler: h.clone() }),
        Arc::new(GetSkillResourceTool { handler: h.clone() }),
        Arc::new(InstallRemoteSkillTool { handler: h.clone() }),
        Arc::new(SearchSkillTool {
            handler: h,
            embedding_provider: emb,
        }),
    ]
}

/// 构建技能写入工具
///
/// 对应 Java: `SkillWriteToolCategory`
pub fn build_write_tools(ctx: &ToolBuildContext) -> Vec<Arc<dyn FunctionTool>> {
    let h = ctx.skill_handler.clone();
    vec![
        Arc::new(AddSkillTool { handler: h.clone() }),
        Arc::new(UpdateSkillInfoTool { handler: h.clone() }),
        Arc::new(UpdateSkillContentTool { handler: h.clone() }),
        Arc::new(DeleteSkillTool { handler: h.clone() }),
        Arc::new(UpdateSkillResourceTool { handler: h.clone() }),
        Arc::new(DeleteSkillResourceTool { handler: h }),
    ]
}
