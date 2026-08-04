use std::collections::HashSet;
use std::sync::{Arc, Mutex, atomic::Ordering};

use serde_json::Value;

use crab_storage::{
    DbPool, EventRecordMapperImpl, OpsAlertMapperImpl, OpsAuditLogMapperImpl,
    OpsAuditQueryFilter, OpsServerMapperImpl, OpsServerMetricMapperImpl, OpsServerPo,
    SystemConfigMapperImpl,
};

use super::*;
use crate::config::ops_confirm::OpsConfirmManager;
use crate::config::ssh_connection_pool::SshConnectionPool;

const OPS_DDL: &str = r#"
    CREATE TABLE IF NOT EXISTS `ops_server` (
        `id` VARCHAR(60) PRIMARY KEY,
        `name` VARCHAR(300) NOT NULL,
        `host` VARCHAR(300) NOT NULL,
        `port` INTEGER NOT NULL DEFAULT 22,
        `username` VARCHAR(100) NOT NULL,
        `auth_type` VARCHAR(20) NOT NULL DEFAULT 'password',
        `credential` TEXT,
        `distro` VARCHAR(200) NOT NULL DEFAULT '',
        `tags` VARCHAR(500) NOT NULL DEFAULT '',
        `location` VARCHAR(200) NOT NULL DEFAULT '',
        `status` VARCHAR(20) NOT NULL DEFAULT 'offline',
        `last_connected_at` DATETIME,
        `notify_channel_ids` VARCHAR(500) NOT NULL DEFAULT '',
        `group_id` VARCHAR(60) NOT NULL DEFAULT '',
        `env` VARCHAR(50) NOT NULL DEFAULT 'unknown',
        `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
        `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
    );
    CREATE TABLE IF NOT EXISTS `ops_server_metric` (
        `id` VARCHAR(60) PRIMARY KEY,
        `server_id` VARCHAR(60) NOT NULL,
        `cpu` REAL NOT NULL DEFAULT 0,
        `memory` REAL NOT NULL DEFAULT 0,
        `disk` REAL NOT NULL DEFAULT 0,
        `net_in` REAL NOT NULL DEFAULT 0,
        `net_out` REAL NOT NULL DEFAULT 0,
        `load_avg` VARCHAR(50) NOT NULL DEFAULT '',
        `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
    );
    CREATE TABLE IF NOT EXISTS `ops_audit_log` (
        `id` VARCHAR(60) PRIMARY KEY,
        `session_id` VARCHAR(60),
        `server_id` VARCHAR(60) NOT NULL,
        `server_name` VARCHAR(300) NOT NULL DEFAULT '',
        `operator` VARCHAR(100) NOT NULL DEFAULT '',
        `intent` VARCHAR(300) NOT NULL DEFAULT '',
        `explanation` TEXT,
        `command` TEXT NOT NULL,
        `risk` VARCHAR(20) NOT NULL,
        `status` VARCHAR(20) NOT NULL,
        `output` TEXT,
        `exit_code` INTEGER,
        `duration` INTEGER NOT NULL DEFAULT 0,
        `confirmed_by` VARCHAR(100),
        `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
        `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
    );
    CREATE TABLE IF NOT EXISTS `system_config` (
        `id` VARCHAR(60) PRIMARY KEY,
        `config_key` VARCHAR(200) NOT NULL UNIQUE,
        `config_value` TEXT,
        `config_desc` VARCHAR(500),
        `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
        `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
    );
    CREATE TABLE IF NOT EXISTS `event_record` (
        `id` VARCHAR(60) PRIMARY KEY,
        `agent_id` VARCHAR(60) NOT NULL DEFAULT 'default',
        `event_type` VARCHAR(60) NOT NULL,
        `agent_type` VARCHAR(30) NOT NULL DEFAULT 'main',
        `conversation_id` VARCHAR(60),
        `agent_phase` VARCHAR(30),
        `visibility` VARCHAR(30),
        `payload` TEXT,
        `sequence_no` INTEGER DEFAULT 0,
        `workspace_id` VARCHAR(60),
        `quest_id` VARCHAR(60),
        `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
    );
"#;

