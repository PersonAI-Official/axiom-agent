mod common;

use std::sync::{Arc, Mutex};

use common::*;
use crab_chatagent::handler::{
    OpsAlertVo, OpsBackupHandler, OpsClusterOverviewVo, OpsExecAcceptedVo, OpsExecHandler,
    OpsExecOutputVo, OpsExecRequestDto, OpsFileHandler, OpsMetricSampleVo, OpsMonitorHandler,
    OpsRemoteBackupEntryVo, OpsRemoteDirEntryVo, OpsServerAddDto, OpsServerDetailVo,
    OpsServerHandler, OpsServerVo, OpsServiceCmdHandler, OpsTestConnectionVo,
};
use crab_chatagent::tools::*;
use crab_chatmodel::FunctionTool;
use serde_json::{json, Value};

// ─── Mock handlers ───────────────────────────────────────────

#[derive(Default)]
struct MockOpsServerHandler {
    add_calls: Mutex<Vec<OpsServerAddDto>>,
    update_calls: Mutex<Vec<(String, Value)>>,
    remove_calls: Mutex<Vec<String>>,
    test_calls: Mutex<Vec<String>>,
}

impl OpsServerHandler for MockOpsServerHandler {
    fn list_servers(
        &self,
        keyword: Option<&str>,
        tag: Option<&str>,
    ) -> Result<Vec<OpsServerVo>, String> {
        let mut servers = vec![OpsServerVo {
            id: "srv-01".to_string(),
            name: "web-01".to_string(),
            host: "10.0.0.1".to_string(),
            port: 22,
            username: "root".to_string(),
            os: Some("Ubuntu 22.04".to_string()),
            tags: vec!["web".to_string(), "prod".to_string()],
            location: None,
            status: "online".to_string(),
            cpu_percent: Some(35.5),
            memory_percent: None,
            disk_percent: None,
        }];
        if let Some(t) = tag {
            servers.retain(|s| s.tags.iter().any(|x| x == t));
        }
        if let Some(k) = keyword {
            servers.retain(|s| s.name.contains(k) || s.host.contains(k));
        }
        Ok(servers)
    }

    fn get_server(&self, server_id: &str) -> Result<Option<OpsServerDetailVo>, String> {
        if server_id == "not-exist" {
            return Ok(None);
        }
        Ok(Some(OpsServerDetailVo {
            server: OpsServerVo {
                id: server_id.to_string(),
                name: "web-01".to_string(),
                ..Default::default()
            },
            latest_metric: Some(OpsMetricSampleVo {
                server_id: server_id.to_string(),
                timestamp: "2026-07-29T10:00:00+08:00".to_string(),
                cpu_percent: Some(42.0),
                ..Default::default()
            }),
            recent_operations: vec![],
        }))
    }

    fn add_server(&self, request: OpsServerAddDto) -> Result<String, String> {
        self.add_calls.lock().unwrap().push(request);
        Ok("srv-new".to_string())
    }

    fn update_server(&self, server_id: &str, fields: Value) -> Result<(), String> {
        self.update_calls
            .lock()
            .unwrap()
            .push((server_id.to_string(), fields));
        Ok(())
    }

    fn remove_server(&self, server_id: &str) -> Result<(), String> {
        self.remove_calls.lock().unwrap().push(server_id.to_string());
        Ok(())
    }

    fn test_connection(&self, server_id: &str) -> Result<OpsTestConnectionVo, String> {
        self.test_calls.lock().unwrap().push(server_id.to_string());
        Ok(OpsTestConnectionVo {
            success: true,
            latency_ms: Some(35),
            os_release: Some("Ubuntu 22.04 LTS".to_string()),
            error: None,
        })
    }
}

struct MockOpsMonitorHandler {
    metric_calls: Mutex<Vec<(String, u32)>>,
    alert_calls: Mutex<Vec<(Option<String>, Option<String>, bool)>>,
    report_calls: Mutex<Vec<(String, String, String)>>,
}

impl MockOpsMonitorHandler {
    fn new() -> Self {
        Self {
            metric_calls: Mutex::new(vec![]),
            alert_calls: Mutex::new(vec![]),
            report_calls: Mutex::new(vec![]),
        }
    }
}

