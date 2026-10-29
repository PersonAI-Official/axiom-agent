mod common;

use std::sync::Arc;
use crab_chatagent::tools::*;
use crab_chatagent::util::file_hash::{hash_bytes, MAX_WRITE_BYTES};
use crab_chatmodel::{ChatAiModelConfig, FunctionTool};
use common::*;
use serde_json::json;

// ─── localGetContentTree ───────────────────────────────────────────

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

// ─── localGetDirectoryTree ─────────────────────────────────────────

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

// ─── localReadFileRange ────────────────────────────────────────────

#[tokio::test]
async fn test_read_file_range_missing_file_path() {
    let tool = ReadFileRangeTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({"startLine": 1})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_read_file_range_without_lines_reads_all() {
    let ws = make_temp_workspace();
    let file = ws.join("all.txt");
    std::fs::write(&file, "l1\nl2\nl3\n").unwrap();
    let tool = ReadFileRangeTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({"filePath": file.to_string_lossy()})).await;
    assert!(result.success, "unexpected: {}", result.result);
    // 输出头部带总行数/字节数/hash（hash 即 localEditFileByReplace 的 expectedHash 来源）
    let expected_hash = hash_bytes(b"l1\nl2\nl3\n");
    assert!(result.result.contains("[文件信息] 总行数: 3，字节数: 9，"), "unexpected: {}", result.result);
    assert!(result.result.contains(&format!("hash: {}", expected_hash)), "unexpected: {}", result.result);
    assert!(result.result.contains("1: l1"), "unexpected: {}", result.result);
    assert!(result.result.contains("3: l3"), "unexpected: {}", result.result);
    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn test_read_file_range_success() {
    let ws = make_temp_workspace();
    let file = ws.join("part.txt");
    std::fs::write(&file, "l1\nl2\nl3\n").unwrap();
    let tool = ReadFileRangeTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({"filePath": file.to_string_lossy(), "startLine": 2, "endLine": 3}))
        .await;
    assert!(result.success, "unexpected: {}", result.result);
    assert!(result.result.contains("2: l2"), "unexpected: {}", result.result);
    assert!(result.result.contains("3: l3"), "unexpected: {}", result.result);
    assert!(!result.result.contains("1: l1"), "unexpected: {}", result.result);
    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn test_read_file_range_start_out_of_range_fails() {
    let ws = make_temp_workspace();
    let file = ws.join("short.txt");
    std::fs::write(&file, "l1\nl2\n").unwrap();
    let tool = ReadFileRangeTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({"filePath": file.to_string_lossy(), "startLine": 500, "endLine": 510}))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("超出文件范围"), "unexpected: {}", result.result);
    let _ = std::fs::remove_dir_all(&ws);
}

// ─── localSearchCode ───────────────────────────────────────────────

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

// ─── localSetFileContent ───────────────────────────────────────────

#[tokio::test]
async fn test_set_file_content_missing_file_path() {
    let tool = SetFileContentTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({"content": "test"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_set_file_content_missing_content() {
    let tool = SetFileContentTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({"filePath": "test.rs"})).await;
    assert!(!result.success);
}

#[tokio::test]
async fn test_set_file_content_full_overwrite() {
    let ws = make_temp_workspace();
    let file = ws.join("set.txt");
    std::fs::write(&file, "old1\nold2\nold3\n").unwrap();
    let tool = SetFileContentTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({"filePath": file.to_string_lossy(), "content": "fn main() {}"}))
        .await;
    assert!(result.success, "unexpected: {}", result.result);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "fn main() {}");
    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn test_set_file_content_line_range_params_ignored() {
    // 行范围参数已移除：传 startLine/endLine 不再局部替换，直接整文件覆盖
    let ws = make_temp_workspace();
    let file = ws.join("range.txt");
    std::fs::write(&file, "old1\nold2\nold3\n").unwrap();
    let tool = SetFileContentTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({"filePath": file.to_string_lossy(), "startLine": 2, "endLine": 3, "content": "new content"}))
        .await;
    assert!(result.success, "unexpected: {}", result.result);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "new content");
    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn test_set_file_content_over_limit_rejected() {
    let ws = make_temp_workspace();
    let file = ws.join("big-set.txt");
    let tool = SetFileContentTool::new(Arc::new(MockToolLocalExecHandler));
    let content = "x".repeat(MAX_WRITE_BYTES + 1);
    let result = tool
        .execute(json!({"filePath": file.to_string_lossy(), "content": content}))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("64KB"), "unexpected: {}", result.result);
    assert!(!file.exists());
    let _ = std::fs::remove_dir_all(&ws);
}

