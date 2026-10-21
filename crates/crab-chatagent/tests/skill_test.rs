mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use crab_chatagent::handler::EmbeddingProvider;
use crab_chatagent::tools::skill;
use crab_chatmodel::FunctionTool;
use common::*;
use serde_json::json;

fn build_all() -> Vec<Arc<dyn FunctionTool>> {
    let ctx = build_mock_context();
    let mut tools = skill::build_read_tools(&ctx);
    tools.extend(skill::build_write_tools(&ctx));
    tools
}

fn find_tool<'a>(tools: &'a [Arc<dyn FunctionTool>], name: &str) -> &'a Arc<dyn FunctionTool> {
    tools.iter().find(|t| t.name() == name).expect("tool not found")
}

// ─── loadSkillToFiles ─────────────────────────────────────────

#[tokio::test]
async fn test_load_skill_to_files_missing_name() {
    let tools = build_all();
    let tool = find_tool(&tools, "loadSkillToFiles");
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_load_skill_to_files_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "loadSkillToFiles");
    let result = tool.execute(json!({"name": "mock skill"})).await;
    assert!(result.success);
    let expected = std::path::Path::new("/mock/workspace")
        .join(".skills")
        .join("mock skill");
    assert!(
        result.result.contains(expected.to_string_lossy().as_ref()),
        "落盘目录应位于工作空间 .skills/<技能名>/ 下，实际: {}",
        result.result
    );
}

#[tokio::test]
async fn test_load_skill_to_files_illegal_name() {
    let tools = build_all();
    let tool = find_tool(&tools, "loadSkillToFiles");
    for name in ["a/b", "..", "nul:", "  "] {
        let result = tool.execute(json!({"name": name})).await;
        assert!(!result.success, "非法技能名应失败: {}", name);
    }
}

#[tokio::test]
async fn test_load_skill_to_files_not_found() {
    let tools = build_all();
    let tool = find_tool(&tools, "loadSkillToFiles");
    let result = tool.execute(json!({"name": "not-found"})).await;
    assert!(!result.success);
}

// ─── queryRemoteSkills ────────────────────────────────────────

#[tokio::test]
async fn test_query_remote_skills_missing_keyword() {
    let tools = build_all();
    let tool = find_tool(&tools, "queryRemoteSkills");
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_query_remote_skills_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "queryRemoteSkills");
    let result = tool.execute(json!({"keyword": "test"})).await;
    assert!(result.success);
    assert!(result.result.contains("remote skill"));
}

// ─── getSkill ─────────────────────────────────────────────────

#[tokio::test]
async fn test_get_skill_missing_name() {
    let tools = build_all();
    let tool = find_tool(&tools, "getSkill");
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_get_skill_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "getSkill");
    let result = tool.execute(json!({"name": "mock skill"})).await;
    assert!(result.success);
    assert!(result.result.contains("mock skill"));
    assert!(result.result.contains("mock content"));
}

#[tokio::test]
async fn test_get_skill_not_found() {
    let tools = build_all();
    let tool = find_tool(&tools, "getSkill");
    let result = tool.execute(json!({"name": "not-found"})).await;
    assert!(!result.success);
}

// ─── getSkillResource ─────────────────────────────────────────

#[tokio::test]
async fn test_get_skill_resource_missing_name() {
    let tools = build_all();
    let tool = find_tool(&tools, "getSkillResource");
    let result = tool.execute(json!({"resourcePath": "res.md"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_get_skill_resource_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "getSkillResource");
    let result = tool.execute(json!({"name": "mock skill", "resourcePath": "res.md"})).await;
    assert!(result.success);
    assert!(result.result.contains("mock resource content"));
}

#[tokio::test]
async fn test_get_skill_resource_not_found() {
    let tools = build_all();
    let tool = find_tool(&tools, "getSkillResource");
    let result = tool.execute(json!({"name": "not-found", "resourcePath": "res.md"})).await;
    assert!(!result.success);
}

// ─── installRemoteSkill ───────────────────────────────────────

#[tokio::test]
async fn test_install_remote_skill_missing_name() {
    let tools = build_all();
    let tool = find_tool(&tools, "installRemoteSkill");
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_install_remote_skill_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "installRemoteSkill");
    let result = tool.execute(json!({"name": "remote skill"})).await;
    assert!(result.success);
}

#[tokio::test]
async fn test_install_remote_skill_not_found() {
    let tools = build_all();
    let tool = find_tool(&tools, "installRemoteSkill");
    let result = tool.execute(json!({"name": "not-exist-remote"})).await;
    assert!(!result.success);
}

// ─── searchSkill ──────────────────────────────────────────────

#[tokio::test]
async fn test_search_skill_missing_query() {
    let tools = build_all();
    let tool = find_tool(&tools, "searchSkill");
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_search_skill_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "searchSkill");
    let result = tool.execute(json!({"query": "test"})).await;
    assert!(result.success);
    assert!(result.result.contains("mock skill"));
}