impl OpsMonitorHandler for MockOpsMonitorHandler {
    fn query_metrics(
        &self,
        server_id: &str,
        minutes: u32,
    ) -> Result<Vec<OpsMetricSampleVo>, String> {
        self.metric_calls
            .lock()
            .unwrap()
            .push((server_id.to_string(), minutes));
        Ok(vec![OpsMetricSampleVo {
            server_id: server_id.to_string(),
            timestamp: "2026-07-29T10:00:00+08:00".to_string(),
            cpu_percent: Some(55.0),
            memory_percent: Some(70.0),
            ..Default::default()
        }])
    }

    fn cluster_overview(&self) -> Result<OpsClusterOverviewVo, String> {
        Ok(OpsClusterOverviewVo {
            total: 3,
            online: 2,
            alerting: 1,
            offline: 0,
            avg_cpu_percent: Some(45.0),
            ..Default::default()
        })
    }

    fn list_alerts(
        &self,
        server_id: Option<&str>,
        level: Option<&str>,
        include_resolved: bool,
    ) -> Result<Vec<OpsAlertVo>, String> {
        self.alert_calls.lock().unwrap().push((
            server_id.map(|s| s.to_string()),
            level.map(|s| s.to_string()),
            include_resolved,
        ));
        Ok(vec![OpsAlertVo {
            id: "alert-1".to_string(),
            server_id: "srv-01".to_string(),
            level: "warning".to_string(),
            message: "CPU 使用率超阈值".to_string(),
            resolved: false,
            create_time: "2026-07-29T09:00:00+08:00".to_string(),
            ..Default::default()
        }])
    }

    fn report_alert(&self, server_id: &str, level: &str, message: &str) -> Result<String, String> {
        if server_id == "not-exist" {
            return Err(format!("服务器不存在: {}", server_id));
        }
        self.report_calls.lock().unwrap().push((
            server_id.to_string(),
            level.to_string(),
            message.to_string(),
        ));
        Ok("alert-new".to_string())
    }
}

#[derive(Default)]
struct MockOpsExecHandler {
    exec_calls: Mutex<Vec<OpsExecRequestDto>>,
    output_calls: Mutex<Vec<String>>,
    stop_calls: Mutex<Vec<String>>,
}

impl OpsExecHandler for MockOpsExecHandler {
    fn exec_command(&self, request: OpsExecRequestDto) -> Result<OpsExecAcceptedVo, String> {
        self.exec_calls.lock().unwrap().push(request);
        Ok(OpsExecAcceptedVo {
            executor_id: "exec-123".to_string(),
            status: "running".to_string(),
            message: Some("已转入后台执行".to_string()),
            output: None,
        })
    }

    fn get_exec_output(&self, executor_id: &str) -> Result<OpsExecOutputVo, String> {
        self.output_calls
            .lock()
            .unwrap()
            .push(executor_id.to_string());
        Ok(OpsExecOutputVo {
            executor_id: executor_id.to_string(),
            status: "completed".to_string(),
            output: "total 16\n...".to_string(),
            exit_code: Some(0),
        })
    }

    fn stop_exec(&self, executor_id: &str) -> Result<(), String> {
        self.stop_calls
            .lock()
            .unwrap()
            .push(executor_id.to_string());
        Ok(())
    }
}

#[derive(Default)]
struct MockOpsFileHandler {
    write_calls: Mutex<Vec<(String, String, String, String)>>,
    delete_calls: Mutex<Vec<(String, String, String)>>,
    log_calls: Mutex<Vec<(String, String, Option<u32>, Option<String>)>>,
}

impl OpsFileHandler for MockOpsFileHandler {
    fn read_remote_file(&self, server_id: &str, path: &str) -> Result<String, String> {
        Ok(format!("content of {}:{}", server_id, path))
    }

    fn query_logs(
        &self,
        server_id: &str,
        path: &str,
        lines: Option<u32>,
        grep: Option<&str>,
    ) -> Result<String, String> {
        self.log_calls.lock().unwrap().push((
            server_id.to_string(),
            path.to_string(),
            lines,
            grep.map(|s| s.to_string()),
        ));
        Ok("log line 1\nlog line 2".to_string())
    }

    fn list_remote_dir(
        &self,
        _server_id: &str,
        _path: &str,
    ) -> Result<Vec<OpsRemoteDirEntryVo>, String> {
        Ok(vec![OpsRemoteDirEntryVo {
            name: "nginx.conf".to_string(),
            entry_type: "file".to_string(),
            size: Some(2048),
            modify_time: Some("2026-07-28 12:00".to_string()),
        }])
    }

