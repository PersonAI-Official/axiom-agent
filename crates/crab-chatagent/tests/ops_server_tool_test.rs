//! `server` 分类工具的入参契约测试（`TestServersConnectionTool`）
//!
//! 覆盖工具层（LLM 入参 → handler 调用）的分支：省略/空数组展开全量资产、
//! 显式列表去重保序、非法元素、单次上限、资产为空，以及返回结果的 camelCase 字段。
//! 连接测试本身（SSH、并发、写回）由 src-tauri 侧 handler 测试覆盖。

use std::sync::{Arc, Mutex};

use crab_chatagent::handler::{
    OpsServerAddDto, OpsServerDetailVo, OpsServerHandler, OpsServerVo, OpsTestConnectionItemVo,
    OpsTestConnectionsVo, MAX_BATCH_TEST_SERVERS,
};
use crab_chatagent::tools::TestServersConnectionTool;
use crab_chatmodel::{FunctionTool, FunctionToolResult};
use serde_json::{json, Value};

/// 记录 `test_connections` 实际收到的 serverId，并返回逐台成功的结果
struct MockOpsServerHandler {
    servers: Vec<OpsServerVo>,
    tested: Mutex<Vec<String>>,
}

impl MockOpsServerHandler {
    /// `ids` 为服务器资产（列表项）ID，顺序即 `list_servers` 返回顺序
    fn new(ids: &[&str]) -> Arc<Self> {
        Arc::new(Self {
            servers: ids
                .iter()
                .map(|id| OpsServerVo {
                    id: (*id).to_string(),
                    host: format!("{id}.example.com"),
                    ..Default::default()
                })
                .collect(),
            tested: Mutex::new(Vec::new()),
        })
    }

    /// 工具实际传给 handler 的 serverId 序列
    fn tested_ids(&self) -> Vec<String> {
        self.tested.lock().unwrap().clone()
    }
}

impl OpsServerHandler for MockOpsServerHandler {
    fn list_servers(
        &self,
        _keyword: Option<&str>,
        _tag: Option<&str>,
    ) -> Result<Vec<OpsServerVo>, String> {
        Ok(self.servers.clone())
    }

    fn get_server(&self, _server_id: &str) -> Result<Option<OpsServerDetailVo>, String> {
        Ok(None)
    }

    fn add_server(&self, _request: OpsServerAddDto) -> Result<String, String> {
        Err("mock: add_server 不应被调用".to_string())
    }

    fn update_server(&self, _server_id: &str, _fields: Value) -> Result<(), String> {
        Err("mock: update_server 不应被调用".to_string())
    }

    fn remove_server(&self, _server_id: &str) -> Result<(), String> {
        Err("mock: remove_server 不应被调用".to_string())
    }

    fn test_connections(&self, server_ids: &[String]) -> Result<OpsTestConnectionsVo, String> {
        self.tested
            .lock()
            .unwrap()
            .extend(server_ids.iter().cloned());
        let results: Vec<OpsTestConnectionItemVo> = server_ids
            .iter()
            .map(|server_id| OpsTestConnectionItemVo {
                server_id: server_id.clone(),
                name: String::new(),
                host: String::new(),
                success: true,
                latency_ms: Some(7),
                os_release: Some("Ubuntu 22.04".to_string()),
                error: None,
            })
            .collect();
        let total = results.len();
        Ok(OpsTestConnectionsVo {
            total,
            success_count: total,
            failed_count: 0,
            summary: format!("mock: 共 {total} 台"),
            results,
        })
    }
}

fn build_tool(ids: &[&str]) -> (Arc<MockOpsServerHandler>, TestServersConnectionTool) {
    let handler = MockOpsServerHandler::new(ids);
    let tool = TestServersConnectionTool::new(handler.clone());
    (handler, tool)
}