async fn test_deps(
    data_dir: &std::path::Path,
    resource_dir: &std::path::Path,
    event_sink: Option<OpsEventSink>,
) -> (Arc<OpsSharedDeps>, Arc<dyn crab_storage::OpsServerMapper>, Arc<dyn crab_storage::OpsAuditLogMapper>) {
    let db = Arc::new(DbPool::open_in_memory().unwrap());
    db.query(|conn| {
        conn.execute_batch(OPS_DDL)?;
        Ok(())
    })
    .await
    .unwrap();

    let ops_server_mapper: Arc<dyn crab_storage::OpsServerMapper> =
        Arc::new(OpsServerMapperImpl::new(db.clone()));
    let ops_server_metric_mapper: Arc<dyn crab_storage::OpsServerMetricMapper> =
        Arc::new(OpsServerMetricMapperImpl::new(db.clone()));
    let ops_alert_mapper: Arc<dyn crab_storage::OpsAlertMapper> =
        Arc::new(OpsAlertMapperImpl::new(db.clone()));
    let ops_audit_log_mapper: Arc<dyn crab_storage::OpsAuditLogMapper> =
        Arc::new(OpsAuditLogMapperImpl::new(db.clone()));
    let system_config_mapper: Arc<dyn crab_storage::SystemConfigMapper> =
        Arc::new(SystemConfigMapperImpl::new(db.clone()));
    let event_record_mapper: Arc<dyn crab_storage::EventRecordMapper> =
        Arc::new(EventRecordMapperImpl::new(db.clone()));

    let ssh_pool = Arc::new(SshConnectionPool::new(
        ops_server_mapper.clone(),
        std::env::temp_dir().join("ops-test-known_hosts"),
    ));
    let deps = Arc::new(OpsSharedDeps::new(
        ssh_pool,
        ops_server_mapper.clone(),
        ops_server_metric_mapper,
        ops_alert_mapper,
        ops_audit_log_mapper.clone(),
        system_config_mapper,
        Arc::new(OpsConfirmManager::new()),
        Arc::new(OpsExecutorRegistry::new()),
        data_dir.to_path_buf(),
        resource_dir.to_path_buf(),
        event_record_mapper,
    ));
    deps.set_event_sink(event_sink);
    (deps, ops_server_mapper, ops_audit_log_mapper)
}

fn server_po(id: &str, name: &str, status: &str, tags: &str) -> OpsServerPo {
    OpsServerPo {
        id: id.to_string(),
        name: name.to_string(),
        host: "192.168.1.10".to_string(),
        port: 22,
        username: "root".to_string(),
        auth_type: "password".to_string(),
        credential: None,
        distro: "Ubuntu 22.04".to_string(),
        tags: tags.to_string(),
        location: String::new(),
        status: status.to_string(),
        last_connected_at: None,
        create_time: None,
        update_time: None,
        notify_channel_ids: String::new(),
        group_id: String::new(),
        env: "unknown".to_string(),
    }
}

// ─── server handler ─────────────────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn list_servers_maps_vo_and_filters_tag() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, server_mapper, _) = test_deps(&dir, &dir, None).await;
    server_mapper.insert(&server_po("srv-1", "web-01", "online", "prod,web")).await.unwrap();
    server_mapper.insert(&server_po("srv-2", "db-01", "warning", "prod,db")).await.unwrap();

    let handler = TauriOpsServerHandler::new(deps);
    let all = handler.list_servers(None, None).unwrap();
    assert_eq!(all.len(), 2);
    // warning → alerting
    let db01 = all.iter().find(|s| s.id == "srv-2").unwrap();
    assert_eq!(db01.status, "alerting");
    assert_eq!(db01.os.as_deref(), Some("Ubuntu 22.04"));
    assert_eq!(db01.tags, vec!["prod".to_string(), "db".to_string()]);

    let web = handler.list_servers(None, Some("web")).unwrap();
    assert_eq!(web.len(), 1);
    assert_eq!(web[0].id, "srv-1");

    let kw = handler.list_servers(Some("db-01"), None).unwrap();
    assert_eq!(kw.len(), 1);

    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn get_server_returns_none_when_missing() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, _, _) = test_deps(&dir, &dir, None).await;
    let handler = TauriOpsServerHandler::new(deps);
    assert!(handler.get_server("missing").unwrap().is_none());
    std::fs::remove_dir_all(&dir).ok();
}

