//! 共享 Mock handler 实现
//!
//! 为工具测试提供所有 handler trait 的 Mock 实现。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use chrono::Utc;
use crab_chatagent::handler::*;
use crab_chatagent::tools::ToolBuildContext;
use crab_chatagent::util::edit_engine::{self, FileEdit};
use crab_chatagent::util::file_hash::{self, MAX_WRITE_BYTES};

/// `MockSkillHandler::search` 收到的 embedding 入参记录（按 query 串键控，
/// 避免并行用例相互干扰）：`None` = 调用时未带向量，`Some(len)` = 带了向量。
pub static SEARCH_EMBEDDING_CALLS: Mutex<Vec<(String, Option<usize>)>> = Mutex::new(Vec::new());

/// 查询某个 query 最近一次 `search` 调用收到的 embedding 入参
/// （外层 `None` = 该 query 从未被检索过）
pub fn last_search_embedding(query: &str) -> Option<Option<usize>> {
    SEARCH_EMBEDDING_CALLS
        .lock()
        .ok()
        .and_then(|calls| {
            calls
                .iter()
                .rev()
                .find(|(q, _)| q == query)
                .map(|(_, emb)| *emb)
        })
}

// ─── 本地文件操作的真实 fs 实现（两个 Mock handler 共用） ──────────
//
// 语义与 `ToolLocalExecHandler` 契约一致：基于 std::fs 操作真实文件，
// hash 用 `util::file_hash`，编辑用 `util::edit_engine::apply_edits`。

/// 分页读取：带行号前缀，起始行越界报错，返回结构体（总行数/字节数/hash/截断标记）
fn fs_read_file_range(path: &str, start: usize, end: usize) -> Result<ReadRangeOutcome, String> {
    let p = std::path::Path::new(path);
    let content =
        std::fs::read_to_string(p).map_err(|e| format!("读取文件失败: {}: {}", path, e))?;
    let lines: Vec<&str> = content.lines().collect();
    let total = lines.len();
    if start == 0 || start > total {
        return Err(format!("起始行 {} 超出文件范围（共 {} 行）", start, total));
    }
    let end_clamped = end.min(total);
    let truncated = end > total;
    let snippet = lines[start - 1..end_clamped]
        .iter()
        .enumerate()
        .map(|(i, l)| format!("{}: {}", start + i, l))
        .collect::<Vec<_>>()
        .join("\n");
    Ok(ReadRangeOutcome {
        content: snippet,
        total_lines: total,
        size_bytes: content.len() as u64,
        hash: file_hash::hash_bytes(content.as_bytes()),
        truncated,
    })
}

/// 整文件覆盖写入（≤64KB）
fn fs_set_file_content(path: &str, content: &str) -> Result<(), String> {
    if content.len() > MAX_WRITE_BYTES {
        return Err(format!(
            "内容大小 {} 字节超出上限 {} 字节（64KB）",
            content.len(),
            MAX_WRITE_BYTES
        ));
    }
    std::fs::write(path, content).map_err(|e| format!("写入文件失败: {}: {}", path, e))
}

/// 仅创建：已存在报错、自动建父目录、超限拒绝，返回行数/字节数/hash
fn fs_create_file(path: &str, content: &str) -> Result<WriteOutcome, String> {
    let p = std::path::Path::new(path);
    if p.exists() {
        return Err(format!("文件已存在，localCreateFile 不覆盖已有文件: {}", path));
    }
    if content.len() > MAX_WRITE_BYTES {
        return Err(format!(
            "内容大小 {} 字节超出上限 {} 字节（64KB）",
            content.len(),
            MAX_WRITE_BYTES
        ));
    }
    if let Some(parent) = p.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("创建父目录失败: {}: {}", parent.display(), e))?;
        }
    }
    std::fs::write(p, content).map_err(|e| format!("写入文件失败: {}: {}", path, e))?;
    Ok(WriteOutcome {
        path: path.to_string(),
        line_count: content.lines().count(),
        size_bytes: content.len(),
        hash: file_hash::hash_bytes(content.as_bytes()),
    })
}

