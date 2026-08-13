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

// ─── applySkin（激活）─────────────────────────────────────────

#[tokio::test]
async fn test_apply_skin_missing_param() {
    let tool = ApplySkinTool::new(temp_manager(), None);
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
    assert!(result.result.contains("id"));
}

#[tokio::test]
async fn test_apply_skin_activate() {
    let manager = temp_manager();
    manager
        .install_files(&valid_skin_json("dark-night"), None)
        .unwrap();
    let handler = Arc::new(MockSkinEventHandler::default());
    let tool = ApplySkinTool::new(manager.clone(), Some(handler.clone()));
    let result = tool.execute(json!({"id": "dark-night"})).await;
    assert!(result.success);
    assert!(result.result.contains("dark-night"));
    assert!(result.result.contains("已激活"));
    assert_eq!(manager.active_id(), "dark-night");
    assert_eq!(handler.call_count(), 1);
}

#[tokio::test]
async fn test_apply_skin_not_found() {
    let manager = temp_manager();
    let handler = Arc::new(MockSkinEventHandler::default());
    let tool = ApplySkinTool::new(manager.clone(), Some(handler.clone()));
    let result = tool.execute(json!({"id": "not-exist"})).await;
    assert!(!result.success);
    assert!(result.result.contains("激活皮肤失败"));
    assert_eq!(handler.call_count(), 0);
}

#[tokio::test]
async fn test_apply_skin_no_handler() {
    let manager = temp_manager();
    manager
        .install_files(&valid_skin_json("calm"), None)
        .unwrap();
    let tool = ApplySkinTool::new(manager.clone(), None);
    let result = tool.execute(json!({"id": "calm"})).await;
    assert!(result.success);
    assert_eq!(manager.active_id(), "calm");
}

// ─── createSkin ──────────────────────────────────────────────

#[tokio::test]
async fn test_create_skin_missing_name() {
    let tool = CreateSkinTool::new(temp_manager(), None);
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
    assert!(result.result.contains("name"));
}

#[tokio::test]
async fn test_create_skin_minimal() {
    let manager = temp_manager();
    let handler = Arc::new(MockSkinEventHandler::default());
    let tool = CreateSkinTool::new(manager.clone(), Some(handler.clone()));
    let result = tool.execute(json!({"name": "新皮肤"})).await;
    assert!(result.success);
    assert!(result.result.contains("新皮肤"));
    assert!(result.result.contains("applySkin"));
    assert_eq!(handler.call_count(), 1);
    let skins = manager.list_skins().unwrap();
    assert_eq!(skins.len(), 2);
    let created = skins.iter().find(|s| s.name == "新皮肤").unwrap();
    assert!(!created.id.is_empty());
    assert!(created.id != "default");
}

#[tokio::test]
async fn test_create_skin_with_json() {
    let manager = temp_manager();
    let tool = CreateSkinTool::new(manager.clone(), None);
    let skin_json = json!({
        "version": "1.0.0",
        "colors": { "--el-color-primary": "#ff0000" }
    })
    .to_string();
    let result = tool
        .execute(json!({"name": "红色主题", "skinJson": skin_json}))
        .await;
    assert!(result.success);
    let skins = manager.list_skins().unwrap();
    let created = skins.iter().find(|s| s.name == "红色主题").unwrap();
    let (_, value) = manager.get_skin(&created.id).unwrap();
    assert_eq!(
        value["colors"]["--el-color-primary"].as_str().unwrap(),
        "#ff0000"
    );
    assert!(value["id"].as_str().unwrap() == created.id);
}

#[tokio::test]
async fn test_create_skin_invalid_json() {
    let manager = temp_manager();
    let tool = CreateSkinTool::new(manager.clone(), None);
    let result = tool
        .execute(json!({"name": "坏皮肤", "skinJson": "{bad json}"}))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("创建失败"));
}

// ─── updateSkin ──────────────────────────────────────────────

#[tokio::test]
async fn test_update_skin_missing_id() {
    let tool = UpdateSkinTool::new(temp_manager(), None);
    let result = tool.execute(json!({"skinJson": "{}"})).await;
    assert!(!result.success);
    assert!(result.result.contains("id"));
}

#[tokio::test]
async fn test_update_skin_missing_json() {
    let tool = UpdateSkinTool::new(temp_manager(), None);
    let result = tool.execute(json!({"id": "some-skin"})).await;
    assert!(!result.success);
    assert!(result.result.contains("skinJson"));
}