/// 向量生成失败时降级为纯分词检索（与 graphQuery 一致），不再整体失败
#[tokio::test]
async fn test_search_skill_degrades_when_embedding_fails() {
    struct FailingEmbeddingProvider(AtomicUsize);

    #[async_trait::async_trait]
    impl EmbeddingProvider for FailingEmbeddingProvider {
        async fn embed(&self, _text: &str) -> Result<Vec<f32>, String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Err("embedding 生成失败".to_string())
        }
    }

    let mut ctx = build_mock_context();
    let provider = Arc::new(FailingEmbeddingProvider(AtomicUsize::new(0)));
    ctx.embedding_provider = Some(provider.clone());
    let tools = skill::build_read_tools(&ctx);
    let tool = find_tool(&tools, "searchSkill");

    let result = tool.execute(json!({"query": "degrade-embed-none"})).await;
    assert!(
        result.success,
        "向量失败应降级而非整体失败，实际: {}",
        result.result
    );
    assert!(
        result.result.contains("mock skill"),
        "降级后应返回分词检索结果，实际: {}",
        result.result
    );
    assert_eq!(
        provider.0.load(Ordering::SeqCst),
        1,
        "应确实调用过向量生成（确认走的是失败降级分支，而不是未配置 provider 的分支）"
    );
    // 必须把 None 交给 handler.search：若误传 Some(vec![])（空向量召回）本断言会失败
    assert_eq!(
        last_search_embedding("degrade-embed-none"),
        Some(None),
        "降级时应向 handler.search 传 None（纯分词检索）"
    );
}

// ─── addSkill ─────────────────────────────────────────────────

#[tokio::test]
async fn test_add_skill_missing_name() {
    let tools = build_all();
    let tool = find_tool(&tools, "addSkill");
    let result = tool.execute(json!({"description": "desc"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_add_skill_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "addSkill");
    // mock 中名称为 "not-found" 时 get_by_name 返回 None，视为名称未占用
    let result = tool.execute(json!({"name": "not-found"})).await;
    assert!(result.success);
    assert!(result.result.contains("mock-skill-id"));
}

#[tokio::test]
async fn test_add_skill_duplicate_name() {
    let tools = build_all();
    let tool = find_tool(&tools, "addSkill");
    let result = tool.execute(json!({"name": "mock skill"})).await;
    assert!(!result.success);
    assert!(result.result.contains("已存在"));
}

// ─── updateSkillInfo ──────────────────────────────────────────

#[tokio::test]
async fn test_update_skill_info_missing_id() {
    let tools = build_all();
    let tool = find_tool(&tools, "updateSkillInfo");
    let result = tool.execute(json!({"name": "updated"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_update_skill_info_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "updateSkillInfo");
    let result = tool.execute(json!({"id": "skill-1", "name": "updated", "description": "desc"})).await;
    assert!(result.success);
}

// ─── updateSkillContent ───────────────────────────────────────

#[tokio::test]
async fn test_update_skill_content_missing_id() {
    let tools = build_all();
    let tool = find_tool(&tools, "updateSkillContent");
    let result = tool.execute(json!({"content": "new content"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_update_skill_content_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "updateSkillContent");
    let result = tool.execute(json!({"id": "skill-1", "content": "new content"})).await;
    assert!(result.success);
}

// ─── deleteSkill ──────────────────────────────────────────────

#[tokio::test]
async fn test_delete_skill_missing_id() {
    let tools = build_all();
    let tool = find_tool(&tools, "deleteSkill");
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_delete_skill_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "deleteSkill");
    let result = tool.execute(json!({"id": "skill-1"})).await;
    assert!(result.success);
}

// ─── updateSkillResource ──────────────────────────────────────

#[tokio::test]
async fn test_update_skill_resource_missing_skill_id() {
    let tools = build_all();
    let tool = find_tool(&tools, "updateSkillResource");
    let result = tool.execute(json!({"resourcePath": "res.md", "content": "new"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_update_skill_resource_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "updateSkillResource");
    let result = tool.execute(json!({"skillId": "skill-1", "resourcePath": "res.md", "content": "new"})).await;
    assert!(result.success);
}

// ─── deleteSkillResource ──────────────────────────────────────

#[tokio::test]
async fn test_delete_skill_resource_missing_skill_id() {
    let tools = build_all();
    let tool = find_tool(&tools, "deleteSkillResource");
    let result = tool.execute(json!({"resourcePath": "res.md"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_delete_skill_resource_missing_resource_path() {
    let tools = build_all();
    let tool = find_tool(&tools, "deleteSkillResource");
    let result = tool.execute(json!({"skillId": "skill-1"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_delete_skill_resource_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "deleteSkillResource");
    let result = tool.execute(json!({"skillId": "skill-1", "resourcePath": "res.md"})).await;
    assert!(result.success);
}