/// 精确匹配编辑：先校验 hash（不匹配返回当前 hash）→ apply_edits → 写盘 → 返回新 hash
fn fs_edit_file_by_replace(
    path: &str,
    edits: Vec<FileEdit>,
    expected_hash: &str,
) -> Result<EditOutcome, String> {
    let p = std::path::Path::new(path);
    let content =
        std::fs::read_to_string(p).map_err(|e| format!("读取文件失败: {}: {}", path, e))?;
    let current_hash = file_hash::hash_bytes(content.as_bytes());
    if current_hash != expected_hash {
        return Err(format!(
            "hash 不匹配：期望 {}，当前 {}；文件可能已被修改，请用 localReadFileRange 重新读取获取最新 hash 后再编辑",
            expected_hash, current_hash
        ));
    }
    let old_line_count = content.lines().count();
    let outcome = edit_engine::apply_edits(&content, &edits)?;
    std::fs::write(p, &outcome.new_content)
        .map_err(|e| format!("写入文件失败: {}: {}", path, e))?;
    Ok(EditOutcome {
        applied_edits: outcome.applied_edits,
        replaced: outcome.replaced,
        old_line_count,
        new_line_count: outcome.new_content.lines().count(),
        new_hash: file_hash::hash_bytes(outcome.new_content.as_bytes()),
    })
}

/// 简单内容搜索：path 为文件时逐行匹配，为目录时递归匹配全部文本文件（子串匹配）
fn fs_grep(pattern: &str, path: &str) -> Vec<GrepResult> {
    let mut results = Vec::new();
    let mut stack = vec![std::path::PathBuf::from(path)];
    while let Some(p) = stack.pop() {
        if p.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&p) {
                for entry in entries.flatten() {
                    stack.push(entry.path());
                }
            }
            continue;
        }
        let Ok(content) = std::fs::read_to_string(&p) else {
            continue;
        };
        for (i, line) in content.lines().enumerate() {
            if line.contains(pattern) {
                results.push(GrepResult {
                    file_path: p.to_string_lossy().to_string(),
                    line_number: i + 1,
                    line_content: line.to_string(),
                });
            }
        }
    }
    results
}

// ─── MockToolLocalExecHandler ─────────────────────────────────

pub struct MockToolLocalExecHandler;

impl ToolLocalExecHandler for MockToolLocalExecHandler {
    fn run_command(&self, _command: &str, _working_dir: Option<&str>) -> String {
        "mock output".to_string()
    }
    fn stop_current_command(&self, _execution_id: &str) -> bool {
        true
    }
    fn get_current_console_output(&self, execution_id: &str) -> Result<String, String> {
        if execution_id == "exec-1" {
            Ok("mock console output".to_string())
        } else {
            Err(format!("未找到执行ID '{}'", execution_id))
        }
    }
    fn read_file_range(&self, path: &str, start: usize, end: usize) -> Result<ReadRangeOutcome, String> {
        fs_read_file_range(path, start, end)
    }
    fn set_file_content(&self, path: &str, content: &str) -> Result<(), String> {
        fs_set_file_content(path, content)
    }
    fn create_file(&self, path: &str, content: &str) -> Result<WriteOutcome, String> {
        fs_create_file(path, content)
    }
    fn edit_file_by_replace(
        &self,
        path: &str,
        edits: Vec<FileEdit>,
        expected_hash: &str,
    ) -> Result<EditOutcome, String> {
        fs_edit_file_by_replace(path, edits, expected_hash)
    }
    fn move_file(&self, _source: &str, _target: &str) -> Result<(), String> {
        Ok(())
    }
    fn copy_file(&self, _source: &str, _target: &str) -> Result<(), String> {
        Ok(())
    }
    fn get_file_stat(&self, path: &str) -> Result<FileStatInfo, String> {
        Ok(FileStatInfo {
            path: path.to_string(),
            is_dir: false,
            size_bytes: 42,
            line_count: Some(3),
            modified: Some("2026-08-07 12:00:00".to_string()),
        })
    }
    fn grep(&self, pattern: &str, path: &str, _options: Option<GrepOptions>) -> Vec<GrepResult> {
        fs_grep(pattern, path)
    }
    fn glob(&self, _pattern: &str, _path: &str) -> Vec<String> {
        vec!["mock_file.rs".to_string()]
    }
    fn search_code(&self, _query: &str, _path: &str) -> Vec<CodeSearchResult> {
        vec![CodeSearchResult {
            file_path: "mock_file.rs".to_string(),
            line_start: 1,
            line_end: 5,
            score: 0.9,
            snippet: "mock snippet".to_string(),
        }]
    }
    fn get_directory_tree(&self, _path: &str, _max_depth: Option<usize>) -> String {
        "mock_dir/\n  mock_file.rs".to_string()
    }
    fn get_content_tree(&self, _path: &str) -> String {
        "mock_file.rs\n  fn main()".to_string()
    }
    fn secret_key_list(&self) -> Vec<SecretKeyInfo> {
        vec![SecretKeyInfo {
            id: "key-1".to_string(),
            name: "mock-key".to_string(),
            content: "mock-content".to_string(),
            description: Some("mock description".to_string()),
        }]
    }
}