#[tokio::test]
async fn test_update_skin_success() {
    let manager = temp_manager();
    manager
        .install_files(&valid_skin_json("skin-a"), None)
        .unwrap();
    let handler = Arc::new(MockSkinEventHandler::default());
    let tool = UpdateSkinTool::new(manager.clone(), Some(handler.clone()));
    let updated = json!({
        "name": "新名字",
        "version": "2.0.0",
        "colors": { "--el-color-primary": "#ff0000" }
    })
    .to_string();
    let result = tool
        .execute(json!({"id": "skin-a", "skinJson": updated}))
        .await;
    assert!(result.success);
    assert!(result.result.contains("新名字"));
    assert_eq!(handler.call_count(), 1);
    let (_, value) = manager.get_skin("skin-a").unwrap();
    assert_eq!(value["name"].as_str().unwrap(), "新名字");
    assert_eq!(value["version"].as_str().unwrap(), "2.0.0");
    assert_eq!(
        value["colors"]["--el-color-primary"].as_str().unwrap(),
        "#ff0000"
    );
}

#[tokio::test]
async fn test_update_skin_id_preserved() {
    let manager = temp_manager();
    manager
        .install_files(&valid_skin_json("skin-a"), None)
        .unwrap();
    let tool = UpdateSkinTool::new(manager.clone(), None);
    let updated = json!({
        "id": "different-id",
        "name": "改名",
        "version": "1.0.0"
    })
    .to_string();
    let result = tool
        .execute(json!({"id": "skin-a", "skinJson": updated}))
        .await;
    assert!(result.success);
    let (_, value) = manager.get_skin("skin-a").unwrap();
    assert_eq!(value["id"].as_str().unwrap(), "skin-a");
}

#[tokio::test]
async fn test_update_skin_not_found() {
    let tool = UpdateSkinTool::new(temp_manager(), None);
    let result = tool
        .execute(json!({"id": "not-exist", "skinJson": "{\"name\":\"x\",\"version\":\"1.0.0\"}"}))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("修改失败"));
}

// ─── deleteSkin ──────────────────────────────────────────────

#[tokio::test]
async fn test_delete_skin_missing_id() {
    let tool = DeleteSkinTool::new(temp_manager(), None);
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
    assert!(result.result.contains("id"));
}

#[tokio::test]
async fn test_delete_skin_success() {
    let manager = temp_manager();
    manager
        .install_files(&valid_skin_json("temp-skin"), None)
        .unwrap();
    assert_eq!(manager.list_skins().unwrap().len(), 2);
    let handler = Arc::new(MockSkinEventHandler::default());
    let tool = DeleteSkinTool::new(manager.clone(), Some(handler.clone()));
    let result = tool.execute(json!({"id": "temp-skin"})).await;
    assert!(result.success);
    assert!(result.result.contains("已删除"));
    assert_eq!(handler.call_count(), 1);
    assert_eq!(manager.list_skins().unwrap().len(), 1);
}

#[tokio::test]
async fn test_delete_skin_builtin() {
    let manager = temp_manager();
    let tool = DeleteSkinTool::new(manager.clone(), None);
    let result = tool.execute(json!({"id": "default"})).await;
    assert!(!result.success);
    assert!(result.result.contains("删除皮肤失败"));
    assert_eq!(manager.list_skins().unwrap().len(), 1);
}

#[tokio::test]
async fn test_delete_skin_not_found() {
    let tool = DeleteSkinTool::new(temp_manager(), None);
    let result = tool.execute(json!({"id": "not-exist"})).await;
    assert!(!result.success);
    assert!(result.result.contains("删除皮肤失败"));
}

#[tokio::test]
async fn test_delete_active_falls_back_to_default() {
    let manager = temp_manager();
    manager
        .install_files(&valid_skin_json("temp-active"), None)
        .unwrap();
    manager.activate_skin("temp-active").unwrap();
    assert_eq!(manager.active_id(), "temp-active");
    let tool = DeleteSkinTool::new(manager.clone(), None);
    let result = tool.execute(json!({"id": "temp-active"})).await;
    assert!(result.success);
    assert_eq!(manager.active_id(), "default");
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
    assert_eq!(
        names,
        vec![
            "applySkin",
            "createSkin",
            "updateSkin",
            "deleteSkin",
            "listSkins",
            "getSkin",
        ]
    );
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
    assert!(names.contains(&"createSkin"));
    assert!(names.contains(&"updateSkin"));
    assert!(names.contains(&"deleteSkin"));
    assert!(names.contains(&"listSkins"));
    assert!(names.contains(&"getSkin"));
}

#[test]
fn test_build_categories_skin_has_load_notice() {
    let mut ctx = build_mock_context();
    ctx.skin_manager = Some(temp_manager());
    let categories = build_tool_categories(&ctx);
    let skin = categories
        .iter()
        .find(|c| c.category_id == "skin")
        .expect("皮肤分类应存在");
    assert!(skin.load_notice.is_some());
    let notice = skin.load_notice.as_ref().unwrap();
    assert!(notice.contains("skin-designer"));
}