// ─── exec handler：confirm_level=auto 时黑名单命令自动执行 ───

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn exec_command_blacklisted_auto_executes_when_confirm_level_auto() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let events: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
    let events_clone = events.clone();
    let sink: OpsEventSink = Arc::new(move |name, payload| {
        events_clone.lock().unwrap().push((name.to_string(), payload));
    });
    let (deps, server_mapper, audit_mapper) = test_deps(&dir, &dir, Some(sink)).await;

    // 设置确认执行等级为 auto（所有等级自动执行）
    deps.system_config_mapper
        .insert(&crab_storage::SystemConfigPo {
            id: "test-cfg-1".to_string(),
            config_key: "opsScriptConfirmLevel".to_string(),
            config_value: Some("auto".to_string()),
            config_desc: Some("脚本确认执行等级".to_string()),
            create_time: Some("2026-01-01 00:00:00".to_string()),
            update_time: Some("2026-01-01 00:00:00".to_string()),
        })
        .await
        .unwrap();

    // 使用不可达服务器（127.0.0.1:1），SSH 连接会立即失败
    let mut srv = server_po("srv-1", "web-01", "online", "");
    srv.host = "127.0.0.1".to_string();
    srv.port = 1;
    server_mapper.insert(&srv).await.unwrap();

    let handler = TauriOpsExecHandler::new(deps.clone());
    let vo = handler
        .exec_command(crab_chatagent::handler::OpsExecRequestDto {
            server_ids: vec!["srv-1".to_string()],
            command: "rm -rf /var/lib/mysql".to_string(),
            intent: "清理数据库目录".to_string(),
            timeout_sec: Some(10),
        })
        .unwrap();

    // 自动执行（无需确认），SSH 失败
    assert_eq!(vo.status, "failed");

    // 审计写入 failed / critical
    let page = audit_mapper
        .select_page(&OpsAuditQueryFilter { page: 1, size: 10, ..Default::default() })
        .await
        .unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.records[0].status, "failed");
    assert_eq!(page.records[0].risk, "critical");

    // 未推送 blocked / pending 事件
    let events = events.lock().unwrap();
    assert!(!events.iter().any(|(n, _)| n == OPS_EVENT_BLOCKED));
    assert!(!events.iter().any(|(n, _)| n == OPS_EVENT_PENDING));

    // 注册表状态 failed
    let holder = deps.executor_registry.get(&vo.executor_id).unwrap();
    assert_eq!(holder.lock().unwrap().status, "failed");

    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn exec_command_unknown_server_rejected() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, _, _) = test_deps(&dir, &dir, None).await;
    let handler = TauriOpsExecHandler::new(deps);
    let err = handler
        .exec_command(crab_chatagent::handler::OpsExecRequestDto {
            server_ids: vec!["no-such".to_string()],
            command: "df -h".to_string(),
            intent: "查看磁盘".to_string(),
            timeout_sec: None,
        })
        .unwrap_err();
    assert!(err.contains("服务器不存在"));
    std::fs::remove_dir_all(&dir).ok();
}

// ─── exec handler：quest 绑定服务器白名单授权 ─────────────