    fn write_remote_file(
        &self,
        server_id: &str,
        path: &str,
        content: &str,
        intent: &str,
    ) -> Result<(), String> {
        self.write_calls.lock().unwrap().push((
            server_id.to_string(),
            path.to_string(),
            content.to_string(),
            intent.to_string(),
        ));
        Ok(())
    }

    fn delete_remote_file(&self, server_id: &str, path: &str, intent: &str) -> Result<(), String> {
        self.delete_calls.lock().unwrap().push((
            server_id.to_string(),
            path.to_string(),
            intent.to_string(),
        ));
        Ok(())
    }
}

struct MockOpsBackupHandler {
    content: Option<String>,
    restore_calls: Mutex<Vec<(String, String, String)>>,
}

impl MockOpsBackupHandler {
    fn new(content: Option<String>) -> Self {
        Self {
            content,
            restore_calls: Mutex::new(vec![]),
        }
    }
}

impl OpsBackupHandler for MockOpsBackupHandler {
    fn list_remote_backups(
        &self,
        _server_id: Option<&str>,
        _file_path: Option<&str>,
    ) -> Result<Vec<OpsRemoteBackupEntryVo>, String> {
        Ok(vec![OpsRemoteBackupEntryVo {
            file_uuid: "uuid-1".to_string(),
            server_id: "srv-01".to_string(),
            file_path: "/etc/nginx/nginx.conf".to_string(),
            change_type: "modified".to_string(),
            modify_count: 3,
            first_backup_time: "2026-07-01T10:00:00+08:00".to_string(),
            last_backup_time: "2026-07-20T11:00:00+08:00".to_string(),
            ..Default::default()
        }])
    }

    fn get_remote_backup_content(&self, file_uuid: &str, version: &str) -> Result<String, String> {
        match &self.content {
            Some(c) => Ok(c.clone()),
            None => Err(format!(
                "备份版本不存在（fileUuid={}, version={}）",
                file_uuid, version
            )),
        }
    }

    fn restore_remote_backup(
        &self,
        file_uuid: &str,
        version: &str,
        intent: &str,
    ) -> Result<(), String> {
        self.restore_calls.lock().unwrap().push((
            file_uuid.to_string(),
            version.to_string(),
            intent.to_string(),
        ));
        Ok(())
    }
}

struct MockOpsServiceCmdHandler {
    calls: Mutex<Vec<(String, String)>>,
}

impl MockOpsServiceCmdHandler {
    fn new() -> Self {
        Self {
            calls: Mutex::new(vec![]),
        }
    }
}

impl OpsServiceCmdHandler for MockOpsServiceCmdHandler {
    fn exec_readonly_command(
        &self,
        server_id: &str,
        command: &str,
    ) -> Result<String, String> {
        self.calls
            .lock()
            .unwrap()
            .push((server_id.to_string(), command.to_string()));
        if server_id == "not-exist" {
            return Err(format!("服务器不存在: {}", server_id));
        }
        Ok(format!("output of: {}", command))
    }
}

// ─── server 分类 ─────────────────────────────────────────────

#[tokio::test]
async fn test_list_servers_passthrough_and_filter() {
    let tool = ListServersTool::new(Arc::new(MockOpsServerHandler::default()));
    let result = tool.execute(json!({})).await;
    assert!(result.success);
    let entries: Vec<Value> = serde_json::from_str(&result.result).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["id"], "srv-01");
    assert_eq!(entries[0]["cpuPercent"], 35.5);

    let result = tool.execute(json!({"tag": "db"})).await;
    assert!(result.success);
    assert_eq!(result.result, "无服务器资产记录");
}

#[tokio::test]
async fn test_get_server_missing_and_not_found() {
    let tool = GetServerTool::new(Arc::new(MockOpsServerHandler::default()));
    assert!(!tool.execute(json!({})).await.success);

    let result = tool.execute(json!({"serverId": "not-exist"})).await;
    assert!(!result.success);
    assert!(result.result.contains("不存在"));

    let result = tool.execute(json!({"serverId": "srv-01"})).await;
    assert!(result.success);
    let detail: Value = serde_json::from_str(&result.result).unwrap();
    assert_eq!(detail["id"], "srv-01");
    assert_eq!(detail["latestMetric"]["cpuPercent"], 42.0);
}