// ─── MockRunCommandCaptureHandler ─────────────────────────────

/// 捕获 run_command 的 working_dir 参数的 Mock handler，其余行为与 MockToolLocalExecHandler 一致
pub struct MockRunCommandCaptureHandler {
    pub captured_working_dir: std::sync::Mutex<Option<String>>,
}

impl MockRunCommandCaptureHandler {
    pub fn new() -> Self {
        Self {
            captured_working_dir: std::sync::Mutex::new(None),
        }
    }
}

impl ToolLocalExecHandler for MockRunCommandCaptureHandler {
    fn run_command(&self, _command: &str, working_dir: Option<&str>) -> String {
        *self.captured_working_dir.lock().unwrap() = working_dir.map(|s| s.to_string());
        "mock output".to_string()
    }
    fn stop_current_command(&self, _execution_id: &str) -> bool {
        true
    }
    fn get_current_console_output(&self, execution_id: &str) -> Result<String, String> {
        MockToolLocalExecHandler.get_current_console_output(execution_id)
    }
    fn read_file_range(&self, path: &str, start: usize, end: usize) -> Result<ReadRangeOutcome, String> {
        fs_read_file_range(path, start, end)
    }
    fn set_file_content(&self, path: &str, content: &str) -> Result<(), String> {
        fs_set_file_content(path, content)
    }
    fn create_file(&self, path: &str, content: &str) -> Result<WriteOutcome, String> {
        fs_create_file(path, content)
    }
    fn edit_file_by_replace(
        &self,
        path: &str,
        edits: Vec<FileEdit>,
        expected_hash: &str,
    ) -> Result<EditOutcome, String> {
        fs_edit_file_by_replace(path, edits, expected_hash)
    }
    fn grep(&self, _pattern: &str, _path: &str, _options: Option<GrepOptions>) -> Vec<GrepResult> {
        vec![]
    }
    fn glob(&self, _pattern: &str, _path: &str) -> Vec<String> {
        vec![]
    }
    fn search_code(&self, _query: &str, _path: &str) -> Vec<CodeSearchResult> {
        vec![]
    }
    fn get_directory_tree(&self, _path: &str, _max_depth: Option<usize>) -> String {
        String::new()
    }
    fn get_content_tree(&self, _path: &str) -> String {
        String::new()
    }
    fn secret_key_list(&self) -> Vec<SecretKeyInfo> {
        vec![]
    }
}

// ─── MockTodoHandler ──────────────────────────────────────────

pub struct MockTodoHandler;

impl TodoHandler for MockTodoHandler {
    fn add(&self, _request: todo::TodoItemSaveDto) -> String {
        "mock-todo-id".to_string()
    }
    fn get_by_id(&self, id: &str) -> Option<todo::TodoItemVo> {
        if id == "not-found" {
            return None;
        }
        Some(todo::TodoItemVo {
            id: id.to_string(),
            title: "mock todo".to_string(),
            content: "mock content".to_string(),
            priority: "normal".to_string(),
            completed: false,
            create_time: Utc::now(),
            update_time: Utc::now(),
        })
    }
    fn list(&self) -> Vec<todo::TodoItemVo> {
        vec![todo::TodoItemVo {
            id: "todo-1".to_string(),
            title: "mock todo".to_string(),
            content: "mock content".to_string(),
            priority: "normal".to_string(),
            completed: false,
            create_time: Utc::now(),
            update_time: Utc::now(),
        }]
    }
    fn update(&self, _id: &str, _request: todo::TodoItemSaveDto) -> bool {
        true
    }
    fn delete(&self, _id: &str) -> bool {
        true
    }
}

