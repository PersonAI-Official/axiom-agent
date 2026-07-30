mod common;

use std::sync::Arc;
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
async fn test_load_skill_to_files_missing_skill_id() {
    let tools = build_all();
    let tool = find_tool(&tools, "loadSkillToFiles");
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_load_skill_to_files_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "loadSkillToFiles");
    let result = tool.execute(json!({"skillId": "skill-1"})).await;
    assert!(result.success);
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
async fn test_get_skill_missing_id() {
    let tools = build_all();
    let tool = find_tool(&tools, "getSkill");
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_get_skill_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "getSkill");
    let result = tool.execute(json!({"id": "skill-1"})).await;
    assert!(result.success);
    assert!(result.result.contains("mock skill"));
}

// ─── getSkillResource ─────────────────────────────────────────

#[tokio::test]
async fn test_get_skill_resource_missing_skill_id() {
    let tools = build_all();
    let tool = find_tool(&tools, "getSkillResource");
    let result = tool.execute(json!({"resourcePath": "res.md"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_get_skill_resource_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "getSkillResource");
    let result = tool.execute(json!({"skillId": "skill-1", "resourcePath": "res.md"})).await;
    assert!(result.success);
    assert!(result.result.contains("mock resource content"));
}

// ─── installRemoteSkill ───────────────────────────────────────

#[tokio::test]
async fn test_install_remote_skill_missing_id() {
    let tools = build_all();
    let tool = find_tool(&tools, "installRemoteSkill");
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_install_remote_skill_success() {
    let tools = build_all();
    let tool = find_tool(&tools, "installRemoteSkill");
    let result = tool.execute(json!({"remoteSkillId": "remote-1"})).await;
    assert!(result.success);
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
    let result = tool.execute(json!({"name": "new skill"})).await;
    assert!(result.success);
    assert!(result.result.contains("mock-skill-id"));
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