#[tokio::test]
async fn test_add_server_validation_and_dto() {
    let handler = Arc::new(MockOpsServerHandler::default());
    let tool = AddServerTool::new(handler.clone());

    // 缺必填
    assert!(!tool.execute(json!({})).await.success);
    assert!(!tool
        .execute(json!({"name": "n", "host": "h"}))
        .await
        .success);
    // authType 非法
    let result = tool
        .execute(json!({
            "name": "n", "host": "10.0.0.2", "username": "root",
            "authType": "token", "credential": "x"
        }))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("authType"));

    // 正常透传
    let result = tool
        .execute(json!({
            "name": "db-01", "host": "10.0.0.3", "port": 2222, "username": "ops",
            "authType": "private_key", "credential": "-----BEGIN KEY-----",
            "tags": "db,prod", "location": "上海机房"
        }))
        .await;
    assert!(result.success);
    assert!(result.result.contains("srv-new"));
    let calls = handler.add_calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    let dto = &calls[0];
    assert_eq!(dto.name, "db-01");
    assert_eq!(dto.port, Some(2222));
    assert_eq!(dto.auth_type, "private_key");
    assert_eq!(dto.tags.as_deref(), Some("db,prod"));
}

#[tokio::test]
async fn test_update_remove_test_connection() {
    let handler = Arc::new(MockOpsServerHandler::default());

    let update = UpdateServerTool::new(handler.clone());
    assert!(!update.execute(json!({})).await.success);
    assert!(!update
        .execute(json!({"serverId": "srv-01"}))
        .await
        .success);
    let result = update
        .execute(json!({"serverId": "srv-01", "fields": {"tags": "web"}}))
        .await;
    assert!(result.success);
    let calls = handler.update_calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "srv-01");
    assert_eq!(calls[0].1["tags"], "web");
    drop(calls);

    let remove = RemoveServerTool::new(handler.clone());
    assert!(!remove.execute(json!({})).await.success);
    assert!(remove.execute(json!({"serverId": "srv-01"})).await.success);
    assert_eq!(handler.remove_calls.lock().unwrap()[0], "srv-01");

    let test = TestConnectionTool::new(handler.clone());
    assert!(!test.execute(json!({})).await.success);
    let result = test.execute(json!({"serverId": "srv-01"})).await;
    assert!(result.success);
    let vo: Value = serde_json::from_str(&result.result).unwrap();
    assert_eq!(vo["success"], true);
    assert_eq!(vo["latencyMs"], 35);
}

// ─── monitor 分类 ────────────────────────────────────────────

#[tokio::test]
async fn test_query_metrics_default_and_clamp() {
    let handler = Arc::new(MockOpsMonitorHandler::new());
    let tool = QueryMetricsTool::new(handler.clone());

    assert!(!tool.execute(json!({})).await.success);

    let result = tool.execute(json!({"serverId": "srv-01"})).await;
    assert!(result.success);
    assert_eq!(handler.metric_calls.lock().unwrap()[0].1, 60);

    tool.execute(json!({"serverId": "srv-01", "minutes": 99999}))
        .await;
    assert_eq!(handler.metric_calls.lock().unwrap()[1].1, 1440);
}

#[tokio::test]
async fn test_cluster_overview() {
    let tool = GetClusterOverviewTool::new(Arc::new(MockOpsMonitorHandler::new()));
    let result = tool.execute(json!({})).await;
    assert!(result.success);
    let vo: Value = serde_json::from_str(&result.result).unwrap();
    assert_eq!(vo["total"], 3);
    assert_eq!(vo["alerting"], 1);
}

#[tokio::test]
async fn test_list_alerts_level_validation_and_passthrough() {
    let handler = Arc::new(MockOpsMonitorHandler::new());
    let tool = ListAlertsTool::new(handler.clone());

    let result = tool.execute(json!({"level": "fatal"})).await;
    assert!(!result.success);
    assert!(result.result.contains("level"));

    let result = tool
        .execute(json!({"serverId": "srv-01", "level": "warning", "includeResolved": true}))
        .await;
    assert!(result.success);
    let calls = handler.alert_calls.lock().unwrap();
    assert_eq!(
        calls[0],
        (
            Some("srv-01".to_string()),
            Some("warning".to_string()),
            true
        )
    );
}