// ─── localCreateFile ───────────────────────────────────────────────

#[tokio::test]
async fn test_create_file_success_returns_hash() {
    let ws = make_temp_workspace();
    let file = ws.join("new.txt");
    let tool = CreateFileTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({"filePath": file.to_string_lossy(), "content": "a\nb\n"}))
        .await;
    assert!(result.success, "unexpected: {}", result.result);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "a\nb\n");
    let expected_hash = hash_bytes(b"a\nb\n");
    assert!(result.result.contains("2 行 / 4 字节"), "unexpected: {}", result.result);
    assert!(result.result.contains(&format!("hash: {}", expected_hash)), "unexpected: {}", result.result);
    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn test_create_file_existing_path_rejected() {
    let ws = make_temp_workspace();
    let file = ws.join("dup.txt");
    std::fs::write(&file, "old").unwrap();
    let tool = CreateFileTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({"filePath": file.to_string_lossy(), "content": "new"}))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("已存在"), "unexpected: {}", result.result);
    // 已存在文件不被覆盖
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "old");
    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn test_create_file_creates_parent_dirs() {
    let ws = make_temp_workspace();
    let file = ws.join("sub").join("dir").join("new.txt");
    let tool = CreateFileTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({"filePath": file.to_string_lossy(), "content": "nested"}))
        .await;
    assert!(result.success, "unexpected: {}", result.result);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "nested");
    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn test_create_file_over_limit_rejected() {
    let ws = make_temp_workspace();
    let file = ws.join("big-create.txt");
    let tool = CreateFileTool::new(Arc::new(MockToolLocalExecHandler));
    let content = "x".repeat(MAX_WRITE_BYTES + 1);
    let result = tool
        .execute(json!({"filePath": file.to_string_lossy(), "content": content}))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("64KB"), "unexpected: {}", result.result);
    assert!(!file.exists());
    let _ = std::fs::remove_dir_all(&ws);
}

// ─── localEditFileByReplace ────────────────────────────────────────

#[tokio::test]
async fn test_edit_file_by_replace_missing_expected_hash() {
    let tool = EditFileByReplaceTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({"filePath": "a.txt", "edits": [{"oldString": "a", "newString": "b"}]}))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("expectedHash"), "unexpected: {}", result.result);
}