#[test]
fn tool_exposes_batch_name_and_optional_server_ids() {
    let (_handler, tool) = build_tool(&["srv-1"]);
    assert_eq!(tool.name(), "testServersConnection");
    let params = tool.parameters();
    assert_eq!(params.len(), 1, "仅一个 serverIds 入参");
    assert_eq!(params[0].name, "serverIds");
    assert_eq!(params[0].r#type, "array");
    assert_eq!(params[0].required, Some(false), "serverIds 可省略");
    assert!(tool.description().contains("单次最多 50 台"));
}

#[tokio::test]
async fn omitted_or_empty_server_ids_expand_to_all_assets() {
    // 省略入参
    let (handler, tool) = build_tool(&["srv-1", "srv-2"]);
    let result: FunctionToolResult = tool.execute(json!({})).await;
    assert!(result.success, "{}", result.result);
    assert_eq!(handler.tested_ids(), vec!["srv-1", "srv-2"]);
    assert!(result.result.contains("\"total\": 2"), "{}", result.result);
    assert!(
        result.result.contains("\"successCount\": 2"),
        "返回 VO 为 camelCase：{}",
        result.result
    );

    // 空数组等价于省略
    let (handler, tool) = build_tool(&["srv-1"]);
    let result = tool.execute(json!({ "serverIds": [] })).await;
    assert!(result.success, "{}", result.result);
    assert_eq!(handler.tested_ids(), vec!["srv-1"]);
}

#[tokio::test]
async fn explicit_ids_are_deduped_and_keep_input_order() {
    let (handler, tool) = build_tool(&["srv-1"]);
    let result = tool
        .execute(json!({ "serverIds": ["srv-2", "srv-1", "srv-2", " srv-3 "] }))
        .await;
    assert!(result.success, "{}", result.result);
    assert_eq!(
        handler.tested_ids(),
        vec!["srv-2", "srv-1", "srv-3"],
        "重复 ID 去重且保留首次出现顺序、两端空白被裁剪"
    );
}

#[tokio::test]
async fn invalid_server_ids_are_rejected_without_touching_handler() {
    let (handler, tool) = build_tool(&["srv-1"]);
    let cases = [
        json!({ "serverIds": "srv-1" }),   // 非数组
        json!({ "serverIds": [1, 2] }),    // 非字符串元素
        json!({ "serverIds": ["  "] }),    // 空白串
    ];
    for case in cases {
        let result = tool.execute(case.clone()).await;
        assert!(!result.success, "应拒绝：{case}");
        assert!(!result.result.is_empty());
    }
    assert!(handler.tested_ids().is_empty(), "非法入参不得触达 handler");
}

#[tokio::test]
async fn over_limit_batch_is_rejected_before_testing() {
    // 显式传入 51 台
    let (handler, tool) = build_tool(&["srv-1"]);
    let too_many: Vec<String> = (0..=MAX_BATCH_TEST_SERVERS)
        .map(|index| format!("srv-{index}"))
        .collect();
    let result = tool.execute(json!({ "serverIds": too_many })).await;
    assert!(!result.success);
    assert!(result.result.contains("超过单次上限"), "{}", result.result);
    assert!(handler.tested_ids().is_empty(), "超限时不得发起任何连接测试");

    // 省略入参但资产本身超过上限：同样拒绝并提示分批
    let all: Vec<String> = (0..=MAX_BATCH_TEST_SERVERS)
        .map(|index| format!("asset-{index}"))
        .collect();
    let refs: Vec<&str> = all.iter().map(String::as_str).collect();
    let (handler, tool) = build_tool(&refs);
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
    assert!(result.result.contains("超过单次上限"), "{}", result.result);
    assert!(handler.tested_ids().is_empty());
}

#[tokio::test]
async fn empty_asset_list_reports_no_testable_server() {
    let (handler, tool) = build_tool(&[]);
    let result = tool.execute(json!({})).await;
    assert!(!result.success);
    assert!(result.result.contains("服务器资产为空"), "{}", result.result);
    assert!(handler.tested_ids().is_empty());
}