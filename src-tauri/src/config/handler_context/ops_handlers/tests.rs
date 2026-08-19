use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use serde_json::Value;

use crab_storage::{
    DbPool, EventRecordMapperImpl, OpsAlertMapperImpl, OpsAuditLogMapperImpl, OpsAuditQueryFilter,
    OpsServerMapperImpl, OpsServerMetricMapperImpl, OpsServerPo, SystemConfigMapperImpl,
    SystemConfigPo,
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
    CREATE TABLE IF NOT EXISTS `ops_alert` (
        `id` VARCHAR(60) PRIMARY KEY,
        `server_id` VARCHAR(60) NOT NULL,
        `level` VARCHAR(20) NOT NULL,
        `message` TEXT NOT NULL,
        `resolved` INTEGER NOT NULL DEFAULT 0,
        `analyze_status` VARCHAR(20) NOT NULL DEFAULT 'pending',
        `analysis` TEXT,
        `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
        `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
        `resolved_at` DATETIME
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
        `event_type` VARCHAR(60) NOT NULL,
        `agent_type` VARCHAR(30) NOT NULL DEFAULT 'main',
        `conversation_id` VARCHAR(60),
        `agent_phase` VARCHAR(30),
        `visibility` VARCHAR(30),
        `payload` TEXT,
        `sequence_no` INTEGER DEFAULT 0,
        `quest_id` VARCHAR(60),
        `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
    );
"#;

async fn test_deps(
    data_dir: &std::path::Path,
    resource_dir: &std::path::Path,
    event_sink: Option<OpsEventSink>,
) -> (
    Arc<OpsSharedDeps>,
    Arc<dyn crab_storage::OpsServerMapper>,
    Arc<dyn crab_storage::OpsAuditLogMapper>,
) {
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
        data_dir.to_path_buf(),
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
    }
}

// ─── server handler ─────────────────────────────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn list_servers_maps_vo_and_filters_tag() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, server_mapper, _) = test_deps(&dir, &dir, None).await;
    server_mapper
        .insert(&server_po("srv-1", "web-01", "online", "prod,web"))
        .await
        .unwrap();
    server_mapper
        .insert(&server_po("srv-2", "db-01", "warning", "prod,db"))
        .await
        .unwrap();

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
async fn list_servers_filtered_by_whitelist() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, server_mapper, _) = test_deps(&dir, &dir, None).await;
    server_mapper
        .insert(&server_po("srv-1", "web-01", "online", "prod,web"))
        .await
        .unwrap();
    server_mapper
        .insert(&server_po("srv-2", "db-01", "warning", "prod,db"))
        .await
        .unwrap();

    // agent-report 白名单会话：仅能看到绑定的服务器
    deps.set_context(
        Some("q1".to_string()),
        "agent-report",
        Some(allowed_set(&["srv-1"])),
        None,
    );
    let handler = TauriOpsServerHandler::new(deps.clone());
    let list = handler.list_servers(None, None).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].id, "srv-1");

    // 空白名单（会话未绑定服务器）：全部不可见
    deps.set_context(
        Some("q1".to_string()),
        "agent-report",
        Some(HashSet::new()),
        None,
    );
    let handler = TauriOpsServerHandler::new(deps.clone());
    assert!(handler.list_servers(None, None).unwrap().is_empty());

    // 无白名单上下文（agent-auto / agent-cron）：不过滤
    deps.set_context(Some("q2".to_string()), "agent-auto", None, None);
    let handler = TauriOpsServerHandler::new(deps.clone());
    assert_eq!(handler.list_servers(None, None).unwrap().len(), 2);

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

// ─── exec handler：confirm_level=auto 时高风险命令自动执行 ───

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn exec_command_auto_executes_when_confirm_level_auto() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let events: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
    let events_clone = events.clone();
    let sink: OpsEventSink = Arc::new(move |name, payload| {
        events_clone
            .lock()
            .unwrap()
            .push((name.to_string(), payload));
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
            ..Default::default()
        })
        .unwrap();

    // 自动执行（无需确认），SSH 失败
    assert_eq!(vo.status, "failed");

    // 审计写入 failed / high（测试环境未配置模型，兜底判定为高风险）
    let page = audit_mapper
        .select_page(&OpsAuditQueryFilter {
            page: 1,
            size: 10,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.records[0].status, "failed");
    assert_eq!(page.records[0].risk, "high");

    // 未推送 pending 事件
    let events = events.lock().unwrap();
    assert!(!events.iter().any(|(n, _)| n == OPS_EVENT_PENDING));

    // 注册表状态 failed
    let holder = deps.executor_registry.get(&vo.executor_id).unwrap();
    assert_eq!(holder.lock().unwrap().status, "failed");

    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn exec_command_high_rejected_in_agent_report_when_no_auto_handle() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let events: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
    let events_clone = events.clone();
    let sink: OpsEventSink = Arc::new(move |name, payload| {
        events_clone
            .lock()
            .unwrap()
            .push((name.to_string(), payload));
    });
    let (deps, server_mapper, audit_mapper) = test_deps(&dir, &dir, Some(sink)).await;
    server_mapper
        .insert(&server_po("srv-1", "web-01", "online", ""))
        .await
        .unwrap();

    // 测试环境未配置模型 → 风险判定走兜底 high；关闭自动修复后高危及以上直接拒绝，不进确认流
    deps.system_config_mapper
        .insert(&crab_storage::SystemConfigPo {
            id: "test-cfg-auto-handle".to_string(),
            config_key: "opsAlertAutoHandle".to_string(),
            config_value: Some("false".to_string()),
            config_desc: Some("告警自动修复开关".to_string()),
            create_time: Some("2026-01-01 00:00:00".to_string()),
            update_time: Some("2026-01-01 00:00:00".to_string()),
        })
        .await
        .unwrap();
    deps.set_context(
        Some("q1".to_string()),
        "agent-report",
        Some(allowed_set(&["srv-1"])),
        None,
    );

    let handler = TauriOpsExecHandler::new(deps.clone());
    let vo = handler
        .exec_command(crab_chatagent::handler::OpsExecRequestDto {
            server_ids: vec!["srv-1".to_string()],
            command: "rm -rf /var/lib/mysql".to_string(),
            intent: "清理数据库目录".to_string(),
            timeout_sec: Some(10),
            ..Default::default()
        })
        .unwrap();

    // 直接拒绝：状态 cancelled，消息提示拒绝执行
    assert_eq!(vo.status, "cancelled");
    assert!(vo.message.unwrap().contains("拒绝执行"));

    // 审计写入 blocked / high
    let page = audit_mapper
        .select_page(&OpsAuditQueryFilter {
            page: 1,
            size: 10,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.records[0].status, "blocked");
    assert_eq!(page.records[0].risk, "high");

    // 未推送 pending 事件（不等待人工确认，不阻塞后续处理）
    let events = events.lock().unwrap();
    assert!(!events.iter().any(|(n, _)| n == OPS_EVENT_PENDING));

    // 注册表状态 cancelled
    let holder = deps.executor_registry.get(&vo.executor_id).unwrap();
    assert_eq!(holder.lock().unwrap().status, "cancelled");

    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn auto_flow_reject_threshold_follows_auto_handle_config() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, _, _) = test_deps(&dir, &dir, None).await;

    // 非告警分析处理流程：一律不直接拒绝（走正常确认流）
    deps.set_context(
        Some("q0".to_string()),
        "agent",
        Some(allowed_set(&["srv-1"])),
        None,
    );
    assert!(!deps.should_reject_in_auto_flow("high"));
    assert!(!deps.should_reject_in_auto_flow("critical"));

    // 告警分析处理 + 未开启自动修复：高危及以上直接拒绝，中危放行
    deps.set_context(
        Some("q1".to_string()),
        "agent-report",
        Some(allowed_set(&["srv-1"])),
        None,
    );
    deps.system_config_mapper
        .insert(&SystemConfigPo {
            id: "cfg-auto-off".to_string(),
            config_key: "opsAlertAutoHandle".to_string(),
            config_value: Some("false".to_string()),
            config_desc: None,
            create_time: None,
            update_time: None,
        })
        .await
        .unwrap();
    assert!(deps.should_reject_in_auto_flow("high"));
    assert!(deps.should_reject_in_auto_flow("critical"));
    assert!(!deps.should_reject_in_auto_flow("medium"));
    assert!(!deps.should_reject_in_auto_flow("low"));
    assert!(!deps.should_reject_in_auto_flow("safe"));

    // 告警分析处理 + 开启自动修复：仅非常危险直接拒绝，高危放行
    deps.system_config_mapper
        .update(&SystemConfigPo {
            id: "cfg-auto-off".to_string(),
            config_key: "opsAlertAutoHandle".to_string(),
            config_value: Some("true".to_string()),
            config_desc: None,
            create_time: None,
            update_time: None,
        })
        .await
        .unwrap();
    assert!(!deps.should_reject_in_auto_flow("high"));
    assert!(deps.should_reject_in_auto_flow("critical"));
    assert!(!deps.should_reject_in_auto_flow("medium"));

    // 告警分析处理 + 配置缺失：缺省视为开启自动修复，仅非常危险拒绝
    deps.system_config_mapper
        .delete_by_key("opsAlertAutoHandle")
        .await
        .unwrap();
    assert!(!deps.should_reject_in_auto_flow("high"));
    assert!(deps.should_reject_in_auto_flow("critical"));

    deps.clear_context_if("q1");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn auto_flow_reject_threshold_configurable_via_level_keys() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, _, _) = test_deps(&dir, &dir, None).await;
    deps.set_context(
        Some("q1".to_string()),
        "agent-auto",
        Some(allowed_set(&["srv-1"])),
        None,
    );

    // 服务器侧：开启自动修复（缺省），自定义 opsAlertFixRejectLevel=medium → 允许中及以下，高危及以上拒绝
    deps.system_config_mapper
        .insert(&SystemConfigPo {
            id: "cfg-fix-level".to_string(),
            config_key: "opsAlertFixRejectLevel".to_string(),
            config_value: Some("medium".to_string()),
            config_desc: None,
            create_time: None,
            update_time: None,
        })
        .await
        .unwrap();
    assert!(!deps.should_reject_in_auto_flow("medium"));
    assert!(deps.should_reject_in_auto_flow("high"));
    assert!(deps.should_reject_in_auto_flow("critical"));
    assert!(!deps.should_reject_in_auto_flow("low"));
    assert!(!deps.should_reject_in_auto_flow("safe"));

    // 非法配置值回退缺省 high（允许高及以下，仅非常危险拒绝）
    deps.system_config_mapper
        .update(&SystemConfigPo {
            id: "cfg-fix-level".to_string(),
            config_key: "opsAlertFixRejectLevel".to_string(),
            config_value: Some("bogus".to_string()),
            config_desc: None,
            create_time: None,
            update_time: None,
        })
        .await
        .unwrap();
    assert!(!deps.should_reject_in_auto_flow("high"));
    assert!(deps.should_reject_in_auto_flow("critical"));

    // 服务器侧：关闭自动修复，自定义 opsAlertAnalyzeRejectLevel=low → 允许低及以下，中危及以上拒绝
    deps.system_config_mapper
        .insert(&SystemConfigPo {
            id: "cfg-auto-off2".to_string(),
            config_key: "opsAlertAutoHandle".to_string(),
            config_value: Some("false".to_string()),
            config_desc: None,
            create_time: None,
            update_time: None,
        })
        .await
        .unwrap();
    deps.system_config_mapper
        .insert(&SystemConfigPo {
            id: "cfg-analyze-level".to_string(),
            config_key: "opsAlertAnalyzeRejectLevel".to_string(),
            config_value: Some("low".to_string()),
            config_desc: None,
            create_time: None,
            update_time: None,
        })
        .await
        .unwrap();
    assert!(!deps.should_reject_in_auto_flow("low"));
    assert!(deps.should_reject_in_auto_flow("medium"));
    assert!(!deps.should_reject_in_auto_flow("safe"));

    // 数据库侧：开启自动修复，自定义 opsDbFixRejectLevel=medium → 允许中及以下，高危及以上拒绝
    deps.system_config_mapper
        .insert(&SystemConfigPo {
            id: "cfg-db-auto-on".to_string(),
            config_key: "opsDbAutoHandle".to_string(),
            config_value: Some("true".to_string()),
            config_desc: None,
            create_time: None,
            update_time: None,
        })
        .await
        .unwrap();
    deps.system_config_mapper
        .insert(&SystemConfigPo {
            id: "cfg-db-fix-level".to_string(),
            config_key: "opsDbFixRejectLevel".to_string(),
            config_value: Some("medium".to_string()),
            config_desc: None,
            create_time: None,
            update_time: None,
        })
        .await
        .unwrap();
    assert!(!deps.should_reject_in_db_auto_flow("medium"));
    assert!(deps.should_reject_in_db_auto_flow("high"));
    assert!(deps.should_reject_in_db_auto_flow("critical"));
    assert!(!deps.should_reject_in_db_auto_flow("low"));

    // 数据库侧：关闭自动修复，自定义 opsDbAnalyzeRejectLevel=low → 允许低及以下，中危及以上拒绝
    deps.system_config_mapper
        .update(&SystemConfigPo {
            id: "cfg-db-auto-on".to_string(),
            config_key: "opsDbAutoHandle".to_string(),
            config_value: Some("false".to_string()),
            config_desc: None,
            create_time: None,
            update_time: None,
        })
        .await
        .unwrap();
    deps.system_config_mapper
        .insert(&SystemConfigPo {
            id: "cfg-db-analyze-level".to_string(),
            config_key: "opsDbAnalyzeRejectLevel".to_string(),
            config_value: Some("low".to_string()),
            config_desc: None,
            create_time: None,
            update_time: None,
        })
        .await
        .unwrap();
    assert!(!deps.should_reject_in_db_auto_flow("low"));
    assert!(deps.should_reject_in_db_auto_flow("medium"));
    assert!(!deps.should_reject_in_db_auto_flow("safe"));

    deps.clear_context_if("q1");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn db_auto_flow_reject_threshold_follows_db_auto_handle_config() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, _, _) = test_deps(&dir, &dir, None).await;

    // 非告警分析处理流程：一律不直接拒绝（走正常确认流）
    deps.set_context(
        Some("q0".to_string()),
        "agent",
        Some(allowed_set(&["srv-1"])),
        None,
    );
    assert!(!deps.should_reject_in_db_auto_flow("high"));
    assert!(!deps.should_reject_in_db_auto_flow("critical"));

    deps.set_context(
        Some("q1".to_string()),
        "agent-auto",
        Some(allowed_set(&["srv-1"])),
        None,
    );

    // 配置缺失：缺省视为未开启数据库自动修复，高危及以上直接拒绝
    assert!(deps.should_reject_in_db_auto_flow("high"));
    assert!(deps.should_reject_in_db_auto_flow("critical"));
    assert!(!deps.should_reject_in_db_auto_flow("medium"));

    // 未开启数据库自动修复：高危及以上直接拒绝，中危放行
    deps.system_config_mapper
        .insert(&SystemConfigPo {
            id: "cfg-db-auto-off".to_string(),
            config_key: "opsDbAutoHandle".to_string(),
            config_value: Some("false".to_string()),
            config_desc: None,
            create_time: None,
            update_time: None,
        })
        .await
        .unwrap();
    assert!(deps.should_reject_in_db_auto_flow("high"));
    assert!(deps.should_reject_in_db_auto_flow("critical"));
    assert!(!deps.should_reject_in_db_auto_flow("medium"));
    assert!(!deps.should_reject_in_db_auto_flow("low"));
    assert!(!deps.should_reject_in_db_auto_flow("safe"));

    // 开启数据库自动修复：仅非常危险直接拒绝，高危放行
    deps.system_config_mapper
        .update(&SystemConfigPo {
            id: "cfg-db-auto-off".to_string(),
            config_key: "opsDbAutoHandle".to_string(),
            config_value: Some("true".to_string()),
            config_desc: None,
            create_time: None,
            update_time: None,
        })
        .await
        .unwrap();
    assert!(!deps.should_reject_in_db_auto_flow("high"));
    assert!(deps.should_reject_in_db_auto_flow("critical"));
    assert!(!deps.should_reject_in_db_auto_flow("medium"));

    deps.clear_context_if("q1");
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
            ..Default::default()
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
    server_mapper
        .insert(&server_po("srv-1", "web-01", "online", ""))
        .await
        .unwrap();
    server_mapper
        .insert(&server_po("srv-2", "db-01", "online", ""))
        .await
        .unwrap();
    deps.set_context(
        Some("q1".to_string()),
        "agent",
        Some(allowed_set(&["srv-1"])),
        None,
    );

    let handler = TauriOpsExecHandler::new(deps.clone());
    let err = handler
        .exec_command(crab_chatagent::handler::OpsExecRequestDto {
            server_ids: vec!["srv-2".to_string()],
            command: "df -h".to_string(),
            intent: "查看磁盘".to_string(),
            timeout_sec: None,
            ..Default::default()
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
    server_mapper
        .insert(&server_po("srv-1", "web-01", "online", ""))
        .await
        .unwrap();
    deps.set_context(Some("q1".to_string()), "agent", Some(HashSet::new()), None);

    let handler = TauriOpsExecHandler::new(deps.clone());
    let err = handler
        .exec_command(crab_chatagent::handler::OpsExecRequestDto {
            server_ids: vec!["srv-1".to_string()],
            command: "df -h".to_string(),
            intent: "查看磁盘".to_string(),
            timeout_sec: None,
            ..Default::default()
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
    assert!(deps
        .authorize_server_ids(&["a".to_string(), "b".to_string()])
        .is_ok());
    deps.set_context(
        Some("q1".to_string()),
        "agent",
        Some(allowed_set(&["srv-1"])),
        None,
    );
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
    server_mapper
        .insert(&server_po("srv-1", "web-01", "online", ""))
        .await
        .unwrap();
    server_mapper
        .insert(&server_po("srv-2", "db-01", "online", ""))
        .await
        .unwrap();
    deps.set_context(
        Some("q1".to_string()),
        "agent",
        Some(allowed_set(&["srv-1"])),
        None,
    );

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
    deps.set_context(Some("q1".to_string()), "agent-auto", None, None);
    assert!(deps.authorize_server_id("srv-1").is_ok());
    assert!(deps.authorize_server_id("any-other").is_ok());
    deps.clear_context_if("q1");
    deps.set_context(Some("q2".to_string()), "agent-cron", None, None);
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
    assert!(holder
        .lock()
        .unwrap()
        .stop_flag
        .load(std::sync::atomic::Ordering::Relaxed));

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
    server_mapper
        .insert(&server_po("srv-1", "web-01", "online", ""))
        .await
        .unwrap();
    let handler = TauriOpsFileHandler::new(deps);

    assert!(handler.read_remote_file("srv-1", "etc/passwd").is_err());
    assert!(handler
        .read_remote_file("srv-1", "/etc/passwd; rm x")
        .is_err());
    assert!(handler.read_remote_file("srv-1", "/etc/$(whoami)").is_err());
    assert!(handler.read_remote_file("srv-1", "/etc/a`id`").is_err());
    assert!(handler
        .query_logs("srv-1", "/var/log/a.log", None, Some("x | ls"))
        .is_err());
    assert!(handler
        .list_remote_dir("srv-1", "/var/log > /tmp/x")
        .is_err());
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

// ─── 本地变更确认门（confirmed_local_mutation） ─────────────

fn local_verdict(level: &str) -> OpsRiskVerdict {
    OpsRiskVerdict {
        level: level.to_string(),
        explanation: "删除本地文件".to_string(),
        impact: "文件被删除，可从备份恢复".to_string(),
    }
}

fn event_recorder() -> (Arc<Mutex<Vec<(String, Value)>>>, OpsEventSink) {
    let events: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
    let events_clone = events.clone();
    let sink: OpsEventSink = Arc::new(move |name, payload| {
        events_clone
            .lock()
            .unwrap()
            .push((name.to_string(), payload));
    });
    (events, sink)
}

/// 轮询等待 ops_command_pending 事件并取出其 payload
async fn wait_pending_payload(events: &Arc<Mutex<Vec<(String, Value)>>>) -> Value {
    for _ in 0..100 {
        let found = events
            .lock()
            .unwrap()
            .iter()
            .find(|(n, _)| n == OPS_EVENT_PENDING)
            .map(|(_, p)| p.clone());
        if let Some(p) = found {
            return p;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("应推送待确认事件");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_mutation_below_threshold_executes_directly() {
    let dir = std::env::temp_dir().join(format!("ops-local-{}", uuid::Uuid::new_v4()));
    let (events, sink) = event_recorder();
    let (deps, _, audit_mapper) = test_deps(&dir, &dir, Some(sink)).await;

    // 默认确认等级 low；safe 低于阈值 → 不确认直接执行
    let executed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let executed2 = executed.clone();
    let res = confirmed_local_mutation(
        &deps,
        "deleteFile /ws/a.txt",
        "delete file /ws/a.txt",
        &local_verdict("safe"),
        move || {
            executed2.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        },
        "deleteFile",
    );
    assert!(res.is_ok());
    assert!(executed.load(std::sync::atomic::Ordering::SeqCst));

    // 未推送 pending 事件
    assert!(!events
        .lock()
        .unwrap()
        .iter()
        .any(|(n, _)| n == OPS_EVENT_PENDING));

    // 审计 success / confirmed_by=auto / server_id=local
    let page = audit_mapper
        .select_page(&OpsAuditQueryFilter {
            page: 1,
            size: 10,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.records[0].status, "success");
    assert_eq!(page.records[0].confirmed_by.as_deref(), Some("auto"));
    assert_eq!(page.records[0].server_id, "local");
    assert_eq!(page.records[0].server_name, "本地");

    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_mutation_failure_audits_failed() {
    let dir = std::env::temp_dir().join(format!("ops-local-{}", uuid::Uuid::new_v4()));
    let (deps, _, audit_mapper) = test_deps(&dir, &dir, None).await;

    let res: Result<(), String> = confirmed_local_mutation(
        &deps,
        "setFileContent /ws/a.txt",
        "write file /ws/a.txt",
        &local_verdict("safe"),
        || Err("写入文件失败: 磁盘已满".to_string()),
        "setFileContent",
    );
    assert_eq!(res.unwrap_err(), "写入文件失败: 磁盘已满");

    let page = audit_mapper
        .select_page(&OpsAuditQueryFilter {
            page: 1,
            size: 10,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.records[0].status, "failed");
    assert_eq!(page.records[0].server_id, "local");

    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_mutation_executes_after_user_confirmation() {
    let dir = std::env::temp_dir().join(format!("ops-local-{}", uuid::Uuid::new_v4()));
    let (events, sink) = event_recorder();
    let (deps, _, audit_mapper) = test_deps(&dir, &dir, Some(sink)).await;

    // high >= 默认阈值 low → 需要人工确认
    let executed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let deps2 = deps.clone();
    let executed2 = executed.clone();
    let handle = tokio::spawn(async move {
        confirmed_local_mutation(
            &deps2,
            "deleteDirectory /ws/logs",
            "delete directory /ws/logs",
            &local_verdict("high"),
            move || {
                executed2.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            },
            "deleteDirectory",
        )
    });

    // pending payload 结构与远程版一致：serverIds=["local"]、serverNames=["本地"]
    let payload = wait_pending_payload(&events).await;
    assert_eq!(payload["serverIds"], serde_json::json!(["local"]));
    assert_eq!(payload["serverNames"], serde_json::json!(["本地"]));
    assert_eq!(payload["command"], "deleteDirectory /ws/logs");
    assert_eq!(payload["risk"], "high");
    let message_id = payload["messageId"].as_str().unwrap().to_string();

    // 确认前闭包未执行
    assert!(!executed.load(std::sync::atomic::Ordering::SeqCst));

    assert!(deps.confirm_manager.resolve(&message_id, true, None));
    let res = handle.await.unwrap();
    assert!(res.is_ok());
    assert!(executed.load(std::sync::atomic::Ordering::SeqCst));

    // confirmed 事件已推送
    assert!(events
        .lock()
        .unwrap()
        .iter()
        .any(|(n, _)| n == OPS_EVENT_CONFIRMED));

    // 审计 success / confirmed_by=user
    let page = audit_mapper
        .select_page(&OpsAuditQueryFilter {
            page: 1,
            size: 10,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.records[0].status, "success");
    assert_eq!(page.records[0].confirmed_by.as_deref(), Some("user"));
    assert_eq!(page.records[0].server_id, "local");

    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_mutation_cancelled_blocks_execution_and_audits_cancelled() {
    let dir = std::env::temp_dir().join(format!("ops-local-{}", uuid::Uuid::new_v4()));
    let (events, sink) = event_recorder();
    let (deps, _, audit_mapper) = test_deps(&dir, &dir, Some(sink)).await;

    let executed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let deps2 = deps.clone();
    let executed2 = executed.clone();
    let handle = tokio::spawn(async move {
        confirmed_local_mutation(
            &deps2,
            "deleteFile /ws/a.txt",
            "delete file /ws/a.txt",
            &local_verdict("high"),
            move || {
                executed2.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            },
            "deleteFile",
        )
    });

    let payload = wait_pending_payload(&events).await;
    let message_id = payload["messageId"].as_str().unwrap().to_string();
    assert!(deps
        .confirm_manager
        .resolve(&message_id, false, Some("路径有误".to_string())));

    let res: Result<(), String> = handle.await.unwrap();
    let err = res.unwrap_err();
    assert!(err.contains("路径有误"), "unexpected: {}", err);
    // 取消后闭包不执行（不产生任何变更与备份）
    assert!(!executed.load(std::sync::atomic::Ordering::SeqCst));

    // cancelled 事件已推送
    assert!(events
        .lock()
        .unwrap()
        .iter()
        .any(|(n, _)| n == OPS_EVENT_CANCELLED));

    // 审计 cancelled / 无确认人，output 记录取消原因
    let page = audit_mapper
        .select_page(&OpsAuditQueryFilter {
            page: 1,
            size: 10,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.records[0].status, "cancelled");
    assert_eq!(page.records[0].confirmed_by, None);
    assert!(page.records[0]
        .output
        .as_deref()
        .unwrap_or("")
        .contains("路径有误"));
    assert_eq!(page.records[0].server_id, "local");

    std::fs::remove_dir_all(&dir).ok();
}

// ─── 「阈值 或 ask」一次确认：ask 配置在阈值不命中时仍触发一次确认 ───

/// tool_ask_confirmed：读取用户对工具配置的「每次询问」原始值
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tool_ask_confirmed_reads_user_config() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, _, _) = test_deps(&dir, &dir, None).await;

    // 未配置 → false
    assert!(!deps.tool_ask_confirmed("execCommand"));

    // 配置为 ask（前端词表 ask / 旧词表 ASK 均命中）→ true
    deps.system_config_mapper
        .insert(&crab_storage::SystemConfigPo {
            id: "t1".to_string(),
            config_key: "toolPermissions".to_string(),
            config_value: Some(r#"{"execCommand":"ask"}"#.to_string()),
            config_desc: None,
            create_time: None,
            update_time: None,
        })
        .await
        .unwrap();
    assert!(deps.tool_ask_confirmed("execCommand"));

    // 配置为 run → false
    deps.system_config_mapper
        .delete_by_key("toolPermissions")
        .await
        .unwrap();
    deps.system_config_mapper
        .insert(&crab_storage::SystemConfigPo {
            id: "t2".to_string(),
            config_key: "toolPermissions".to_string(),
            config_value: Some(r#"{"execCommand":"run"}"#.to_string()),
            config_desc: None,
            create_time: None,
            update_time: None,
        })
        .await
        .unwrap();
    assert!(!deps.tool_ask_confirmed("execCommand"));

    std::fs::remove_dir_all(&dir).ok();
}

/// 确认执行等级为 auto（阈值不确认）但工具配置「每次询问」→ 仍确认一次（或关系）
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_mutation_ask_triggers_confirmation_when_confirm_level_auto() {
    let dir = std::env::temp_dir().join(format!("ops-local-{}", uuid::Uuid::new_v4()));
    let (events, sink) = event_recorder();
    let (deps, _, audit_mapper) = test_deps(&dir, &dir, Some(sink)).await;

    // 确认执行等级 auto（任何风险都不按阈值确认）
    deps.system_config_mapper
        .insert(&crab_storage::SystemConfigPo {
            id: "c1".to_string(),
            config_key: "opsScriptConfirmLevel".to_string(),
            config_value: Some("auto".to_string()),
            config_desc: None,
            create_time: None,
            update_time: None,
        })
        .await
        .unwrap();
    // 用户对 deleteFile 配置「每次询问」
    deps.system_config_mapper
        .insert(&crab_storage::SystemConfigPo {
            id: "c2".to_string(),
            config_key: "toolPermissions".to_string(),
            config_value: Some(r#"{"deleteFile":"ask"}"#.to_string()),
            config_desc: None,
            create_time: None,
            update_time: None,
        })
        .await
        .unwrap();

    // safe 低于阈值，但 ask 命中 → 仍需人工确认一次
    let executed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let deps2 = deps.clone();
    let executed2 = executed.clone();
    let handle = tokio::spawn(async move {
        confirmed_local_mutation(
            &deps2,
            "deleteFile /ws/a.txt",
            "delete file /ws/a.txt",
            &local_verdict("safe"),
            move || {
                executed2.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            },
            "deleteFile",
        )
    });

    let payload = wait_pending_payload(&events).await;
    assert_eq!(payload["command"], "deleteFile /ws/a.txt");
    assert_eq!(payload["risk"], "safe");
    let message_id = payload["messageId"].as_str().unwrap().to_string();

    // 确认前闭包未执行
    assert!(!executed.load(std::sync::atomic::Ordering::SeqCst));

    assert!(deps.confirm_manager.resolve(&message_id, true, None));
    let res = handle.await.unwrap();
    assert!(res.is_ok());
    assert!(executed.load(std::sync::atomic::Ordering::SeqCst));

    // 审计 success / confirmed_by=user（ask 命中确认，确认人为 user）
    let page = audit_mapper
        .select_page(&OpsAuditQueryFilter {
            page: 1,
            size: 10,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.records[0].status, "success");
    assert_eq!(page.records[0].confirmed_by.as_deref(), Some("user"));

    std::fs::remove_dir_all(&dir).ok();
}

// ─── 脚本执行工具确认等级门槛（直接执行=自动 / 每次询问=按等级） ─────

/// 脚本执行工具「每次询问 + 确认等级」按等级门槛生效：
/// ask+medium 时，低危（low < medium）自动执行，中危及以上才确认
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn script_exec_ask_threshold_gates_confirmation() {
    let dir = std::env::temp_dir().join(format!("ops-scriptexec-{}", uuid::Uuid::new_v4()));
    let (events, sink) = event_recorder();
    let (deps, _, _) = test_deps(&dir, &dir, Some(sink)).await;

    // 每次询问 + 确认等级 medium（复合格式）
    deps.system_config_mapper
        .insert(&crab_storage::SystemConfigPo {
            id: "s1".to_string(),
            config_key: "toolPermissions".to_string(),
            config_value: Some(
                r#"{"runCommand":{"permission":"ask","confirmLevel":"medium"}}"#.to_string(),
            ),
            config_desc: None,
            create_time: None,
            update_time: None,
        })
        .await
        .unwrap();

    // 低危（low < medium）→ 自动执行，不确认
    let executed_low = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let executed_low2 = executed_low.clone();
    let res = confirmed_local_mutation(
        &deps,
        "runCommand echo hi",
        "执行本地命令",
        &local_verdict("low"),
        move || {
            executed_low2.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        },
        "runCommand",
    );
    assert!(res.is_ok());
    assert!(executed_low.load(std::sync::atomic::Ordering::SeqCst));
    assert!(!events
        .lock()
        .unwrap()
        .iter()
        .any(|(n, _)| n == OPS_EVENT_PENDING));

    // 高危（high >= medium）→ 需人工确认，确认前不执行
    let executed_high = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let deps2 = deps.clone();
    let executed_high2 = executed_high.clone();
    let handle = tokio::spawn(async move {
        confirmed_local_mutation(
            &deps2,
            "runCommand rm -rf /tmp/x",
            "执行本地命令",
            &local_verdict("high"),
            move || {
                executed_high2.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            },
            "runCommand",
        )
    });

    let payload = wait_pending_payload(&events).await;
    assert_eq!(payload["command"], "runCommand rm -rf /tmp/x");
    assert_eq!(payload["risk"], "high");
    let message_id = payload["messageId"].as_str().unwrap().to_string();
    assert!(!executed_high.load(std::sync::atomic::Ordering::SeqCst));

    assert!(deps.confirm_manager.resolve(&message_id, true, None));
    let res = handle.await.unwrap();
    assert!(res.is_ok());
    assert!(executed_high.load(std::sync::atomic::Ordering::SeqCst));

    std::fs::remove_dir_all(&dir).ok();
}

/// 脚本执行工具「直接执行」→ 自动执行，不确认（即使 critical 也不确认）
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn script_exec_run_direct_auto_executes() {
    let dir = std::env::temp_dir().join(format!("ops-scriptexec-{}", uuid::Uuid::new_v4()));
    let (events, sink) = event_recorder();
    let (deps, _, _) = test_deps(&dir, &dir, Some(sink)).await;

    // 直接执行（run）：任何风险等级均自动执行，不确认
    deps.system_config_mapper
        .insert(&crab_storage::SystemConfigPo {
            id: "s1".to_string(),
            config_key: "toolPermissions".to_string(),
            config_value: Some(r#"{"runCommand":"run"}"#.to_string()),
            config_desc: None,
            create_time: None,
            update_time: None,
        })
        .await
        .unwrap();

    let executed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let executed2 = executed.clone();
    let res = confirmed_local_mutation(
        &deps,
        "runCommand rm -rf /tmp/x",
        "执行本地命令",
        &local_verdict("critical"),
        move || {
            executed2.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        },
        "runCommand",
    );
    assert!(res.is_ok());
    assert!(executed.load(std::sync::atomic::Ordering::SeqCst));
    assert!(!events
        .lock()
        .unwrap()
        .iter()
        .any(|(n, _)| n == OPS_EVENT_PENDING));

    std::fs::remove_dir_all(&dir).ok();
}

// ─── 会话绑定白名单：server / monitor / file 查询类工具 ────

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn server_handler_rejects_unbound_server() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, server_mapper, _) = test_deps(&dir, &dir, None).await;
    server_mapper
        .insert(&server_po("srv-1", "web-01", "online", ""))
        .await
        .unwrap();
    server_mapper
        .insert(&server_po("srv-2", "db-01", "online", ""))
        .await
        .unwrap();
    deps.set_context(
        Some("q1".to_string()),
        "agent",
        Some(allowed_set(&["srv-1"])),
        None,
    );

    let handler = TauriOpsServerHandler::new(deps.clone());
    let err = handler.get_server("srv-2").unwrap_err();
    assert!(err.contains("未绑定到当前会话"));
    let err = handler
        .update_server("srv-2", serde_json::json!({"name": "x"}))
        .unwrap_err();
    assert!(err.contains("未绑定到当前会话"));
    let err = handler.remove_server("srv-2").unwrap_err();
    assert!(err.contains("未绑定到当前会话"));
    let err = handler.test_connection("srv-2").unwrap_err();
    assert!(err.contains("未绑定到当前会话"));

    // 绑定服务器正常放行
    assert!(handler.get_server("srv-1").unwrap().is_some());
    handler
        .update_server("srv-1", serde_json::json!({"name": "web-01-renamed"}))
        .unwrap();

    deps.clear_context_if("q1");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn monitor_handler_rejects_unbound_server() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, server_mapper, _) = test_deps(&dir, &dir, None).await;
    server_mapper
        .insert(&server_po("srv-1", "web-01", "online", ""))
        .await
        .unwrap();
    server_mapper
        .insert(&server_po("srv-2", "db-01", "online", ""))
        .await
        .unwrap();
    deps.set_context(
        Some("q1".to_string()),
        "agent",
        Some(allowed_set(&["srv-1"])),
        None,
    );

    let handler = TauriOpsMonitorHandler::new(deps.clone());
    let err = handler.query_metrics("srv-2", 30).unwrap_err();
    assert!(err.contains("未绑定到当前会话"));
    let err = handler
        .report_alert("srv-2", "warning", "cpu 过高")
        .unwrap_err();
    assert!(err.contains("未绑定到当前会话"));
    let err = handler
        .list_alerts(Some("srv-2"), None, None, false)
        .unwrap_err();
    assert!(err.contains("未绑定到当前会话"));

    deps.clear_context_if("q1");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn list_alerts_filters_by_source() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, server_mapper, _) = test_deps(&dir, &dir, None).await;
    server_mapper
        .insert(&server_po("srv-1", "web-01", "online", ""))
        .await
        .unwrap();

    let handler = TauriOpsMonitorHandler::new(deps.clone());
    handler.report_alert("srv-1", "warning", "cpu 过高").unwrap();

    // 非法来源参数直接报错
    let err = handler
        .list_alerts(None, Some("host"), None, false)
        .unwrap_err();
    assert!(err.contains("source 参数非法"));

    // 未注入数据源依赖时全部归为服务器告警：datasource 来源无匹配，不传/server 查全部
    assert!(handler
        .list_alerts(None, Some("datasource"), None, false)
        .unwrap()
        .is_empty());
    let all = handler.list_alerts(None, None, None, false).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].source.as_deref(), Some("server"));
    assert_eq!(all[0].server_name.as_deref(), Some("web-01"));
    assert_eq!(
        handler
            .list_alerts(None, Some("server"), None, false)
            .unwrap()
            .len(),
        1
    );

    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn query_logs_rejects_unbound_server() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, server_mapper, _) = test_deps(&dir, &dir, None).await;
    server_mapper
        .insert(&server_po("srv-1", "web-01", "online", ""))
        .await
        .unwrap();
    server_mapper
        .insert(&server_po("srv-2", "db-01", "online", ""))
        .await
        .unwrap();
    deps.set_context(
        Some("q1".to_string()),
        "agent",
        Some(allowed_set(&["srv-1"])),
        None,
    );

    let handler = TauriOpsFileHandler::new(deps.clone());
    let err = handler
        .query_logs("srv-2", "/var/log/syslog", None, None)
        .unwrap_err();
    assert!(err.contains("未绑定到当前会话"));

    deps.clear_context_if("q1");
    std::fs::remove_dir_all(&dir).ok();
}