#[tokio::test]
async fn test_report_alert_validation_and_passthrough() {
    let handler = Arc::new(MockOpsMonitorHandler::new());
    let tool = ReportAlertTool::new(handler.clone());

    // 缺必填
    assert!(!tool.execute(json!({})).await.success);
    assert!(!tool.execute(json!({"serverId": "srv-01"})).await.success);
    assert!(!tool
        .execute(json!({"serverId": "srv-01", "level": "warning"}))
        .await
        .success);

    // level 非法
    let result = tool
        .execute(json!({"serverId": "srv-01", "level": "fatal", "message": "m"}))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("level"));

    // 服务器不存在（handler 侧校验）
    let result = tool
        .execute(json!({"serverId": "not-exist", "level": "warning", "message": "m"}))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("不存在"));

    // 正常透传
    let result = tool
        .execute(json!({
            "serverId": "srv-01",
            "level": "warning",
            "message": "定时巡检发现服务 nginx 状态异常：inactive (dead)"
        }))
        .await;
    assert!(result.success);
    assert!(result.result.contains("alert-new"));
    let calls = handler.report_calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0],
        (
            "srv-01".to_string(),
            "warning".to_string(),
            "定时巡检发现服务 nginx 状态异常：inactive (dead)".to_string()
        )
    );
}

// ─── exec 分类 ───────────────────────────────────────────────

#[tokio::test]
async fn test_exec_command_server_ids_parsing() {
    let handler = Arc::new(MockOpsExecHandler::default());
    let tool = ExecCommandTool::new(handler.clone());

    // 缺必填
    assert!(!tool.execute(json!({})).await.success);
    assert!(!tool
        .execute(json!({"serverIds": "[\"srv-01\"]"}))
        .await
        .success);
    assert!(!tool
        .execute(json!({"serverIds": "[\"srv-01\"]", "command": "ls"}))
        .await
        .success);

    // serverIds 非法
    for bad in [
        json!({"serverIds": "not-json", "command": "ls", "intent": "i"}),
        json!({"serverIds": "[]", "command": "ls", "intent": "i"}),
        json!({"serverIds": "[1,2]", "command": "ls", "intent": "i"}),
    ] {
        assert!(
            !tool.execute(bad).await.success,
            "非法 serverIds 应失败"
        );
    }

    // JSON 字符串数组
    let result = tool
        .execute(json!({
            "serverIds": "[\"srv-01\",\"srv-02\"]",
            "command": "df -h",
            "intent": "查看磁盘水位",
            "timeoutSec": 60
        }))
        .await;
    assert!(result.success);
    let accepted: Value = serde_json::from_str(&result.result).unwrap();
    assert_eq!(accepted["executorId"], "exec-123");
    assert_eq!(accepted["status"], "running");
    let calls = handler.exec_calls.lock().unwrap();
    assert_eq!(calls[0].server_ids, vec!["srv-01", "srv-02"]);
    assert_eq!(calls[0].command, "df -h");
    assert_eq!(calls[0].intent, "查看磁盘水位");
    assert_eq!(calls[0].timeout_sec, Some(60));
    drop(calls);

    // 直接传数组兼容
    let result = tool
        .execute(json!({"serverIds": ["srv-03"], "command": "ls", "intent": "i"}))
        .await;
    assert!(result.success);
    assert_eq!(
        handler.exec_calls.lock().unwrap()[1].server_ids,
        vec!["srv-03"]
    );
}

#[tokio::test]
async fn test_get_exec_output_and_stop() {
    let handler = Arc::new(MockOpsExecHandler::default());

    let output = GetExecOutputTool::new(handler.clone());
    assert!(!output.execute(json!({})).await.success);
    let result = output.execute(json!({"executorId": "exec-9"})).await;
    assert!(result.success);
    let vo: Value = serde_json::from_str(&result.result).unwrap();
    assert_eq!(vo["status"], "completed");
    assert_eq!(vo["exitCode"], 0);

    let stop = StopExecTool::new(handler.clone());
    assert!(!stop.execute(json!({})).await.success);
    assert!(stop.execute(json!({"executorId": "exec-9"})).await.success);
    assert_eq!(handler.stop_calls.lock().unwrap()[0], "exec-9");
}

// ─── file 分类 ───────────────────────────────────────────────

