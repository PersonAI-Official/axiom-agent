mod common;

use std::sync::Arc;

use common::*;
use crab_chatagent::handler::FileBackupEntry;
use crab_chatagent::tools::*;
use crab_chatmodel::FunctionTool;
use serde_json::json;

fn make_entry(conversation_id: &str, file_uuid: &str, file_path: &str) -> FileBackupEntry {
    FileBackupEntry {
        conversation_id: conversation_id.to_string(),
        file_uuid: file_uuid.to_string(),
        file_path: file_path.to_string(),
        change_type: "modified".to_string(),
        modify_count: 1,
        first_backup_time: "2026-07-20T10:00:00+08:00".to_string(),
        last_backup_time: "2026-07-20T11:00:00+08:00".to_string(),
    }
}

// ─── listFileBackups ────────────────────────────────────────

#[tokio::test]
async fn test_list_file_backups_flat_all_conversations() {
    let handler = MockFileBackupHandler::new(
        vec![
            make_entry("conv1", "u1", "C:/ws/a.txt"),
            make_entry("conv2", "u2", "C:/ws/b.txt"),
        ],
        None,
        Ok(()),
    );
    let tool = ListFileBackupsTool::new(Arc::new(handler));
    let result = tool.execute(json!({})).await;
    assert!(result.success);
    let entries: Vec<serde_json::Value> = serde_json::from_str(&result.result).unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["conversationId"], "conv1");
    assert_eq!(entries[1]["conversationId"], "conv2");
}

#[tokio::test]
async fn test_list_file_backups_filter_by_conversation() {
    let handler = MockFileBackupHandler::new(
        vec![
            make_entry("conv1", "u1", "C:/ws/a.txt"),
            make_entry("conv2", "u2", "C:/ws/b.txt"),
        ],
        None,
        Ok(()),
    );
    let tool = ListFileBackupsTool::new(Arc::new(handler));
    let result = tool.execute(json!({"conversationId": "conv2"})).await;
    assert!(result.success);
    let entries: Vec<serde_json::Value> = serde_json::from_str(&result.result).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["fileUuid"], "u2");
}

#[tokio::test]
async fn test_list_file_backups_truncation_hint() {
    let entries: Vec<FileBackupEntry> = (0..120)
        .map(|i| make_entry("conv1", &format!("u{}", i), &format!("C:/ws/f{}.txt", i)))
        .collect();
    let handler = MockFileBackupHandler::new(entries, None, Ok(()));
    let tool = ListFileBackupsTool::new(Arc::new(handler));
    let result = tool.execute(json!({})).await;
    assert!(result.success);
    assert!(result.result.contains("filePath"), "超限时应提示用 filePath 过滤");
}

// ─── getFileBackupContent ───────────────────────────────────

#[tokio::test]
async fn test_get_file_backup_content_missing_params() {
    let tool = GetFileBackupContentTool::new(Arc::new(MockFileBackupHandler::new(vec![], None, Ok(()))));
    assert!(!tool.execute(json!({})).await.success);
    assert!(!tool.execute(json!({"conversationId": "conv1"})).await.success);
    assert!(!tool
        .execute(json!({"conversationId": "conv1", "fileUuid": "  "}))
        .await
        .success);
}

#[tokio::test]
async fn test_get_file_backup_content_invalid_version() {
    let tool = GetFileBackupContentTool::new(Arc::new(MockFileBackupHandler::new(vec![], None, Ok(()))));
    let result = tool
        .execute(json!({"conversationId": "conv1", "fileUuid": "u1", "version": "latest"}))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("version"));
}

#[tokio::test]
async fn test_get_file_backup_content_version_not_exists() {
    let tool = GetFileBackupContentTool::new(Arc::new(MockFileBackupHandler::new(vec![], None, Ok(()))));
    let result = tool
        .execute(json!({"conversationId": "conv1", "fileUuid": "u1", "version": "old"}))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("不存在"));
}