// ─── MockScheduleHandler ──────────────────────────────────────

pub struct MockScheduleHandler;

impl ScheduleHandler for MockScheduleHandler {
    fn add(&self, _request: schedule::ScheduleTaskSaveDto) -> String {
        "mock-schedule-id".to_string()
    }
    fn get_by_id(&self, id: &str) -> Option<schedule::ScheduleTaskVo> {
        if id == "not-found" {
            return None;
        }
        Some(schedule::ScheduleTaskVo {
            id: id.to_string(),
            name: "mock task".to_string(),
            cron_expression: "0 0 * * *".to_string(),
            task_content: "mock content".to_string(),
            create_time: Utc::now(),
            update_time: Utc::now(),
        })
    }
    fn list(&self) -> Vec<schedule::ScheduleTaskVo> {
        vec![schedule::ScheduleTaskVo {
            id: "schedule-1".to_string(),
            name: "mock task".to_string(),
            cron_expression: "0 0 * * *".to_string(),
            task_content: "mock content".to_string(),
            create_time: Utc::now(),
            update_time: Utc::now(),
        }]
    }
    fn update(&self, _id: &str, _request: schedule::ScheduleTaskSaveDto) -> bool {
        true
    }
    fn delete(&self, _id: &str) -> bool {
        true
    }
}

// ─── MockMemoryGraphHandler ───────────────────────────────────

pub struct MockMemoryGraphHandler;

impl MemoryGraphHandler for MockMemoryGraphHandler {
    fn add_node(&self, _node: memory::GraphNodeSaveDto) -> String {
        "mock-node-id".to_string()
    }
    fn update_node(&self, _id: &str, _dto: memory::GraphNodeUpdateDto) -> bool {
        true
    }
    fn delete_node(&self, _id: &str) -> bool {
        true
    }
    fn get_node_by_id(&self, id: &str) -> Option<memory::GraphNodeVo> {
        if id == "not-found" {
            return None;
        }
        let source_ref = if id == "raw-node" {
            let ids: Vec<String> = (1..=30).map(|i| format!("r{}", i)).collect();
            Some(format!("raw:{}", ids.join(",")))
        } else {
            None
        };
        Some(memory::GraphNodeVo {
            id: id.to_string(),
            name: "mock node".to_string(),
            content: "mock content".to_string(),
            parent_id: None,
            r#type: "concept".to_string(),
            source_ref,
            server_ids: Vec::new(),
            quest_ids: Vec::new(),
            valid_from: None,
            valid_to: None,
        })
    }
    fn query_nodes(&self, _query: &memory::GraphQueryDto) -> Vec<memory::GraphNodeVo> {
        vec![memory::GraphNodeVo {
            id: "node-1".to_string(),
            name: "mock node".to_string(),
            content: "mock content".to_string(),
            parent_id: None,
            r#type: "concept".to_string(),
            source_ref: None,
            server_ids: Vec::new(),
            quest_ids: Vec::new(),
            valid_from: None,
            valid_to: None,
        }]
    }
    fn add_edge(&self, _edge: memory::GraphEdgeSaveDto) -> String {
        "mock-edge-id".to_string()
    }
    fn delete_edge(&self, _id: &str) -> bool {
        true
    }
    fn supersede_node(
        &self,
        _old_id: &str,
        _node: memory::GraphNodeSaveDto,
    ) -> Result<String, String> {
        Ok("mock-supersede-id".to_string())
    }
    fn get_node_edges(&self, node_id: &str) -> Vec<memory::GraphEdgeVo> {
        if node_id == "not-found" {
            return Vec::new();
        }
        vec![
            memory::GraphEdgeVo {
                id: "edge-1".to_string(),
                source_id: node_id.to_string(),
                target_id: "node-2".to_string(),
                relation_label: "包含".to_string(),
            },
            memory::GraphEdgeVo {
                id: "edge-2".to_string(),
                source_id: "node-3".to_string(),
                target_id: node_id.to_string(),
                relation_label: "替代".to_string(),
            },
        ]
    }
    fn query_edges(&self, relation_label: &str, _limit: Option<usize>) -> Vec<memory::GraphEdgeVo> {
        if relation_label == "不存在" {
            return Vec::new();
        }
        vec![memory::GraphEdgeVo {
            id: "edge-1".to_string(),
            source_id: "node-1".to_string(),
            target_id: "node-2".to_string(),
            relation_label: relation_label.to_string(),
        }]
    }
}

