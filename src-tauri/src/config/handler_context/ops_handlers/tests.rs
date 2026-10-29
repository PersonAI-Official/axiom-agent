use std::collections::HashSet;
use std::sync::Arc;

use crab_storage::{
    DbPool, EventRecordMapperImpl, OpsAlertMapperImpl, OpsAuditLogMapperImpl, OpsAuditQueryFilter,
    ObsSourceMapperImpl, OpsServerMapperImpl, OpsServerMetricMapperImpl, OpsServerPo,
    SystemConfigMapperImpl, SystemConfigPo,
};

use super::*;
use crate::config::ssh_connection_pool::SshConnectionPool;
use crab_chatagent::handler::MAX_BATCH_TEST_SERVERS;

const OPS_DDL: &str = r#"
    CREATE TABLE IF NOT EXISTS `ops_obs_source` (
        `id` INTEGER PRIMARY KEY AUTOINCREMENT,
        `code` TEXT NOT NULL,
        `kind` TEXT NOT NULL,
        `name` TEXT NOT NULL DEFAULT '',
        `tags` TEXT NOT NULL DEFAULT '',
        `api_type` TEXT NOT NULL DEFAULT 'prometheus',
        `base_url` TEXT NOT NULL DEFAULT '',
        `series_path` TEXT NOT NULL DEFAULT '',
        `tag_queries` TEXT NOT NULL DEFAULT '',
        `auth_scheme` TEXT NOT NULL DEFAULT 'bearer',
        `token` TEXT NOT NULL DEFAULT '',
        `allowlist` TEXT NOT NULL DEFAULT '',
        `allow_intranet` INTEGER NOT NULL DEFAULT 1,
        `remark` TEXT NOT NULL DEFAULT '',
        `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
        `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
    );
    CREATE UNIQUE INDEX IF NOT EXISTS `uq_obs_source_kind_code` ON `ops_obs_source` (`kind`, lower(trim(`code`)));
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
        `metric_source` VARCHAR(20) NOT NULL DEFAULT 'ssh',
        `metric_instance` VARCHAR(500) NOT NULL DEFAULT '',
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
        `analyze_quest_id` VARCHAR(60),
        `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
        `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
        `resolved_at` DATETIME,
        `entity_type` VARCHAR(20) NOT NULL DEFAULT 'server',
        `entity_id` VARCHAR(60) NOT NULL DEFAULT '',
        `rule_key` VARCHAR(120) NOT NULL DEFAULT ''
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

