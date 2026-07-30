mod common;

use std::sync::Arc;
use crab_chatagent::tools::*;
use crab_chatmodel::FunctionTool;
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
async fn test_read_file_range_missing_start_line() {
    let tool = ReadFileRangeTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({"filePath": "test.rs"})).await;
    assert!(!result.success);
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
    let result = tool.execute(json!({"filePath": "test.rs", "startLine": 3, "content": "single line replace"})).await;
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
    let tool = RunCommandTool::new(Arc::new(MockToolLocalExecHandler), None);
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_run_command_success() {
    let tool = RunCommandTool::new(Arc::new(MockToolLocalExecHandler), None);
    let result = tool.execute(json!({"commandContent": "echo hello"})).await;
    assert!(result.success);
}

#[tokio::test]
async fn test_run_command_passes_working_dir() {
    let handler = Arc::new(MockRunCommandCaptureHandler::new());
    let tool = RunCommandTool::new(handler.clone(), None);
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
    let tool = RunCommandTool::new(handler.clone(), None);
    let result = tool
        .execute(json!({"commandContent": "cargo build", "workingDir": "  "}))
        .await;
    assert!(result.success);
    assert!(handler.captured_working_dir.lock().unwrap().is_none());
}

// ─── deleteFile ───────────────────────────────────────────────

fn make_temp_workspace() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("person-ai-test-{}", uuid::Uuid::new_v4()));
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

// ─── runCommand 文件操作拦截 ──────────────────────────────────

async fn run_command_blocked(command: &str) -> bool {
    let tool = RunCommandTool::new(Arc::new(MockToolLocalExecHandler), None);
    let result = tool.execute(json!({"commandContent": command})).await;
    !result.success && result.result.contains("已拦截")
}

#[tokio::test]
async fn test_run_command_blocks_file_ops() {
    for cmd in [
        "rm -rf target",
        "del a.txt",
        "rmdir /s /q build",
        "mv a.txt b.txt",
        "move a.txt b.txt",
        "copy a.txt b.txt",
        "cp -r src dst",
        "sed -i 's/a/b/' f.txt",
        "echo hello > a.txt",
        "type x >> log.txt",
        "echo a && rm b.txt",
        "cat f.txt | tee out.txt",
    ] {
        assert!(run_command_blocked(cmd).await, "should block: {}", cmd);
    }
}

#[tokio::test]
async fn test_run_command_allows_non_file_ops() {
    let tool = RunCommandTool::new(Arc::new(MockToolLocalExecHandler), None);
    for cmd in [
        "cargo build",
        "cargo test 2>&1",
        "npm run build",
        "git rm a.txt",
        "git status",
        "docker rm container-1",
        "echo done > nul",
        "grep \"a > b\" file.txt",
        "ls -la",
    ] {
        let result = tool.execute(json!({"commandContent": cmd})).await;
        assert!(result.success, "should allow: {}", cmd);
    }
}

// ─── runCommand 模型判定器 ────────────────────────────────────

struct StubSafetyJudge {
    verdict: Result<bool, String>,
}

#[async_trait::async_trait]
impl crab_chatagent::handler::CommandSafetyJudge for StubSafetyJudge {
    async fn is_file_operation(&self, _command: &str) -> Result<bool, String> {
        self.verdict.clone()
    }
}

#[tokio::test]
async fn test_run_command_judge_blocks_when_model_says_yes() {
    let judge = Arc::new(StubSafetyJudge { verdict: Ok(true) });
    let tool = RunCommandTool::new(Arc::new(MockToolLocalExecHandler), Some(judge));
    // 本地规则不会拦截 cargo build，但模型判定为文件操作时必须拦截
    let result = tool.execute(json!({"commandContent": "cargo build"})).await;
    assert!(!result.success);
    assert!(result.result.contains("已拦截"));
}

#[tokio::test]
async fn test_run_command_judge_allows_when_model_says_no() {
    let judge = Arc::new(StubSafetyJudge { verdict: Ok(false) });
    let tool = RunCommandTool::new(Arc::new(MockToolLocalExecHandler), Some(judge));
    // 本地规则会拦截 rm，但模型判定为非文件操作时以模型为准
    let result = tool.execute(json!({"commandContent": "rm -rf target"})).await;
    assert!(result.success);
}

#[tokio::test]
async fn test_run_command_judge_failure_falls_back_to_local_rules() {
    let judge = Arc::new(StubSafetyJudge {
        verdict: Err("model unavailable".to_string()),
    });
    let tool = RunCommandTool::new(Arc::new(MockToolLocalExecHandler), Some(judge));
    let blocked = tool.execute(json!({"commandContent": "rm -rf target"})).await;
    assert!(!blocked.success);
    let allowed = tool.execute(json!({"commandContent": "cargo build"})).await;
    assert!(allowed.success);
}


#[tokio::test]
async fn test_get_current_console_output_success() {
    let tool = GetCurrentConsoleOutputTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({"executorId": "exec-1"})).await;
    assert!(result.success);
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
    assert!(result.result.contains("mock-key"));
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
