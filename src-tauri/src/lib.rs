//! Axiom-Agent 桌面应用主库
//!
//! 对应 Java `PersonAiSpringBootApplication`，替代 Spring Boot HTTP 服务，
//! 改造为 Tauri 桌面应用：前端 webview + Rust IPC，不启动任何 HTTP 服务。

use std::fs;
use std::io::Write as IoWrite;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, TrayIconBuilder, TrayIconEvent};
use tauri::Manager;
use tauri_plugin_dialog::DialogExt;
use tracing_subscriber::prelude::*;

pub mod commands;
mod config;
pub mod constants;
mod error;
mod handler;
pub mod cli;
pub mod updater;

// ==================== 日志 ====================

static APP_LOG: Mutex<Option<std::fs::File>> = Mutex::new(None);
static TRACING_GUARD: Mutex<Option<tracing_appender::non_blocking::WorkerGuard>> = Mutex::new(None);

fn app_log(msg: &str) {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let utc_plus_8 = ((secs / 3600 + 8) % 24, (secs / 60) % 60, secs % 60);
    let days = secs / 86400;
    let (y, m, d) = days_to_date(days);
    let line = format!(
        "[{:04}-{:02}-{:02} {:02}:{:02}:{:02}] {}\n",
        y, m, d, utc_plus_8.0, utc_plus_8.1, utc_plus_8.2, msg
    );
    println!("{}", line.trim());
    if let Ok(mut log_file) = APP_LOG.lock() {
        if let Some(f) = log_file.as_mut() {
            let _ = f.write_all(line.as_bytes());
        }
    }
}

fn days_to_date(days: u64) -> (u64, u64, u64) {
    let mut y = 1970u64;
    let mut remaining = days;
    loop {
        let dy = if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 { 366 } else { 365 };
        if remaining < dy { break; }
        remaining -= dy;
        y += 1;
    }
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let md: [u64; 12] = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let mut m = 0;
    for (i, &days_in) in md.iter().enumerate() {
        if remaining < days_in { m = i; break; }
        remaining -= days_in;
        m = i;
    }
    (y, m as u64 + 1, remaining + 1)
}

fn get_project_root() -> std::path::PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            if exe_dir.join("resources").exists() || exe_dir.join("data").exists() {
                return exe_dir.to_path_buf();
            }
        }
    }
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| std::path::PathBuf::from("."))
}

/// 数据目录（data/）的根：打包安装时用 exe 所在目录（安装目录），
/// 开发运行时（exe 位于 target/debug 或 target/release）始终用 exe 所在目录，
/// 保证开发数据固定在 target/<profile>/data，不依赖 data 目录是否已存在。
fn get_data_root() -> std::path::PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            let is_dev_profile = exe_dir
                .file_name()
                .map(|n| n == "debug" || n == "release")
                .unwrap_or(false)
                && exe_dir
                    .parent()
                    .and_then(|p| p.file_name())
                    .map(|n| n == "target")
                    .unwrap_or(false);
            if exe_dir.join("resources").exists() || is_dev_profile {
                return exe_dir.to_path_buf();
            }
        }
    }
    get_project_root()
}

fn get_log_dir() -> Option<std::path::PathBuf> {
    Some(get_data_root().join("data").join("logs"))
}

const DESKTOP_LOG_MAX_BYTES: u64 = 50 * 1024 * 1024;

fn init_app_log() {
    if let Some(log_dir) = get_log_dir() {
        let _ = fs::create_dir_all(&log_dir);
        let log_path = log_dir.join("desktop.log");
        if let Ok(meta) = fs::metadata(&log_path) {
            if meta.len() > DESKTOP_LOG_MAX_BYTES {
                let _ = fs::rename(&log_path, log_dir.join("desktop.log.1"));
            }
        }
        if let Ok(mut f) = fs::File::create(&log_path) {
            // 写入 UTF-8 BOM，防止 Windows 编辑器按 GBK 解析导致中文乱码
            let _ = f.write_all(&[0xEF, 0xBB, 0xBF]);
            if let Ok(mut log_file) = APP_LOG.lock() {
                *log_file = Some(f);
            }
        }
    }
}

fn init_tracing() {
    let log_path = match get_log_dir() {
        Some(dir) => dir.join("desktop.log"),
        None => return,
    };
    let file = match std::fs::OpenOptions::new()
        .create(true).append(true).open(&log_path) {
            Ok(f) => f,
            Err(_) => return,
        };
    let (nb, guard) = tracing_appender::non_blocking(file);
    if let Ok(mut g) = TRACING_GUARD.lock() {
        *g = Some(guard);
    }
    let file_layer = tracing_subscriber::fmt::layer()
        .with_writer(nb)
        .with_ansi(false);
    let console_layer = tracing_subscriber::fmt::layer()
        .with_writer(std::io::stdout)
        .with_filter(tracing_subscriber::filter::LevelFilter::WARN);
    tracing_subscriber::registry()
        .with(file_layer)
        .with(console_layer)
        .init();
}

// ==================== 基础 Tauri 命令 ====================

/// 原生目录选择对话框
#[tauri::command]
fn select_directory(app_handle: tauri::AppHandle) -> Result<Option<String>, String> {
    let result = app_handle.dialog().file().set_title("选择工作空间目录").blocking_pick_folder();
    match result {
        Some(path) => Ok(Some(path.to_string())),
        None => Ok(None),
    }
}

/// 前端写入应用日志
#[tauri::command]
fn write_app_log(message: &str) {
    app_log(&format!("[frontend] {}", message));
}

/// 读取桌面端日志
#[tauri::command]
fn read_desktop_log() -> Result<String, String> {
    let log_dir = get_log_dir().ok_or("无法获取日志目录")?;
    let log_path = log_dir.join("desktop.log");
    if log_path.exists() {
        let content = fs::read_to_string(&log_path).map_err(|e| format!("读取日志失败: {}", e))?;
        let lines: Vec<&str> = content.lines().rev().take(200).collect();
        Ok(lines.into_iter().rev().collect::<Vec<_>>().join("\n"))
    } else {
        Ok("日志文件不存在".to_string())
    }
}