#[tokio::test]
async fn test_edit_file_by_replace_hash_mismatch_returns_current_hash() {
    let ws = make_temp_workspace();
    let file = ws.join("mismatch.txt");
    std::fs::write(&file, "hello\n").unwrap();
    let tool = EditFileByReplaceTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({
            "filePath": file.to_string_lossy(),
            "edits": [{"oldString": "hello", "newString": "hi"}],
            "expectedHash": "0000000000000000",
        }))
        .await;
    assert!(!result.success);
    // 拒绝时返回当前 hash，提示重新读取
    let current_hash = hash_bytes(b"hello\n");
    assert!(result.result.contains(&current_hash), "unexpected: {}", result.result);
    // 文件未被修改
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "hello\n");
    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn test_edit_file_by_replace_chained_new_hash() {
    // 链式编辑：第二次直接用第一次返回的新 hash，中间无需重新读取
    let ws = make_temp_workspace();
    let file = ws.join("chain.txt");
    let create = CreateFileTool::new(Arc::new(MockToolLocalExecHandler));
    let r = create
        .execute(json!({"filePath": file.to_string_lossy(), "content": "a\nb\nc\n"}))
        .await;
    assert!(r.success, "unexpected: {}", r.result);

    let edit = EditFileByReplaceTool::new(Arc::new(MockToolLocalExecHandler));
    let h1 = hash_bytes(b"a\nb\nc\n");
    let r1 = edit
        .execute(json!({
            "filePath": file.to_string_lossy(),
            "edits": [{"oldString": "b", "newString": "B"}],
            "expectedHash": h1,
        }))
        .await;
    assert!(r1.success, "unexpected: {}", r1.result);
    // 返回的新 hash 与合成内容一致（可直接复用为下一次 expectedHash）
    let h2 = hash_bytes(b"a\nB\nc\n");
    assert!(r1.result.contains(&format!("新 hash: {}", h2)), "unexpected: {}", r1.result);

    let r2 = edit
        .execute(json!({
            "filePath": file.to_string_lossy(),
            "edits": [{"oldString": "c", "newString": "C"}],
            "expectedHash": h2,
        }))
        .await;
    assert!(r2.success, "unexpected: {}", r2.result);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "a\nB\nC\n");

    // 旧 hash 已被淘汰：再用 h1 编辑应被拒并返回当前 hash
    let h3 = hash_bytes(b"a\nB\nC\n");
    let r3 = edit
        .execute(json!({
            "filePath": file.to_string_lossy(),
            "edits": [{"oldString": "a", "newString": "A"}],
            "expectedHash": h1,
        }))
        .await;
    assert!(!r3.success);
    assert!(r3.result.contains(&h3), "unexpected: {}", r3.result);
    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn test_edit_file_by_replace_multi_match_reports_line_numbers() {
    let ws = make_temp_workspace();
    let file = ws.join("multi.txt");
    std::fs::write(&file, "x\ny\nx\nz\nx\n").unwrap();
    let tool = EditFileByReplaceTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({
            "filePath": file.to_string_lossy(),
            "edits": [{"oldString": "x", "newString": "X"}],
            "expectedHash": hash_bytes(b"x\ny\nx\nz\nx\n"),
        }))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("3 处"), "unexpected: {}", result.result);
    assert!(result.result.contains("1、3、5"), "unexpected: {}", result.result);
    assert!(result.result.contains("replaceAll"), "unexpected: {}", result.result);
    // 原子性：失败不落盘
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "x\ny\nx\nz\nx\n");
    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn test_edit_file_by_replace_replace_all() {
    let ws = make_temp_workspace();
    let file = ws.join("all.txt");
    std::fs::write(&file, "x\ny\nx\n").unwrap();
    let tool = EditFileByReplaceTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({
            "filePath": file.to_string_lossy(),
            "edits": [{"oldString": "x", "newString": "X", "replaceAll": true}],
            "expectedHash": hash_bytes(b"x\ny\nx\n"),
        }))
        .await;
    assert!(result.success, "unexpected: {}", result.result);
    assert!(result.result.contains("替换 2 处"), "unexpected: {}", result.result);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "X\ny\nX\n");
    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn test_edit_file_by_replace_over_limit_rejected() {
    let ws = make_temp_workspace();
    let file = ws.join("grow.txt");
    std::fs::write(&file, "a\n").unwrap();
    let tool = EditFileByReplaceTool::new(Arc::new(MockToolLocalExecHandler));
    let big = "b".repeat(MAX_WRITE_BYTES + 1);
    let result = tool
        .execute(json!({
            "filePath": file.to_string_lossy(),
            "edits": [{"oldString": "a", "newString": big}],
            "expectedHash": hash_bytes(b"a\n"),
        }))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("超出上限"), "unexpected: {}", result.result);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "a\n");
    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn test_placeholder_skeleton_filled_in_order() {
    // 占位符骨架流程：localCreateFile 写骨架 → 按编号逐段 localEditFileByReplace 填充
    // （每段用上一次返回的新 hash）→ 完成后 grep "<<<<“ 零结果
    let ws = make_temp_workspace();
    let file = ws.join("skeleton.txt");
    let skeleton = "<<<<SECTION_1>>>>\n<<<<SECTION_2>>>>\n";

    let create = CreateFileTool::new(Arc::new(MockToolLocalExecHandler));
    let r = create
        .execute(json!({"filePath": file.to_string_lossy(), "content": skeleton}))
        .await;
    assert!(r.success, "unexpected: {}", r.result);
    let h0 = hash_bytes(skeleton.as_bytes());
    assert!(r.result.contains(&h0), "unexpected: {}", r.result);

    let edit = EditFileByReplaceTool::new(Arc::new(MockToolLocalExecHandler));
    let r1 = edit
        .execute(json!({
            "filePath": file.to_string_lossy(),
            "edits": [{"oldString": "<<<<SECTION_1>>>>", "newString": "fn first() {}"}],
            "expectedHash": h0,
        }))
        .await;
    assert!(r1.success, "unexpected: {}", r1.result);
    let h1 = hash_bytes(b"fn first() {}\n<<<<SECTION_2>>>>\n");
    assert!(r1.result.contains(&h1), "unexpected: {}", r1.result);

    let r2 = edit
        .execute(json!({
            "filePath": file.to_string_lossy(),
            "edits": [{"oldString": "<<<<SECTION_2>>>>", "newString": "fn second() {}"}],
            "expectedHash": h1,
        }))
        .await;
    assert!(r2.success, "unexpected: {}", r2.result);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "fn first() {}\nfn second() {}\n"
    );

    // 收尾：grep "<<<<“ 确认无残留占位符（而非读全文）
    let grep = GrepTool::new(Arc::new(MockToolLocalExecHandler), ws.to_string_lossy().to_string());
    let r3 = grep
        .execute(json!({"pattern": "<<<<", "path": file.to_string_lossy()}))
        .await;
    assert!(r3.success, "unexpected: {}", r3.result);
    assert!(r3.result.is_empty(), "占位符应无残留: {}", r3.result);
    let _ = std::fs::remove_dir_all(&ws);
}

