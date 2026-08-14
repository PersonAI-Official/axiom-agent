mod common;

use std::sync::Arc;
use crab_chatagent::tools::*;
use crab_chatmodel::{ChatAiModelConfig, FunctionTool};
use common::*;
use serde_json::json;

// ─── getContentTree ───────────────────────────────────────────

#[tokio::test]
async fn test_get_content_tree_missing_file_path() {
    let tool = GetContentTreeTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_get_content_tree_success() {
    let tool = GetContentTreeTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({"filePath": "test.rs"})).await;
    assert!(result.success);
}

// ─── getDirectoryTree ─────────────────────────────────────────

#[tokio::test]
async fn test_get_directory_tree_default_workspace() {
    let tool = GetDirectoryTreeTool::new(
        Arc::new(MockToolLocalExecHandler),
        "/workspace".to_string(),
    );
    let result = tool.execute(json!({})).await;
    assert!(result.success);
}

#[tokio::test]
async fn test_get_directory_tree_success() {
    let tool = GetDirectoryTreeTool::new(
        Arc::new(MockToolLocalExecHandler),
        "/workspace".to_string(),
    );
    let result = tool.execute(json!({"rootPath": "/tmp", "maxDepth": 2})).await;
    assert!(result.success);
}

// ─── glob ─────────────────────────────────────────────────────