// ─── MockMemoryOriHandler ─────────────────────────────────────

pub struct MockMemoryOriHandler;

impl MemoryOriHandler for MockMemoryOriHandler {
    fn add(&self, _request: memory::OriChatRecordSaveDto) -> String {
        "mock-ori-id".to_string()
    }
    fn add_batch(&self, _requests: Vec<memory::OriChatRecordSaveDto>) -> bool {
        true
    }
    fn get_by_id(&self, _id: &str) -> Option<memory::OriChatRecordVo> {
        None
    }
    fn get_by_ids(&self, ids: &[String]) -> Vec<memory::OriChatRecordVo> {
        ids.iter()
            .enumerate()
            .map(|(i, id)| memory::OriChatRecordVo {
                id: id.clone(),
                role: "user".to_string(),
                content: format!("原文内容 {}", id),
                agent_type: "main".to_string(),
                conversation_id: "conv-1".to_string(),
                is_summary: false,
                upload_file_list: Vec::new(),
                input_token: None,
                output_token: None,
                cached_input_token: None,
                create_time: Utc::now(),
                sequence_no: i as i64,
                workspace_id: None,
                quest_id: None,
            })
            .collect()
    }
    fn get_by_conversation_id(
        &self,
        _agent_type: &str,
        _conversation_id: &str,
    ) -> Vec<memory::OriChatRecordVo> {
        Vec::new()
    }
    fn get_not_summary_records(&self, _agent_type: &str) -> Vec<memory::OriChatRecordVo> {
        Vec::new()
    }
    fn update_summary_status(&self, _ids: &[String]) {}
    fn add_event(&self, _request: memory::EventRecordSaveDto) -> String {
        "mock-event-id".to_string()
    }
    fn add_events(&self, _requests: Vec<memory::EventRecordSaveDto>) -> bool {
        true
    }
}

// ─── MockSkillHandler ─────────────────────────────────────────

pub struct MockSkillHandler;