// ==================== 数据库迁移 ====================

/// 数据库迁移：首启建表 + systemId 初始化
///
/// 在 `DbPool::initialize` 中于扩展（sqlite-vec/libsimple）加载完成后执行——
/// 首启的 init.sql 含 FTS5 jieba 分词器虚拟表，必须在 libsimple 加载之后执行。
pub fn run_migrations(conn: &crab_storage::Connection) -> crab_storage::Result<()> {
    let table_count: i64 = conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='system_config'",
        [],
        |row| row.get(0),
    )?;

    if table_count == 0 {
        let init_sql = include_str!("../../migrations/V1_1_2_20260416__init.sql");
        conn.execute_batch(init_sql)?;
        app_log("数据库表结构初始化完成");
        init_system_id(conn)?;
        conn.execute_batch("PRAGMA user_version = 14")?;
        app_log("数据库初始化完成，user_version=14（单运维智能体合并基线）");
    }

    // 增量迁移（幂等，新旧库均执行）：ops_scan_task 扫描任务 + ops_finding 统一隐患（§3.2）
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS `ops_scan_task` (
            `id` VARCHAR(60) PRIMARY KEY,
            `name` VARCHAR(200) NOT NULL,
            `server_scope` TEXT NOT NULL DEFAULT 'all',
            `rule_ids` TEXT NOT NULL DEFAULT '',
            `interval_secs` INTEGER NOT NULL DEFAULT 300,
            `daily_time` VARCHAR(5),
            `enabled` INTEGER NOT NULL DEFAULT 1,
            `last_run_at` DATETIME,
            `last_status` VARCHAR(20),
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE TABLE IF NOT EXISTS `ops_finding` (
            `id` VARCHAR(60) PRIMARY KEY,
            `server_id` VARCHAR(60) NOT NULL,
            `task_id` VARCHAR(60),
            `rule_id` VARCHAR(60) NOT NULL,
            `category` VARCHAR(20) NOT NULL,
            `level` VARCHAR(20) NOT NULL,
            `title` VARCHAR(300) NOT NULL,
            `detail` TEXT,
            `evidence` TEXT,
            `status` VARCHAR(20) NOT NULL DEFAULT 'open',
            `first_seen` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `last_seen` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `resolved_at` DATETIME
        );
        CREATE INDEX IF NOT EXISTS `idx_ops_finding_server_status` ON `ops_finding` (`server_id`, `status`);
        CREATE INDEX IF NOT EXISTS `idx_ops_finding_rule_server` ON `ops_finding` (`rule_id`, `server_id`);",
    )?;

    // 增量迁移（幂等）：ops_alert.message 改为 TEXT——告警原文完整入库不省略
    // （扫描聚合告警标题全量列出不再截断，旧列 VARCHAR(1000) 长度不匹配）。
    // SQLite 不支持 ALTER COLUMN 改类型，检测列类型非 TEXT 时整表重建并拷贝数据；
    // 无外键引用 ops_alert，仅 idx_ops_alert_server 索引需重建。
    let alert_message_is_text = {
        let mut stmt = conn.prepare("PRAGMA table_info(ops_alert)")?;
        let cols = stmt
            .query_map([], |row| Ok((row.get::<_, String>(1)?, row.get::<_, String>(2)?)))?
            .collect::<Result<Vec<(String, String)>, _>>()?;
        cols.iter()
            .find(|(name, _)| name == "message")
            .map(|(_, ty)| ty.trim().eq_ignore_ascii_case("TEXT"))
            .unwrap_or(true)
    };
    if !alert_message_is_text {
        conn.execute_batch(
            "CREATE TABLE `ops_alert_tmp` (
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
            INSERT INTO `ops_alert_tmp` (id, server_id, level, message, resolved, analyze_status, analysis, create_time, update_time, resolved_at)
                SELECT id, server_id, level, message, resolved, analyze_status, analysis, create_time, update_time, resolved_at FROM `ops_alert`;
            DROP TABLE `ops_alert`;
            ALTER TABLE `ops_alert_tmp` RENAME TO `ops_alert`;
            CREATE INDEX IF NOT EXISTS `idx_ops_alert_server` ON `ops_alert` (`server_id`, `resolved`);",
        )?;
        app_log("ops_alert.message 列改为 TEXT 类型（重建表，保留存量数据）");
    }

    // 增量迁移（幂等）：ops_scan_task 增加 daily_time 每日定点执行时刻列（默认每日 02:00 危险扫描）
    let has_daily_time = {
        let mut stmt = conn.prepare("PRAGMA table_info(ops_scan_task)")?;
        let columns = stmt
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<Result<Vec<String>, _>>()?;
        columns.iter().any(|c| c == "daily_time")
    };
    if !has_daily_time {
        conn.execute_batch("ALTER TABLE `ops_scan_task` ADD COLUMN `daily_time` VARCHAR(5);")?;
        app_log("ops_scan_task 表新增 daily_time 列");
    }
    // 增量迁移（幂等）：默认危险扫描任务改为三级（高等/中等/初等），清理旧的单一每日任务
    conn.execute_batch("DELETE FROM `ops_scan_task` WHERE `id` = 'default-daily-danger-scan';")?;

    // 增量迁移（幂等）：opsAlertAutoHandle 配置（false 时定时报表任务仅分析不处理）
    conn.execute_batch(
        "INSERT OR IGNORE INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`) \
         VALUES ('45', 'opsAlertAutoHandle', 'false', '定时报表任务是否自动处理告警（false 则仅分析）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP);",
    )?;

    // 增量迁移（幂等）：opsAlertAutoFixScope 配置（告警分析处理LLM允许自动修复的场景说明）
    conn.execute_batch(&format!(
        "INSERT OR IGNORE INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`) \
         VALUES ('65', 'opsAlertAutoFixScope', '{}', '告警分析处理LLM允许自动修复的场景说明（注入处理提示词；opsAlertAutoHandle=true 时生效）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP);",
        crate::config::ops_alert_report::DEFAULT_AUTO_FIX_SCOPE,
    ))?;

    // 增量迁移（幂等）：opsInspectionAutoAlert 配置已废弃——告警固定写入 ops_alert 并联动排查，清理老库残留
    conn.execute_batch("DELETE FROM `system_config` WHERE `config_key` = 'opsInspectionAutoAlert';")?;

    // 增量迁移（幂等）：opsInspectionEnabled 配置已废弃——定时巡检固定开启、不再可配置，清理老库残留
    conn.execute_batch("DELETE FROM `system_config` WHERE `config_key` = 'opsInspectionEnabled';")?;

    // 增量迁移（幂等）：ops_server_metric 增加磁盘读写速率与网络延迟/丢包列
    let metric_columns = {
        let mut stmt = conn.prepare("PRAGMA table_info(ops_server_metric)")?;
        let columns = stmt
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<Result<Vec<String>, _>>()?;
        columns
    };
    for (col, ddl) in [
        ("disk_read", "ALTER TABLE `ops_server_metric` ADD COLUMN `disk_read` REAL NOT NULL DEFAULT 0;"),
        ("disk_write", "ALTER TABLE `ops_server_metric` ADD COLUMN `disk_write` REAL NOT NULL DEFAULT 0;"),
        ("net_latency", "ALTER TABLE `ops_server_metric` ADD COLUMN `net_latency` REAL NOT NULL DEFAULT 0;"),
        ("net_loss", "ALTER TABLE `ops_server_metric` ADD COLUMN `net_loss` REAL NOT NULL DEFAULT 0;"),
    ] {
        if !metric_columns.iter().any(|c| c == col) {
            conn.execute_batch(ddl)?;
            app_log(&format!("ops_server_metric 表新增 {col} 列"));
        }
    }

    // 增量迁移（幂等）：ops_server_metric 增加运行时间、CPU核数、内存总量、连接数、TIME_WAIT 列
    let metric_columns2 = {
        let mut stmt = conn.prepare("PRAGMA table_info(ops_server_metric)")?;
        let columns = stmt
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<Result<Vec<String>, _>>()?;
        columns
    };
    for (col, ddl) in [
        ("uptime_seconds", "ALTER TABLE `ops_server_metric` ADD COLUMN `uptime_seconds` INTEGER NOT NULL DEFAULT 0;"),
        ("cpu_cores", "ALTER TABLE `ops_server_metric` ADD COLUMN `cpu_cores` INTEGER NOT NULL DEFAULT 0;"),
        ("memory_total_mb", "ALTER TABLE `ops_server_metric` ADD COLUMN `memory_total_mb` REAL NOT NULL DEFAULT 0;"),
        ("connections", "ALTER TABLE `ops_server_metric` ADD COLUMN `connections` INTEGER NOT NULL DEFAULT 0;"),
        ("tcp_time_wait", "ALTER TABLE `ops_server_metric` ADD COLUMN `tcp_time_wait` INTEGER NOT NULL DEFAULT 0;"),
        ("max_conns", "ALTER TABLE `ops_server_metric` ADD COLUMN `max_conns` INTEGER NOT NULL DEFAULT 0;"),
        ("max_bandwidth", "ALTER TABLE `ops_server_metric` ADD COLUMN `max_bandwidth` REAL NOT NULL DEFAULT 0;"),
    ] {
        if !metric_columns2.iter().any(|c| c == col) {
            conn.execute_batch(ddl)?;
            app_log(&format!("ops_server_metric 表新增 {col} 列"));
        }
    }

    // 增量迁移（幂等）：清理已废弃的 env 环境标签列（v1.1.2 前的老库仍保留该列，mapper 已不再读写）
    for (table, col) in [("ops_server", "env"), ("ops_server_group", "env")] {
        let has_env = {
            let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
            let columns = stmt
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<Result<Vec<String>, _>>()?;
            columns.iter().any(|c| c == col)
        };
        if has_env {
            conn.execute_batch(&format!("ALTER TABLE `{table}` DROP COLUMN `{col}`;"))?;
            app_log(&format!("{table} 表移除已废弃的 {col} 列"));
        }
    }

    // 增量迁移（幂等）：opsAlertConnThreshold 连接数占比告警阈值配置（实际连接数/最大连接数）
    conn.execute_batch(
        "INSERT OR IGNORE INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`) \
         VALUES ('46', 'opsAlertConnThreshold', '85', '连接数占比告警阈值（%，实际连接数/最大连接数），达到触发warning', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP);",
    )?;

    // 增量迁移（幂等）：opsAlertBandwidthThreshold 带宽占比告警阈值配置（网络入/出速率/最大带宽）
    conn.execute_batch(
        "INSERT OR IGNORE INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`) \
         VALUES ('66', 'opsAlertBandwidthThreshold', '85', '带宽占比告警阈值（%，网络入/出速率/最大带宽），达到触发warning', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP);",
    )?;

    // 增量迁移（幂等）：网络质量告警配置（延迟阈值 ms / 丢包率阈值 %）
    conn.execute_batch(
        "INSERT OR IGNORE INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`) \
         VALUES ('67', 'opsAlertNetLatencyMs', '200', '网络延迟告警阈值（ms），达到触发warning', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP), \
                ('68', 'opsAlertNetLossPct', '5', '网络丢包率告警阈值（%），达到触发warning', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP);",
    )?;

    // 增量迁移（幂等）：关键端口/进程存活告警配置（未监听/消失即告警）
    conn.execute_batch(
        "INSERT OR IGNORE INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`) \
         VALUES ('69', 'opsAlertCriticalPorts', '', '关键端口列表（TCP监听端口，逗号分隔），未监听即告警', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP), \
                ('70', 'opsAlertCriticalProcesses', '', '关键进程列表（进程名，逗号分隔），消失即告警', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP);",
    )?;

    // 增量迁移（幂等）：quest_info 增加 quest_type 任务类型列
    // （告警分析处理 quest 创建时写入 '告警分析处理'，执行时据此写死工具权限为全部直接执行）
    let has_quest_type = {
        let mut stmt = conn.prepare("PRAGMA table_info(quest_info)")?;
        let columns = stmt
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<Result<Vec<String>, _>>()?;
        columns.iter().any(|c| c == "quest_type")
    };
    if !has_quest_type {
        conn.execute_batch(
            "ALTER TABLE `quest_info` ADD COLUMN `quest_type` VARCHAR(30) DEFAULT '';",
        )?;
        app_log("quest_info 表新增 quest_type 列");
    }

    // 增量迁移（幂等）：ops_alert_report 告警分析报告与来源告警关联表
    // （一份告警分析报告汇总多条已排查告警，记录 report_id ↔ alert_id 关联，便于反查来源）
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS `ops_alert_report` (
            `report_id` VARCHAR(60) NOT NULL,
            `alert_id` VARCHAR(60) NOT NULL,
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            PRIMARY KEY (`report_id`, `alert_id`)
        );
        CREATE INDEX IF NOT EXISTS `idx_ops_alert_report_alert` ON `ops_alert_report` (`alert_id`);",
    )?;

    Ok(())
}