#[tokio::test]
async fn test_read_remote_file_and_query_logs() {
    let handler = Arc::new(MockOpsFileHandler::default());

    let read = ReadRemoteFileTool::new(handler.clone());
    assert!(!read.execute(json!({})).await.success);
    assert!(!read.execute(json!({"serverId": "srv-01"})).await.success);
    let result = read
        .execute(json!({"serverId": "srv-01", "path": "/etc/hosts"}))
        .await;
    assert!(result.success);
    assert_eq!(result.result, "content of srv-01:/etc/hosts");

    let logs = QueryLogsTool::new(handler.clone());
    assert!(!logs.execute(json!({})).await.success);
    let result = logs
        .execute(json!({
            "serverId": "srv-01", "path": "/var/log/app.log",
            "lines": 200, "grep": "ERROR"
        }))
        .await;
    assert!(result.success);
    let calls = handler.log_calls.lock().unwrap();
    assert_eq!(calls[0].2, Some(200));
    assert_eq!(calls[0].3.as_deref(), Some("ERROR"));
}

#[tokio::test]
async fn test_list_remote_dir() {
    let tool = ListRemoteDirTool::new(Arc::new(MockOpsFileHandler::default()));
    assert!(!tool.execute(json!({})).await.success);
    let result = tool
        .execute(json!({"serverId": "srv-01", "path": "/etc/nginx"}))
        .await;
    assert!(result.success);
    let entries: Vec<Value> = serde_json::from_str(&result.result).unwrap();
    assert_eq!(entries[0]["name"], "nginx.conf");
    assert_eq!(entries[0]["entryType"], "file");
}

#[tokio::test]
async fn test_write_and_delete_remote_file_validation_and_passthrough() {
    let handler = Arc::new(MockOpsFileHandler::default());

    let write = WriteRemoteFileTool::new(handler.clone());
    assert!(!write.execute(json!({})).await.success);
    // content 缺失（空串 content 允许，键缺失不允许）
    assert!(!write
        .execute(json!({"serverId": "s", "path": "/a", "intent": "i"}))
        .await
        .success);
    let result = write
        .execute(json!({
            "serverId": "srv-01", "path": "/etc/app.conf",
            "content": "key=value", "intent": "更新应用配置"
        }))
        .await;
    assert!(result.success);
    let calls = handler.write_calls.lock().unwrap();
    assert_eq!(calls[0].1, "/etc/app.conf");
    assert_eq!(calls[0].2, "key=value");
    assert_eq!(calls[0].3, "更新应用配置");
    drop(calls);

    let delete = DeleteRemoteFileTool::new(handler.clone());
    assert!(!delete.execute(json!({})).await.success);
    assert!(!delete
        .execute(json!({"serverId": "s", "path": "/a"}))
        .await
        .success);
    let result = delete
        .execute(json!({"serverId": "srv-01", "path": "/tmp/old.log", "intent": "清理过期日志"}))
        .await;
    assert!(result.success);
    assert_eq!(handler.delete_calls.lock().unwrap()[0].2, "清理过期日志");
}

// ─── backup 分类 ─────────────────────────────────────────────

#[tokio::test]
async fn test_list_remote_backups() {
    let tool = ListRemoteBackupsTool::new(Arc::new(MockOpsBackupHandler::new(None)));
    let result = tool.execute(json!({})).await;
    assert!(result.success);
    let entries: Vec<Value> = serde_json::from_str(&result.result).unwrap();
    assert_eq!(entries[0]["fileUuid"], "uuid-1");
    assert_eq!(entries[0]["changeType"], "modified");
    assert_eq!(entries[0]["modifyCount"], 3);
}

#[tokio::test]
async fn test_get_remote_backup_content_version_check_and_truncate() {
    let tool = GetRemoteBackupContentTool::new(Arc::new(MockOpsBackupHandler::new(None)));
    assert!(!tool.execute(json!({})).await.success);
    assert!(!tool
        .execute(json!({"fileUuid": "u1", "version": "latest"}))
        .await
        .success);
    let result = tool
        .execute(json!({"fileUuid": "u1", "version": "old"}))
        .await;
    assert!(!result.success);
    assert!(result.result.contains("不存在"));

    let content: String = (1..=250).map(|i| format!("line{}\n", i)).collect();
    let tool = GetRemoteBackupContentTool::new(Arc::new(MockOpsBackupHandler::new(Some(content))));
    let result = tool
        .execute(json!({"fileUuid": "u1", "version": "new"}))
        .await;
    assert!(result.success);
    assert!(result.result.contains("line200"));
    assert!(!result.result.contains("line201\n"), "超过 200 行应截断");
    assert!(result.result.contains("250 行"));
}