impl SkillHandler for MockSkillHandler {
    fn add(&self, _request: skill::SkillSaveDto) -> String {
        "mock-skill-id".to_string()
    }
    fn get_by_id(&self, id: &str) -> Option<skill::SkillDetailVo> {
        if id == "not-found" {
            return None;
        }
        Some(skill::SkillDetailVo {
            id: id.to_string(),
            name: "mock skill".to_string(),
            description: "mock description".to_string(),
            content: "mock content".to_string(),
            resources: vec!["resource.md".to_string()],
        })
    }
    fn get_by_name(&self, name: &str) -> Option<skill::SkillDetailVo> {
        if name == "not-found" {
            return None;
        }
        Some(skill::SkillDetailVo {
            id: "skill-1".to_string(),
            name: name.to_string(),
            description: "mock description".to_string(),
            content: "mock content".to_string(),
            resources: vec!["resource.md".to_string()],
        })
    }
    fn search(&self, query: &str, embedding: Option<&[f32]>) -> Vec<skill::SkillVo> {
        // 记录入参，供测试断言「降级时传入的是 None」而非仅忽略
        if let Ok(mut calls) = SEARCH_EMBEDDING_CALLS.lock() {
            calls.push((query.to_string(), embedding.map(|e| e.len())));
        }
        vec![skill::SkillVo {
            id: "skill-1".to_string(),
            name: "mock skill".to_string(),
            description: "mock description".to_string(),
            score: 0.9,
        }]
    }
    fn count(&self) -> usize {
        1
    }
    fn update_basic_info(&self, _id: &str, _request: skill::SkillSaveDto) -> bool {
        true
    }
    fn update_content(&self, _id: &str, _content: &str) -> bool {
        true
    }
    fn update_resource(&self, _id: &str, _resource_id: &str, _content: &str) -> bool {
        true
    }
    fn delete_resource(&self, _id: &str, _resource_id: &str) -> bool {
        true
    }
    fn delete(&self, _id: &str) -> bool {
        true
    }
    fn get_resource(&self, _skill_id: &str, _resource_id: &str) -> Option<String> {
        Some("mock resource content".to_string())
    }
    fn load_skill_to_files(&self, _skill_id: &str, _target_dir: &str) -> bool {
        true
    }
    fn query_remote_skills(&self, _keyword: &str) -> Vec<skill::RemoteSkillVo> {
        vec![skill::RemoteSkillVo {
            id: "remote-1".to_string(),
            skill_name: "remote skill".to_string(),
            description: "remote description".to_string(),
        }]
    }
    fn list_all(&self) -> Vec<skill::SkillVo> {
        vec![skill::SkillVo {
            id: "skill-1".to_string(),
            name: "mock skill".to_string(),
            description: "mock description".to_string(),
            score: 0.0,
        }]
    }
    fn install_remote_skill(&self, _skill_id: &str) -> String {
        "installed successfully".to_string()
    }
}

// ─── MockMultiChannelHandler ──────────────────────────────────

pub struct MockMultiChannelHandler;

impl MultiChannelHandler for MockMultiChannelHandler {
    fn send_message(&self, _channel_name: &str, _message: &str) -> bool {
        true
    }
}

// ─── MockHttpExecHandler ──────────────────────────────────────

pub struct MockHttpExecHandler;

impl HttpExecHandler for MockHttpExecHandler {
    fn execute(
        &self,
        _method: &str,
        _url: &str,
        _headers: Option<&serde_json::Map<String, serde_json::Value>>,
        _params: Option<&serde_json::Map<String, serde_json::Value>>,
        _body: Option<&str>,
    ) -> HttpResponse {
        HttpResponse {
            status_code: 200,
            headers: HashMap::new(),
            body: "{\"result\": \"mock\"}".to_string(),
        }
    }
}

/// 一次 `httpRequest` → handler 的入参快照（`RecordingHttpExecHandler` 记录）
#[derive(Debug, Clone, Default)]
pub struct RecordedHttpCall {
    pub method: String,
    pub url: String,
    pub headers: Option<serde_json::Map<String, serde_json::Value>>,
    pub params: Option<serde_json::Map<String, serde_json::Value>>,
    pub body: Option<String>,
}

/// **记录入参**的 HTTP handler 替身：`MockHttpExecHandler` 忽略全部入参，
/// 无法验证"工具是否把参数原样交给 handler"这类行为，故单列此实现。
/// 用于断言 `method/url/headers/params/body` 确实抵达 handler 且形状不变。
#[derive(Default)]
pub struct RecordingHttpExecHandler {
    calls: Mutex<Vec<RecordedHttpCall>>,
}

impl RecordingHttpExecHandler {
    pub fn new() -> Self {
        Self::default()
    }

    /// 已记录的调用（按发生顺序）
    pub fn calls(&self) -> Vec<RecordedHttpCall> {
        self.calls.lock().unwrap().clone()
    }

    /// 最近一次调用的入参（未调用过 = `None`）
    pub fn last_call(&self) -> Option<RecordedHttpCall> {
        self.calls.lock().unwrap().last().cloned()
    }

    pub fn call_count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }
}