/// 幂等初始化 systemId（系统唯一标识，作为系统名称展示）
///
/// 已存在 systemId 时不插入；迁移版本 >= 1 的库必然已包含 systemId。
fn init_system_id(conn: &crab_storage::Connection) -> crab_storage::Result<()> {
    let new_uuid = uuid::Uuid::new_v4().to_string();
    let insert_sql = format!(
        "INSERT INTO system_config (id, config_key, config_value, config_desc, create_time, update_time) \
         SELECT '20', 'systemId', '{}', '系统唯一标识', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP \
         WHERE NOT EXISTS (SELECT 1 FROM system_config WHERE config_key = 'systemId')",
        new_uuid
    );
    conn.execute_batch(&insert_sql)?;
    app_log(&format!("systemId 初始化完成: {}", new_uuid));
    Ok(())
}

// ==================== 应用入口 ====================

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_app_log();
    init_tracing();
    // 主线程 panic（如 wry/RefCell 冲突）默认只打到 stderr，这里落盘便于排查界面卡死
    std::panic::set_hook(Box::new(|info| {
        let backtrace = std::backtrace::Backtrace::force_capture();
        tracing::error!("PANIC: {}\n{}", info, backtrace);
    }));
    app_log("Axiom-Agent 桌面应用启动中 (Rust 原生后端)...");

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            // 1. 初始化路径（对应 Java RuntimePathUtils.initializeSystemProperties）
            // resources 与 .vite-dev-port 基于项目根（打包=安装目录，开发=仓库根）；
            // data 目录单独用 get_data_root()：打包=安装目录，开发固定 target/<profile>/data
            let project_root = get_project_root();
            let data_dir = get_data_root().join("data");
            let mut resource_dir = project_root.join("resources");

            // 打包后若 project_root 推算的 resources 目录不存在，回退到 Tauri 官方 resource_dir API
            if !resource_dir.exists() {
                if let Ok(tauri_resource_root) = app.path().resource_dir() {
                    let candidate = tauri_resource_root.join("resources");
                    if candidate.exists() {
                        resource_dir = candidate;
                    }
                }
            }

            app_log(&format!("项目根目录: {:?}", project_root));
            app_log(&format!("数据目录: {:?}", data_dir));
            app_log(&format!("资源目录: {:?}", resource_dir));

            // 确保数据目录存在
            let _ = fs::create_dir_all(&data_dir);

            // 2. 打开数据库（只建立连接，扩展加载与迁移异步执行）
            let db_path = data_dir.join("axiom-agent.db");
            app_log(&format!("数据库路径: {:?}", db_path));

            let db = match crab_storage::DbPool::open(&db_path) {
                Ok(db) => {
                    app_log("数据库打开成功");
                    db
                }
                Err(e) => {
                    app_log(&format!("数据库打开失败: {}，使用内存数据库", e));
                    crab_storage::DbPool::open_in_memory()
                        .expect("内存数据库创建失败")
                }
            };

            // 2.1 异步初始化数据库（加载扩展 + 执行迁移），不阻塞 setup 与事件循环，
            // 此期间的 IPC 查询会在 DbPool::query 中等待就绪信号
            {
                let init_db = db.clone();
                let init_data_dir = data_dir.clone();
                let init_resource_dir = resource_dir.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = init_db.initialize(run_migrations).await {
                        app_log(&format!("数据库异步初始化失败: {}", e));
                        return;
                    }
                    // 重启恢复（跨重启恢复）：迁移完成后扫描被进程终止打断的委派会话，
                    // 补「执行被应用重启中断」tool 结果，不自动重建续跑
                    let db_arc = Arc::new(init_db.clone());
                    let stm_mapper = Arc::new(crab_storage::ShortTermMemoryMapperImpl::new(db_arc.clone()))
                        as Arc<dyn crab_storage::ShortTermMemoryMapper>;
                    let event_mapper = Arc::new(crab_storage::EventRecordMapperImpl::new(db_arc))
                        as Arc<dyn crab_storage::EventRecordMapper>;
                    if let Err(e) =
                        commands::chat::resume::recover_interrupted_delegations(&stm_mapper, &event_mapper).await
                    {
                        app_log(&format!("委派会话重启恢复失败: {}", e));
                    }

                    // 图谱初始化（固定节点 + 关系边 + embedding 向量，幂等）：
                    // 随数据库初始化完成即执行，保证首次对话前「图谱记忆」已有基础数据
                    {
                        let graph_db = Arc::new(init_db.clone());
                        let system_config_mapper = Arc::new(
                            crab_storage::SystemConfigMapperImpl::new(graph_db.clone()),
                        ) as Arc<dyn crab_storage::SystemConfigMapper>;
                        let embedding_model =
                            commands::agent_init::build_embedding_model(&system_config_mapper)
                                .await;
                        let init_ctx = commands::agent_init::AgentInitContext {
                            app_metadata_mapper: Arc::new(
                                crab_storage::AppMetadataMapperImpl::new(graph_db.clone()),
                            ),
                            system_config_mapper,
                            kg_entities_mapper: Arc::new(
                                crab_storage::KgEntitiesMapperImpl::new(graph_db.clone()),
                            ),
                            kg_entity_content_mapper: Arc::new(
                                crab_storage::KgEntityContentMapperImpl::new(graph_db.clone()),
                            ),
                            kg_relations_mapper: Arc::new(
                                crab_storage::KgRelationsMapperImpl::new(graph_db.clone()),
                            ),
                            skill_mapper: Arc::new(
                                crab_storage::SkillMapperImpl::new(graph_db.clone()),
                            ),
                            skill_resource_mapper: Arc::new(
                                crab_storage::SkillResourceMapperImpl::new(graph_db),
                            ),
                            data_dir: init_data_dir,
                            resource_dir: init_resource_dir,
                        };
                        let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
                        commands::agent_init::graph::initialize_graph(
                            &init_ctx,
                            &now,
                            embedding_model.as_ref(),
                        )
                        .await;
                    }
                });
            }

            // 3. 构建 AppState（依赖注入容器）
            let app_state = config::AppState::new(db, data_dir, resource_dir);

            // 3.0.1 初始化皮肤目录：先从 resources/skins 播种内置皮肤（含默认皮肤），
            // 资源缺失时 ensure_default 回退到编译期内嵌的默认皮肤
            let builtin_skins_dir = app_state.resource_dir.join("skins");
            if let Err(e) = app_state.skin_manager.seed_builtin_skins(&builtin_skins_dir) {
                app_log(&format!("内置皮肤播种失败: {}", e));
            }
            if let Err(e) = app_state.skin_manager.ensure_default() {
                app_log(&format!("默认皮肤初始化失败: {}", e));
            }

            // 3.1 加载定时任务并启动引擎
            {
                let schedule_engine = app_state.schedule_engine.clone();
                let schedule_task_mapper = app_state.schedule_task_mapper.clone();
                let short_term_memory_mapper = app_state.short_term_memory_mapper.clone();
                let app_handle = app.handle().clone();

                tauri::async_runtime::spawn(async move {
                    // 加载所有定时任务
                    if let Ok(tasks) = schedule_task_mapper.select_all().await {
                        for task_po in &tasks {
                            schedule_engine.add_task(crate::config::handler_context::schedule_po_to_engine_task(task_po));
                        }
                        tracing::info!("已加载 {} 个定时任务", tasks.len());
                    }

                    // 启动定时任务引擎
                    let callback = Arc::new(move |task: &crab_chatagent::ScheduleTask| {
                        tracing::info!("执行定时任务: {} (agent={})", task.id, task.agent_id);
                        match task.task_type {
                            2 => {
                                // AI 自维护任务 = 定时巡检（§4.7）：单智能体（运维助手），
                                // 到点即驱动运维智能体跑巡检会话（operator='agent-cron'），无全局开关
                                let app = app_handle.clone();
                                let schedule_task_mapper = schedule_task_mapper.clone();
                                let task_id = task.id.clone();
                                let task_name = task.name.clone();
                                tokio::spawn(async move {
                                    let state = app.state::<config::AppState>();
                                    let content = match schedule_task_mapper
                                        .get_by_id(&task_id)
                                        .await
                                    {
                                        Ok(Some(po)) => {
                                            po.task_content.unwrap_or_default()
                                        }
                                        Ok(None) => {
                                            tracing::warn!(
                                                "定时巡检任务 {} 已不存在，跳过",
                                                task_id
                                            );
                                            return;
                                        }
                                        Err(e) => {
                                            tracing::warn!(
                                                "读取定时巡检任务 {} 失败: {}",
                                                task_id,
                                                e
                                            );
                                            return;
                                        }
                                    };
                                    if content.trim().is_empty() {
                                        tracing::warn!(
                                            "定时巡检任务 {} 内容为空，跳过",
                                            task_id
                                        );
                                        return;
                                    }
                                    let quest_id =
                                        uuid::Uuid::new_v4().to_string();
                                    let title = format!("[定时巡检] {}", task_name);
                                    tracing::info!(
                                        "触发定时巡检: {} (quest={})",
                                        task_name,
                                        quest_id
                                    );
                                    let timeout_min = state
                                        .get_config_value("opsInspectionTimeoutMin")
                                        .await
                                        .and_then(|v| v.parse::<i32>().ok())
                                        .unwrap_or(30)
                                        .max(1) as u64;
                                    match tokio::time::timeout(
                                        std::time::Duration::from_secs(timeout_min * 60),
                                        commands::ops::run_ops_agent_quest(
                                            app.clone(),
                                            state.inner(),
                                            quest_id,
                                            title,
                                            content,
                                            "agent-cron",
                                            String::new(),
                                        ),
                                    )
                                    .await
                                    {
                                        Ok(Ok(())) => {}
                                        Ok(Err(inner_err)) => {
                                            tracing::warn!(
                                                "定时巡检任务 {} 驱动失败: {}",
                                                task_id,
                                                inner_err
                                            );
                                        }
                                        Err(_) => {
                                            tracing::warn!(
                                                "定时巡检任务 {} 超时（{} 分钟），已放弃等待",
                                                task_id,
                                                timeout_min
                                            );
                                        }
                                    }
                                });
                            }
                            3 => {
                                // 清空短期记忆
                                let mapper = short_term_memory_mapper.clone();
                                tokio::spawn(async move {
                                    let _ = mapper.delete_all().await;
                                    tracing::info!("已清空短期记忆");
                                });
                            }
                            _ => {
                                tracing::warn!("未知定时任务类型: {}", task.task_type);
                            }
                        }
                    });
                    schedule_engine.start(callback);
                    tracing::info!("定时任务引擎已启动");
                });
            }

            // 3.1.1 启动运维指标采集器（服务器运维模式 §4.2，默认每 60s 采样非离线服务器）
            {
                let ops_metric_collector = app_state.ops_metric_collector.clone();
                tauri::async_runtime::spawn(async move {
                    ops_metric_collector.run().await;
                });
            }

            // 3.1.2 告警联动排查器（§4.3）：注入 AppHandle，启动 5 分钟轮询循环
            // （扫描 pending 告警驱动排查），并做启动恢复扫描
            // （analyzing 补录「排查被应用重启中断」置 failed）
            {
                let ops_alert_analyzer = app_state.ops_alert_analyzer.clone();
                ops_alert_analyzer.set_app_handle(app.handle().clone());
                tauri::async_runtime::spawn(async move {
                    ops_alert_analyzer.recover_on_startup().await;
                });
                let ops_alert_analyzer = app_state.ops_alert_analyzer.clone();
                tauri::async_runtime::spawn(async move {
                    ops_alert_analyzer.run().await;
                });
            }

            // 3.1.3 Sprint 2~3 运维增强引擎：指标聚合 / 预测 / 报表（后台循环）
            {
                let aggregator = app_state.ops_metric_aggregator.clone();
                tauri::async_runtime::spawn(async move {
                    aggregator.run().await;
                });
                let prediction = app_state.ops_prediction_engine.clone();
                tauri::async_runtime::spawn(async move {
                    prediction.run().await;
                });
                let report = app_state.ops_report_engine.clone();
                tauri::async_runtime::spawn(async move {
                    report.run().await;
                });
            }

            // 3.1.4 自动扫描引擎（§3.2：内置规则库周期扫描 → ops_finding 隐患落库）：
            // 注入 AppHandle 用于推送扫描进度事件（ops_scan_progress）；
            // 启动时先幂等补齐默认的三级分级危险扫描任务（高/中/初），
            // 再补跑被应用重启中断（last_status = running）的扫描任务
            {
                let scan_engine = app_state.ops_scan_engine.clone();
                scan_engine.set_app_handle(app.handle().clone());
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = scan_engine.ensure_default_tasks().await {
                        tracing::warn!(error = %e, "[ops] 启动时创建默认分级危险扫描任务失败");
                    }
                    scan_engine.recover_interrupted().await;
                    scan_engine.run().await;
                });
            }

            // 3.1.5 告警分析报告引擎：注入 AppHandle（报告由告警排查成功即时生成，无需后台循环/启动补跑）
            app_state
                .ops_alert_report_engine
                .set_app_handle(app.handle().clone());

            app.manage(app_state);
            app_log("AppState 初始化完成");

            // 3.1.6 运维模式（4b2）：注入 AGUI 事件 sink（app.emit，事件名为 ops_command_* 常量），
            // 并按 §9.5 重启一致性原则清空可能残留的待确认命令
            {
                use tauri::Emitter;
                let state = app.state::<config::AppState>();
                let app_handle = app.handle().clone();
                state.ops_handlers.set_event_sink(Some(Arc::new(
                    move |name: &str, payload: serde_json::Value| {
                        if let Err(e) = app_handle.emit(name, &payload) {
                            tracing::warn!(event = name, error = %e, "[ops] AGUI 事件推送失败");
                        }
                    },
                )));
                state.ops_confirm_manager.cancel_all();
            }

            // 开发模式：读取 Vite 实际端口，导航到正确的 devUrl
            // 解决 Vite 端口被占用时自动 +1 但 Tauri 仍使用原端口的问题
            {
                let port_file = project_root.join("src-tauri/.vite-dev-port");
                // 等待 Vite 写入实际端口（最多等待 2 秒，100ms 间隔）
                let actual_port = (0..20).find_map(|_| {
                    if let Ok(port_str) = std::fs::read_to_string(&port_file) {
                        if let Ok(port) = port_str.trim().parse::<u16>() {
                            return Some(port);
                        }
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    None
                });
                if let Some(port) = actual_port {
                    if let Some(window) = app.get_webview_window("main") {
                        let url = format!("http://localhost:{}", port);
                        if let Ok(url) = url::Url::parse(&url) {
                            let _ = window.navigate(url);
                            app_log(&format!("已导航到 Vite 实际端口: {}", port));
                        }
                    }
                }
            }

            // 3.2 后台连接所有已启用的 MCP Server，失败仅记日志，不阻塞启动
            {
                let state = app.state::<config::AppState>();
                state
                    .mcp_runtime
                    .set_event_handler(Arc::new(config::McpEventBridge::new(app.handle().clone())));
                let app_handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let state = app_handle.state::<config::AppState>();
                    if let Ok(servers) = state.mcp_server_mapper.list_enabled().await {
                        for po in servers {
                            match crate::commands::mcp::parse_raw_config(&po.id, &po.raw_config) {
                                Ok(config) => {
                                    if let Err(e) = state.mcp_runtime.connect(&config).await {
                                        tracing::warn!(server = %po.name, error = %e, "MCP 服务器启动连接失败");
                                    }
                                }
                                Err(e) => {
                                    tracing::warn!(server = %po.name, error = %e, "MCP 服务器配置无效");
                                }
                            }
                        }
                    }
                });
            }

            // 4. 创建系统托盘
            let show_item = MenuItem::with_id(app, "show", "显示窗口", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_item, &quit_item])?;
            let _tray = TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .menu(&menu)
                .tooltip("Axiom-Agent")
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "show" => {
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.set_focus();
                        }
                    }
                    "quit" => { app.exit(0); }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, .. } = event {
                        let app = tray.app_handle();
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.set_focus();
                        }
                    }
                })
                .build(app)?;

            app_log("Axiom-Agent 桌面应用启动完成");

            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        // 5. 注册所有 command（对应原 19 个 Controller 的 78 个端点）
        .invoke_handler(tauri::generate_handler![
            // 基础命令
            select_directory,
            write_app_log,
            read_desktop_log,
            // 对话 (ChatController)
            commands::chat::stream_chat_agui,
            commands::chat::get_chat_history,
            commands::chat::get_chat_history_event,
            commands::chat::clear_short_memory,
            commands::chat::delete_chat_messages,
            commands::chat::start_new_session,
            commands::chat::stop_answering,
            commands::chat::answer_ask_user,
            commands::chat::confirm_tool_execution,
            commands::chat::get_console_output,
            commands::chat::stop_command,
            commands::chat::get_answering_status,
            // 系统配置 (ConfigController: 10 端点)
            commands::config::get_initialized_status,
            commands::config::get_system_id,
            commands::config::update_system_config,
            commands::config::get_config_list,
            commands::config::update_model_config,
            commands::config::update_embedding_config,
            commands::config::get_chat_models,
            commands::config::get_embedding_vendors,
            // 记忆图谱
            commands::memory::get_memory_graph_node_detail,
            commands::memory::get_memory_graph_all,
            // 智能体配置 (AiAgentConfigController + ToolPermissionController)
            commands::agent_config::get_agent_initialized_status,
            commands::agent_config::set_agent_initialized,
            commands::agent_config::update_workspace_config,
            commands::agent_config::get_workspace_config,
            commands::agent_config::get_agent_api_key,
            commands::agent_config::update_agent_api_key,
            commands::agent_config::get_agent_soul_content,
            commands::agent_config::update_agent_soul_content,
            commands::agent_config::get_wecom_config,
            commands::agent_config::update_wecom_config,
            commands::agent_config::get_feishu_config,
            commands::agent_config::update_feishu_config,
            commands::agent_config::get_weixin_config,
            commands::agent_config::update_weixin_config,
            commands::agent_config::get_tool_categories,
            commands::agent_config::get_tool_permissions,
            commands::agent_config::update_tool_permissions,
            commands::agent_config::start_weixin_qr_login,
            commands::agent_config::get_weixin_qr_login_status,
            commands::agent_config::get_weixin_qr_login_image,
            // 技能管理 (SkillController: 5 端点)
            commands::skill::get_skill_by_id,
            commands::skill::list_skills,
            commands::skill::page_skills,
            commands::skill::delete_skill,
            commands::skill::search_remote_skills,
            commands::skill::install_remote_skill,
            // MCP Server 管理
            commands::mcp::list_mcp_servers,
            commands::mcp::add_mcp_server,
            commands::mcp::update_mcp_server,
            commands::mcp::delete_mcp_server,
            commands::mcp::set_mcp_server_enabled,
            commands::mcp::test_mcp_connection,
            commands::mcp::refresh_mcp_server,
            commands::mcp::authorize_mcp_server,
            commands::mcp::cancel_mcp_authorize,
            commands::mcp::list_mcp_server_tools,
            commands::mcp::get_mcp_runtime_status,
            commands::mcp::install_mcp_npm,
            commands::mcp::install_mcp_uv,
            // 定时任务 (ScheduleTaskController: 6 端点)
            commands::schedule::get_schedule_task_by_id,
            commands::schedule::list_schedule_tasks,
            commands::schedule::page_schedule_tasks,
            commands::schedule::create_schedule_task,
            commands::schedule::update_schedule_task,
            commands::schedule::delete_schedule_task,
            // 工作空间+任务 (QuestInfoController)
            commands::workspace::get_workspace_tree,
            commands::workspace::get_workspace_quests,
            commands::workspace::search_quests,
            commands::workspace::create_quest,
            commands::workspace::delete_quest,
            commands::workspace::list_workspace_files,
            // 记忆管理
            commands::memory::list_raw_memories,
            commands::memory::list_short_term_memories,
            commands::memory::backfill_fts_content,
            // 待办事项 (TodoItemController: 6 端点)
            commands::todo_item::add_todo_item,
            commands::todo_item::update_todo_item,
            commands::todo_item::delete_todo_item,
            commands::todo_item::get_todo_item_by_id,
            commands::todo_item::list_todo_items,
            commands::todo_item::page_todo_items,
            // 密钥管理 (SecretKeyController: 5 端点)
            commands::secret_key::add_secret_key,
            commands::secret_key::update_secret_key_basic,
            commands::secret_key::update_secret_key_content,
            commands::secret_key::delete_secret_key,
            commands::secret_key::list_secret_keys,
            // 文件操作 (FileController: 4 端点)
            commands::file::upload_and_read_file,
            commands::file::get_file_content,
            commands::file::update_file_content,
            commands::file::save_file_to,
            // 服务器运维模式 (ops: 资产 CRUD + SSH 连接测试)
            commands::ops::ops_server_list,
            commands::ops::ops_server_export,
            commands::ops::ops_server_add,
            commands::ops::ops_server_import,
            commands::ops::ops_server_update,
            commands::ops::ops_server_delete,
            commands::ops::ops_server_test_connection,
            // 服务器运维模式 (ops: 指标采集 + 告警)
            commands::ops::ops_server_refresh,
            commands::ops::ops_metric_series,
            commands::ops::ops_metric_latest,
            commands::ops::ops_alert_list,
            commands::ops::ops_service_list,
            // 服务器运维模式 (ops: 运维助手 + 对话运维)
            commands::ops::ops_agent_ensure,
            commands::ops::ops_chat_session_list,
            commands::ops::ops_chat_session_create,
            commands::ops::ops_chat_session_delete,
            commands::ops::ops_chat_session_archive,
            commands::ops::ops_chat_session_bind_servers,
            commands::ops::ops_chat_session_search,
            commands::ops::ops_chat_session_export,
            commands::ops::ops_chat_history,
            commands::ops::ops_sub_agent_history,
            commands::ops::ops_chat_send,
            commands::ops::ops_chat_confirm,
            commands::ops::ops_chat_cancel,
            commands::ops::ops_chat_stop,
            commands::ops::ops_get_exec_output,
            // 服务器运维模式 (ops: 审计 / 备份 / 网关状态)
            commands::ops::ops_audit_list,
            commands::ops::ops_backup_list,
            commands::ops::ops_backup_content,
            commands::ops::ops_backup_restore,
            commands::ops::ops_gateway_status,
            // 服务器运维模式 (ops: 通知通道 Sprint 1)
            commands::ops_notify::ops_notify_channel_list,
            commands::ops_notify::ops_notify_channel_create,
            commands::ops_notify::ops_notify_channel_update,
            commands::ops_notify::ops_notify_channel_set_enabled,
            commands::ops_notify::ops_notify_channel_delete,
            commands::ops_notify::ops_notify_channel_test,
            commands::ops_notify::ops_notify_log_list,
            commands::ops_notify::ops_notify_log_by_alert,
            commands::ops_notify::ops_server_update_notify_channels,
            // 服务器运维模式 (ops: 快捷操作面板 Sprint 1)
            commands::ops_quick_action::ops_quick_action_list,
            commands::ops_quick_action::ops_quick_action_save,
            commands::ops_quick_action::ops_quick_action_delete,
            commands::ops_quick_action::ops_quick_action_run,
            commands::ops_quick_action::ops_quick_diagnose,
            // 服务器运维模式 (ops: 服务器分组 Sprint 2)
            commands::ops_server_group::ops_group_tree,
            commands::ops_server_group::ops_group_save,
            commands::ops_server_group::ops_group_delete,
            commands::ops_server_group::ops_server_move_group,
            commands::ops_server_group::ops_dynamic_rule_list,
            commands::ops_server_group::ops_dynamic_rule_save,
            commands::ops_server_group::ops_dynamic_rule_delete,
            commands::ops_server_group::ops_dynamic_rule_refresh,
            // 服务器运维模式 (ops: 知识图谱查询)
            commands::ops_graph::ops_kg_graph,
            commands::ops_graph::ops_kg_node_detail,
            // 服务器运维模式 (ops: 预测分析 Sprint 2)
            commands::ops_prediction::ops_prediction_list_by_metric,
            commands::ops_prediction::ops_prediction_get,
            commands::ops_prediction::ops_prediction_all,
            commands::ops_prediction::ops_metric_daily_series,
            commands::ops_prediction::ops_metric_monthly_series,
            commands::ops_prediction::ops_metric_yearly_series,
            commands::ops_prediction::ops_prediction_run,
            commands::ops_prediction::ops_metric_aggregate_now,
            commands::ops_prediction::ops_analysis_capacity,
            // 服务器运维模式 (ops: 报表与运营统计 Sprint 3)
            commands::ops_report::ops_report_list,
            commands::ops_report::ops_report_get,
            commands::ops_report::ops_report_generate,
            commands::ops_report::ops_report_export_excel,
            commands::ops_report::ops_report_export_markdown,
            // 服务器运维模式 (ops: 自动扫描 §3.2)
            commands::ops_scan::ops_scan_rule_list,
            commands::ops_scan::ops_scan_rule_set_enabled,
            commands::ops_scan::ops_scan_task_list,
            commands::ops_scan::ops_scan_task_save,
            commands::ops_scan::ops_scan_task_delete,
            commands::ops_scan::ops_scan_task_run,
            commands::ops_scan::ops_finding_list,
            commands::ops_scan::ops_finding_update_status,
            commands::ops_scan::ops_finding_batch_update_status,
            // 授权认证 (ServerAuthController: 9 端点)
            commands::server_auth::get_server_auth_status,
            commands::server_auth::get_bootstrap_status,
            commands::server_auth::get_token_status,
            commands::server_auth::create_auth_session,
            commands::server_auth::save_auth_result,
            commands::server_auth::logout_server_auth,
            commands::server_auth::refresh_auth_token,
            commands::server_auth::get_auth_session,
            commands::server_auth::cancel_auth_session,
            commands::server_auth::get_account_info,
            // 实时语音转写
            commands::voice::voice_transcribe_start,
            commands::voice::voice_transcribe_send,
            commands::voice::voice_transcribe_stop,
            // 音频文件转写
            commands::voice::transcribe_audio_file,
            // 渠道 (ChannelController: 2 端点)
            commands::channel::get_channel_by_id,
            commands::channel::list_channels,
            // 备份管理 (BackupController: 5 端点)
            commands::backup::list_backup_conversations,
            commands::backup::list_backup_files,
            commands::backup::list_backup_versions,
            commands::backup::get_backup_content,
            commands::backup::restore_backup,
            // 皮肤管理
            commands::skin::list_skins,
            commands::skin::get_skin,
            commands::skin::get_active_skin,
            commands::skin::activate_skin,
            commands::skin::install_skin,
            commands::skin::import_skin,
            commands::skin::install_skin_files,
            commands::skin::uninstall_skin,
            commands::skin::export_skin,
            commands::skin::read_skin_resource,
            commands::skin::write_skin_resource,
            commands::skin::list_market_skins,
            commands::skin::get_market_skin,
            commands::skin::download_market_skin,
            commands::skin::save_skin,
            commands::skin::create_skin,
            commands::skin::ai_generate_skin,
            // 检查更新
            commands::updater::get_app_version,
            commands::updater::check_update,
            commands::updater::start_download_update,
            commands::updater::get_update_status,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application");

    #[allow(unused_variables)]
    app.run(|app_handle, event| {
        #[cfg(target_os = "macos")]
        if let tauri::RunEvent::Reopen { .. } = event {
            if let Some(window) = app_handle.get_webview_window("main") {
                let _ = window.show();
                let _ = window.set_focus();
            }
        }
    });
}