#[tokio::test]
async fn test_restore_remote_backup_passthrough() {
    let handler = Arc::new(MockOpsBackupHandler::new(None));
    let tool = RestoreRemoteBackupTool::new(handler.clone());
    assert!(!tool.execute(json!({})).await.success);
    assert!(!tool
        .execute(json!({"fileUuid": "u1", "version": "old"}))
        .await
        .success);
    let result = tool
        .execute(json!({"fileUuid": "u1", "version": "old", "intent": "回滚误改配置"}))
        .await;
    assert!(result.success);
    let calls = handler.restore_calls.lock().unwrap();
    assert_eq!(calls[0].1, "old");
    assert_eq!(calls[0].2, "回滚误改配置");
}

// ─── serviceCmd 分类 ─────────────────────────────────────────

#[tokio::test]
async fn test_ls_tool_validates_and_passes_path() {
    let handler = Arc::new(MockOpsServiceCmdHandler::new());
    let tool = LsTool::new(handler.clone());

    // 缺必填
    assert!(!tool.execute(json!({})).await.success);

    // 正常调用，默认 path=/
    let result = tool.execute(json!({"serverId": "srv-01"})).await;
    assert!(result.success);
    assert!(result.result.contains("ls -la"));
    let calls = handler.calls.lock().unwrap();
    assert_eq!(calls[0].0, "srv-01");
    assert!(calls[0].1.contains("/"));
    drop(calls);

    // 指定 path
    let result = tool.execute(json!({"serverId": "srv-01", "path": "/var/log"})).await;
    assert!(result.success);
    assert!(handler.calls.lock().unwrap()[1].1.contains("/var/log"));

    // 路径注入校验
    let result = tool.execute(json!({"serverId": "srv-01", "path": "/etc;a"})).await;
    assert!(!result.success);
    assert!(result.result.contains("非法字符"));
}

#[tokio::test]
async fn test_fixed_command_tools_pass_server_id() {
    let handler = Arc::new(MockOpsServiceCmdHandler::new());

    // ps
    let tool = PsTool::new(handler.clone());
    assert!(!tool.execute(json!({})).await.success);
    let result = tool.execute(json!({"serverId": "srv-01"})).await;
    assert!(result.success);
    assert!(handler.calls.lock().unwrap()[0].1.contains("ps aux"));

    // top
    let tool = TopTool::new(handler.clone());
    let result = tool.execute(json!({"serverId": "srv-01"})).await;
    assert!(result.success);
    assert!(handler.calls.lock().unwrap()[1].1.contains("top"));

    // df
    let tool = DfTool::new(handler.clone());
    let result = tool.execute(json!({"serverId": "srv-01"})).await;
    assert!(result.success);
    assert!(handler.calls.lock().unwrap()[2].1.contains("df -h"));

    // free
    let tool = FreeTool::new(handler.clone());
    let result = tool.execute(json!({"serverId": "srv-01"})).await;
    assert!(result.success);
    assert!(handler.calls.lock().unwrap()[3].1.contains("free -h"));

    // uptime
    let tool = UptimeTool::new(handler.clone());
    let result = tool.execute(json!({"serverId": "srv-01"})).await;
    assert!(result.success);
    assert!(handler.calls.lock().unwrap()[4].1.contains("uptime"));

    // ss
    let tool = SsTool::new(handler.clone());
    let result = tool.execute(json!({"serverId": "srv-01"})).await;
    assert!(result.success);
    assert!(handler.calls.lock().unwrap()[5].1.contains("ss -tlnp"));
}

#[tokio::test]
async fn test_service_cmd_handler_error_passthrough() {
    let handler = Arc::new(MockOpsServiceCmdHandler::new());
    let tool = DfTool::new(handler.clone());
    let result = tool.execute(json!({"serverId": "not-exist"})).await;
    assert!(!result.success);
    assert!(result.result.contains("服务器不存在"));
}

// ─── 分类装配 ────────────────────────────────────────────────