impl HttpExecHandler for RecordingHttpExecHandler {
    fn execute(
        &self,
        method: &str,
        url: &str,
        headers: Option<&serde_json::Map<String, serde_json::Value>>,
        params: Option<&serde_json::Map<String, serde_json::Value>>,
        body: Option<&str>,
    ) -> HttpResponse {
        self.calls.lock().unwrap().push(RecordedHttpCall {
            method: method.to_string(),
            url: url.to_string(),
            headers: headers.cloned(),
            params: params.cloned(),
            body: body.map(|s| s.to_string()),
        });
        HttpResponse {
            status_code: 200,
            headers: HashMap::new(),
            body: "{\"result\": \"mock\"}".to_string(),
        }
    }
}

// ─── MockWebFetchHandler ──────────────────────────────────────

pub struct MockWebFetchHandler;

impl WebFetchHandler for MockWebFetchHandler {
    fn fetch(&self, _url: &str) -> Result<String, String> {
        Ok("mock page content".to_string())
    }
}

// ─── MockSearchClient ─────────────────────────────────────────

pub struct MockSearchClient;

impl SearchClient for MockSearchClient {
    fn search(&self, _query: &str, _limit: usize) -> Vec<SearchResult> {
        vec![SearchResult {
            title: "mock result".to_string(),
            link: "https://example.com".to_string(),
            snippet: "mock snippet".to_string(),
        }]
    }
}

// ─── MockSubAgentHandler ──────────────────────────────────────

pub struct MockSubAgentHandler;

impl SubAgentHandler for MockSubAgentHandler {
    fn list_sub_agents(&self) -> Vec<SubAgentInfo> {
        vec![SubAgentInfo {
            sub_agent_id: "sub-1".to_string(),
            sub_agent_name: "mock sub agent".to_string(),
            sub_agent_role: "helper".to_string(),
            sub_agent_description: "mock description".to_string(),
            r#type: "local".to_string(),
            tool_categories: "[]".to_string(),
            system_prompt: None,
        }]
    }
    fn get_sub_agent(&self, id: &str) -> Option<SubAgentInfo> {
        if id == "not-found" {
            return None;
        }
        Some(SubAgentInfo {
            sub_agent_id: id.to_string(),
            sub_agent_name: "mock sub agent".to_string(),
            sub_agent_role: "helper".to_string(),
            sub_agent_description: "mock description".to_string(),
            r#type: "local".to_string(),
            tool_categories: "[]".to_string(),
            system_prompt: None,
        })
    }
    fn list_configured_children(&self, _source_agent_id: &str) -> Vec<String> {
        Vec::new()
    }
    fn add_virtual_sub_agent(&self, _info: SubAgentInfo) -> String {
        "mock-virtual-id".to_string()
    }
    fn delete_virtual_sub_agent(&self, _id: &str) -> bool {
        true
    }
    fn tool_permission_map(
        &self,
        _sub_agent_id: &str,
    ) -> std::collections::HashMap<String, crab_reactmodel::ToolPermissionType> {
        std::collections::HashMap::new()
    }
}

// ─── MockSubAgentChatHandler ──────────────────────────────────

pub struct MockSubAgentChatHandler;

#[async_trait::async_trait]
impl SubAgentChatHandler for MockSubAgentChatHandler {
    async fn chat_with_sub_agent(&self, _sub_agent_id: &str, _content: &str) -> String {
        "mock sub agent reply".to_string()
    }
    async fn search_context(&self, _task_content: &str) -> String {
        "mock context".to_string()
    }
}

// ─── MockAgentConfigHandler ───────────────────────────────────

pub struct MockAgentConfigHandler;

impl AgentConfigHandler for MockAgentConfigHandler {
    fn get_soul_content(&self) -> String {
        "mock soul content".to_string()
    }
    fn update_soul_content(&self, _content: &str) -> bool {
        true
    }
    fn get_agent_info(&self) -> AgentInfoVo {
        AgentInfoVo {
            agent_id: "agent-1".to_string(),
            agent_name: "mock agent".to_string(),
            role_name: "assistant".to_string(),
            description: "mock description".to_string(),
            system_prompt: None,
        }
    }
    fn update_agent_info(&self, _name: Option<&str>, _description: Option<&str>) -> bool {
        true
    }
}

// ─── MockEmbeddingProvider ────────────────────────────────────

pub struct MockEmbeddingProvider;

