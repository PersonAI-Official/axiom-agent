//! 共享 Mock handler 实现
//!
//! 为工具测试提供所有 handler trait 的 Mock 实现。
// 各测试二进制只用到部分 Mock，统一允许 dead_code
#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::Arc;

use chrono::Utc;
use crab_chatagent::handler::*;
use crab_chatagent::tools::ToolBuildContext;

// ─── MockToolLocalExecHandler ─────────────────────────────────

pub struct MockToolLocalExecHandler;

impl ToolLocalExecHandler for MockToolLocalExecHandler {
    fn search_code(&self, _query: &str, _path: &str) -> Vec<CodeSearchResult> {
        vec![CodeSearchResult {
            file_path: "mock_file.rs".to_string(),
            line_start: 1,
            line_end: 5,
            score: 0.9,
            snippet: "mock snippet".to_string(),
        }]
    }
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
        Some(memory::GraphNodeVo {
            id: id.to_string(),
            name: "mock node".to_string(),
            content: "mock content".to_string(),
            parent_id: None,
            r#type: "concept".to_string(),
            source_ref: None,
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
        }]
    }
    fn add_edge(&self, _edge: memory::GraphEdgeSaveDto) -> String { "mock-edge-id".to_string() }
    fn delete_edge(&self, _id: &str) -> bool { true }
    fn supersede_node(&self, _old_id: &str, _node: memory::GraphNodeSaveDto) -> Result<String, String> {
        Ok("mock-supersede-id".to_string())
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
    fn add_virtual_sub_agent(&self, _info: SubAgentInfo) -> String { "mock-virtual-id".to_string() }
    fn delete_virtual_sub_agent(&self, _id: &str) -> bool { true }
    fn list_configured_children(&self, _source_agent_id: &str) -> Vec<String> { Vec::new() }
    fn get_sub_agent_skill(&self, _id: &str) -> Option<String> { None }
    fn get_sub_agent_impression(&self, _id: &str) -> Option<String> { None }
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

// ─── Mock ToolBuildContext ────────────────────────────────────

pub fn build_mock_context() -> ToolBuildContext {
    ToolBuildContext {
        workspace: "/mock/workspace".to_string(),
        workspace_id: "mock-workspace-id".to_string(),
        schedule_handler: Arc::new(MockScheduleHandler),
        sub_agent_handler: Arc::new(MockSubAgentHandler),
        memory_graph_handler: Arc::new(MockMemoryGraphHandler),
        memory_ori_handler: None,
        sub_agent_chat_handler: Some(Arc::new(MockSubAgentChatHandler)),
        embedding_provider: Some(Arc::new(MockEmbeddingProvider)),
        ops_server_handler: None,
        ops_monitor_handler: None,
        ops_exec_handler: None,
        ops_file_handler: None,
        ops_backup_handler: None,
        ops_service_cmd_handler: None,
        permission_map: HashMap::new(),
    }
}