/// 测试用：向可观测源表写入一条记录（默认编码 default；token 以密文落库，与保存路径一致）
#[allow(clippy::too_many_arguments)]
async fn seed_obs_source(
    deps: &OpsSharedDeps,
    data_dir: &std::path::Path,
    kind: &str,
    code: &str,
    base_url: &str,
    api_type: &str,
    series_path: &str,
    allowlist: &str,
    tag_queries: &str,
    token_plain: &str,
) {
    let token = if token_plain.is_empty() {
        String::new()
    } else {
        crate::config::credential_crypto::encrypt(data_dir, token_plain).expect("加密 token")
    };
    deps.obs_source_mapper
        .insert(&crab_storage::ObsSourcePo {
            id: 0,
            code: code.to_string(),
            kind: kind.to_string(),
            name: format!("测试源 {code}"),
            tags: "测试".to_string(),
            api_type: api_type.to_string(),
            base_url: base_url.to_string(),
            series_path: series_path.to_string(),
            tag_queries: tag_queries.to_string(),
            auth_scheme: "bearer".to_string(),
            token,
            allowlist: allowlist.to_string(),
            allow_intranet: true,
            remark: String::new(),
            create_time: None,
            update_time: None,
        })
        .await
        .expect("写入测试可观测源");
}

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
    let obs_source_mapper: Arc<dyn crab_storage::ObsSourceMapper> =
        Arc::new(ObsSourceMapperImpl::new(db.clone()));

    let ssh_pool = Arc::new(SshConnectionPool::new(
        ops_server_mapper.clone(),
        // 与生产同布局（`AppState` 用 `data_dir/known_hosts`）；`data_dir` 每个测试都带 uuid，
        // 不再用固定的 `temp_dir/ops-test-known_hosts`（那是跨测试/跨进程共享的可变状态）
        data_dir.join("known_hosts"),
        data_dir.to_path_buf(),
    ));
    let deps = Arc::new(OpsSharedDeps::new(
        ssh_pool,
        ops_server_mapper.clone(),
        ops_server_metric_mapper,
        ops_alert_mapper,
        ops_audit_log_mapper.clone(),
        system_config_mapper,
        obs_source_mapper,
        Arc::new(crab_storage::SecretKeyMapperImpl::new(db.clone())),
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
        // 已废弃：两列仅为兼容保留（外部源不参与采集），测试替身写中性空值
        metric_source: String::new(),
        metric_instance: String::new(),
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
async fn list_servers_not_filtered_by_whitelist() {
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

    // 白名单会话（如 agent-report 告警处理）：服务器资产列表不做白名单过滤，返回全部服务器
    deps.set_context(
        Some("q1".to_string()),
        "agent-report",
        Some(allowed_set(&["srv-1"])),
        None,
    );
    let handler = TauriOpsServerHandler::new(deps.clone());
    assert_eq!(handler.list_servers(None, None).unwrap().len(), 2);

    // 空白名单（会话未绑定服务器）：同样返回全部
    deps.set_context(
        Some("q1".to_string()),
        "agent-report",
        Some(HashSet::new()),
        None,
    );
    let handler = TauriOpsServerHandler::new(deps.clone());
    assert_eq!(handler.list_servers(None, None).unwrap().len(), 2);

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
    let (deps, server_mapper, audit_mapper) = test_deps(&dir, &dir, None).await;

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

    // 自动执行（交互式 agent 的确认由引擎权限卡承担，handler 不再二次确认），SSH 失败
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

    // 注册表状态 failed
    let holder = deps.executor_registry.get(&vo.executor_id).unwrap();
    assert_eq!(holder.lock().unwrap().status, "failed");

    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn exec_command_background_returns_immediately_and_records_final_result() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, server_mapper, audit_mapper) = test_deps(&dir, &dir, None).await;

    // 不可达服务器（127.0.0.1:1）：后台 SSH 连接快速失败，可观察终态落库
    let mut srv = server_po("srv-1", "web-01", "online", "");
    srv.host = "127.0.0.1".to_string();
    srv.port = 1;
    server_mapper.insert(&srv).await.unwrap();

    let handler = TauriOpsExecHandler::new(deps.clone());
    let vo = handler
        .exec_command(crab_chatagent::handler::OpsExecRequestDto {
            server_ids: vec!["srv-1".to_string()],
            command: "df -h".to_string(),
            intent: "查看磁盘".to_string(),
            timeout_sec: Some(600),
            background: true,
            ..Default::default()
        })
        .unwrap();

    // 受理即返回 running，不等前台预算（timeout_sec=600 不生效）
    assert_eq!(vo.status, "running");
    assert!(vo.message.unwrap().contains("后台"));
    let holder = deps.executor_registry.get(&vo.executor_id).unwrap();
    assert_eq!(holder.lock().unwrap().status, "running");

    // 轮询等待后台任务到终态：SSH 失败后注册表与审计记录真实结果
    let executor_id = vo.executor_id;
    let registry = deps.executor_registry.clone();
    let mut terminal = String::new();
    for _ in 0..150 {
        {
            let holder = registry.get(&executor_id).unwrap();
            let status = holder.lock().unwrap().status.clone();
            if status != "running" && status != "pending" {
                terminal = status;
                break;
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(terminal, "failed");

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

    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn exec_command_high_rejected_in_agent_report_when_no_auto_handle() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, server_mapper, audit_mapper) = test_deps(&dir, &dir, None).await;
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
    assert!(handler.download_remote_file("srv-1", "etc/app.conf").is_err());
    assert!(handler
        .download_remote_file("srv-1", "/etc/a; rm -rf /")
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_mutation_below_threshold_executes_directly() {
    let dir = std::env::temp_dir().join(format!("ops-local-{}", uuid::Uuid::new_v4()));
    let (deps, _, audit_mapper) = test_deps(&dir, &dir, None).await;

    // 交互式 agent 下 gate 工具的确认由引擎权限卡承担，handler 不再确认，直接执行
    let executed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let executed2 = executed.clone();
    let res = confirmed_local_mutation(
        &deps,
        "localDeleteFile /ws/a.txt",
        "delete file /ws/a.txt",
        &local_verdict("safe"),
        move || {
            executed2.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        },
        "localDeleteFile",
    );
    assert!(res.is_ok());
    assert!(executed.load(std::sync::atomic::Ordering::SeqCst));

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
        "localSetFileContent /ws/a.txt",
        "write file /ws/a.txt",
        &local_verdict("safe"),
        || Err("写入文件失败: 磁盘已满".to_string()),
        "localSetFileContent",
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

// ─── tool_ask_confirmed：读取用户对工具配置的「每次询问」原始值 ───

/// tool_ask_confirmed：读取用户对工具配置的「每次询问」原始值
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tool_ask_confirmed_reads_user_config() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, _, _) = test_deps(&dir, &dir, None).await;

    // 未配置 → false
    assert!(!deps.tool_ask_confirmed("remoteRunCommand"));

    // 配置为 ask（前端词表 ask / 旧词表 ASK 均命中）→ true
    deps.system_config_mapper
        .insert(&crab_storage::SystemConfigPo {
            id: "t1".to_string(),
            config_key: "toolPermissions".to_string(),
            config_value: Some(r#"{"remoteRunCommand":"ask"}"#.to_string()),
            config_desc: None,
            create_time: None,
            update_time: None,
        })
        .await
        .unwrap();
    assert!(deps.tool_ask_confirmed("remoteRunCommand"));

    // 配置为 run → false
    deps.system_config_mapper
        .delete_by_key("toolPermissions")
        .await
        .unwrap();
    deps.system_config_mapper
        .insert(&crab_storage::SystemConfigPo {
            id: "t2".to_string(),
            config_key: "toolPermissions".to_string(),
            config_value: Some(r#"{"remoteRunCommand":"run"}"#.to_string()),
            config_desc: None,
            create_time: None,
            update_time: None,
        })
        .await
        .unwrap();
    assert!(!deps.tool_ask_confirmed("remoteRunCommand"));

    std::fs::remove_dir_all(&dir).ok();
}

/// 交互式 agent 下 gate 工具的确认已由引擎权限卡承担：即使配置了「每次询问」，
/// handler 层 needs_confirm 恒 false，直接执行且 confirmed_by=auto
/// （用户确认/取消发生在引擎权限挂起/恢复，见 HashMapPermissionChecker::decide_with_params）
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_mutation_ask_with_auto_level_auto_executes() {
    let dir = std::env::temp_dir().join(format!("ops-local-{}", uuid::Uuid::new_v4()));
    let (deps, _, audit_mapper) = test_deps(&dir, &dir, None).await;

    // 用户对 localDeleteFile 配置「每次询问」（裸字符串，无 per-tool confirmLevel）
    deps.system_config_mapper
        .insert(&crab_storage::SystemConfigPo {
            id: "c2".to_string(),
            config_key: "toolPermissions".to_string(),
            config_value: Some(r#"{"localDeleteFile":"ask"}"#.to_string()),
            config_desc: None,
            create_time: None,
            update_time: None,
        })
        .await
        .unwrap();

    // 交互式 agent（test_deps 默认上下文 operator=agent）→ handler 不确认，直接执行
    let executed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let executed2 = executed.clone();
    let res = confirmed_local_mutation(
        &deps,
        "localDeleteFile /ws/a.txt",
        "delete file /ws/a.txt",
        &local_verdict("safe"),
        move || {
            executed2.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        },
        "localDeleteFile",
    );
    assert!(res.is_ok());
    assert!(executed.load(std::sync::atomic::Ordering::SeqCst));

    // 审计 success / confirmed_by=auto（未经过人工确认）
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

    std::fs::remove_dir_all(&dir).ok();
}

// ─── 脚本执行工具确认等级门槛（直接执行=自动 / 每次询问=按等级） ─────

/// 非交互流程（agent-cron）命中确认阈值直接拒绝：
/// 「每次询问 + 确认等级 medium」时，低危（low < medium）自动执行，
/// 高危（high >= medium）无人可确认 → 写 blocked 审计并返回 Err，闭包不执行
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn script_exec_ask_threshold_gates_confirmation() {
    let dir = std::env::temp_dir().join(format!("ops-scriptexec-{}", uuid::Uuid::new_v4()));
    let (deps, _, audit_mapper) = test_deps(&dir, &dir, None).await;

    // 非交互流程上下文（定时巡检）
    deps.set_context(Some("q1".to_string()), "agent-cron", None, None);

    // 每次询问 + 确认等级 medium（复合格式）
    deps.system_config_mapper
        .insert(&crab_storage::SystemConfigPo {
            id: "s1".to_string(),
            config_key: "toolPermissions".to_string(),
            config_value: Some(
                r#"{"localRunCommand":{"permission":"ask","confirmLevel":"medium"}}"#.to_string(),
            ),
            config_desc: None,
            create_time: None,
            update_time: None,
        })
        .await
        .unwrap();

    // 低危（low < medium）→ 自动执行
    let executed_low = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let executed_low2 = executed_low.clone();
    let res = confirmed_local_mutation(
        &deps,
        "localRunCommand echo hi",
        "执行本地命令",
        &local_verdict("low"),
        move || {
            executed_low2.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        },
        "localRunCommand",
    );
    assert!(res.is_ok());
    assert!(executed_low.load(std::sync::atomic::Ordering::SeqCst));

    // 高危（high >= medium）→ 无人值守直接拒绝，闭包不执行
    let executed_high = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let executed_high2 = executed_high.clone();
    let res: Result<(), String> = confirmed_local_mutation(
        &deps,
        "localRunCommand rm -rf /tmp/x",
        "执行本地命令",
        &local_verdict("high"),
        move || {
            executed_high2.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        },
        "localRunCommand",
    );
    let err = res.unwrap_err();
    assert!(err.contains("需人工确认"), "unexpected: {}", err);
    assert!(!executed_high.load(std::sync::atomic::Ordering::SeqCst));

    // 审计：success(low) + blocked(high)
    let page = audit_mapper
        .select_page(&OpsAuditQueryFilter {
            page: 1,
            size: 10,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(page.total, 2);
    let blocked = page
        .records
        .iter()
        .find(|r| r.status == "blocked")
        .expect("应有 blocked 审计");
    assert_eq!(blocked.risk, "high");
    assert_eq!(blocked.command, "localRunCommand rm -rf /tmp/x");
    assert_eq!(blocked.confirmed_by, None);
    assert!(blocked
        .output
        .as_deref()
        .unwrap_or("")
        .contains("需人工确认"));

    deps.clear_context_if("q1");
    std::fs::remove_dir_all(&dir).ok();
}

/// 交互式 agent 下 gate 工具任何风险等级（含 critical）都直接执行：
/// 确认由引擎权限卡承担，handler 层不再二次确认
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn script_exec_run_direct_auto_executes() {
    let dir = std::env::temp_dir().join(format!("ops-scriptexec-{}", uuid::Uuid::new_v4()));
    let (deps, _, _) = test_deps(&dir, &dir, None).await;

    // 直接执行（run）：任何风险等级均自动执行，不确认
    deps.system_config_mapper
        .insert(&crab_storage::SystemConfigPo {
            id: "s1".to_string(),
            config_key: "toolPermissions".to_string(),
            config_value: Some(r#"{"localRunCommand":"run"}"#.to_string()),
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
        "localRunCommand rm -rf /tmp/x",
        "执行本地命令",
        &local_verdict("critical"),
        move || {
            executed2.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        },
        "localRunCommand",
    );
    assert!(res.is_ok());
    assert!(executed.load(std::sync::atomic::Ordering::SeqCst));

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
    // getServer / testServersConnection 不做白名单校验（updateServer / removeServer 仍校验）
    assert!(handler.get_server("srv-2").unwrap().is_some());
    // 批量连接测试按「服务器不存在」逐台失败返回，而非白名单拒绝（证明未走 authorize_server_id）
    let batch = handler.test_connections(&["ghost".to_string()]).unwrap();
    assert_eq!((batch.total, batch.failed_count), (1, 1));
    assert!(
        batch.results[0]
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("服务器不存在"),
        "连接测试不受会话绑定白名单限制：{:?}",
        batch.results[0].error
    );
    let err = handler
        .update_server("srv-2", serde_json::json!({"name": "x"}))
        .unwrap_err();
    assert!(err.contains("未绑定到当前会话"));
    let err = handler.remove_server("srv-2").unwrap_err();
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
async fn server_handler_batch_test_connections_validates_input_and_isolates_failures() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, server_mapper, _) = test_deps(&dir, &dir, None).await;
    server_mapper
        .insert(&server_po("srv-1", "web-01", "online", ""))
        .await
        .unwrap();

    let handler = TauriOpsServerHandler::new(deps.clone());
    // 空列表直接拒绝
    assert!(handler
        .test_connections(&[])
        .unwrap_err()
        .contains("不能为空"));
    // 超过单次上限直接拒绝（避免一次同步发起过多 SSH 连接）
    let too_many: Vec<String> = (0..=MAX_BATCH_TEST_SERVERS)
        .map(|index| format!("srv-{index}"))
        .collect();
    assert_eq!(too_many.len(), MAX_BATCH_TEST_SERVERS + 1);
    assert!(handler
        .test_connections(&too_many)
        .unwrap_err()
        .contains("最多测试"));
    // cap 按去重后长度判断：51 个重复 ID 去重后只剩 1 台，放行且只测一次
    // （用不存在的 ghost 保证不发起 SSH）
    let repeated = vec!["ghost".to_string(); MAX_BATCH_TEST_SERVERS + 1];
    let deduped = handler.test_connections(&repeated).unwrap();
    assert_eq!(
        (deduped.total, deduped.failed_count),
        (1, 1),
        "重复 ID 去重后只测一台"
    );
    // 不存在的服务器逐台失败返回（不发起连接），结果与入参顺序一致、其余项不受影响
    let vo = handler
        .test_connections(&["ghost-a".to_string(), "ghost-b".to_string()])
        .unwrap();
    assert_eq!((vo.total, vo.success_count, vo.failed_count), (2, 0, 2));
    assert!(vo.summary.contains("共 2 台"));
    assert_eq!(vo.results[0].server_id, "ghost-a");
    assert_eq!(vo.results[1].server_id, "ghost-b");
    assert!(vo
        .results
        .iter()
        .all(|item| !item.success && item.latency_ms.is_none() && item.error.is_some()));

    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn write_back_test_error_marks_server_offline() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, server_mapper, _) = test_deps(&dir, &dir, None).await;
    let mut po = server_po("srv-1", "web-01", "online", "");
    po.last_connected_at = Some("2026-01-01 00:00:00".to_string());
    server_mapper.insert(&po).await.unwrap();

    // 连接层报错（Err，非 ok=false）：状态由 online 回退为 offline
    write_back_test_error(&deps.ops_server_mapper, "srv-1").await;
    let after = server_mapper.get_by_id("srv-1").await.unwrap().unwrap();
    assert_eq!(after.status, "offline", "连接测试 Err 也要置离线");
    // last_connected_at 保留最近一次成功连接时间（mapper 传 None 不覆写该列，
    // 与既有 ok=false 分支一致）
    assert_eq!(
        after.last_connected_at.as_deref(),
        Some("2026-01-01 00:00:00"),
        "离线不清空最近连接时间"
    );

    // 资产不存在时不 panic（UPDATE 影响 0 行）
    write_back_test_error(&deps.ops_server_mapper, "ghost").await;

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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn upload_remote_file_validates_inputs() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, server_mapper, _) = test_deps(&dir, &dir, None).await;
    server_mapper
        .insert(&server_po("srv-1", "web-01", "online", ""))
        .await
        .unwrap();
    deps.set_context(
        Some("q1".to_string()),
        "agent",
        Some(allowed_set(&["srv-1"])),
        None,
    );

    let handler = TauriOpsFileHandler::new(deps.clone());
    let local = dir.join("pkg.tar.gz");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(&local, b"payload").unwrap();

    // 远程路径必须绝对路径（不进入绑定校验/审计）
    let err = handler
        .upload_remote_file("srv-1", &local.to_string_lossy(), "relative/pkg.tar.gz", "部署")
        .unwrap_err();
    assert!(err.contains("绝对路径"), "实际报错: {err}");

    // 目标服务器未绑定到当前会话
    let err = handler
        .upload_remote_file("srv-2", &local.to_string_lossy(), "/opt/pkg.tar.gz", "部署")
        .unwrap_err();
    assert!(err.contains("未绑定到当前会话"), "实际报错: {err}");

    // 本地源文件不存在
    let err = handler
        .upload_remote_file("srv-1", &dir.join("no-such-file.bin").to_string_lossy(), "/opt/pkg.tar.gz", "部署")
        .unwrap_err();
    assert!(err.contains("本地文件不存在"), "实际报错: {err}");

    // 本地路径是目录
    let err = handler
        .upload_remote_file("srv-1", &dir.to_string_lossy(), "/opt/pkg.tar.gz", "部署")
        .unwrap_err();
    assert!(err.contains("本地路径不是文件"), "实际报错: {err}");

    deps.clear_context_if("q1");
    std::fs::remove_dir_all(&dir).ok();
}

// ─── 内部确认工具清单（AGENT_GATE_TOOLS）注册断言 ────────────

#[test]
fn agent_gate_tools_registers_file_write_tools() {
    // 文件操作工具改造：新工具名注册进 gate 清单，旧工具名移除
    for name in [
        "localCreateFile",
        "localEditFileByReplace",
        "remoteCreateFile",
        "remoteEditFileByReplace",
        "localSetFileContent",
        "remoteWriteFile",
        "remoteUploadFile",
    ] {
        assert!(
            AGENT_GATE_TOOLS.contains(&name),
            "AGENT_GATE_TOOLS 应包含 {}",
            name
        );
    }
    for name in ["writeFileRange", "replaceFileContent"] {
        assert!(
            !AGENT_GATE_TOOLS.contains(&name),
            "AGENT_GATE_TOOLS 不应再包含已删除的 {}",
            name
        );
    }
}

#[test]
fn migrate_tool_permissions_value_rewrites_legacy_keys() {
    // 旧 key：replaceFileContent → localEditFileByReplace（值保留）；writeFileRange 残留删除；
    // testConnection 更名为 testServersConnection（值保留）；其余原样
    let v = serde_json::json!({
        "replaceFileContent": {"permission": "ask", "confirmLevel": "high"},
        "writeFileRange": "ask",
        "testConnection": "ask",
        "localDeleteFile": "run"
    });
    let migrated = migrate_tool_permissions_value(v);
    assert_eq!(
        migrated.get("localEditFileByReplace").unwrap(),
        &serde_json::json!({"permission": "ask", "confirmLevel": "high"})
    );
    assert!(migrated.get("replaceFileContent").is_none());
    assert!(migrated.get("writeFileRange").is_none());
    assert_eq!(
        migrated.get("testServersConnection").unwrap(),
        &serde_json::json!("ask")
    );
    assert!(migrated.get("testConnection").is_none());
    assert_eq!(migrated.get("localDeleteFile").unwrap(), &serde_json::json!("run"));
    // 非对象输入原样返回
    assert_eq!(
        migrate_tool_permissions_value(serde_json::json!("not-an-object")),
        serde_json::json!("not-an-object")
    );
}


// ─── 可观测 / 采集切换（需求 3 / 4 / 8） ──────────────────────

/// 标签深钻：`/api/v1/labels` 响应 → 标签名列表
#[test]
fn parse_metric_label_names_from_prometheus_response() {
    use crate::commands::ops::parse_metric_label_names;

    // 标准 Prometheus 形状：{"status":"success","data":[...]}
    let names = parse_metric_label_names(
        r#"{"status":"success","data":["job","instance","__name__","instance","env",""]}"#,
    );
    assert_eq!(names, vec!["__name__", "env", "instance", "job"]);
    // 顶层数组与对象数组（{"name":..}）兼容
    let names = parse_metric_label_names(r#"["b","a"]"#);
    assert_eq!(names, vec!["a", "b"]);
    let names = parse_metric_label_names(r#"{"data":[{"name":"job"},{"label":"env"},{"x":1}]}"#);
    assert_eq!(names, vec!["env", "job"]);
    // 无法识别 / 非 JSON → 空列表（不编造）
    assert!(parse_metric_label_names(r#"{"status":"success"}"#).is_empty());
    assert!(parse_metric_label_names("boom").is_empty());
    assert!(parse_metric_label_names("").is_empty());
}

/// 标签深钻：`/api/v1/label/<name>/values` 响应 → 取值列表（去重、保留源顺序）
#[test]
fn parse_metric_label_values_dedupes_and_keeps_order() {
    use crate::commands::ops::parse_metric_label_values;

    let values = parse_metric_label_values(
        r#"{"status":"success","data":["prod","dev","prod"," staging ",""]}"#,
    );
    assert_eq!(values, vec!["prod", "dev", "staging"]);
    assert!(parse_metric_label_values("[]").is_empty());
    assert!(parse_metric_label_values("{bad json").is_empty());
}

/// 时间范围优先级：startMs/endMs 齐备时覆盖 lookbackMinutes（需求 5）
#[test]
fn trace_request_prefers_explicit_time_range_over_lookback() {
    use crate::commands::ops::{build_trace_request, OpsTraceSearchParams};

    let start_ms = 1_700_000_000_000u64;
    let end_ms = 1_700_000_600_000u64;
    let params = OpsTraceSearchParams {
        service: Some("checkout".into()),
        state: Some("error".into()),
        min_duration_ms: Some(500),
        limit: Some(5),
        // lookback 与显式范围同时给出：显式范围优先
        lookback_minutes: Some(1),
        start_ms: Some(start_ms),
        end_ms: Some(end_ms),
        ..Default::default()
    };
    let (url, method, headers, body) = build_trace_request("http://jaeger:16686/", &params).unwrap();
    assert_eq!(method, "get");
    assert!(headers.is_empty());
    assert!(body.is_none());
    assert!(url.starts_with("http://jaeger:16686/api/traces?"), "url={url}");
    // Jaeger 约定：微秒
    assert!(url.contains("start=1700000000000000"), "url={url}");
    assert!(url.contains("end=1700000600000000"), "url={url}");
    assert!(url.contains("service=checkout"));
    // Jaeger 的 minDuration 是 Go duration 字符串（本地真例 v1.76.0 实测：裸数字被拒
    // `400 time: missing unit in duration "500"`，`500ms` 正常返回）
    assert!(url.contains("minDuration=500ms"), "url={url}");
    // 反向守卫：不得再发裸毫秒/裸微秒（真例 400）
    assert!(!url.contains("minDuration=500000"), "url={url}");
    assert!(!url.contains("minDuration=500&"), "url={url}");
    assert!(url.contains("limit=5"));
    // state=error → tags={"error":"true"}（URL 编码）
    assert!(url.contains("tags=%7B%22error%22%3A%22true%22%7D"), "url={url}");

    // 二者不齐备（仅 end）→ 回退 lookback，不再使用显式值
    let params = OpsTraceSearchParams {
        service: Some("checkout".into()),
        lookback_minutes: Some(30),
        end_ms: Some(end_ms),
        ..Default::default()
    };
    let (url, _, _, _) = build_trace_request("http://jaeger:16686", &params).unwrap();
    assert!(!url.contains("end=1700000600000000"), "url={url}");

    // end <= start 视为无效范围 → 回退 lookback
    let params = OpsTraceSearchParams {
        service: Some("checkout".into()),
        lookback_minutes: Some(30),
        start_ms: Some(end_ms),
        end_ms: Some(start_ms),
        ..Default::default()
    };
    let (url, _, _, _) = build_trace_request("http://jaeger:16686", &params).unwrap();
    assert!(!url.contains("start=1700000600000000"), "url={url}");
}

/// 链路标准协议收敛：TraceID 精确查询不要求 service，缺 service 的条件查询报错（需求 4）
#[test]
fn trace_request_by_trace_id_without_service() {
    use crate::commands::ops::{build_trace_request, OpsTraceSearchParams};

    let params = OpsTraceSearchParams {
        trace_id: Some("abc123".into()),
        ..Default::default()
    };
    let (url, _, _, _) = build_trace_request("http://jaeger:16686", &params).unwrap();
    // 复数端点：本地真例 v1.76.0 上单数 `/api/trace/{id}` 返回 200 + text/html（SPA 首页 4490B），
    // 会被 `status != 200` 检查放行成 JSON 解析失败；`/api/traces/{id}` 返回 200 + application/json
    assert_eq!(url, "http://jaeger:16686/api/traces/abc123");
    assert!(!url.contains("/api/trace/"), "不得回退单数端点: {url}");

    let params = OpsTraceSearchParams {
        service: Some("   ".into()),
        ..Default::default()
    };
    let err = build_trace_request("http://jaeger:16686", &params).unwrap_err();
    assert!(format!("{err}").contains("服务名"), "实际报错: {err}");
}

/// 链路响应解析：识别 traces 数组 / 无法识别结构降级 raw / 非 JSON 降级 rawText
#[test]
fn parse_trace_query_response_shapes() {
    use crate::commands::ops::parse_trace_query_response;

    let v = parse_trace_query_response(r#"{"data":[{"traceID":"a"},{"traceID":"b"}]}"#);
    assert_eq!(v["count"], 2);
    assert_eq!(v["traces"][0]["traceID"], "a");
    assert_eq!(v["truncated"], false);

    let v = parse_trace_query_response(r#"[{"traceID":"a"}]"#);
    assert_eq!(v["count"], 1);

    let v = parse_trace_query_response(r#"{"status":"success"}"#);
    assert_eq!(v["raw"]["status"], "success");

    let v = parse_trace_query_response("<html>bad gateway</html>");
    assert_eq!(v["rawText"], "<html>bad gateway</html>");
}

/// 链路 state 过滤：error → error=true；success **显式拒绝**（Jaeger 只能按标签正向过滤，
/// 无法表达「非 error」，真例上 `tags={"error":"false"}` 只会返回空列表）；all/其他不下发 tags
#[test]
fn trace_request_state_error_true_and_rejects_success() {
    use crate::commands::ops::{build_trace_request, OpsTraceSearchParams};

    let build = |state: &str| {
        let params = OpsTraceSearchParams {
            service: Some("checkout".into()),
            state: Some(state.into()),
            ..Default::default()
        };
        build_trace_request("http://jaeger:16686", &params).unwrap().0
    };

    assert!(
        build("error").contains("tags=%7B%22error%22%3A%22true%22%7D"),
        "state=error 应下发 error=true"
    );
    // success → Validation 拒绝（不得下发 error=false：真例上只匹配显式打标 span → 空列表）
    for raw in ["success", " Success ", "SUCCESS"] {
        let params = OpsTraceSearchParams {
            service: Some("checkout".into()),
            state: Some(raw.into()),
            ..Default::default()
        };
        let msg = format!(
            "{}",
            build_trace_request("http://jaeger:16686", &params).unwrap_err()
        );
        assert!(
            msg.contains("不受支持") && msg.contains("state=error"),
            "{raw}: {msg}"
        );
    }
    for state in ["all", "unknown", ""] {
        assert!(
            !build(state).contains("tags="),
            "state={state} 不应下发 tags 过滤"
        );
    }
}

/// 链路输入健壮性：traceId 白名单校验、巨值限幅 + saturating 换算（不 panic）
#[test]
fn trace_request_validates_trace_id_and_saturates_huge_inputs() {
    use crate::commands::ops::{
        build_trace_request, OpsTraceSearchParams, MAX_TRACE_LOOKBACK_MINUTES,
        MAX_TRACE_MIN_DURATION_MS,
    };

    // 1) traceId 非法字符 → Validation，且不拼进 URL
    for bad in ["abc/../etc", "a b", "x?y=1", "trace#1", "中文"] {
        let params = OpsTraceSearchParams {
            trace_id: Some(bad.into()),
            ..Default::default()
        };
        let err = build_trace_request("http://jaeger:16686", &params).unwrap_err();
        assert!(
            format!("{err}").contains("traceId"),
            "非法 traceId {bad:?} 应报 traceId 校验错误，实际: {err}"
        );
    }
    // 合法字符（含 - _）正常，且拼接前编码
    let params = OpsTraceSearchParams {
        trace_id: Some("abc-123_XY".into()),
        ..Default::default()
    };
    let (url, _, _, _) = build_trace_request("http://jaeger:16686/", &params).unwrap();
    assert_eq!(url, "http://jaeger:16686/api/traces/abc-123_XY");
    assert!(!url.contains("/api/trace/"), "不得回退单数端点: {url}");

    // 2) 巨值不 panic：lookback 限幅 ≤1440 分钟、minDuration 限幅 ≤1 天
    let params = OpsTraceSearchParams {
        service: Some("svc".into()),
        lookback_minutes: Some(u64::MAX),
        min_duration_ms: Some(u64::MAX),
        ..Default::default()
    };
    let (url, _, _, _) = build_trace_request("http://jaeger:16686", &params).unwrap();
    let qs_raw = |key: &str| -> String {
        url.split(&format!("{key}="))
            .nth(1)
            .and_then(|rest| rest.split('&').next())
            .unwrap_or_else(|| panic!("URL 缺少 {key}: {url}"))
            .to_string()
    };
    let qs_num = |key: &str| -> u64 {
        qs_raw(key)
            .parse()
            .unwrap_or_else(|_| panic!("URL 的 {key} 不是纯数字: {url}"))
    };
    assert_eq!(qs_num("limit"), 15);
    // minDuration 是 **Go duration 字符串**（真例 v1.76.0：裸数字 400 `time: missing unit
    // in duration`），限幅 ≤1 天仍生效，但必须带 `ms` 单位
    assert_eq!(
        qs_raw("minDuration"),
        format!("{}ms", MAX_TRACE_MIN_DURATION_MS),
        "minDuration 应限幅到 1 天且带 Go 单位: {url}"
    );
    assert!(
        !qs_raw("minDuration").chars().all(|c| c.is_ascii_digit()),
        "不得回退裸数字 minDuration: {url}"
    );
    let span_us = qs_num("end") - qs_num("start");
    assert_eq!(
        span_us,
        MAX_TRACE_LOOKBACK_MINUTES.saturating_mul(60).saturating_mul(1_000_000),
        "lookback 应限幅到 1440 分钟: {url}"
    );

    // 3) start/end 巨值走 saturating_mul，不 panic
    let params = OpsTraceSearchParams {
        service: Some("svc".into()),
        start_ms: Some(u64::MAX - 1),
        end_ms: Some(u64::MAX),
        ..Default::default()
    };
    let (url, _, _, _) = build_trace_request("http://jaeger:16686", &params).unwrap();
    assert!(url.contains("start=") && url.contains("end="));
}

/// 标签缓存 TTL：新鲜缓存命中、过期缓存视为未命中（触发主动刷新）、旧格式安全降级
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn metric_tags_cache_respects_ttl() {
    use crate::commands::ops::{
        now_epoch_ms, read_metric_tags_cache, write_system_config, METRIC_TAG_CACHE_KEY,
        METRIC_TAG_CACHE_TTL_SECS,
    };

    let dir = std::env::temp_dir().join(format!("ops-tags-ttl-{}", uuid::Uuid::new_v4()));
    let (deps, _, _) = test_deps(&dir, &dir, None).await;
    let mapper: &dyn crab_storage::SystemConfigMapper = &*deps.system_config_mapper;

    // 未缓存 → None
    assert!(read_metric_tags_cache(mapper, "").await.is_none());

    let tags = r#"{"refreshedAt":"2026-10-20 17:00:00","labels":[{"name":"job","values":["node-exporter"]}]}"#;
    // 新鲜缓存 → 命中且字段反序列化正确
    let fresh = format!(r#"{{"cachedAtMs":{},"tags":{tags}}}"#, now_epoch_ms());
    write_system_config(mapper, METRIC_TAG_CACHE_KEY, &fresh)
        .await
        .unwrap();
    let cached = read_metric_tags_cache(mapper, "")
        .await
        .expect("新鲜缓存应命中");
    assert_eq!(cached.labels.len(), 1);
    assert_eq!(cached.labels[0].name, "job");
    assert_eq!(cached.labels[0].values, vec!["node-exporter".to_string()]);

    // 超出 TTL（TTL+1s）→ None（调用方据此主动刷新，不再永远读旧值）
    let expired_ms = now_epoch_ms()
        .saturating_sub(METRIC_TAG_CACHE_TTL_SECS.saturating_mul(1000).saturating_add(1000));
    let expired = format!(r#"{{"cachedAtMs":{expired_ms},"tags":{tags}}}"#);
    write_system_config(mapper, METRIC_TAG_CACHE_KEY, &expired)
        .await
        .unwrap();
    assert!(
        read_metric_tags_cache(mapper, "").await.is_none(),
        "过期缓存必须视为未命中"
    );

    // 旧格式（task-6 无 cachedAtMs）→ 安全降级为未命中，不 panic
    write_system_config(mapper, METRIC_TAG_CACHE_KEY, tags)
        .await
        .unwrap();
    assert!(read_metric_tags_cache(mapper, "").await.is_none());

    // 非法 JSON → 未命中
    write_system_config(mapper, METRIC_TAG_CACHE_KEY, "not-json")
        .await
        .unwrap();
    assert!(read_metric_tags_cache(mapper, "").await.is_none());
}

/// 可观测源保存请求：旧调用方携带的历史字段（apiType / requestTemplate / url）被 serde 忽略而不报错
#[test]
fn save_obs_source_request_tolerates_legacy_and_missing_fields() {
    use crate::commands::ops::SaveObsSourceRequest;

    // 最小载荷（code/kind 必填，其余缺省）
    let req: SaveObsSourceRequest =
        serde_json::from_str(r#"{"code":"prod","kind":"metric"}"#).unwrap();
    assert_eq!(req.code, "prod");
    assert!(req.id.is_none() && req.token.is_none() && req.base_url.is_empty());

    // 旧表单字段被忽略（无 deny_unknown_fields）
    let json = r#"{"code":"prod","kind":"metric","baseUrl":"http://p:9090","apiType":"prometheus","tagQueries":"up","requestTemplate":"{\"path\":\"/x\"}","url":"http://old"}"#;
    let req: SaveObsSourceRequest = serde_json::from_str(json).expect("旧字段不应解析失败");
    assert_eq!(req.api_type.as_deref(), Some("prometheus"));
    assert_eq!(req.tag_queries.as_deref(), Some("up"));
}

// ─── task-15：本地真实 HTTP 端到端（真实 TCP/HTTP 栈 + 真 Provider，零外网） ─────

/// 网关替身返回的真实业务封装信封（`series_path=data`）：
/// 第 2 条与第 1 条标签重复（验证去重）、第 3 条含 `__name__`（验证非 `__` 优先）
const GATEWAY_ENVELOPE: &str = r#"{"message":"success","code":0,"data":[
    {"metric":{"app":"web","job":"api","instance":"10.0.0.1:9100"},"values":[[1760000000,"1"]]},
    {"metric":{"app":"web","job":"api"},"values":[[1760000060,"1"]]},
    {"metric":{"__name__":"biz_metric","app":"web"},"values":[[1760000060,"1"]]}]}"#;

/// 本地封装网关替身：[`std::net::TcpListener`] 绑 `127.0.0.1:0` 动态端口，
/// 按序服务给定响应后退出（读完请求头即回，`Connection: close`），全程零外网。
struct LocalGateway {
    port: u16,
    req_rx: std::sync::mpsc::Receiver<String>,
    handle: std::thread::JoinHandle<()>,
}

impl LocalGateway {
    fn start(responses: Vec<(&'static str, String)>) -> Self {
        use std::io::{Read, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("绑定本地端口");
        listener.set_nonblocking(true).expect("accept 非阻塞");
        let port = listener.local_addr().expect("读取本地端口").port();
        let (tx, req_rx) = std::sync::mpsc::channel();
        let handle = std::thread::spawn(move || {
            // 用例未发够请求时不阻塞：最多等 5s 即退出并释放 listener
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            let mut served = 0usize;
            while served < responses.len() {
                let accepted: Option<std::net::TcpStream> = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break Some(stream),
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            if std::time::Instant::now() >= deadline {
                                break None;
                            }
                            std::thread::sleep(std::time::Duration::from_millis(5));
                        }
                        Err(_) => break None,
                    }
                };
                let Some(mut stream) = accepted else { return };
                // accept 出的 socket 需显式回到阻塞模式（listener 上设过 nonblocking，避免
                // 「客户端还没发字节就 WouldBlock → 误读成空请求」的竞态），再设读超时兜底
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                }
                // 空连接（本机代理探活等）不消耗响应
                if buf.is_empty() {
                    continue;
                }
                let (status, body) = &responses[served];
                let _ = tx.send(String::from_utf8_lossy(&buf).to_string());
                let resp = format!(
                    "{status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
                served += 1;
            }
        });
        Self {
            port,
            req_rx,
            handle,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    /// 取下一个请求原文（5s 上限，避免用例挂死）
    fn request(&self) -> String {
        self.req_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("本地网关应在 5s 内收到请求")
    }

    fn finish(self) {
        self.handle.join().expect("本地网关线程正常退出");
    }
}

/// 真 HTTP 端到端成功路径：`build_metric_provider(cfg).query_series(..)`（即
/// `refresh_metric_tags_custom` 的同一条链路）→ 本地网关 → 信封解析 → 标签并集。
/// 断言请求含查询参数与 `Authorization: Bearer`，响应标签非 `__` 优先且去重。
#[tokio::test]
async fn custom_provider_over_local_http_extracts_tags_with_bearer() {
    use crate::commands::ops::{build_metric_provider, MetricSourceConfig};
    use crate::config::prometheus_metric_provider::merge_series_label_values;

    let gateway = LocalGateway::start(vec![("HTTP/1.1 200 OK", GATEWAY_ENVELOPE.to_string())]);
    let token = "t-local-e2e-secret";
    let cfg = MetricSourceConfig {
        // 带末尾 '/'（用户真实配置形状）验证 Provider 会规整
        base_url: gateway.url("/api/monitor/prometheus/query_range/"),
        token: token.to_string(),
        allowlist: "127.0.0.1".to_string(),
        api_type: "custom".to_string(),
        auth_scheme: "bearer".to_string(),
        series_path: "data".to_string(),
        tag_queries: String::new(), // 空 = 内置默认发现查询 `up`
        // 该用例走 loopback 网关（白名单 127.0.0.1）⇒ 源上开关必须是「放行」
        allow_intranet: true,
    };

    let series = build_metric_provider(&cfg)
        .query_series("up", Some(1760000000000), Some(1760000900000), 60, 50)
        .await
        .expect("本地封装网关应返回可解析序列");
    let tags = crate::commands::ops::tag_labels_from_union(merge_series_label_values(&series));
    assert_eq!(
        tags.iter()
            .map(|l| (l.name.as_str(), l.values.clone()))
            .collect::<Vec<_>>(),
        vec![
            ("app", vec!["web".to_string()]),
            ("instance", vec!["10.0.0.1:9100".to_string()]),
            ("job", vec!["api".to_string()]),
            ("__name__", vec!["biz_metric".to_string()]),
        ]
    );
    // task-19：全量、无截断
    assert!(tags.iter().all(|l| l.total_values == l.values.len()));

    let req = gateway.request();
    let lower = req.to_ascii_lowercase();
    assert!(lower.starts_with("get "), "{req}");
    // task-16：custom 端点按配置**原样**使用，配置里的尾斜杠不得被规整掉
    // （真实网关对缺尾斜杠形式返回 301，而出网层 Policy::none 有意不跟随）
    assert!(
        req.contains("/api/monitor/prometheus/query_range/?promql=up"),
        "尾斜杠被规整掉（会撞网关 301）：{req}"
    );
    assert!(
        !req.contains("query_range?promql"),
        "端点被改写：{req}"
    );
    assert!(
        req.contains("start=1760000000000") && req.contains("end=1760000900000"),
        "{req}"
    );
    assert!(req.contains("step=60"), "{req}");
    // 鉴权走请求头
    assert!(
        lower.contains(&format!(
            "authorization: bearer {}",
            token.to_ascii_lowercase()
        )),
        "{req}"
    );
    gateway.finish();
}

/// 真 HTTP 失败诊断：网关回 502 → Provider 错误串含 HTTP 状态 + 响应片段，且不含 token
#[tokio::test]
async fn custom_provider_over_local_http_reports_502_without_leaking_token() {
    use crate::commands::ops::{build_metric_provider, MetricSourceConfig};

    let gateway = LocalGateway::start(vec![(
        "HTTP/1.1 502 Bad Gateway",
        "<html>bad gateway from local stub</html>".to_string(),
    )]);
    let token = "t-local-e2e-secret";
    let cfg = MetricSourceConfig {
        base_url: gateway.url("/api/monitor/prometheus/query_range"),
        token: token.to_string(),
        allowlist: "127.0.0.1".to_string(),
        api_type: "custom".to_string(),
        auth_scheme: "bearer".to_string(),
        series_path: "data".to_string(),
        tag_queries: String::new(), // 空 = 内置默认发现查询 `up`
        // 该用例走 loopback 网关（白名单 127.0.0.1）⇒ 源上开关必须是「放行」
        allow_intranet: true,
    };

    // 不传窗口 → 走 Provider 缺省 5 分钟窗口分支
    let err = build_metric_provider(&cfg)
        .query_series("up", None, None, 60, 50)
        .await
        .unwrap_err();
    assert!(err.contains("502"), "{err}");
    assert!(err.contains("bad gateway from local stub"), "{err}");
    assert!(!err.contains(token), "{err}");

    // 失败请求同样带鉴权头，但错误串不回显
    let req = gateway.request().to_ascii_lowercase();
    assert!(
        req.contains("authorization: bearer t-local-e2e-secret"),
        "{req}"
    );
    assert!(!err.to_ascii_lowercase().contains("authorization"), "{err}");
    gateway.finish();
}

/// 生产入口 `refresh_metric_tags` 真 HTTP 端到端（配置读自临时库 + 密文 token）：
/// 首个发现查询（`up`）返回空序列 → 宽选择器兜底 → 标签提取 + 落缓存。
/// 断言两次请求 promql 不同（真的在网络上按序兜底）且都带 Bearer。
#[tokio::test]
async fn refresh_metric_tags_custom_over_local_http_falls_back_and_caches() {
    use crate::commands::ops::{read_metric_tags_cache, refresh_metric_tags};

    let gateway = LocalGateway::start(vec![
        (
            "HTTP/1.1 200 OK",
            r#"{"message":"success","code":0,"data":[]}"#.to_string(),
        ),
        ("HTTP/1.1 200 OK", GATEWAY_ENVELOPE.to_string()),
    ]);

    let dir = std::env::temp_dir().join(format!("ops-tags-e2e-{}", uuid::Uuid::new_v4()));
    let (deps, _, _) = test_deps(&dir, &dir, None).await;
    let mapper: &dyn crab_storage::SystemConfigMapper = &*deps.system_config_mapper;
    let token = "tok-e2e-must-not-leak";

    // 源配置落 ops_obs_source（默认编码 default）；token 以密文落库，由 read_metric_source_config 解密
    seed_obs_source(
        &deps,
        &dir,
        "metric",
        "default",
        &gateway.url("/api/monitor/prometheus/query_range/"),
        "custom",
        "data",
        "127.0.0.1",
        "",
        token,
    )
    .await;

    let vo = refresh_metric_tags(&*deps.obs_source_mapper, mapper, &dir, &deps.secret_key_mapper, "")
        .await
        .expect("本地网关应完成标签深钻");
    assert_eq!(
        vo.labels
            .iter()
            .map(|l| (l.name.as_str(), l.values.clone()))
            .collect::<Vec<_>>(),
        vec![
            ("app", vec!["web".to_string()]),
            ("instance", vec!["10.0.0.1:9100".to_string()]),
            ("job", vec!["api".to_string()]),
            ("__name__", vec!["biz_metric".to_string()]),
        ]
    );
    assert!(!vo.refreshed_at.is_empty());

    // 第 1 次请求 `up`（空序列）→ 第 2 次宽选择器兜底，均在网络上真实发生且带鉴权头
    let first = gateway.request().to_ascii_lowercase();
    let second = gateway.request().to_ascii_lowercase();
    assert!(
        first.contains("promql=up") && first.contains("step=60"),
        "{first}"
    );
    assert!(
        second.contains("promql=%7b") && second.contains("__name__"),
        "{second}"
    );
    assert!(!second.contains("promql=up"), "{second}");
    for req in [&first, &second] {
        assert!(
            req.contains("authorization: bearer tok-e2e-must-not-leak"),
            "{req}"
        );
        // 15 分钟窗口 + step 60（轻量、有上限）
        assert!(req.contains("step=60"), "{req}");
    }

    // 成功结果落缓存（同一信封 / TTL 语义），且缓存内容不含 token
    let cached = read_metric_tags_cache(mapper, "")
        .await
        .expect("应写入标签缓存");
    assert_eq!(cached.labels.len(), vo.labels.len());
    let raw = serde_json::to_string(&cached).unwrap();
    assert!(!raw.contains(token), "{raw}");
    gateway.finish();
}

// ─── task-13：业务封装（custom）指标源标签深钻（全部离线 fixture，不联网） ─────

/// custom 形态必须走「查询响应提取标签」链路（旧实现直接返回「不提供标准接口」的 Err）。
/// 出网被白名单拒绝时，聚合 Err 列出已尝试查询与上游诊断；白名单校验在任何网络 I/O 之前，
/// 因此本用例完全不联网（task-13 要求）。
#[tokio::test]
async fn refresh_metric_tags_custom_source_runs_discovery_queries() {
    use crate::commands::ops::{
        read_metric_tags_cache, refresh_metric_tags,
    };

    let dir = std::env::temp_dir().join(format!("ops-tags-custom-{}", uuid::Uuid::new_v4()));
    let (deps, _, _) = test_deps(&dir, &dir, None).await;
    let mapper: &dyn crab_storage::SystemConfigMapper = &*deps.system_config_mapper;

    // 未配置指标源 → 明确提示，不发任何请求
    assert!(refresh_metric_tags(&*deps.obs_source_mapper, mapper, &dir, &deps.secret_key_mapper, "")
        .await
        .unwrap_err()
        .contains("未配置指标源"));

    // 业务封装源：端点被出网白名单拒绝（校验先于 DNS/socket），两个发现查询都会失败
    seed_obs_source(
        &deps,
        &dir,
        "metric",
        "default",
        "https://blocked.invalid/prometheus/query_range",
        "custom",
        "data",
        "allowed.example.com",
        "",
        "",
    )
    .await;

    let err = refresh_metric_tags(&*deps.obs_source_mapper, mapper, &dir, &deps.secret_key_mapper, "")
        .await
        .unwrap_err();
    // 走的是新的发现链路：报「标签发现失败 + 已尝试查询」，不再是「不支持」
    assert!(err.contains("标签发现失败"), "{err}");
    assert!(err.contains("已尝试 2 个查询"), "{err}");
    assert!(err.contains("up") && err.contains("__name__"), "{err}");
    assert!(err.contains("白名单"), "{err}");
    assert!(!err.contains("不提供标准"), "{err}");
    // 失败不写缓存：调用方下次仍会重试，不会把失败固化 30 分钟
    assert!(read_metric_tags_cache(mapper, "").await.is_none());
}

/// 原生（prometheus）路径回归：仍走标准 `/api/v1/labels`，不受 custom 分支改动影响
#[tokio::test]
async fn refresh_metric_tags_native_source_uses_labels_endpoint() {
    use crate::commands::ops::refresh_metric_tags;

    let dir = std::env::temp_dir().join(format!("ops-tags-native-{}", uuid::Uuid::new_v4()));
    let (deps, _, _) = test_deps(&dir, &dir, None).await;
    let mapper: &dyn crab_storage::SystemConfigMapper = &*deps.system_config_mapper;

    seed_obs_source(
        &deps,
        &dir,
        "metric",
        "default",
        "https://blocked.invalid/prometheus/",
        "prometheus",
        "",
        "allowed.example.com",
        "",
        "",
    )
    .await;

    let err = refresh_metric_tags(&*deps.obs_source_mapper, mapper, &dir, &deps.secret_key_mapper, "")
        .await
        .unwrap_err();
    // 原生分支仍请求标准 labels 接口（末尾 '/' 规整后拼接），失败信息可诊断
    assert!(
        err.contains("https://blocked.invalid/prometheus/api/v1/labels"),
        "{err}"
    );
    assert!(err.contains("白名单"), "{err}");
}

/// task-17：多查询**并集**（不再首个成功即停）+ 宽选择器只在并集为空时兜底
#[tokio::test]
async fn discover_metric_tags_unions_all_queries_and_only_falls_back_when_empty() {
    use crate::commands::ops::{
        discover_metric_tags_with, TAG_DISCOVERY_WIDE_QUERY,
    };
    use crate::config::prometheus_metric_provider::MetricSeries;

    let series_of = |ls: Vec<(&str, &str)>| MetricSeries {
        labels: ls
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        points: vec![],
    };
    // 两个配置查询各贡献一部分标签 → 并集必须同时包含两边
    let queries = vec!["up".to_string(), "node_load1".to_string()];
    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let seen = calls.clone();
    let tags = discover_metric_tags_with(&queries, move |promql: String| {
        let seen = seen.clone();
        async move {
            seen.lock().unwrap().push(promql.clone());
            Ok(vec![if promql == "up" {
                series_of(vec![("job", "k8s-node-exporter"), ("instance", "n1")])
            } else {
                series_of(vec![("mountpoint", "/data"), ("instance", "n2")])
            }])
        }
    })
    .await
    .expect("多查询并集应成功");
    assert_eq!(
        tags.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
        vec!["instance", "job", "mountpoint"]
    );
    assert_eq!(tags[0].1, vec!["n1".to_string(), "n2".to_string()]);
    // 已有结果 → 宽选择器不得被调用（大源上它会 400）
    assert_eq!(
        calls.lock().unwrap().clone(),
        vec!["up".to_string(), "node_load1".to_string()]
    );

    // 全部配置查询都无果 → 才尝试宽选择器
    let calls2 = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let seen2 = calls2.clone();
    let tags2 = discover_metric_tags_with(&queries, move |promql: String| {
        let seen2 = seen2.clone();
        async move {
            let wide = promql == TAG_DISCOVERY_WIDE_QUERY;
            seen2.lock().unwrap().push(promql.clone());
            if wide {
                Ok(vec![series_of(vec![("fallback", "yes")])])
            } else {
                Ok(Vec::new())
            }
        }
    })
    .await
    .expect("宽选择器兜底应成功");
    assert_eq!(tags2, vec![("fallback".to_string(), vec!["yes".to_string()])]);
    assert_eq!(
        calls2.lock().unwrap().clone(),
        vec!["up".to_string(), "node_load1".to_string(), TAG_DISCOVERY_WIDE_QUERY.to_string()]
    );
}

/// task-17：部分查询失败（含宽选择器 400）但并集非空 ⇒ 成功返回，失败只 warn
#[tokio::test]
async fn discover_metric_tags_partial_failure_still_succeeds() {
    use crate::commands::ops::discover_metric_tags_with;
    use crate::config::prometheus_metric_provider::MetricSeries;

    let queries = vec!["up".to_string(), "broken_metric".to_string()];
    let tags = discover_metric_tags_with(&queries, |promql: String| async move {
        if promql == "up" {
            Ok(vec![MetricSeries {
                labels: vec![("job".to_string(), "k8s-node-exporter".to_string())],
                points: vec![],
            }])
        } else {
            Err::<Vec<MetricSeries>, String>(
                "指标查询返回非 200: 400，响应片段: number of matching timeseries exceeds 300000"
                    .to_string(),
            )
        }
    })
    .await
    .expect("部分失败不应让整体失败");
    assert_eq!(tags, vec![("job".to_string(), vec!["k8s-node-exporter".to_string()])]);
}

/// 全部查询失败：Err 必须带上游 HTTP 状态 + 响应片段 + 已尝试查询，且不含 token
#[tokio::test]
async fn discover_metric_tags_reports_http_diagnostics_without_token() {
    use crate::commands::ops::discover_metric_tags_with;
    use crate::config::prometheus_metric_provider::MetricSeries;

    let queries = vec!["up".to_string()];
    let err = discover_metric_tags_with(&queries, |_q: String| async move {
        // 与 PrometheusMetricProvider::query_series 的真实错误形状一致：状态 + 响应片段
        Err::<Vec<MetricSeries>, String>(
            "指标查询返回非 200: 502，响应片段: <html>bad gateway</html>".to_string(),
        )
    })
    .await
    .unwrap_err();

    assert!(err.contains("502"), "{err}");
    assert!(err.contains("bad gateway"), "{err}");
    // 聚合错误里同时列出配置查询与最后兜底的宽选择器
    assert!(err.contains("up") && err.contains(r#"{__name__=~".+"}"#), "{err}");
    assert!(err.contains("已尝试 2 个查询"), "{err}");
    // 鉴权只走请求头，错误串不得回显任何鉴权material
    assert!(
        !err.contains("Bearer") && !err.contains("Authorization") && !err.contains("token"),
        "{err}"
    );
}

/// 查询成功但无序列 / 序列无标签：返回可诊断 Err，绝不编造标签
#[tokio::test]
async fn discover_metric_tags_never_fabricates_on_empty_results() {
    use crate::commands::ops::discover_metric_tags_with;
    use crate::config::prometheus_metric_provider::MetricSeries;

    let queries = vec!["up".to_string()];
    let none = discover_metric_tags_with(&queries, |_q: String| async move {
        Ok::<Vec<MetricSeries>, String>(Vec::new())
    })
    .await
    .unwrap_err();
    // up + 宽选择器兜底 = 2 次尝试
    assert!(none.contains("已尝试 2 个查询"), "{none}");
    assert!(none.contains("0 条序列"), "{none}");

    // 有序列但 metric 标签为空（封装源常见）→ 同样不编造
    let no_labels = discover_metric_tags_with(&queries, |_q: String| async move {
        Ok::<Vec<MetricSeries>, String>(vec![MetricSeries {
            labels: vec![],
            points: vec![],
        }])
    })
    .await
    .unwrap_err();
    assert!(no_labels.contains("不含任何标签"), "{no_labels}");
}

/// task-19：深钻**无任何截断**——150 个不同标签名 + 单标签 150 个取值全部返回，
/// 且 `totalValues == values.len()`；控制台/看板取数同样全量（`limit=None`）
#[tokio::test]
async fn no_truncation_for_tags_and_metric_query() {
    use crate::commands::ops::{query_metric_series, tag_labels_from_union};
    use crate::config::prometheus_metric_provider::{merge_series_label_values, MetricSeries};

    // 离线：150 个不同标签名 + 一个含 150 个取值的公共标签，另有重复项验证去重
    let mut series: Vec<MetricSeries> = (0..150)
        .map(|i| MetricSeries {
            labels: vec![
                (format!("lbl_{i:03}"), "v".to_string()),
                ("instance".to_string(), format!("n{i:03}")),
            ],
            points: vec![],
        })
        .collect();
    series.push(series[0].clone());
    let labels = tag_labels_from_union(merge_series_label_values(&series));
    assert_eq!(labels.len(), 151, "150 个 lbl_* + instance 全部返回");
    let inst = labels.iter().find(|l| l.name == "instance").unwrap();
    assert_eq!(inst.values.len(), 150, "取值全量且去重");
    assert_eq!(inst.total_values, inst.values.len());
    assert!(labels.iter().all(|l| l.total_values == l.values.len()));

    // 真 HTTP：150 条序列（每条一个不同标签名）→ 控制台路径全量解析，深钻并集同样全量
    let items: Vec<String> = (0..150)
        .map(|i| {
            format!(
                r#"{{"metric":{{"lbl_{i:03}":"v","role":"worker"}},"values":[[1760000000,"1"]]}}"#
            )
        })
        .collect();
    let body = format!(
        r#"{{"message":"success","code":0,"data":[{}]}}"#,
        items.join(",")
    );
    let gateway = LocalGateway::start(vec![("HTTP/1.1 200 OK", body)]);

    let dir = std::env::temp_dir().join(format!("ops-tags-nocap-{}", uuid::Uuid::new_v4()));
    let (deps, _, _) = test_deps(&dir, &dir, None).await;
    // 用户把标签发现查询配成别的指标，也不得改变控制台取数行为
    seed_obs_source(
        &deps,
        &dir,
        "metric",
        "default",
        &gateway.url("/api/monitor/prometheus/query_range/"),
        "custom",
        "data",
        "127.0.0.1",
        "node_load1\nnode_load5",
        "",
    )
    .await;

    let series = query_metric_series(&*deps.obs_source_mapper, &dir, &deps.secret_key_mapper, "", "up", Some(15), Some(60), None)
        .await
        .expect("控制台查询应成功");
    assert_eq!(series.len(), 150, "控制台/看板取数不得被截断");
    assert_eq!(
        tag_labels_from_union(merge_series_label_values(&series)).len(),
        151,
        "150 个 lbl_* + role"
    );
    // 请求里用的是控制台自己的 promql（不是发现查询列表）
    let req = gateway.request();
    assert!(req.contains("promql=up"), "{req}");
    gateway.finish();
}

/// task-19：并行归并分支（> 512 条序列走 `std::thread::scope`）必须无损：
/// 全量取值、去重、字典序、非 `__` 前缀优先
#[test]
fn parallel_union_merge_is_lossless() {
    use crate::config::prometheus_metric_provider::{merge_series_label_values, MetricSeries};

    let mut series: Vec<MetricSeries> = (0..1500)
        .map(|i| MetricSeries {
            labels: vec![
                ("instance".to_string(), format!("n{i}")),
                ("shard".to_string(), format!("s{}", i % 3)),
                ("__name__".to_string(), "up".to_string()),
            ],
            points: vec![],
        })
        .collect();
    series.push(series[0].clone()); // 重复项验证去重

    let out = merge_series_label_values(&series);
    assert_eq!(
        out.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
        vec!["instance", "shard", "__name__"],
        "非 __ 前缀优先 + 字典序"
    );
    let inst = &out[0].1;
    assert_eq!(inst.len(), 1500, "全量取值、去重");
    assert!(inst.windows(2).all(|w| w[0] < w[1]), "取值按字典序");
    assert_eq!(
        out[1].1,
        vec!["s0".to_string(), "s1".to_string(), "s2".to_string()]
    );
}

/// task-19：发现查询列表解析（空 / 换行 / 逗号 / 去重，**无条数上限**）与有效列表（默认 `up` 前置）
#[test]
fn parse_and_effective_tag_queries_normalize_user_input() {
    use crate::commands::ops::{effective_tag_queries, parse_tag_queries};

    assert!(parse_tag_queries("").is_empty());
    assert!(parse_tag_queries("  \n , \n").is_empty());
    assert_eq!(
        parse_tag_queries("up\nnode_load1,\n  node_memory_MemAvailable_bytes  \n"),
        vec![
            "up".to_string(),
            "node_load1".to_string(),
            "node_memory_MemAvailable_bytes".to_string()
        ]
    );
    // 去重（换行/逗号混用）
    assert_eq!(
        parse_tag_queries("up,up\nnode_load1\nnode_load1"),
        vec!["up".to_string(), "node_load1".to_string()]
    );
    // 无条数上限：50 条配置查询全部保留
    let many = (0..50)
        .map(|i| format!("m{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(parse_tag_queries(&many).len(), 50);

    // 空配置 → 仅默认 up
    assert_eq!(effective_tag_queries(""), vec!["up".to_string()]);
    // 用户列表 → 默认 up 前置且去重
    assert_eq!(
        effective_tag_queries("node_load1\nup"),
        vec!["up".to_string(), "node_load1".to_string()]
    );
}

/// task-19：`totalLabels` / `totalValues` 语义 = 实际全量；旧缓存 JSON 仍可反序列化（additive）
#[test]
fn total_counts_equal_full_lengths_and_legacy_cache_still_parses() {
    use crate::commands::ops::{tag_labels_from_union, OpsMetricLabelVo, OpsMetricTagsVo};

    let merged = vec![
        (
            "instance".to_string(),
            (0..2006).map(|i| format!("node-{i}")).collect::<Vec<_>>(),
        ),
        ("job".to_string(), vec!["k8s-node-exporter".to_string()]),
        ("zone".to_string(), vec!["az1".to_string()]),
    ];
    let labels = tag_labels_from_union(merged);
    assert_eq!(labels.len(), 3, "标签名全量");
    assert_eq!(labels[0].values.len(), 2006, "取值全量");
    assert_eq!(labels[0].total_values, 2006);
    assert!(labels.iter().all(|l| l.total_values == l.values.len()));

    // 旧缓存（只有 refreshedAt/labels/name/values）仍能解析
    let legacy = r#"{"refreshedAt":"2026-10-20 17:00:00","labels":[{"name":"job","values":["n"]}]}"#;
    let vo: OpsMetricTagsVo = serde_json::from_str(legacy).expect("旧缓存必须兼容");
    assert_eq!(vo.total_labels, 0);
    assert_eq!(vo.labels[0].total_values, 0);
    // 新字段按 camelCase 下发
    let json = serde_json::to_string(&OpsMetricLabelVo {
        name: "instance".to_string(),
        values: vec!["n1".to_string()],
        total_values: 1,
    })
    .unwrap();
    assert!(json.contains("\"totalValues\":1"), "{json}");
}

// ─── 可观测 handler（Phase 3：源清单 + 必填 sourceCode） ──────

/// 源清单（`list_sources`）只回显安全字段：按 kind 分离、tags 拆分、**绝不含 token**
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn observability_list_sources_excludes_token_and_splits_kind() {
    use crab_chatagent::handler::OpsObservabilityHandler;

    let dir = std::env::temp_dir().join(format!("ops-obs-src-{}", uuid::Uuid::new_v4()));
    let (deps, _, _) = test_deps(&dir, &dir, None).await;
    seed_obs_source(
        &deps,
        &dir,
        "metric",
        "prod",
        "http://p:9090",
        "prometheus",
        "",
        "example.com",
        "",
        "s3cr3t-token",
    )
    .await;
    seed_obs_source(
        &deps,
        &dir,
        "trace",
        "trace-a",
        "http://j:16686",
        "jaeger",
        "",
        "example.com",
        "",
        "",
    )
    .await;
    let handler = TauriOpsObservabilityHandler::new(deps);

    let metrics = handler.list_sources("metric").unwrap();
    assert_eq!(metrics.len(), 1, "只返回指标源");
    assert_eq!(metrics[0].code, "prod");
    assert_eq!(metrics[0].kind, "metric");
    assert_eq!(metrics[0].api_type, "prometheus");
    assert_eq!(metrics[0].base_url, "http://p:9090");
    assert_eq!(metrics[0].tags, vec!["测试".to_string()]);

    // 序列化结果绝不含 token 明文，也不含任何凭据字段名
    let json = serde_json::to_string(&metrics).unwrap();
    assert!(!json.contains("s3cr3t-token"), "{json}");
    assert!(!json.to_ascii_lowercase().contains("token"), "{json}");

    let traces = handler.list_sources("trace").unwrap();
    assert_eq!(traces.len(), 1);
    assert_eq!(traces[0].code, "trace-a");
    assert_eq!(traces[0].api_type, "jaeger");

    // 历史别名兼容；非法 kind 报错
    assert_eq!(handler.list_sources("metrics").unwrap().len(), 1);
    assert!(handler.list_sources("log").is_err());

    std::fs::remove_dir_all(&dir).ok();
}

/// 空编码一律拒绝（**不回退默认源**）；编码不存在时明确报错
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn observability_queries_reject_blank_source_code_without_default_fallback() {
    use crab_chatagent::handler::OpsObservabilityHandler;

    let dir = std::env::temp_dir().join(format!("ops-obs-code-{}", uuid::Uuid::new_v4()));
    let (deps, _, _) = test_deps(&dir, &dir, None).await;
    let handler = TauriOpsObservabilityHandler::new(deps.clone());

    // 空 / 纯空白编码：明确要求指定编码
    for raw in ["", "   "] {
        let err = handler.query_metrics(raw, "up", None, None, None).unwrap_err();
        assert!(err.contains("未指定指标源编码"), "{err}");
    }
    let err = handler.list_metric_tags("").unwrap_err();
    assert!(err.contains("未指定指标源编码"), "{err}");
    let err = handler.query_traces("", &Default::default()).unwrap_err();
    assert!(err.contains("未指定链路源编码"), "{err}");

    // 已配置源但编码不存在：精确报错，不静默回退到已配置源
    seed_obs_source(&deps, &dir, "metric", "prod", "http://p:9090", "prometheus", "", "", "", "").await;
    let err = handler
        .query_metrics("nope", "up", None, None, None)
        .unwrap_err();
    assert!(err.contains("未找到编码为 nope"), "{err}");

    std::fs::remove_dir_all(&dir).ok();
}

/// 指定已存在编码：handler 按该源配置发起真 HTTP 查询（本地网关假响应），不回显 token
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn observability_query_metrics_uses_the_named_source() {
    use crab_chatagent::handler::OpsObservabilityHandler;

    let gateway = LocalGateway::start(vec![("HTTP/1.1 200 OK", GATEWAY_ENVELOPE.to_string())]);
    let dir = std::env::temp_dir().join(format!("ops-obs-e2e-{}", uuid::Uuid::new_v4()));
    let (deps, _, _) = test_deps(&dir, &dir, None).await;
    let token = "tok-obs-must-not-leak";
    seed_obs_source(
        &deps,
        &dir,
        "metric",
        "prod",
        &gateway.url("/api/monitor/prometheus/query_range/"),
        "custom",
        "data",
        "127.0.0.1",
        "",
        token,
    )
    .await;
    let handler = TauriOpsObservabilityHandler::new(deps);

    let value = handler
        .query_metrics("prod", "up", None, None, Some(50))
        .expect("按编码查询应成功");
    let json = serde_json::to_string(&value).unwrap();
    assert!(json.contains("biz_metric"), "{json}");
    assert!(!json.contains(token), "查询结果不得回显 token：{json}");

    // 请求确实带上了该源的 Bearer token（证明确实使用了这条源配置）
    let req = gateway.request().to_ascii_lowercase();
    assert!(
        req.contains(&format!("authorization: bearer {token}")),
        "{req}"
    );
    gateway.finish();

    std::fs::remove_dir_all(&dir).ok();
}

// ─── 并发运行上下文隔离（回归：会话绑定白名单被并发运行覆盖） ───────────
//
// 线上事故：交互会话 q1 绑定 person-ai-prod 运行中，告警自动排查会话 q2（绑定
// qa-X86 工作节点）启动并把进程级全局白名单改成 qa-X86，q1 的 remoteRunCommand 随即
// 被「未绑定到当前会话」拒绝，智能体据此向用户报告「会话绑定切回去了」。

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fork_context_isolates_concurrent_runs() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, _, _) = test_deps(&dir, &dir, None).await;

    // 两个并发运行各 fork 一份上下文快照
    let interactive = deps.fork_with_context(
        Some("q-person".to_string()),
        "agent",
        Some(allowed_set(&["person-ai-prod"])),
        None,
    );
    let alert = deps.fork_with_context(
        Some("q-alert".to_string()),
        "agent-auto",
        Some(allowed_set(&["qa-x86-worker"])),
        None,
    );

    // 父实例（或第三个运行）之后切换上下文，不得影响已 fork 的运行
    deps.set_context(
        Some("q-cron".to_string()),
        "agent-cron",
        Some(allowed_set(&["cron-target"])),
        None,
    );

    assert!(interactive.authorize_server_id("person-ai-prod").is_ok());
    assert!(
        interactive.authorize_server_id("qa-x86-worker").is_err(),
        "交互会话不得被并发告警运行的白名单覆盖"
    );
    assert!(alert.authorize_server_id("qa-x86-worker").is_ok());
    assert!(alert.authorize_server_id("person-ai-prod").is_err());

    // 审计归属（session_id / operator）也各自独立
    assert_eq!(interactive.current_operator(), "agent");
    assert_eq!(alert.current_operator(), "agent-auto");
    assert_eq!(deps.current_operator(), "agent-cron");

    // 清父实例上下文不影响 fork 出的运行（旧实现 clear_context_if 会误清）
    deps.clear_context_if("q-cron");
    assert!(interactive.authorize_server_id("person-ai-prod").is_ok());

    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn session_run_handlers_keep_their_own_snapshot() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, _, _) = test_deps(&dir, &dir, None).await;
    let global = OpsHandlers::new(deps);

    // 会话 A（交互）：绑定 srv-a
    let run_a = global.run_for("q-a", "agent", Some(allowed_set(&["srv-a"])), None);
    // 会话 B（告警自动排查）：并发登记绑定 srv-b
    let run_b = global.run_for("q-b", "agent-auto", Some(allowed_set(&["srv-b"])), None);
    // 会话 C（定时巡检）再登记，制造多次覆盖
    let _run_c = global.run_for("q-c", "agent-cron", Some(allowed_set(&["srv-c"])), None);

    // 先登记的运行快照不受后续登记影响
    assert!(run_a.deps.authorize_server_id("srv-a").is_ok());
    assert!(run_a.deps.authorize_server_id("srv-b").is_err());
    assert!(run_b.deps.authorize_server_id("srv-b").is_ok());
    assert!(run_b.deps.authorize_server_id("srv-a").is_err());
    assert_eq!(run_a.current_operator(), "agent");
    assert_eq!(run_b.current_operator(), "agent-auto");

    // 续跑（askUser 回答 / 未决重算重建智能体）按会话取回同一份运行实例
    let resumed = global.for_session("q-a").expect("会话运行实例应已登记");
    assert!(Arc::ptr_eq(&run_a, &resumed), "续跑必须复用同一运行实例，而非新建默认上下文");
    assert!(resumed.deps.authorize_server_id("srv-a").is_ok());

    // 未登记的会话（非 ops 入口 / 应用重启后）回退 None，由调用方沿用全局实例
    assert!(global.for_session("q-unknown").is_none());

    // 会话删除后清掉注册表项
    global.forget_session("q-a");
    assert!(global.for_session("q-a").is_none());

    std::fs::remove_dir_all(&dir).ok();
}

/// 复现线上事故时序：交互会话（person-ai-prod）运行中，另一会话（qa-X86）并发启动。
/// 旧实现下后者的 `set_context` 会覆盖前者的白名单，导致前者的工具拒绝报错里列出
/// 别人的服务器（智能体据此误报「会话绑定切回去了」），且审计 session_id 丢失。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn incident_replay_concurrent_runs_keep_own_binding_and_audit() {
    let dir = std::env::temp_dir().join(format!("ops-handlers-{}", uuid::Uuid::new_v4()));
    let (deps, server_mapper, audit_mapper) = test_deps(&dir, &dir, None).await;
    server_mapper
        .insert(&server_po("person-ai-prod", "person-ai-prod", "online", ""))
        .await
        .unwrap();
    server_mapper
        .insert(&server_po("qa-x86-worker", "qa-X86-集群-02-工作节点", "online", ""))
        .await
        .unwrap();
    let global = OpsHandlers::new(deps);

    // ① 交互会话先启动，绑定 person-ai-prod
    let person = global.run_for(
        "q-person",
        "agent",
        Some(allowed_set(&["person-ai-prod"])),
        None,
    );
    // ② 另一会话紧接着启动（线上由「新建会话自动绑最新服务器」得到 qa-X86）
    let qa = global.run_for(
        "q-qa",
        "agent",
        Some(allowed_set(&["qa-x86-worker"])),
        None,
    );

    // ③ 交互会话的工具实例拒绝非本会话服务器时，报错只列自己的绑定
    let person_exec = TauriOpsExecHandler::new(person.deps.clone());
    let err = person_exec
        .exec_command(crab_chatagent::handler::OpsExecRequestDto {
            server_ids: vec!["qa-x86-worker".to_string()],
            command: "docker compose up -d".to_string(),
            intent: "部署 PersonAI".to_string(),
            timeout_sec: None,
            ..Default::default()
        })
        .unwrap_err();
    assert!(
        err.contains("当前已绑定的服务器ID：person-ai-prod"),
        "报错应列出本会话绑定：{err}"
    );
    assert!(
        !err.contains("当前已绑定的服务器ID：qa-x86-worker"),
        "报错不得把并发会话的服务器列为当前绑定：{err}"
    );
    // 交互会话对自己绑定的服务器照常放行
    assert!(person.deps.authorize_server_id("person-ai-prod").is_ok());
    assert!(qa.deps.authorize_server_id("qa-x86-worker").is_ok());

    // ④ 审计归属：两个并发运行各写自己的 session_id / operator
    let audit_entry = |server_id: &str| OpsAuditEntry {
        session_id: None,
        server_id: server_id.to_string(),
        server_name: server_id.to_string(),
        operator: String::new(),
        intent: "部署".to_string(),
        explanation: None,
        command: "docker compose up -d".to_string(),
        risk: "low".to_string(),
        status: "success".to_string(),
        output: None,
        exit_code: Some(0),
        duration_ms: 1,
        confirmed_by: None,
    };
    person.deps.write_audit(audit_entry("person-ai-prod"));
    qa.deps.write_audit(audit_entry("qa-x86-worker"));

    let page = audit_mapper
        .select_page(&OpsAuditQueryFilter::default())
        .await
        .unwrap();
    let person_row = page
        .records
        .iter()
        .find(|r| r.server_id == "person-ai-prod")
        .expect("交互会话审计应落库");
    let qa_row = page
        .records
        .iter()
        .find(|r| r.server_id == "qa-x86-worker")
        .expect("并发会话审计应落库");
    assert_eq!(person_row.session_id.as_deref(), Some("q-person"));
    assert_eq!(person_row.operator, "agent");
    assert_eq!(qa_row.session_id.as_deref(), Some("q-qa"));
    assert_eq!(qa_row.operator, "agent");

    // ⑤ 父实例后续再切上下文 / 清理，均不影响两个运行实例
    global.deps.set_context(
        Some("q-cron".to_string()),
        "agent-cron",
        Some(allowed_set(&["cron-target"])),
        None,
    );
    global.deps.clear_context_if("q-cron");
    assert!(person.deps.authorize_server_id("person-ai-prod").is_ok());
    assert!(qa.deps.authorize_server_id("qa-x86-worker").is_ok());

    std::fs::remove_dir_all(&dir).ok();
}