fn allowed_set(ids: &[&str]) -> HashSet<String> {
    ids.iter().map(|s| s.to_string()).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn exec_command_rejects_unbound_server() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, server_mapper, _) = test_deps(&dir, &dir, None).await;
    server_mapper.insert(&server_po("srv-1", "web-01", "online", "")).await.unwrap();
    server_mapper.insert(&server_po("srv-2", "db-01", "online", "")).await.unwrap();
    deps.set_context(Some("q1".to_string()), "agent", Some(allowed_set(&["srv-1"])));

    let handler = TauriOpsExecHandler::new(deps.clone());
    let err = handler
        .exec_command(crab_chatagent::handler::OpsExecRequestDto {
            server_ids: vec!["srv-2".to_string()],
            command: "df -h".to_string(),
            intent: "查看磁盘".to_string(),
            timeout_sec: None,
        })
        .unwrap_err();
    assert!(err.contains("未绑定到当前会话"));
    deps.clear_context_if("q1");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn exec_command_blocks_all_when_quest_unbound() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, server_mapper, _) = test_deps(&dir, &dir, None).await;
    server_mapper.insert(&server_po("srv-1", "web-01", "online", "")).await.unwrap();
    deps.set_context(Some("q1".to_string()), "agent", Some(HashSet::new()));

    let handler = TauriOpsExecHandler::new(deps.clone());
    let err = handler
        .exec_command(crab_chatagent::handler::OpsExecRequestDto {
            server_ids: vec!["srv-1".to_string()],
            command: "df -h".to_string(),
            intent: "查看磁盘".to_string(),
            timeout_sec: None,
        })
        .unwrap_err();
    assert!(err.contains("未绑定任何服务器"));
    deps.clear_context_if("q1");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn authorize_allows_bound_and_unset_context() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, _, _) = test_deps(&dir, &dir, None).await;
    assert!(deps.authorize_server_id("any").is_ok());
    assert!(deps.authorize_server_ids(&["a".to_string(), "b".to_string()]).is_ok());
    deps.set_context(Some("q1".to_string()), "agent", Some(allowed_set(&["srv-1"])));
    assert!(deps.authorize_server_id("srv-1").is_ok());
    assert!(deps.authorize_server_id("srv-2").is_err());
    deps.clear_context_if("q1");
    assert!(deps.authorize_server_id("srv-2").is_ok());
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn file_handler_rejects_unbound_server() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, server_mapper, _) = test_deps(&dir, &dir, None).await;
    server_mapper.insert(&server_po("srv-1", "web-01", "online", "")).await.unwrap();
    server_mapper.insert(&server_po("srv-2", "db-01", "online", "")).await.unwrap();
    deps.set_context(Some("q1".to_string()), "agent", Some(allowed_set(&["srv-1"])));

    let handler = TauriOpsFileHandler::new(deps.clone());
    let err = handler.read_remote_file("srv-2", "/etc/hosts").unwrap_err();
    assert!(err.contains("未绑定到当前会话"));
    deps.clear_context_if("q1");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn auto_cron_operator_exempts_restriction() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, _, _) = test_deps(&dir, &dir, None).await;
    deps.set_context(Some("q1".to_string()), "agent-auto", None);
    assert!(deps.authorize_server_id("srv-1").is_ok());
    assert!(deps.authorize_server_id("any-other").is_ok());
    deps.clear_context_if("q1");
    deps.set_context(Some("q2".to_string()), "agent-cron", None);
    assert!(deps.authorize_server_id("srv-1").is_ok());
    deps.clear_context_if("q2");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn get_exec_output_and_stop_exec_validate_executor() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, _, _) = test_deps(&dir, &dir, None).await;
    let handler = TauriOpsExecHandler::new(deps.clone());

    assert!(handler.get_exec_output("no-such").is_err());
    assert!(handler.stop_exec("no-such").is_err());

    // 注册一个执行中 holder，stop 置停止标志
    let holder = deps
        .executor_registry
        .register("exec-1", vec![], "sleep 100");
    holder.lock().unwrap().status = "running".to_string();
    handler.stop_exec("exec-1").unwrap();
    assert!(holder.lock().unwrap().stop_flag.load(std::sync::atomic::Ordering::Relaxed));

    // 已结束的执行不可停止
    holder.lock().unwrap().status = "completed".to_string();
    assert!(handler.stop_exec("exec-1").is_err());

    let out = handler.get_exec_output("exec-1").unwrap();
    assert_eq!(out.status, "completed");
    std::fs::remove_dir_all(&dir).ok();
}

// ─── file handler：参数注入校验 ──────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn file_handler_rejects_injection_and_relative_path() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, server_mapper, _) = test_deps(&dir, &dir, None).await;
    server_mapper.insert(&server_po("srv-1", "web-01", "online", "")).await.unwrap();
    let handler = TauriOpsFileHandler::new(deps);

    assert!(handler.read_remote_file("srv-1", "etc/passwd").is_err());
    assert!(handler.read_remote_file("srv-1", "/etc/passwd; rm x").is_err());
    assert!(handler.read_remote_file("srv-1", "/etc/$(whoami)").is_err());
    assert!(handler.read_remote_file("srv-1", "/etc/a`id`").is_err());
    assert!(handler.query_logs("srv-1", "/var/log/a.log", None, Some("x | ls")).is_err());
    assert!(handler.list_remote_dir("srv-1", "/var/log > /tmp/x").is_err());
    assert!(handler.read_remote_file("no-such", "/etc/passwd").is_err());
    std::fs::remove_dir_all(&dir).ok();
}

// ─── 输出截断 ────────────────────────────────────────────

#[test]
fn truncate_output_marks_truncation() {
    let small = "hello";
    assert_eq!(truncate_output(small), "hello");
    let big = "x".repeat(OUTPUT_MAX_BYTES + 100);
    let truncated = truncate_output(&big);
    assert!(truncated.ends_with("...[truncated]"));
    assert!(truncated.len() <= OUTPUT_MAX_BYTES + 20);
}

#[test]
fn validate_remote_path_rules() {
    assert!(validate_remote_path("/etc/nginx/nginx.conf").is_ok());
    assert!(validate_remote_path("etc/passwd").is_err());
    assert!(validate_remote_path("/etc/a;b").is_err());
    assert!(validate_remote_path("/etc/a|b").is_err());
    assert!(validate_remote_path("/etc/a>b").is_err());
    assert!(validate_remote_path("/etc/a\"b").is_err());
    assert!(validate_remote_path("/etc/a\nb").is_err());
}