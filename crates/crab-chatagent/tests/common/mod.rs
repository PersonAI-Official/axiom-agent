//! 共享 Mock handler 实现
//!
//! 为工具测试提供所有 handler trait 的 Mock 实现。

use std::collections::HashMap;
use std::sync::Arc;

use chrono::Utc;
use crab_chatagent::handler::*;
use crab_chatagent::tools::ToolBuildContext;

// ─── MockToolLocalExecHandler ─────────────────────────────────

pub struct MockToolLocalExecHandler;

impl ToolLocalExecHandler for MockToolLocalExecHandler {
    fn run_command(&self, _command: &str, _working_dir: Option<&str>) -> String {
        "mock output".to_string()
    }
    fn stop_current_command(&self, _execution_id: &str) -> bool { true }
    fn get_current_console_output(&self, _execution_id: &str) -> String { "mock console output".to_string() }
    fn read_file_range(&self, _path: &str, _start: usize, _end: usize) -> String {
        "mock file content".to_string()
    }
    fn set_file_content(&self, _path: &str, _content: &str) -> Result<(), String> { Ok(()) }
    fn replace_file_content(&self, _path: &str, _old_text: &str, _new_text: &str) -> bool { true }
    fn move_file(&self, _source: &str, _target: &str) -> Result<(), String> { Ok(()) }
    fn copy_file(&self, _source: &str, _target: &str) -> Result<(), String> { Ok(()) }
    fn get_file_stat(&self, path: &str) -> Result<FileStatInfo, String> {
        Ok(FileStatInfo {
            path: path.to_string(),
            is_dir: false,
            size_bytes: 42,
            line_count: Some(3),
            modified: Some("2026-08-07 12:00:00".to_string()),
        })
    }
    fn grep(&self, _pattern: &str, _path: &str, _options: Option<GrepOptions>) -> Vec<GrepResult> {
        vec![GrepResult {
            file_path: "mock_file.rs".to_string(),
            line_number: 1,
            line_content: "mock line".to_string(),
        }]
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
    fn stop_current_command(&self, _execution_id: &str) -> bool { true }
    fn get_current_console_output(&self, _execution_id: &str) -> String { "mock console output".to_string() }
    fn read_file_range(&self, _path: &str, _start: usize, _end: usize) -> String {
        "mock file content".to_string()
    }
    fn set_file_content(&self, _path: &str, _content: &str) -> Result<(), String> { Ok(()) }
    fn replace_file_content(&self, _path: &str, _old_text: &str, _new_text: &str) -> bool { true }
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
    fn add(&self, _request: todo::TodoItemSaveDto) -> String { "mock-todo-id".to_string() }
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
    fn update(&self, _id: &str, _request: todo::TodoItemSaveDto) -> bool { true }
    fn delete(&self, _id: &str) -> bool { true }
}

// ─── MockScheduleHandler ──────────────────────────────────────

pub struct MockScheduleHandler;

impl ScheduleHandler for MockScheduleHandler {
    fn add(&self, _request: schedule::ScheduleTaskSaveDto) -> String { "mock-schedule-id".to_string() }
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
    fn update(&self, _id: &str, _request: schedule::ScheduleTaskSaveDto) -> bool { true }
    fn delete(&self, _id: &str) -> bool { true }
}

// ─── MockMemoryGraphHandler ───────────────────────────────────

pub struct MockMemoryGraphHandler;

impl MemoryGraphHandler for MockMemoryGraphHandler {
    fn add_node(&self, _node: memory::GraphNodeSaveDto) -> String { "mock-node-id".to_string() }
    fn update_node(&self, _id: &str, _dto: memory::GraphNodeUpdateDto) -> bool { true }
    fn delete_node(&self, _id: &str) -> bool { true }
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
            valid_from: None,
            valid_to: None,
        }]
    }
    fn add_edge(&self, _edge: memory::GraphEdgeSaveDto) -> String { "mock-edge-id".to_string() }
    fn delete_edge(&self, _id: &str) -> bool { true }
    fn supersede_node(&self, _old_id: &str, _node: memory::GraphNodeSaveDto) -> Result<String, String> {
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
    fn add(&self, _request: memory::OriChatRecordSaveDto) -> String { "mock-ori-id".to_string() }
    fn add_batch(&self, _requests: Vec<memory::OriChatRecordSaveDto>) -> bool { true }
    fn get_by_id(&self, _id: &str) -> Option<memory::OriChatRecordVo> { None }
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
    fn get_by_conversation_id(&self, _agent_type: &str, _conversation_id: &str) -> Vec<memory::OriChatRecordVo> {
        Vec::new()
    }
    fn get_not_summary_records(&self, _agent_type: &str) -> Vec<memory::OriChatRecordVo> {
        Vec::new()
    }
    fn update_summary_status(&self, _ids: &[String]) {}
    fn add_event(&self, _request: memory::EventRecordSaveDto) -> String { "mock-event-id".to_string() }
    fn add_events(&self, _requests: Vec<memory::EventRecordSaveDto>) -> bool { true }
}