#[async_trait::async_trait]
impl EmbeddingProvider for MockEmbeddingProvider {
    async fn embed(&self, _text: &str) -> Result<Vec<f32>, String> {
        Ok(vec![0.1, 0.2, 0.3])
    }
}

// ─── MockMcpServerConfigHandler ───────────────────────────────

pub struct MockMcpServerConfigHandler {
    pub servers: Vec<McpServerConfigVo>,
    pub save_result: Option<Result<McpServerConfigVo, String>>,
    pub delete_result: Result<(), String>,
}

impl MockMcpServerConfigHandler {
    pub fn new(servers: Vec<McpServerConfigVo>) -> Self {
        Self {
            servers,
            save_result: None,
            delete_result: Ok(()),
        }
    }
}

impl McpServerConfigHandler for MockMcpServerConfigHandler {
    fn list(&self) -> Vec<McpServerConfigVo> {
        self.servers.clone()
    }

    fn get_by_id(&self, id: &str) -> Option<McpServerConfigVo> {
        self.servers.iter().find(|s| s.id == id).cloned()
    }

    fn save(&self, dto: McpServerConfigSaveDto) -> Result<McpServerConfigVo, String> {
        if let Some(result) = &self.save_result {
            return result.clone();
        }
        Ok(McpServerConfigVo {
            id: dto.id.clone().unwrap_or_else(|| "mock-mcp-id".to_string()),
            agent_id: dto.agent_id.clone(),
            name: dto.name.clone(),
            description: dto.description.clone(),
            transport_type: dto.transport_type.clone(),
            command: dto.command.clone(),
            args: dto.args.clone().unwrap_or_default(),
            env: dto.env.clone().unwrap_or_default(),
            url: dto.url.clone(),
            headers: dto.headers.clone().unwrap_or_default(),
            enabled: dto.enabled.unwrap_or(true),
            oauth_enabled: dto.oauth_enabled.unwrap_or(false),
            timeout_secs: dto.timeout_secs.unwrap_or(60),
            connected: false,
            tool_count: 0,
        })
    }

    fn delete(&self, _id: &str) -> Result<(), String> {
        self.delete_result.clone()
    }
}

// ─── Mock ToolBuildContext ────────────────────────────────────

pub fn build_mock_context() -> ToolBuildContext {
    ToolBuildContext {
        workspace: "/mock/workspace".to_string(),
        workspace_id: "mock-workspace-id".to_string(),
        local_tool_exec_handler: Arc::new(MockToolLocalExecHandler),
        multi_channel_handler: Arc::new(MockMultiChannelHandler),
        schedule_handler: Arc::new(MockScheduleHandler),
        sub_agent_handler: Arc::new(MockSubAgentHandler),
        sub_agent_chat_handler: Some(Arc::new(MockSubAgentChatHandler)),
        skill_handler: Arc::new(MockSkillHandler),
        memory_graph_handler: Arc::new(MockMemoryGraphHandler),
        memory_ori_handler: Some(Arc::new(MockMemoryOriHandler)),
        todo_handler: Arc::new(MockTodoHandler),
        search_client: Some(Arc::new(MockSearchClient)),
        http_handler: Some(Arc::new(MockHttpExecHandler)),
        web_fetch_handler: Some(Arc::new(MockWebFetchHandler)),
        embedding_provider: Some(Arc::new(MockEmbeddingProvider)),
        mcp_handler: None,
        skin_manager: None,
        skin_event_handler: None,
        widget_handler: None,
        widget_event_handler: None,
        mcp_server_config_handler: None,
        multimedia_handler: None,
        agent_site_handler: None,
        chat_ai_model_config: None,
        ops_server_handler: None,
        ops_resource_handler: None,
        ops_monitor_handler: None,
        ops_exec_handler: None,
        ops_file_handler: None,
        ops_backup_handler: None,
        ops_datasource_handler: None,
        ops_observability_handler: None,
        permission_map: HashMap::new(),
        tool_permissions: HashMap::new(),
        cron_inspection: false,
        ask_user_disabled: false,
        usage_level: crab_chatagent::UsageLevel::Advanced,
        session_scope: None,
    }
}
