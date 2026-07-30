mod common;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use common::*;
use crab_chatagent::handler::SkinEventHandler;
use crab_chatagent::tools::*;
use crab_chatmodel::FunctionTool;
use crab_skin::SkinManager;
use serde_json::json;

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_manager() -> Arc<SkinManager> {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let root: PathBuf =
        std::env::temp_dir().join(format!("crab-skin-tool-test-{}-{}", std::process::id(), n));
    let manager = SkinManager::new(root);
    manager.ensure_default().unwrap();
    Arc::new(manager)
}

#[derive(Default)]
struct MockSkinEventHandler {
    calls: Mutex<usize>,
}

impl MockSkinEventHandler {
    fn call_count(&self) -> usize {
        *self.calls.lock().unwrap()
    }
}

impl SkinEventHandler for MockSkinEventHandler {
    fn notify_skin_changed(&self) {
        *self.calls.lock().unwrap() += 1;
    }
}

fn valid_skin_json(id: &str) -> String {
    json!({
        "id": id,
        "name": "测试皮肤",
        "version": "1.0.0",
        "colors": { "--el-color-primary": "#7c3aed" }
    })
    .to_string()
}

// ─── applySkin ───────────────────────────────────────────────

#[tokio::test]
async fn test_apply_skin_missing_param() {
    let tool = ApplySkinTool::new(temp_manager(), None);
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
    assert!(result.result.contains("skinJson"));
}

#[tokio::test]
async fn test_apply_skin_install_and_activate() {
    let manager = temp_manager();
    let handler = Arc::new(MockSkinEventHandler::default());
    let tool = ApplySkinTool::new(manager.clone(), Some(handler.clone()));
    let result = tool
        .execute(json!({"skinJson": valid_skin_json("dark-night")}))
        .await;
    assert!(result.success);
    assert!(result.result.contains("dark-night"));
    assert!(result.result.contains("已设为当前皮肤"));
    assert_eq!(manager.active_id(), "dark-night");
    assert_eq!(handler.call_count(), 1);
}

#[tokio::test]
async fn test_apply_skin_without_activate() {
    let manager = temp_manager();
    let handler = Arc::new(MockSkinEventHandler::default());
    let tool = ApplySkinTool::new(manager.clone(), Some(handler.clone()));
    let result = tool
        .execute(json!({"skinJson": valid_skin_json("calm"), "activate": false}))
        .await;
    assert!(result.success);
    assert!(result.result.contains("未激活"));
    assert_eq!(manager.active_id(), "default");
    assert_eq!(handler.call_count(), 1);
}

#[tokio::test]
async fn test_apply_skin_invalid_json_not_notified() {
    let manager = temp_manager();
    let handler = Arc::new(MockSkinEventHandler::default());
    let tool = ApplySkinTool::new(manager.clone(), Some(handler.clone()));
    let result = tool.execute(json!({"skinJson": "{}"})).await;
    assert!(!result.success);
    assert!(result.result.contains("皮肤校验失败"));
    assert_eq!(handler.call_count(), 0);
}

#[tokio::test]
async fn test_apply_skin_overwrite_existing() {
    let manager = temp_manager();
    let tool = ApplySkinTool::new(manager.clone(), None);
    tool.execute(json!({"skinJson": valid_skin_json("skin-a"), "activate": false}))
        .await;
    let updated = json!({
        "id": "skin-a",
        "name": "新名字",
        "version": "2.0.0",
        "colors": { "--el-color-primary": "#ff0000" }
    })
    .to_string();
    let result = tool
        .execute(json!({"skinJson": updated, "activate": false}))
        .await;
    assert!(result.success);
    let (_, value) = manager.get_skin("skin-a").unwrap();
    assert_eq!(value["name"].as_str().unwrap(), "新名字");
}

// ─── listSkins ───────────────────────────────────────────────

#[tokio::test]
async fn test_list_skins_default_only() {
    let manager = temp_manager();
    let tool = ListSkinsTool::new(manager.clone());
    let result = tool.execute(json!({})).await;
    assert!(result.success);
    let output: serde_json::Value = serde_json::from_str(&result.result).unwrap();
    assert_eq!(output["activeId"].as_str().unwrap(), "default");
    let skins = output["skins"].as_array().unwrap();
    assert_eq!(skins.len(), 1);
    assert_eq!(skins[0]["id"].as_str().unwrap(), "default");
    assert_eq!(skins[0]["active"].as_bool().unwrap(), true);
}

#[tokio::test]
async fn test_list_skins_marks_active() {
    let manager = temp_manager();
    manager
        .install_files(&valid_skin_json("dark-night"), None)
        .unwrap();
    manager.activate_skin("dark-night").unwrap();
    let tool = ListSkinsTool::new(manager.clone());
    let result = tool.execute(json!({})).await;
    assert!(result.success);
    let output: serde_json::Value = serde_json::from_str(&result.result).unwrap();
    assert_eq!(output["activeId"].as_str().unwrap(), "dark-night");
    let skins = output["skins"].as_array().unwrap();
    assert_eq!(skins.len(), 2);
    let dark = skins
        .iter()
        .find(|s| s["id"].as_str().unwrap() == "dark-night")
        .unwrap();
    assert_eq!(dark["active"].as_bool().unwrap(), true);
}

// ─── getSkin ─────────────────────────────────────────────────

#[tokio::test]
async fn test_get_skin_returns_full_json() {
    let manager = temp_manager();
    manager
        .install_files(&valid_skin_json("dark-night"), None)
        .unwrap();
    let tool = GetSkinTool::new(manager.clone());
    let result = tool.execute(json!({"id": "dark-night"})).await;
    assert!(result.success);
    let output: serde_json::Value = serde_json::from_str(&result.result).unwrap();
    assert_eq!(output["id"].as_str().unwrap(), "dark-night");
    assert_eq!(output["colors"]["--el-color-primary"].as_str().unwrap(), "#7c3aed");
}

#[tokio::test]
async fn test_get_skin_missing_param() {
    let tool = GetSkinTool::new(temp_manager());
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
    assert!(result.result.contains("id"));
}

#[tokio::test]
async fn test_get_skin_not_found() {
    let tool = GetSkinTool::new(temp_manager());
    let result = tool.execute(json!({"id": "not-exist"})).await;
    assert!(!result.success);
    assert!(result.result.contains("获取皮肤失败"));
}

// ─── 工具构建 ────────────────────────────────────────────────

#[test]
fn test_build_tools_with_skin_manager() {
    let mut ctx = build_mock_context();
    ctx.skin_manager = Some(temp_manager());
    let tools = crab_chatagent::tools::skin::build_tools(&ctx);
    let names: Vec<&str> = tools.iter().map(|t| t.name()).collect();
    assert_eq!(names, vec!["applySkin", "listSkins", "getSkin"]);
}

#[test]
fn test_build_tools_without_skin_manager() {
    let ctx = build_mock_context();
    let tools = crab_chatagent::tools::skin::build_tools(&ctx);
    assert!(tools.is_empty());
}

#[test]
fn test_build_categories_includes_skin_category() {
    let mut ctx = build_mock_context();
    ctx.skin_manager = Some(temp_manager());
    let categories = build_tool_categories(&ctx);
    let skin = categories
        .iter()
        .find(|c| c.category_id == "skin")
        .expect("皮肤分类应存在");
    let names: Vec<&str> = skin.tools.iter().map(|t| t.tool.name()).collect();
    assert!(names.contains(&"applySkin"));
    assert!(names.contains(&"listSkins"));
    assert!(names.contains(&"getSkin"));
}