// ─── MockSkillHandler ─────────────────────────────────────────

pub struct MockSkillHandler;

impl SkillHandler for MockSkillHandler {
    fn add(&self, _request: skill::SkillSaveDto) -> String { "mock-skill-id".to_string() }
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
    fn search(&self, _query: &str, _embedding: Option<&[f32]>) -> Vec<skill::SkillVo> {
        vec![skill::SkillVo {
            id: "skill-1".to_string(),
            name: "mock skill".to_string(),
            description: "mock description".to_string(),
            score: 0.9,
        }]
    }
    fn count(&self) -> usize { 1 }
    fn update_basic_info(&self, _id: &str, _request: skill::SkillSaveDto) -> bool { true }
    fn update_content(&self, _id: &str, _content: &str) -> bool { true }
    fn update_resource(&self, _id: &str, _resource_id: &str, _content: &str) -> bool { true }
    fn delete_resource(&self, _id: &str, _resource_id: &str) -> bool { true }
    fn delete(&self, _id: &str) -> bool { true }
    fn get_resource(&self, _skill_id: &str, _resource_id: &str) -> Option<String> {
        Some("mock resource content".to_string())
    }
    fn load_skill_to_files(&self, _skill_id: &str, _target_dir: &str) -> bool { true }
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
    fn install_remote_skill(&self, _skill_id: &str) -> String { "installed successfully".to_string() }
}

// ─── MockMultiChannelHandler ──────────────────────────────────

pub struct MockMultiChannelHandler;

impl MultiChannelHandler for MockMultiChannelHandler {
    fn send_message(&self, _channel_name: &str, _message: &str) -> bool { true }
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
    fn list_configured_children(&self, _source_agent_id: &str) -> Vec<String> { Vec::new() }
    fn add_virtual_sub_agent(&self, _info: SubAgentInfo) -> String { "mock-virtual-id".to_string() }
    fn delete_virtual_sub_agent(&self, _id: &str) -> bool { true }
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
    fn get_soul_content(&self) -> String { "mock soul content".to_string() }
    fn update_soul_content(&self, _content: &str) -> bool { true }
    fn get_agent_info(&self) -> AgentInfoVo {
        AgentInfoVo {
            agent_id: "agent-1".to_string(),
            agent_name: "mock agent".to_string(),
            role_name: "assistant".to_string(),
            description: "mock description".to_string(),
            system_prompt: None,
        }
    }
    fn update_agent_info(&self, _name: Option<&str>, _description: Option<&str>) -> bool { true }
}

// ─── MockEmbeddingProvider ────────────────────────────────────

pub struct MockEmbeddingProvider;

#[async_trait::async_trait]
impl EmbeddingProvider for MockEmbeddingProvider {
    async fn embed(&self, _text: &str) -> Result<Vec<f32>, String> {
        Ok(vec![0.1, 0.2, 0.3])
    }
}

// ─── MockComputerUseHandler ───────────────────────────────────

pub struct MockComputerUseHandler;

impl ComputerUseHandler for MockComputerUseHandler {
    fn get_desktop_tree(&self) -> Result<Vec<computer_use::WindowInfo>, String> {
        Ok(vec![computer_use::WindowInfo {
            window_id: "window-1".to_string(),
            title: "Mock Window".to_string(),
            app_name: "mock-app".to_string(),
            bounds: computer_use::Rect { x: 0, y: 0, width: 800, height: 600 },
            focused: true,
        }])
    }