#[tokio::test]
async fn test_get_file_backup_content_success() {
    let handler = MockFileBackupHandler::new(vec![], Some("line1\nline2".to_string()), Ok(()));
    let tool = GetFileBackupContentTool::new(Arc::new(handler));
    let result = tool
        .execute(json!({"conversationId": "conv1", "fileUuid": "u1", "version": "new"}))
        .await;
    assert!(result.success);
    assert_eq!(result.result, "line1\nline2");
}

#[tokio::test]
async fn test_get_file_backup_content_truncates_over_200_lines() {
    let content: String = (1..=250).map(|i| format!("line{}\n", i)).collect();
    let handler = MockFileBackupHandler::new(vec![], Some(content), Ok(()));
    let tool = GetFileBackupContentTool::new(Arc::new(handler));
    let result = tool
        .execute(json!({"conversationId": "conv1", "fileUuid": "u1", "version": "new"}))
        .await;
    assert!(result.success);
    assert!(result.result.contains("line200"));
    assert!(!result.result.contains("line201\n"), "超过 200 行的内容应被截断");
    assert!(result.result.contains("250 行"), "截断提示应注明总行数");
    assert!(result.result.contains("前 200 行"), "截断提示应注明截断位置");
}

// ─── restoreFileBackup ──────────────────────────────────────

#[tokio::test]
async fn test_restore_file_backup_missing_params() {
    let tool = RestoreFileBackupTool::new(Arc::new(MockFileBackupHandler::new(vec![], None, Ok(()))));
    assert!(!tool.execute(json!({})).await.success);
    assert!(!tool
        .execute(json!({"conversationId": "conv1", "fileUuid": "u1", "version": "bad"}))
        .await
        .success);
}

#[tokio::test]
async fn test_restore_file_backup_success() {
    let tool = RestoreFileBackupTool::new(Arc::new(MockFileBackupHandler::new(vec![], None, Ok(()))));
    let result = tool
        .execute(json!({"conversationId": "conv1", "fileUuid": "u1", "version": "old"}))
        .await;
    assert!(result.success);
}

#[tokio::test]
async fn test_restore_file_backup_failure_readable_error() {
    let handler = MockFileBackupHandler::new(
        vec![],
        None,
        Err("恢复备份失败: 备份条目不存在".to_string()),
    );
    let tool = RestoreFileBackupTool::new(Arc::new(handler));
    let result = tool
        .execute(json!({"conversationId": "conv1", "fileUuid": "u1", "version": "old"}))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("备份条目不存在"));
}

// ─── 分类装配 ────────────────────────────────────────────────

#[tokio::test]
async fn test_metadata_contains_file_backup_category() {
    let metadata = get_tool_categories_metadata();
    let category = metadata
        .iter()
        .find(|c| c.category_id == "fileBackup")
        .expect("metadata 应包含 fileBackup 分类");
    assert_eq!(category.category_name, "文件备份恢复");
    let names: Vec<&str> = category.tools.iter().map(|t| t.name).collect();
    assert!(names.contains(&"listFileBackups"));
    assert!(names.contains(&"getFileBackupContent"));
    assert!(names.contains(&"restoreFileBackup"));
}

#[tokio::test]
async fn test_build_categories_hides_file_backup_without_handler() {
    let ctx = build_mock_context();
    assert!(ctx.file_backup_handler.is_none());
    let categories = build_tool_categories(&ctx);
    assert!(
        !categories.iter().any(|c| c.category_id == "fileBackup"),
        "file_backup_handler 为 None 时不应暴露 fileBackup 分类"
    );
}

#[tokio::test]
async fn test_build_categories_exposes_file_backup_with_handler() {
    let mut ctx = build_mock_context();
    ctx.file_backup_handler = Some(Arc::new(MockFileBackupHandler::new(vec![], None, Ok(()))));
    let categories = build_tool_categories(&ctx);
    let category = categories
        .iter()
        .find(|c| c.category_id == "fileBackup")
        .expect("装配 handler 后应暴露 fileBackup 分类");
    assert_eq!(category.tools.len(), 3);
}