#[tokio::test]
async fn test_glob_missing_pattern() {
    let tool = GlobTool::new(Arc::new(MockToolLocalExecHandler), "/workspace".to_string());
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_glob_success() {
    let tool = GlobTool::new(Arc::new(MockToolLocalExecHandler), "/workspace".to_string());
    let result = tool.execute(json!({"pattern": "**/*.rs"})).await;
    assert!(result.success);
}

// ─── grep ─────────────────────────────────────────────────────

#[tokio::test]
async fn test_grep_missing_pattern() {
    let tool = GrepTool::new(Arc::new(MockToolLocalExecHandler), "/workspace".to_string());
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_grep_success() {
    let tool = GrepTool::new(Arc::new(MockToolLocalExecHandler), "/workspace".to_string());
    let result = tool.execute(json!({"pattern": "fn main"})).await;
    assert!(result.success);
}

// ─── readFileRange ────────────────────────────────────────────

#[tokio::test]
async fn test_read_file_range_missing_file_path() {
    let tool = ReadFileRangeTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({"startLine": 1})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_read_file_range_without_lines_reads_all() {
    let tool = ReadFileRangeTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({"filePath": "test.rs"})).await;
    assert!(result.success);
}

#[tokio::test]
async fn test_read_file_range_success() {
    let tool = ReadFileRangeTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({"filePath": "test.rs", "startLine": 1, "endLine": 10})).await;
    assert!(result.success);
}

// ─── searchCode ───────────────────────────────────────────────

#[tokio::test]
async fn test_search_code_missing_query() {
    let tool = SearchCodeTool::new(Arc::new(MockToolLocalExecHandler), "/workspace".to_string());
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_search_code_success() {
    let tool = SearchCodeTool::new(Arc::new(MockToolLocalExecHandler), "/workspace".to_string());
    let result = tool.execute(json!({"query": "main function"})).await;
    assert!(result.success);
}

// ─── setFileContent ───────────────────────────────────────────

#[tokio::test]
async fn test_set_file_content_missing_file_path() {
    let tool = SetFileContentTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({"startLine": 1, "content": "test"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_set_file_content_missing_content() {
    let tool = SetFileContentTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({"filePath": "test.rs", "startLine": 1})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_set_file_content_success() {
    let tool = SetFileContentTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({"filePath": "test.rs", "startLine": 1, "content": "fn main() {}"})).await;
    assert!(result.success);
}

#[tokio::test]
async fn test_set_file_content_with_line_range() {
    let tool = SetFileContentTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({"filePath": "test.rs", "startLine": 2, "endLine": 4, "content": "new content"})).await;
    assert!(result.success);
}

#[tokio::test]
async fn test_set_file_content_with_start_line_only() {
    let tool = SetFileContentTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({"filePath": "test.rs", "startLine": 1, "content": "single line replace"})).await;
    assert!(result.success);
}

// ─── replaceFileContent ───────────────────────────────────────

#[tokio::test]
async fn test_replace_file_content_missing_path() {
    let tool = ReplaceFileContentTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({"oldText": "old", "newText": "new"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_replace_file_content_missing_old_text() {
    let tool = ReplaceFileContentTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({"path": "test.rs", "newText": "new"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_replace_file_content_missing_new_text() {
    let tool = ReplaceFileContentTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({"path": "test.rs", "oldText": "old"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_replace_file_content_success() {
    let tool = ReplaceFileContentTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({"path": "test.rs", "oldText": "old", "newText": "new"})).await;
    assert!(result.success);
}

// ─── runCommand ───────────────────────────────────────────────

#[tokio::test]
async fn test_run_command_missing_command_content() {
    let tool = RunCommandTool::new(Arc::new(MockToolLocalExecHandler), None, "ALLOW".to_string());
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_run_command_success() {
    let tool = RunCommandTool::new(Arc::new(MockToolLocalExecHandler), None, "ALLOW".to_string());
    let result = tool.execute(json!({"commandContent": "echo hello"})).await;
    assert!(result.success);
}

#[tokio::test]
async fn test_run_command_passes_working_dir() {
    let handler = Arc::new(MockRunCommandCaptureHandler::new());
    let tool = RunCommandTool::new(handler.clone(), None, "ALLOW".to_string());
    let result = tool
        .execute(json!({"commandContent": "cargo build", "workingDir": "D:/ws/sub"}))
        .await;
    assert!(result.success);
    assert_eq!(
        handler.captured_working_dir.lock().unwrap().as_deref(),
        Some("D:/ws/sub")
    );
}

#[tokio::test]
async fn test_run_command_defaults_working_dir_to_none() {
    let handler = Arc::new(MockRunCommandCaptureHandler::new());
    let tool = RunCommandTool::new(handler.clone(), None, "ALLOW".to_string());
    let result = tool
        .execute(json!({"commandContent": "cargo build", "workingDir": "  "}))
        .await;
    assert!(result.success);
    assert!(handler.captured_working_dir.lock().unwrap().is_none());
}

// ─── deleteFile ───────────────────────────────────────────────

fn make_temp_workspace() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("axiom-agent-test-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[tokio::test]
async fn test_delete_file_absolute_path() {
    let ws = make_temp_workspace();
    let file = ws.join("a.txt");
    std::fs::write(&file, "hello").unwrap();
    let tool = DeleteFileTool::new(Arc::new(MockToolLocalExecHandler), ws.to_string_lossy().to_string());
    let result = tool
        .execute(json!({"filePath": file.to_string_lossy()}))
        .await;
    assert!(result.success);
    assert!(!file.exists());
    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn test_delete_file_relative_path_resolves_workspace() {
    let ws = make_temp_workspace();
    let file = ws.join("sub").join("b.txt");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "hello").unwrap();
    let tool = DeleteFileTool::new(Arc::new(MockToolLocalExecHandler), ws.to_string_lossy().to_string());
    let result = tool.execute(json!({"filePath": "sub/b.txt"})).await;
    assert!(result.success);
    assert!(!file.exists());
    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn test_delete_file_missing_file() {
    let ws = make_temp_workspace();
    let tool = DeleteFileTool::new(Arc::new(MockToolLocalExecHandler), ws.to_string_lossy().to_string());
    let result = tool.execute(json!({"filePath": "not-exist.txt"})).await;
    assert!(!result.success);
    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn test_delete_file_rejects_directory() {
    let ws = make_temp_workspace();
    let tool = DeleteFileTool::new(Arc::new(MockToolLocalExecHandler), ws.to_string_lossy().to_string());
    let result = tool.execute(json!({"filePath": "."})).await;
    assert!(!result.success);
    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn test_delete_file_empty_path() {
    let tool = DeleteFileTool::new(Arc::new(MockToolLocalExecHandler), "D:/ws".to_string());
    let result = tool.execute(json!({"filePath": "  "})).await;
    assert!(!result.success);
}

// ─── deleteDirectory ────────────────────────────────────────────

#[tokio::test]
async fn test_delete_directory_empty_dir() {
    let ws = make_temp_workspace();
    let dir = ws.join("empty-dir");
    std::fs::create_dir_all(&dir).unwrap();
    let tool = DeleteDirectoryTool::new(Arc::new(MockToolLocalExecHandler), ws.to_string_lossy().to_string());
    let result = tool.execute(json!({"dirPath": "empty-dir"})).await;
    assert!(result.success);
    assert!(!dir.exists());
    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn test_delete_directory_non_empty_without_recursive() {
    let ws = make_temp_workspace();
    let dir = ws.join("non-empty");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "hello").unwrap();
    let tool = DeleteDirectoryTool::new(Arc::new(MockToolLocalExecHandler), ws.to_string_lossy().to_string());
    let result = tool.execute(json!({"dirPath": "non-empty"})).await;
    assert!(!result.success);
    assert!(dir.exists());
    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn test_delete_directory_recursive() {
    let ws = make_temp_workspace();
    let dir = ws.join("tree");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("sub").join("a.txt"), "hello").unwrap();
    let tool = DeleteDirectoryTool::new(Arc::new(MockToolLocalExecHandler), ws.to_string_lossy().to_string());
    let result = tool.execute(json!({"dirPath": "tree", "recursive": true})).await;
    assert!(result.success);
    assert!(!dir.exists());
    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn test_delete_directory_rejects_file() {
    let ws = make_temp_workspace();
    std::fs::write(ws.join("a.txt"), "hello").unwrap();
    let tool = DeleteDirectoryTool::new(Arc::new(MockToolLocalExecHandler), ws.to_string_lossy().to_string());
    let result = tool.execute(json!({"dirPath": "a.txt"})).await;
    assert!(!result.success);
    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn test_delete_directory_missing_dir() {
    let ws = make_temp_workspace();
    let tool = DeleteDirectoryTool::new(Arc::new(MockToolLocalExecHandler), ws.to_string_lossy().to_string());
    let result = tool.execute(json!({"dirPath": "not-exist"})).await;
    assert!(!result.success);
    let _ = std::fs::remove_dir_all(&ws);
}


#[tokio::test]
async fn test_get_current_console_output_success() {
    let tool = GetCurrentConsoleOutputTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({"executorId": "exec-1"})).await;
    assert!(result.success);
}

// ─── waitCurrentCommand ───────────────────────────────────────

#[tokio::test]
async fn test_wait_current_command_success() {
    let tool = WaitCurrentCommandTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({"executorId": "exec-1", "timeoutSeconds": 5}))
        .await;
    assert!(result.success);
}

#[tokio::test]
async fn test_wait_current_command_missing_executor_id() {
    let tool = WaitCurrentCommandTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

// ─── stopCurrentCommand ───────────────────────────────────────

#[tokio::test]
async fn test_stop_current_command_success() {
    let tool = StopCurrentCommandTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({"executorId": "exec-1"})).await;
    assert!(result.success);
}

// ─── getSecretKeyList ─────────────────────────────────────────

#[tokio::test]
async fn test_get_secret_key_list_success() {
    let tool = GetSecretKeyListTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({})).await;
    assert!(result.success);
    assert!(result.result.contains("ID: key-1"));
    assert!(result.result.contains("名称: mock-key"));
    assert!(result.result.contains("描述: mock description"));
}

// ─── readPicture ──────────────────────────────────────────────

#[tokio::test]
async fn test_read_picture_missing_file_path() {
    let tool = ReadPictureTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_read_picture_success() {
    let ws = make_temp_workspace();
    let file = ws.join("pic.png");
    // 最小合法 PNG 头
    std::fs::write(&file, [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]).unwrap();
    let tool = ReadPictureTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({"filePath": file.to_string_lossy()}))
        .await;
    assert!(result.success);
    assert!(result.result.contains("已加载"));
    assert!(result.result.contains("pic.png"));
    assert_eq!(result.images.len(), 1);
    assert!(result.images[0].starts_with("data:image/png;base64,"));
    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn test_read_picture_jpeg_mime() {
    let ws = make_temp_workspace();
    let file = ws.join("pic.jpg");
    std::fs::write(&file, [0xFF, 0xD8, 0xFF]).unwrap();
    let tool = ReadPictureTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({"filePath": file.to_string_lossy()}))
        .await;
    assert!(result.success);
    assert!(result.images[0].starts_with("data:image/jpeg;base64,"));
    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn test_read_picture_unsupported_extension() {
    let ws = make_temp_workspace();
    let file = ws.join("a.txt");
    std::fs::write(&file, "hello").unwrap();
    let tool = ReadPictureTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({"filePath": file.to_string_lossy()}))
        .await;
    assert!(!result.success);
    assert!(result.images.is_empty());
    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn test_read_picture_missing_file() {
    let tool = ReadPictureTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({"filePath": "D:/not-exist-dir/not-exist.png"}))
        .await;
    assert!(!result.success);
    assert!(result.images.is_empty());
}

// ─── recognizeImage ──────────────────────────────────────────

#[tokio::test]
async fn test_recognize_image_missing_file_path() {
    let tool = RecognizeImageTool::new(Arc::new(MockToolLocalExecHandler), None);
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
    assert!(result.result.contains("filePath"));
}

#[tokio::test]
async fn test_recognize_image_no_config() {
    let tool = RecognizeImageTool::new(Arc::new(MockToolLocalExecHandler), None);
    let result = tool.execute(json!({"filePath": "pic.png"})).await;
    assert!(!result.success);
    assert!(result.result.contains("配置"));
}

#[tokio::test]
async fn test_recognize_image_not_multimodal() {
    let config = ChatAiModelConfig {
        multimodal: Some(false),
        ..Default::default()
    };
    let tool = RecognizeImageTool::new(Arc::new(MockToolLocalExecHandler), Some(config));
    let result = tool.execute(json!({"filePath": "pic.png"})).await;
    assert!(!result.success);
    assert!(result.result.contains("多模态"));
}

#[tokio::test]
async fn test_recognize_image_bad_file() {
    let config = ChatAiModelConfig {
        multimodal: Some(true),
        ..Default::default()
    };
    let tool = RecognizeImageTool::new(Arc::new(MockToolLocalExecHandler), Some(config));
    let result = tool
        .execute(json!({"filePath": "D:/not-exist-dir/not-exist.png"}))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("读取图片失败"));
}

// ─── readFileRange 截断提示 ───────────────────────────────────

#[tokio::test]
async fn test_read_file_range_truncation_notice() {
    let tool = ReadFileRangeTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({"filePath": "test.rs", "startLine": 1, "endLine": 250}))
        .await;
    assert!(result.success);
    assert!(result.result.contains("已截断至第 200 行"), "unexpected: {}", result.result);
    assert!(result.result.contains("startLine=201"), "unexpected: {}", result.result);
}

#[tokio::test]
async fn test_read_file_range_no_truncation_notice_within_limit() {
    let tool = ReadFileRangeTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({"filePath": "test.rs", "startLine": 1, "endLine": 100}))
        .await;
    assert!(result.success);
    assert!(!result.result.contains("已截断"), "unexpected: {}", result.result);
}

// ─── setFileContent 行号越界 ──────────────────────────────────

#[tokio::test]
async fn test_set_file_content_out_of_range_line_fails() {
    // mock 的 read_file_range 返回单行内容（共 1 行），startLine=500 越界应报错
    let tool = SetFileContentTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({"filePath": "test.rs", "startLine": 500, "content": "x"}))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("超出文件范围"), "unexpected: {}", result.result);
}

#[tokio::test]
async fn test_set_file_content_negative_start_line_fails() {
    let tool = SetFileContentTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({"filePath": "test.rs", "startLine": -1, "content": "x"}))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("行号必须为正整数"), "unexpected: {}", result.result);
}

#[tokio::test]
async fn test_set_file_content_zero_start_line_fails() {
    let tool = SetFileContentTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({"filePath": "test.rs", "startLine": 0, "content": "x"}))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("行号必须为正整数"), "unexpected: {}", result.result);
}

#[tokio::test]
async fn test_set_file_content_negative_end_line_fails() {
    let tool = SetFileContentTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({"filePath": "test.rs", "startLine": 1, "endLine": -3, "content": "x"}))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("行号必须为正整数"), "unexpected: {}", result.result);
}

#[tokio::test]
async fn test_set_file_content_zero_end_line_fails() {
    let tool = SetFileContentTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({"filePath": "test.rs", "startLine": 1, "endLine": 0, "content": "x"}))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("行号必须为正整数"), "unexpected: {}", result.result);
}

// ─── moveFile / copyFile ──────────────────────────────────────

#[tokio::test]
async fn test_move_file_missing_params() {
    let tool = MoveFileTool::new(Arc::new(MockToolLocalExecHandler));
    assert!(!tool.execute(json!({})).await.success);
    assert!(!tool.execute(json!({"sourcePath": "a.txt"})).await.success);
    assert!(!tool.execute(json!({"targetPath": "b.txt"})).await.success);
}

#[tokio::test]
async fn test_move_file_success() {
    let tool = MoveFileTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({"sourcePath": "a.txt", "targetPath": "b.txt"}))
        .await;
    assert!(result.success);
}

#[tokio::test]
async fn test_copy_file_missing_params() {
    let tool = CopyFileTool::new(Arc::new(MockToolLocalExecHandler));
    assert!(!tool.execute(json!({})).await.success);
    assert!(!tool.execute(json!({"sourcePath": "a.txt"})).await.success);
}

#[tokio::test]
async fn test_copy_file_success() {
    let tool = CopyFileTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({"sourcePath": "a.txt", "targetPath": "b.txt"}))
        .await;
    assert!(result.success);
}

// ─── getFileStat ──────────────────────────────────────────────

#[tokio::test]
async fn test_get_file_stat_missing_file_path() {
    let tool = GetFileStatTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_get_file_stat_success() {
    let tool = GetFileStatTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({"filePath": "test.rs"})).await;
    assert!(result.success);
    assert!(result.result.contains("大小: 42 字节"), "unexpected: {}", result.result);
    assert!(result.result.contains("行数: 3"), "unexpected: {}", result.result);
    assert!(result.result.contains("最后修改时间: 2026-08-07 12:00:00"), "unexpected: {}", result.result);
}

// ─── readPicture URL 拒绝 ─────────────────────────────────────

#[tokio::test]
async fn test_read_picture_url_rejected() {
    let tool = ReadPictureTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({"filePath": "https://example.com/pic.png"}))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("仅支持本地"), "unexpected: {}", result.result);
    assert!(result.images.is_empty());
}