    fn get_accessibility_tree(
        &self,
        _window_id: &str,
        _max_depth: Option<i32>,
    ) -> Result<computer_use::AccessibilityNode, String> {
        Ok(computer_use::AccessibilityNode {
            path: "window[0]".to_string(),
            role: "window".to_string(),
            name: "Mock Window".to_string(),
            value: None,
            description: "mock window".to_string(),
            bounds: Some(computer_use::Rect { x: 0, y: 0, width: 800, height: 600 }),
            children: vec![],
            actions: vec!["focus".to_string()],
            focused: true,
            enabled: true,
        })
    }

    fn find_elements(
        &self,
        _query: &str,
        _role: Option<&str>,
        _window_id: Option<&str>,
    ) -> Result<Vec<computer_use::AccessibilityNode>, String> {
        Ok(vec![computer_use::AccessibilityNode {
            path: "window[0]/button[0]".to_string(),
            role: "button".to_string(),
            name: "Mock Button".to_string(),
            value: None,
            description: "mock button".to_string(),
            bounds: Some(computer_use::Rect { x: 100, y: 100, width: 80, height: 30 }),
            children: vec![],
            actions: vec!["click".to_string()],
            focused: false,
            enabled: true,
        }])
    }

    fn click_element(&self, _element_path: &str, _offset: Option<(i32, i32)>) -> Result<(), String> {
        Ok(())
    }

    fn type_text(&self, _text: &str) -> Result<(), String> {
        Ok(())
    }

    fn keyboard_hotkey(&self, _keys: &[String]) -> Result<(), String> {
        Ok(())
    }

    fn keyboard_key_press(&self, _key: &str) -> Result<(), String> {
        Ok(())
    }

    fn scroll_element(
        &self,
        _element_path: &str,
        _direction: &str,
        _amount: i32,
    ) -> Result<(), String> {
        Ok(())
    }

    fn set_element_value(&self, _element_path: &str, _value: &str) -> Result<(), String> {
        Ok(())
    }

    fn activate_window(&self, _window_id: &str) -> Result<(), String> {
        Ok(())
    }

    fn right_click_element(&self, _element_path: &str) -> Result<(), String> {
        Ok(())
    }

    fn double_click_element(&self, _element_path: &str, _offset: Option<(i32, i32)>) -> Result<(), String> {
        Ok(())
    }

    fn mouse_move(&self, _x: i32, _y: i32) -> Result<(), String> {
        Ok(())
    }

    fn mouse_drag(&self, _from_x: i32, _from_y: i32, _to_x: i32, _to_y: i32) -> Result<(), String> {
        Ok(())
    }

    fn screenshot(&self, _window_id: Option<&str>) -> Result<String, String> {
        Ok("data:image/png;base64,bW9jaw==".to_string())
    }
}

// ─── Mock FileBackupHandler ─────────────────────────────────

pub struct MockFileBackupHandler {
    pub entries: Vec<FileBackupEntry>,
    pub content: Option<String>,
    pub restore_result: Result<(), String>,
}

impl MockFileBackupHandler {
    pub fn new(
        entries: Vec<FileBackupEntry>,
        content: Option<String>,
        restore_result: Result<(), String>,
    ) -> Self {
        Self {
            entries,
            content,
            restore_result,
        }
    }
}

impl FileBackupHandler for MockFileBackupHandler {
    fn list_backups(
        &self,
        conversation_id: Option<&str>,
        file_path: Option<&str>,
    ) -> Vec<FileBackupEntry> {
        self.entries
            .iter()
            .filter(|e| conversation_id.map_or(true, |c| e.conversation_id == c))
            .filter(|e| file_path.map_or(true, |p| e.file_path.contains(p)))
            .cloned()
            .collect()
    }

    fn get_backup_content(
        &self,
        _conversation_id: &str,
        _file_uuid: &str,
        _version: &str,
    ) -> Option<String> {
        self.content.clone()
    }

    fn restore_backup(
        &self,
        _conversation_id: &str,
        _file_uuid: &str,
        _version: &str,
    ) -> Result<(), String> {
        self.restore_result.clone()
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
        computer_use_handler: None,
        skin_manager: None,
        skin_event_handler: None,
        file_backup_handler: None,
        mcp_server_config_handler: None,
        multimedia_handler: None,
        agent_site_handler: None,
        chat_ai_model_config: None,
        ops_server_handler: None,
        ops_monitor_handler: None,
        ops_exec_handler: None,
        ops_file_handler: None,
        ops_backup_handler: None,
        permission_map: HashMap::new(),
        tool_permissions: HashMap::new(),
        cron_inspection: false,
    }
}