const OPS_CATEGORY_IDS: [&str; 6] = ["server", "monitor", "exec", "file", "backup", "serviceCmd"];

fn fill_ops_handlers(ctx: &mut crab_chatagent::tools::ToolBuildContext) {
    ctx.ops_server_handler = Some(Arc::new(MockOpsServerHandler::default()));
    ctx.ops_monitor_handler = Some(Arc::new(MockOpsMonitorHandler::new()));
    ctx.ops_exec_handler = Some(Arc::new(MockOpsExecHandler::default()));
    ctx.ops_file_handler = Some(Arc::new(MockOpsFileHandler::default()));
    ctx.ops_backup_handler = Some(Arc::new(MockOpsBackupHandler::new(None)));
    ctx.ops_service_cmd_handler = Some(Arc::new(MockOpsServiceCmdHandler::new()));
}

#[tokio::test]
async fn test_metadata_contains_six_ops_categories() {
    let metadata = get_tool_categories_metadata();
    let expected_tools: [(&str, &str, Vec<&str>); 6] = [
        ("server", "服务器资产", vec!["listServers", "getServer", "addServer", "updateServer", "removeServer", "testConnection"]),
        ("monitor", "监控告警", vec!["queryMetrics", "getClusterOverview", "listAlerts", "reportAlert"]),
        ("exec", "远程执行", vec!["execCommand", "getExecOutput", "stopExec"]),
        ("file", "远程文件", vec!["readRemoteFile", "queryLogs", "listRemoteDir", "writeRemoteFile", "deleteRemoteFile"]),
        ("backup", "远程备份管理", vec!["listRemoteBackups", "getRemoteBackupContent", "restoreRemoteBackup"]),
        ("serviceCmd", "常用系统命令", vec!["ls", "ps", "top", "df", "free", "uptime", "ss"]),
    ];
    for (id, name, tools) in expected_tools {
        let category = metadata
            .iter()
            .find(|c| c.category_id == id)
            .unwrap_or_else(|| panic!("metadata 应包含 {} 分类", id));
        assert_eq!(category.category_name, name);
        let names: Vec<&str> = category.tools.iter().map(|t| t.name).collect();
        for tool in tools {
            assert!(names.contains(&tool), "{} 分类应包含工具 {}", id, tool);
        }
    }
}

#[tokio::test]
async fn test_build_categories_hides_ops_without_handlers() {
    let ctx = build_mock_context();
    let categories = build_tool_categories(&ctx);
    for id in OPS_CATEGORY_IDS {
        assert!(
            !categories.iter().any(|c| c.category_id == id),
            "handler 为 None 时不应暴露 {} 分类",
            id
        );
    }
}

#[tokio::test]
async fn test_build_categories_exposes_ops_with_handlers() {
    let mut ctx = build_mock_context();
    fill_ops_handlers(&mut ctx);
    let categories = build_tool_categories(&ctx);
    let expected: [(&str, usize); 6] = [
        ("server", 6),
        ("monitor", 4),
        ("exec", 3),
        ("file", 5),
        ("backup", 3),
        ("serviceCmd", 7),
    ];
    for (id, tool_count) in expected {
        let category = categories
            .iter()
            .find(|c| c.category_id == id)
            .unwrap_or_else(|| panic!("装配 handler 后应暴露 {} 分类", id));
        assert_eq!(category.tools.len(), tool_count, "{} 分类工具数不符", id);
    }
}

#[tokio::test]
async fn test_build_categories_partial_handler_only_exposes_that_category() {
    let mut ctx = build_mock_context();
    ctx.ops_exec_handler = Some(Arc::new(MockOpsExecHandler::default()));
    let categories = build_tool_categories(&ctx);
    assert!(categories.iter().any(|c| c.category_id == "exec"));
    for id in ["server", "monitor", "file", "backup", "serviceCmd"] {
        assert!(
            !categories.iter().any(|c| c.category_id == id),
            "仅装配 exec handler 时不应暴露 {} 分类",
            id
        );
    }
}

#[tokio::test]
async fn test_ops_categories_forbidden_for_sub_agents() {
    for id in OPS_CATEGORY_IDS {
        assert!(
            crab_chatagent::tools::ToolCategoryType::SUB_AGENT_FORBIDDEN.contains(&id),
            "{} 分类应禁止分配给虚拟子智能体",
            id
        );
    }
}