// ─── localRunCommand ───────────────────────────────────────────────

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

// ─── localDeleteFile ───────────────────────────────────────────────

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

// ─── localDeleteDirectory ────────────────────────────────────────────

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

#[tokio::test]
async fn test_get_current_console_output_unknown_executor_ids_fail() {
    let tool = GetCurrentConsoleOutputTool::new(Arc::new(MockToolLocalExecHandler));
    for executor_id in ["y", "z", "check", "53b1c02d-f79a-469b-81d0-2b31e38edf4f"] {
        let result = tool.execute(json!({"executorId": executor_id})).await;
        assert!(!result.success, "未知 ID 不应返回成功: {}", executor_id);
        assert!(result.result.contains("未找到执行ID"));
        assert!(result.result.contains(executor_id));
    }
}

#[tokio::test]
async fn test_get_current_console_output_missing_executor_id_fails() {
    let tool = GetCurrentConsoleOutputTool::new(Arc::new(MockToolLocalExecHandler));
    for arguments in [json!({}), json!({"executorId": ""}), json!({"executorId": "  "})] {
        assert!(!tool.execute(arguments).await.success);
    }
}

// ─── localWaitCommand ───────────────────────────────────────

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

#[tokio::test]
async fn test_wait_current_command_unknown_executor_id_fails() {
    let tool = WaitCurrentCommandTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool.execute(json!({"executorId": "check"})).await;
    assert!(!result.success);
    assert!(result.result.contains("未找到执行ID"));
}

// ─── localStopCommand ───────────────────────────────────────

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

// ─── localReadPicture ──────────────────────────────────────────────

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

// ─── localRecognizeImage ──────────────────────────────────────────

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

// ─── localReadFileRange 截断提示 ───────────────────────────────────

#[tokio::test]
async fn test_read_file_range_truncation_notice() {
    let ws = make_temp_workspace();
    let file = ws.join("trunc.txt");
    let content: String = (1..=10).map(|i| format!("line{}\n", i)).collect();
    std::fs::write(&file, &content).unwrap();
    let tool = ReadFileRangeTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({"filePath": file.to_string_lossy(), "startLine": 1, "endLine": 250}))
        .await;
    assert!(result.success);
    assert!(result.result.contains("已截断至第 200 行"), "unexpected: {}", result.result);
    assert!(result.result.contains("startLine=201"), "unexpected: {}", result.result);
    let _ = std::fs::remove_dir_all(&ws);
}

#[tokio::test]
async fn test_read_file_range_no_truncation_notice_within_limit() {
    let ws = make_temp_workspace();
    let file = ws.join("no-trunc.txt");
    let content: String = (1..=150).map(|i| format!("line{}\n", i)).collect();
    std::fs::write(&file, &content).unwrap();
    let tool = ReadFileRangeTool::new(Arc::new(MockToolLocalExecHandler));
    let result = tool
        .execute(json!({"filePath": file.to_string_lossy(), "startLine": 1, "endLine": 100}))
        .await;
    assert!(result.success);
    assert!(!result.result.contains("已截断"), "unexpected: {}", result.result);
    let _ = std::fs::remove_dir_all(&ws);
}

// ─── localMoveFile / localCopyFile ──────────────────────────────────────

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

// ─── localGetFileStat ──────────────────────────────────────────────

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

// ─── localReadPicture URL 拒绝 ─────────────────────────────────────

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
