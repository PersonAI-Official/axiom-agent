//! axiom运维智能体 桌面应用主库
//!
//! 对应 Java `PersonAiSpringBootApplication`，替代 Spring Boot HTTP 服务，
//! 改造为 Tauri 桌面应用：前端 webview + Rust IPC，不启动任何 HTTP 服务。

use std::fs;
use std::io::Write as IoWrite;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, TrayIconBuilder, TrayIconEvent};
use tauri::Manager;
use tauri_plugin_dialog::DialogExt;
use tracing_subscriber::prelude::*;

pub mod cli;
pub mod commands;
mod config;
pub mod constants;
mod error;
mod handler;
pub mod plugin_proto;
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
        let dy = if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
            366
        } else {
            365
        };
        if remaining < dy {
            break;
        }
        remaining -= dy;
        y += 1;
    }
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let md: [u64; 12] = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let mut m = 0;
    for (i, &days_in) in md.iter().enumerate() {
        if remaining < days_in {
            m = i;
            break;
        }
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

            // macOS .app 的可执行文件位于 <app>.app/Contents/MacOS；不要回退到
            // 编译机上的 CARGO_MANIFEST_DIR，否则生产包会误把源码目录当作项目根。
            if exe_dir.file_name().and_then(|name| name.to_str()) == Some("MacOS")
                && exe_dir
                    .parent()
                    .and_then(|contents| contents.file_name())
                    .and_then(|name| name.to_str())
                    == Some("Contents")
            {
                if let Some(app_bundle) = exe_dir.parent().and_then(|contents| contents.parent()) {
                    return app_bundle.to_path_buf();
                }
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
/// 注意：macOS 打包 .app 的安装目录不可写，setup 中数据目录会改用
/// 用户应用数据目录（见 setup 内的 cfg(target_os = "macos") 分支）。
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
    // macOS 打包版 .app 安装目录不可写：日志与数据同放用户应用数据目录
    // （与 Tauri app_data_dir 一致：~/Library/Application Support/<identifier>）。
    #[cfg(target_os = "macos")]
    if !cfg!(debug_assertions) {
        let home = std::env::var_os("HOME")?;
        return Some(std::path::PathBuf::from(home)
            .join("Library/Application Support")
            .join("cn.com.pucong.axiom.agent.desktop")
            .join("data")
            .join("logs"));
    }
    Some(get_data_root().join("data").join("logs"))
}

/// 清理上次自更新遗留的 `.old` / `.new` 文件（幂等，失败忽略）。
/// 旧 exe 在更新助手进程退出前仍被占用，这里做几次短暂重试；清理不掉则留待下次启动。
pub(crate) fn cleanup_stale_update_files() {
    let Ok(exe) = std::env::current_exe() else { return };
    let Some(dir) = exe.parent() else { return };
    let Some(name) = exe.file_name().map(|n| n.to_string_lossy().to_string()) else { return };
    for suffix in ["old", "new"] {
        let path = dir.join(format!("{}.{}", name, suffix));
        for _ in 0..3 {
            match std::fs::symlink_metadata(&path) {
                Ok(meta) => {
                    let res = if meta.is_dir() {
                        std::fs::remove_dir_all(&path)
                    } else {
                        std::fs::remove_file(&path)
                    };
                    if res.is_ok() {
                        break;
                    }
                }
                Err(_) => break,
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
    }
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
        if let Ok(mut f) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
        {
            // 写入 UTF-8 BOM，防止 Windows 编辑器按 GBK 解析导致中文乱码
            if f.metadata().map(|meta| meta.len() == 0).unwrap_or(false) {
                let _ = f.write_all(&[0xEF, 0xBB, 0xBF]);
            }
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
        .create(true)
        .append(true)
        .open(&log_path)
    {
        Ok(f) => f,
        Err(_) => return,
    };
    let (nb, guard) = tracing_appender::non_blocking(file);
    if let Ok(mut g) = TRACING_GUARD.lock() {
        *g = Some(guard);
    }
    // 文件层过滤器：此处原先没有任何过滤，导致依赖库的 DEBUG/TRACE（russh 的逐帧
    // `reading, seqn = ...`、h2/hyper 连接池、rustls 握手等）全量落盘 —— desktop.log
    // 因此涨到数百 MB，真正的渠道 ERROR（如微信会话失效）被淹没在噪声里。
    // 默认 `info`：保留本应用的 INFO/WARN/ERROR 与依赖的 WARN+；把最吵的 SSH 库压到 warn。
    // 需要深挖时用环境变量覆盖，例如 `RUST_LOG=debug,russh=trace`。
    let file_filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        tracing_subscriber::EnvFilter::new("info,russh=warn,russh_keys=warn")
    });
    let file_layer = tracing_subscriber::fmt::layer()
        .with_writer(nb)
        .with_ansi(false)
        .with_filter(file_filter);
    let console_layer = tracing_subscriber::fmt::layer()
        .with_writer(std::io::stdout)
        .with_filter(tracing_subscriber::filter::LevelFilter::WARN);
    tracing_subscriber::registry()
        .with(file_layer)
        .with(console_layer)
        .init();
}

// ==================== 基础 Tauri 命令 ====================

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
/// 首启的 init.sql 含 vec0 向量虚拟表，必须在 sqlite-vec 加载之后执行
/// （FTS 表均为 trigram 内置分词器，不依赖 libsimple/jieba）。
///
/// 无存量用户：init.sql 即完整基线（表结构与配置种子全部内联），启动仅需首启建表，
/// 不保留任何旧库升级的增量迁移。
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

    // 服务端地址是客户端登录门禁的必要配置。除了全新建库，还要覆盖
    // “表已存在但种子配置未完整执行”的半初始化数据库，避免新机器首启
    // 直接进入 server_auth_base_url 缺失状态。
    ensure_server_url(conn)?;

    // 数据库安全管理（02-数据库设计 §3.4.18-3.4.21）：幂等建表 + 种子键 + 加列，
    // 首启与存量库升级均走这里（CREATE TABLE IF NOT EXISTS / INSERT OR IGNORE / PRAGMA 判列）
    migrate_datasource_schema(conn)?;

    migrate_quest_model_columns(conn)?;

    // 固定 token 限制配置已废弃（上下文压缩改由动态模型窗口解析驱动），存量库幂等清理
    conn.execute_batch(
        "DELETE FROM `system_config` WHERE `config_key` IN ('sessionMaxWindowToken', 'reactMaxLoopToken');",
    )?;

    // 升版 V1_1_3：告警自动排查防抖窗口默认值 30 分钟 → 2 小时（init.sql 种子已同步为 120），
    // 存量库只矫正仍为旧默认值 '30' 的行，用户已自定义的其他值不动（幂等）
    conn.execute_batch(include_str!(
        "../../migrations/V1_1_3_20260921__ops_analyze_debounce_2h.sql"
    ))?;

    // 升版 V1_1_4：新增看板组件表 ops_widget（新库 init.sql 已含该表，存量库幂等建表）
    conn.execute_batch(include_str!(
        "../../migrations/V1_1_4_20260925__ops_widget.sql"
    ))?;

    // 升版 V1_1_5：ops_widget 幂等加列 always_on_top（桌面窗口置顶）
    migrate_widget_always_on_top(conn)?;

    // 升版 V1_1_6：清空存量持久化的看板窗口尺寸，使默认尺寸 340×260 → 560×420
    // （widget.rs WIDGET_WINDOW_DEFAULT_*）对已开过窗的看板生效（幂等）
    conn.execute_batch(include_str!(
        "../../migrations/V1_1_6_20260926__ops_widget_window_size_reset.sql"
    ))?;

    // 指标采样表补齐磁盘总量列（资源水位展示用；新库 init.sql 已含该列，存量库幂等加列）
    migrate_server_metric_disk_total(conn)?;

    // 指标采样表增加来源列（外部指标源用；新库 init.sql 已含该列，存量库幂等加列）
    migrate_server_metric_source(conn)?;

    // 服务器资产表增加指标来源/实例列（外部指标源用；新库 init.sql 已含该列，存量库幂等加列）
    migrate_server_metric_columns(conn)?;

    // 长期记忆节点补齐来源出处列（资源/会话隔离，修复跨机记忆串台；
    // 新库 init.sql 已含该列，存量库幂等加列）
    migrate_kg_scope_columns(conn)?;

    // 升版 V1_1_7：可观测数据源清单表 ops_obs_source（新库 init.sql 已含该表）+ 旧单条全局
    // 配置一次性迁移为各 1 条记录（幂等：按 kind 标记位 + 该 kind 无记录 + 旧地址非空）
    migrate_obs_sources(conn)?;

    // 升版 V1_1_8：中间件与应用资源管理（ops_resource / 通用指标 / 告警规则 / 采集日志），
    // 并给 ops_alert 补齐实体化列（entity_type / entity_id / rule_key，幂等加列）
    migrate_ops_resource(conn)?;

    // SQLite 空间治理：存量库一次性转换 auto_vacuum=INCREMENTAL（新库在
    // `DbPool::open` 建表前已设置，这里直接跳过）。转换必须在扩展加载之后、
    // 且与设置 PRAGMA 处于同一条连接；失败或磁盘余量不足只告警，下次启动重试。
    match crate::config::db_space::ensure_incremental_space(conn) {
        Ok(true) => app_log("数据库空间回收已启用（auto_vacuum=INCREMENTAL）"),
        Ok(false) => {}
        Err(e) => app_log(&format!("数据库空间回收转换失败（不影响启动）：{e}")),
    }

    Ok(())
}

/// 老库迁移：中间件 / 应用资源管理表结构 + 告警实体化列（幂等）
///
/// 表结构语句在 `migrations/V1_1_8_20261023__ops_resource.sql`（全部 IF NOT EXISTS），
/// 对全新库不会重复建表；`ops_alert` 的三列由 `ensure_alert_entity_columns` 以
/// `PRAGMA table_info` 判列方式补齐（SQLite 无 ADD COLUMN IF NOT EXISTS）。
fn migrate_ops_resource(conn: &crab_storage::Connection) -> crab_storage::Result<()> {
    ensure_alert_entity_columns(conn)?;
    conn.execute_batch(include_str!(
        "../../migrations/V1_1_8_20261023__ops_resource.sql"
    ))?;
    Ok(())
}

/// 老库迁移：ops_alert 增加实体化列（幂等；仅表已存在时调用）
///
/// 存量告警一律视为服务器告警：entity_type 默认 'server'，entity_id 留空，
/// 读取侧用 `COALESCE(NULLIF(entity_id, ''), server_id)` 兼容，无需回填数据。
fn ensure_alert_entity_columns(conn: &crab_storage::Connection) -> crab_storage::Result<()> {
    let table_exists: i64 = conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'ops_alert'",
        [],
        |row| row.get(0),
    )?;
    if table_exists == 0 {
        return Ok(());
    }
    for (column, sql) in [
        (
            "entity_type",
            "ALTER TABLE ops_alert ADD COLUMN entity_type VARCHAR(20) NOT NULL DEFAULT 'server'",
        ),
        (
            "entity_id",
            "ALTER TABLE ops_alert ADD COLUMN entity_id VARCHAR(60) NOT NULL DEFAULT ''",
        ),
        (
            "rule_key",
            "ALTER TABLE ops_alert ADD COLUMN rule_key VARCHAR(120) NOT NULL DEFAULT ''",
        ),
    ] {
        let has_column: i64 = conn.query_row(
            "SELECT count(*) FROM pragma_table_info('ops_alert') WHERE name = ?",
            [column],
            |row| row.get(0),
        )?;
        if has_column == 0 {
            conn.execute_batch(sql)?;
            app_log(&format!("表 ops_alert 幂等加列 {column} 完成"));
        }
    }
    Ok(())
}

/// 老库迁移：可观测数据源清单表 + 旧单条全局配置一次性迁移（幂等）
///
/// 表结构与一次性数据迁移语句都在 `migrations/V1_1_7_20261021__ops_obs_source.sql` 中，
/// 对全新库（init.sql 已建表、无旧配置）与存量库（有旧配置）都安全：
/// - 建表 / 唯一索引：`IF NOT EXISTS`；
/// - 数据迁移：仅当「标记位未写、该 kind 无记录、旧地址非空」三者同时成立才插入。
fn migrate_obs_sources(conn: &crab_storage::Connection) -> crab_storage::Result<()> {
    // 表已存在（早期版本建过表）时先补齐缺失列——紧随其后的数据迁移会引用这些列
    let table_exists: i64 = conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'ops_obs_source'",
        [],
        |row| row.get(0),
    )?;
    if table_exists > 0 {
        ensure_obs_source_columns(conn)?;
    }
    conn.execute_batch(include_str!(
        "../../migrations/V1_1_7_20261021__ops_obs_source.sql"
    ))?;
    Ok(())
}

/// 老库迁移：ops_obs_source 补齐缺失列（幂等；仅表已存在时调用）
fn ensure_obs_source_columns(conn: &crab_storage::Connection) -> crab_storage::Result<()> {
    for (column, sql) in [(
        "tag_queries",
        "ALTER TABLE ops_obs_source ADD COLUMN tag_queries TEXT NOT NULL DEFAULT ''",
    )] {
        let has_column: i64 = conn.query_row(
            "SELECT count(*) FROM pragma_table_info('ops_obs_source') WHERE name = ?",
            [column],
            |row| row.get(0),
        )?;
        if has_column == 0 {
            conn.execute_batch(sql)?;
            app_log(&format!("表 ops_obs_source 幂等加列 {column} 完成"));
        }
    }
    Ok(())
}

/// 老库迁移：kg_entities 增加来源出处列 server_ids / quest_ids（幂等）
fn migrate_kg_scope_columns(conn: &crab_storage::Connection) -> crab_storage::Result<()> {
    for column in ["server_ids", "quest_ids"] {
        let has_column: i64 = conn.query_row(
            "SELECT count(*) FROM pragma_table_info('kg_entities') WHERE name = ?",
            [column],
            |row| row.get(0),
        )?;
        if has_column == 0 {
            conn.execute_batch(&format!(
                "ALTER TABLE kg_entities ADD COLUMN {column} TEXT"
            ))?;
        }
    }
    Ok(())
}

/// 老库迁移：ops_server_metric 增加磁盘总量列（幂等）
fn migrate_server_metric_disk_total(conn: &crab_storage::Connection) -> crab_storage::Result<()> {
    let has_disk_total: i64 = conn.query_row(
        "SELECT count(*) FROM pragma_table_info('ops_server_metric') WHERE name = 'disk_total_mb'",
        [],
        |row| row.get(0),
    )?;
    if has_disk_total == 0 {
        conn.execute_batch(
            "ALTER TABLE ops_server_metric ADD COLUMN disk_total_mb REAL NOT NULL DEFAULT 0",
        )?;
    }
    Ok(())
}

/// 老库迁移：ops_server_metric 增加指标来源列（幂等）
fn migrate_server_metric_source(conn: &crab_storage::Connection) -> crab_storage::Result<()> {
    let has_source: i64 = conn.query_row(
        "SELECT count(*) FROM pragma_table_info('ops_server_metric') WHERE name = 'source'",
        [],
        |row| row.get(0),
    )?;
    if has_source == 0 {
        conn.execute_batch(
            "ALTER TABLE ops_server_metric ADD COLUMN source VARCHAR(20) NOT NULL DEFAULT 'ssh'",
        )?;
    }
    Ok(())
}

/// 老库迁移：ops_server 增加指标来源/实例列（幂等）
fn migrate_server_metric_columns(conn: &crab_storage::Connection) -> crab_storage::Result<()> {
    for (column, sql) in [
        ("metric_source", "ALTER TABLE ops_server ADD COLUMN metric_source VARCHAR(20) NOT NULL DEFAULT 'ssh'"),
        ("metric_instance", "ALTER TABLE ops_server ADD COLUMN metric_instance VARCHAR(500) NOT NULL DEFAULT ''"),
    ] {
        let has_column: i64 = conn.query_row(
            "SELECT count(*) FROM pragma_table_info('ops_server') WHERE name = ?",
            [column],
            |row| row.get(0),
        )?;
        if has_column == 0 {
            conn.execute_batch(sql)?;
        }
    }
    Ok(())
}

/// 老库迁移：ops_widget 增加桌面窗口置顶列（幂等；新库 init.sql 已含该列）
fn migrate_widget_always_on_top(conn: &crab_storage::Connection) -> crab_storage::Result<()> {
    let has_always_on_top: i64 = conn.query_row(
        "SELECT count(*) FROM pragma_table_info('ops_widget') WHERE name = 'always_on_top'",
        [],
        |row| row.get(0),
    )?;
    if has_always_on_top == 0 {
        conn.execute_batch(include_str!(
            "../../migrations/V1_1_5_20260926__ops_widget_always_on_top.sql"
        ))?;
    }
    Ok(())
}

/// 老库迁移：quest_info 增加会话模型偏好列（幂等）
///
/// 新库的 init.sql 已含 model_code / model_type 列；老库在此幂等补齐。
/// 会话创建/每次发送时写入用户选择的模型，消息队列与无状态恢复路径未显式
/// 指定模型时回退读取该偏好。
fn migrate_quest_model_columns(conn: &crab_storage::Connection) -> crab_storage::Result<()> {
    let has_model_code: i64 = conn.query_row(
        "SELECT count(*) FROM pragma_table_info('quest_info') WHERE name = 'model_code'",
        [],
        |row| row.get(0),
    )?;
    if has_model_code == 0 {
        conn.execute_batch("ALTER TABLE quest_info ADD COLUMN model_code VARCHAR(200)")?;
    }
    let has_model_type: i64 = conn.query_row(
        "SELECT count(*) FROM pragma_table_info('quest_info') WHERE name = 'model_type'",
        [],
        |row| row.get(0),
    )?;
    if has_model_type == 0 {
        conn.execute_batch("ALTER TABLE quest_info ADD COLUMN model_type VARCHAR(20)")?;
    }
    app_log("quest_info 补齐 model_code / model_type 列");
    Ok(())
}

/// 数据库安全管理模块幂等迁移（§3.1~§3.5 / §10.6）
fn migrate_datasource_schema(conn: &crab_storage::Connection) -> crab_storage::Result<()> {
    // §3.1 数据源资产表
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS `ops_datasource` (
            `id` VARCHAR(60) PRIMARY KEY,
            `name` VARCHAR(300) NOT NULL,
            `db_type` VARCHAR(30) NOT NULL,
            `host` VARCHAR(300) NOT NULL,
            `port` INTEGER NOT NULL DEFAULT 0,
            `database` VARCHAR(300) NOT NULL DEFAULT '',
            `username` VARCHAR(100) NOT NULL DEFAULT '',
            `auth_type` VARCHAR(20) NOT NULL DEFAULT 'password',
            `credential_encrypted` TEXT,
            `ssl_mode` VARCHAR(20) NOT NULL DEFAULT 'disabled',
            `driver_params` TEXT NOT NULL DEFAULT '',
            `tags` VARCHAR(500) NOT NULL DEFAULT '',
            `location` VARCHAR(200) NOT NULL DEFAULT '',
            `status` VARCHAR(20) NOT NULL DEFAULT 'offline',
            `last_connected_at` DATETIME,
            `group_id` VARCHAR(60) NOT NULL DEFAULT '',
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE INDEX IF NOT EXISTS `idx_ops_datasource_status` ON `ops_datasource` (`status`);
        CREATE INDEX IF NOT EXISTS `idx_ops_datasource_db_type` ON `ops_datasource` (`db_type`);

        -- §3.2 SQL 执行记录表
        CREATE TABLE IF NOT EXISTS `ops_sql_exec_record` (
            `id` VARCHAR(60) PRIMARY KEY,
            `session_id` VARCHAR(60),
            `datasource_id` VARCHAR(60) NOT NULL,
            `datasource_name` VARCHAR(300) NOT NULL DEFAULT '',
            `database` VARCHAR(300) NOT NULL DEFAULT '',
            `operator` VARCHAR(100) NOT NULL DEFAULT '',
            `sql_text` TEXT NOT NULL,
            `sql_type` VARCHAR(20) NOT NULL,
            `risk` VARCHAR(20) NOT NULL,
            `status` VARCHAR(20) NOT NULL,
            `rows_affected` INTEGER,
            `output` TEXT,
            `duration` INTEGER NOT NULL DEFAULT 0,
            `confirmed_by` VARCHAR(100),
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP,
            `update_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE INDEX IF NOT EXISTS `idx_sql_exec_record_ds` ON `ops_sql_exec_record` (`datasource_id`, `create_time`);
        CREATE INDEX IF NOT EXISTS `idx_sql_exec_record_risk` ON `ops_sql_exec_record` (`risk`, `status`);

        -- §3.3 数据源指标采样表（七大类固定列，复制类无主从记 -1）
        CREATE TABLE IF NOT EXISTS `ops_datasource_metric` (
            `id` VARCHAR(60) PRIMARY KEY,
            `datasource_id` VARCHAR(60) NOT NULL,
            `connected` INTEGER NOT NULL DEFAULT 0,
            `latency_ms` REAL NOT NULL DEFAULT 0,
            `active_conns` INTEGER NOT NULL DEFAULT 0,
            `max_conns` INTEGER NOT NULL DEFAULT 0,
            `conn_used_pct` REAL NOT NULL DEFAULT 0,
            `max_used_conns` INTEGER NOT NULL DEFAULT 0,
            `threads_running` INTEGER NOT NULL DEFAULT 0,
            `threads_connected` INTEGER NOT NULL DEFAULT 0,
            `threads_created` INTEGER NOT NULL DEFAULT 0,
            `sleep_conns` INTEGER NOT NULL DEFAULT 0,
            `aborted_conns` INTEGER NOT NULL DEFAULT 0,
            `long_running_queries` INTEGER NOT NULL DEFAULT 0,
            `long_running_txs` INTEGER NOT NULL DEFAULT 0,
            `qps` REAL NOT NULL DEFAULT 0,
            `qps_select` REAL NOT NULL DEFAULT 0,
            `qps_insert` REAL NOT NULL DEFAULT 0,
            `qps_update` REAL NOT NULL DEFAULT 0,
            `qps_delete` REAL NOT NULL DEFAULT 0,
            `qps_commit` REAL NOT NULL DEFAULT 0,
            `tps` REAL NOT NULL DEFAULT 0,
            `slow_queries` INTEGER NOT NULL DEFAULT 0,
            `slow_query_rate` REAL NOT NULL DEFAULT 0,
            `select_scan` INTEGER NOT NULL DEFAULT 0,
            `full_join_scan` INTEGER NOT NULL DEFAULT 0,
            `tmp_disk_tables` INTEGER NOT NULL DEFAULT 0,
            `sort_merge_passes` INTEGER NOT NULL DEFAULT 0,
            `row_lock_waits` INTEGER NOT NULL DEFAULT 0,
            `row_lock_wait_us` REAL NOT NULL DEFAULT 0,
            `table_lock_waits` INTEGER NOT NULL DEFAULT 0,
            `deadlocks` INTEGER NOT NULL DEFAULT 0,
            `blocking_sessions` INTEGER NOT NULL DEFAULT 0,
            `buffer_pool_hit_ratio` REAL NOT NULL DEFAULT 0,
            `buffer_pool_used_pct` REAL NOT NULL DEFAULT 0,
            `dirty_page_pct` REAL NOT NULL DEFAULT 0,
            `repl_io_running` INTEGER NOT NULL DEFAULT -1,
            `repl_sql_running` INTEGER NOT NULL DEFAULT -1,
            `repl_lag_sec` INTEGER NOT NULL DEFAULT -1,
            `relay_log_pending` INTEGER NOT NULL DEFAULT 0,
            `data_size_mb` REAL NOT NULL DEFAULT 0,
            `index_size_mb` REAL NOT NULL DEFAULT 0,
            `data_free_mb` REAL NOT NULL DEFAULT 0,
            `log_size_mb` REAL NOT NULL DEFAULT 0,
            `connection_errors` INTEGER NOT NULL DEFAULT 0,
            `rollback_rate` REAL NOT NULL DEFAULT 0,
            `open_tables` INTEGER NOT NULL DEFAULT 0,
            `extra_json` TEXT,
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE INDEX IF NOT EXISTS `idx_ds_metric_time` ON `ops_datasource_metric` (`datasource_id`, `create_time`);

        -- §3.4 小时/日两级聚合表（结构对齐 ops_metric_hourly / ops_metric_daily）
        CREATE TABLE IF NOT EXISTS `ops_datasource_metric_hourly` (
            `id` VARCHAR(60) PRIMARY KEY,
            `datasource_id` VARCHAR(60) NOT NULL,
            `metric` VARCHAR(60) NOT NULL,
            `hour` VARCHAR(20) NOT NULL,
            `avg` REAL NOT NULL DEFAULT 0,
            `min` REAL NOT NULL DEFAULT 0,
            `max` REAL NOT NULL DEFAULT 0,
            `p95` REAL NOT NULL DEFAULT 0,
            `sample_count` INTEGER NOT NULL DEFAULT 0,
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        CREATE TABLE IF NOT EXISTS `ops_datasource_metric_daily` (
            `id` VARCHAR(60) PRIMARY KEY,
            `datasource_id` VARCHAR(60) NOT NULL,
            `metric` VARCHAR(60) NOT NULL,
            `day` VARCHAR(10) NOT NULL,
            `avg` REAL NOT NULL DEFAULT 0,
            `min` REAL NOT NULL DEFAULT 0,
            `max` REAL NOT NULL DEFAULT 0,
            `p95` REAL NOT NULL DEFAULT 0,
            `sample_count` INTEGER NOT NULL DEFAULT 0,
            `create_time` DATETIME DEFAULT CURRENT_TIMESTAMP
        );
        "#,
    )?;

    // §3.5 system_config 种子键（INSERT OR IGNORE 幂等；照 opsAlertAutoHandle 等种子写法）
    conn.execute_batch(
        r#"
        INSERT OR IGNORE INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`) VALUES
        ('71', 'opsDbConfirmLevel', 'medium', 'SQL执行确认等级阈值（auto/safe/low/medium/high/critical），达到该等级需人工确认', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('72', 'opsDbReadOnlyEnabled', 'true', 'SQL控制台只读模式（开启后控制台手动执行的非select SQL一律需人工确认；仅作用于SQL控制台，不影响LLM工具的确认判定）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('73', 'opsDbTestTimeoutSec', '10', '数据源连接测试超时（秒，3-60）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('74', 'opsDbQueryMaxRows', '1000', '单次查询返回行数上限', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('75', 'opsDbQueryTimeoutSec', '30', '单条SQL执行超时（秒）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('76', 'opsDbCollectIntervalSec', '60', '数据源指标采集间隔（秒，10-3600）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('77', 'opsDbMetricRetentionHours', '24', '数据源指标明细保留时长（小时）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('78', 'opsDbSqlExecRecordRetentionDays', '90', 'SQL执行记录保留时长（天），过期由聚合器周期清理', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('79', 'opsDbOfflineFailCount', '3', '连续采集失败次数，达到判定数据源失联', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('80', 'opsDbConnPctCritical', '90', '数据源连接使用率告警阈值（%），达到触发critical', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('81', 'opsDbConnPctWarning', '75', '数据源连接使用率告警阈值（%），达到触发warning', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('82', 'opsDbThreadsRunningThreshold', '50', '正在执行查询数（threads_running）告警阈值', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('83', 'opsDbSlowQueryThreshold', '10', '窗口慢查询数告警阈值', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('84', 'opsDbSlowQueryRateWarning', '10', '慢查询率告警阈值（%）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('85', 'opsDbLongQuerySec', '60', '判定长查询会话的秒数阈值', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('86', 'opsDbLongTxSec', '60', '判定长事务会话的秒数阈值', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('87', 'opsDbReplLagCritical', '60', '主从延迟critical阈值（秒）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('88', 'opsDbRollbackRateWarning', '5', '事务回滚率告警阈值（%）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('89', 'opsDbConnErrorsWarning', '10', '周期内连接错误数告警阈值', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('90', 'opsDbAggregateHourlyIntervalSec', '3600', '数据源指标小时聚合周期（秒，300-86400）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('91', 'opsDbAggregateDailyIntervalSec', '86400', '数据源指标日聚合周期（秒，3600-604800）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('92', 'opsDbScanIntervalSec', '3600', '数据库安全巡检周期（秒）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('93', 'opsDbAutoFixScope', '以下是可以自动修复的场景：
连接数耗尽：自动终止（killSession）空闲或长时间无活动的会话，释放连接资源。
慢查询/长查询堆积：自动终止执行时间过长的查询会话，恢复实例响应能力。
长事务/死锁：自动终止阻塞其他会话的长事务或死锁会话。
Redis 缓存异常：自动清理过期 key 或执行低危清理命令。
其他情况的问题或故障，只需要分析原因即可。', '数据源告警分析处理LLM允许自动修复的场景说明（注入处理提示词；由 opsDbAutoHandle 开关控制是否生效）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('94', 'opsRedisHitRatioWarning', '90', 'Redis缓存命中率告警阈值（%），低于则warning', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('95', 'opsDbAutoHandle', 'false', '是否开启数据源告警分析LLM自动修复（关闭则仅分析原因并给出建议，默认关闭）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('96', 'opsAlertFixRejectLevel', 'high', '服务器告警分析处理-开启自动修复时脚本执行等级限制（safe/low/medium/high/critical），该值为允许自动执行的最高等级，无人值守流程中超过该等级的脚本直接拒绝执行', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('97', 'opsAlertAnalyzeRejectLevel', 'medium', '服务器告警分析处理-关闭自动修复（仅分析）时脚本执行等级限制（safe/low/medium/high/critical），该值为允许自动执行的最高等级，无人值守流程中超过该等级的脚本直接拒绝执行', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('98', 'opsDbFixRejectLevel', 'high', '数据库告警分析处理-开启自动修复时命令执行等级限制（safe/low/medium/high/critical），该值为允许自动执行的最高等级，无人值守流程中超过该等级的命令直接拒绝执行', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('99', 'opsDbAnalyzeRejectLevel', 'medium', '数据库告警分析处理-关闭自动修复（仅分析）时命令执行等级限制（safe/low/medium/high/critical），该值为允许自动执行的最高等级，无人值守流程中超过该等级的命令直接拒绝执行', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('104', 'opsAlertSmartAnalysis', 'false', '告警触发时是否启动运维智能体分析（默认关闭）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP);
        "#,
    )?;

    // 服务器指标采集扩充：系统线程总数 / 内核线程上限（存量库幂等加列 + 种子告警阈值键）
    ensure_column(conn, "ops_server_metric", "physical_memory_mb", "REAL NOT NULL DEFAULT 0")?;
    ensure_column(conn, "ops_server_metric", "disks_json", "TEXT NOT NULL DEFAULT '[]'")?;
    ensure_column(conn, "ops_server_metric", "thread_count", "INTEGER NOT NULL DEFAULT 0")?;
    ensure_column(conn, "ops_server_metric", "max_threads", "INTEGER NOT NULL DEFAULT 0")?;
    conn.execute_batch(
        r#"
        INSERT OR IGNORE INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`) VALUES
        ('100', 'opsAlertThreadThreshold', '85', '线程数占比告警阈值（%，系统线程总数/内核线程上限 threads-max），达到触发warning', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP);
        "#,
    )?;

    // 服务/容器 URL 可访问性探测：ops_server_service 幂等加列 probe_url + 种子开关/超时键
    ensure_column(conn, "ops_server_service", "probe_url", "TEXT")?;
    conn.execute_batch(
        r#"
        INSERT OR IGNORE INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`) VALUES
        ('101', 'opsUrlProbeEnabled', '1', '服务/容器 URL 可访问性探测开关（1 开启 / 0 关闭），对绑定了探测地址的服务周期 GET 探测', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP),
        ('102', 'opsUrlProbeTimeoutSec', '5', 'URL 可访问性探测超时（秒，1-60）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP);
        "#,
    )?;

    // 使用等级（13-使用等级功能设计）：三档递进裁剪页面入口/智能体工具/后台引擎；
    // 默认 basic（初级），低门槛起步，需要的用户在设置页提升等级
    conn.execute_batch(
        r#"
        INSERT OR IGNORE INTO `system_config` (`id`, `config_key`, `config_value`, `config_desc`, `create_time`, `update_time`) VALUES
        ('103', 'usageLevel', 'basic', '使用等级（basic 初级 / intermediate 中级 / advanced 高级），控制页面菜单、智能体工具与后台引擎的三档递进裁剪；服务器/数据库指标采集与展示全等级开放（告警链路仅高级）', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP);
        "#,
    )?;

    // 4 个 *RejectLevel 键语义由「达到该等级即拒绝」调整为「超过该等级才拒绝」（配置值=允许自动执行的
    // 最高等级），缺省值相应降一档以保持原有行为：fix 键 critical→high、analyze 键 high→medium。
    // 仅迁移仍为旧描述且仍为旧缺省值的行（用户已自定义的不动；描述变更后幂等不再命中）
    conn.execute_batch(
        r#"
        UPDATE `system_config` SET `config_value` = 'high',
            `config_desc` = '服务器告警分析处理-开启自动修复时脚本执行等级限制（safe/low/medium/high/critical），该值为允许自动执行的最高等级，无人值守流程中超过该等级的脚本直接拒绝执行'
        WHERE `config_key` = 'opsAlertFixRejectLevel' AND `config_value` = 'critical' AND `config_desc` LIKE '%达到该等级%';
        UPDATE `system_config` SET `config_value` = 'medium',
            `config_desc` = '服务器告警分析处理-关闭自动修复（仅分析）时脚本执行等级限制（safe/low/medium/high/critical），该值为允许自动执行的最高等级，无人值守流程中超过该等级的脚本直接拒绝执行'
        WHERE `config_key` = 'opsAlertAnalyzeRejectLevel' AND `config_value` = 'high' AND `config_desc` LIKE '%达到该等级%';
        UPDATE `system_config` SET `config_value` = 'high',
            `config_desc` = '数据库告警分析处理-开启自动修复时命令执行等级限制（safe/low/medium/high/critical），该值为允许自动执行的最高等级，无人值守流程中超过该等级的命令直接拒绝执行'
        WHERE `config_key` = 'opsDbFixRejectLevel' AND `config_value` = 'critical' AND `config_desc` LIKE '%达到该等级%';
        UPDATE `system_config` SET `config_value` = 'medium',
            `config_desc` = '数据库告警分析处理-关闭自动修复（仅分析）时命令执行等级限制（safe/low/medium/high/critical），该值为允许自动执行的最高等级，无人值守流程中超过该等级的命令直接拒绝执行'
        WHERE `config_key` = 'opsDbAnalyzeRejectLevel' AND `config_value` = 'high' AND `config_desc` LIKE '%达到该等级%';
        "#,
    )?;

    // 存量库的 opsDbAutoFixScope 描述仍写「复用全局 opsAlertAutoHandle 开关」，幂等刷新为新开关说明
    conn.execute_batch(
        r#"
        UPDATE `system_config` SET `config_desc` = '数据源告警分析处理LLM允许自动修复的场景说明（注入处理提示词；由 opsDbAutoHandle 开关控制是否生效）'
        WHERE `config_key` = 'opsDbAutoFixScope' AND `config_desc` LIKE '%复用全局 opsAlertAutoHandle%';
        "#,
    )?;

    // opsDbReadOnlyEnabled 职责收窄为只管 SQL 控制台手动执行，幂等刷新存量库旧描述
    conn.execute_batch(
        r#"
        UPDATE `system_config` SET `config_desc` = 'SQL控制台只读模式（开启后控制台手动执行的非select SQL一律需人工确认；仅作用于SQL控制台，不影响LLM工具的确认判定）'
        WHERE `config_key` = 'opsDbReadOnlyEnabled' AND `config_desc` LIKE '%是否默认只读模式%';
        "#,
    )?;

    // opsDbAutoFixScope 默认值升级为场景清单（与服务器侧同款格式）；仅迁移仍等于旧默认值的行，
    // 用户自定义内容不覆盖（幂等：迁移后不再匹配旧文案）
    conn.execute_batch(
        r#"
        UPDATE `system_config` SET `config_value` = '以下是可以自动修复的场景：
连接数耗尽：自动终止（killSession）空闲或长时间无活动的会话，释放连接资源。
慢查询/长查询堆积：自动终止执行时间过长的查询会话，恢复实例响应能力。
长事务/死锁：自动终止阻塞其他会话的长事务或死锁会话。
Redis 缓存异常：自动清理过期 key 或执行低危清理命令。
其他情况的问题或故障，只需要分析原因即可。'
        WHERE `config_key` = 'opsDbAutoFixScope' AND `config_value` = '默认仅分析原因并给出建议；如需自动修复，请在此填写允许的修复场景（如：killSession 终止空闲/长查询会话；execSql 执行低危清理 SQL），范围外一律不做变更。';
        "#,
    )?;

    // opsAlertAutoFixScope 默认值扩充自动修复场景（句柄/inode、日志轮转、配置回滚、限流、校时、DNS、
    // 连接耗尽、证书续期及修复后验证要求）；仅迁移仍等于旧默认值的行，用户自定义内容不覆盖
    // （幂等：迁移后不再匹配旧文案）
    conn.execute_batch(
        r#"
        UPDATE `system_config` SET `config_value` = '以下是可以自动修复的场景：
磁盘空间不足：自动清理过期日志、临时文件、回收站或缓存目录，必要时对增长过快的日志执行 logrotate 强制轮转或压缩归档。
文件句柄/inode耗尽：自动清理无用句柄，重启或隔离句柄泄漏的进程，释放文件描述符与 inode 资源。
CPU/内存资源耗尽：自动杀掉消耗 CPU/内存最高的进程，重启“僵尸”进程，或对异常占用资源的进程进行隔离与限制；杀进程前可先尝试回收页缓存、整理 swap 等温和手段。
服务/进程未响应：自动重启因OOM（内存溢出）或被系统终止的关键服务进程；若服务因近期配置变更导致启动失败，自动回滚到上一个可用配置后重启。
节点故障：配合容器编排平台，自动将故障节点上的业务实例迁移至健康节点。
异常流量/攻击：自动触发防火墙策略，封锁恶意IP，或对异常来源执行限流。
系统时间漂移：自动重启校时服务（chronyd/ntpd）并强制同步系统时间。
DNS解析故障：自动刷新 DNS 缓存，必要时切换备用 DNS 服务器。
端口/连接耗尽（如TIME_WAIT堆积）：自动调整内核连接复用参数，或重启泄漏连接的应用进程。
证书即将过期：自动执行证书续期并重载依赖该证书的服务。
修复完成后需重新检查相关指标确认告警已恢复，未恢复时停止重复修复并给出人工处理建议。
其他情况的问题或故障，只需要分析原因即可。'
        WHERE `config_key` = 'opsAlertAutoFixScope' AND `config_value` = '以下是可以自动修复的场景：
磁盘空间不足：自动清理过期日志、临时文件、回收站或缓存目录。
CPU/内存资源耗尽：自动杀掉消耗 CPU/内存最高的进程，重启“僵尸”进程，或对异常占用资源的进程进行隔离与限制。
服务/进程未响应：自动重启因OOM（内存溢出）或被系统终止的关键服务进程。
节点故障：配合容器编排平台，自动将故障节点上的业务实例迁移至健康节点。
异常流量/攻击：自动触发防火墙策略，封锁恶意IP。
其他情况的问题或故障，只需要分析原因即可。';
        "#,
    )?;

    // §10.6 会话数据源白名单：ops_chat_session 幂等加列 datasource_ids（逗号分隔）
    ensure_column(
        conn,
        "ops_chat_session",
        "datasource_ids",
        "VARCHAR(2000) NOT NULL DEFAULT ''",
    )?;

    // §4.3 告警排查会话关联：ops_alert 幂等加列 analyze_quest_id
    // （排查被应用重启中断后，「重新触发」据此续跑原 quest 会话）
    ensure_column(conn, "ops_alert", "analyze_quest_id", "VARCHAR(60)")?;

    // 定时巡检任务目标绑定：schedule_task 幂等加列 target_type（server/database）/ target_ids（逗号分隔，空=全部）
    ensure_column(
        conn,
        "schedule_task",
        "target_type",
        "VARCHAR(20) NOT NULL DEFAULT 'server'",
    )?;
    ensure_column(
        conn,
        "schedule_task",
        "target_ids",
        "VARCHAR(2000) NOT NULL DEFAULT ''",
    )?;

    // 定时任务类型：schedule_task 幂等加列 task_type（dialog-对话任务 / script-脚本任务）、
    // script_content（脚本内容）与 match_value（脚本输出匹配值，输出包含才触发）
    ensure_column(
        conn,
        "schedule_task",
        "task_type",
        "VARCHAR(20) NOT NULL DEFAULT 'dialog'",
    )?;
    ensure_column(conn, "schedule_task", "script_content", "TEXT")?;
    ensure_column(
        conn,
        "schedule_task",
        "match_value",
        "VARCHAR(500) DEFAULT ''",
    )?;

    // §8.1 改造点 3：ops_scan_task 幂等加列 scope_type（存量行落 'server'，语义不变）；
    // 加列后把数据库巡检默认任务标记为数据源范围（UPDATE 幂等，引擎按列值判定任务范围）
    if !column_exists(conn, "ops_scan_task", "scope_type")? {
        conn.execute_batch(config::ops_scan_engine::OPS_SCAN_TASK_SCOPE_TYPE_ALTER)?;
        app_log("表 ops_scan_task 幂等加列 scope_type 完成");
    }
    conn.execute_batch(config::ops_scan_engine::OPS_SCAN_TASK_DB_SCOPE_UPDATE)?;

    Ok(())
}

/// 判断列是否存在（PRAGMA table_info）
fn column_exists(
    conn: &crab_storage::Connection,
    table: &str,
    column: &str,
) -> crab_storage::Result<bool> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info(`{table}`)"))?;
    let exists = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .flatten()
        .any(|name| name == column);
    Ok(exists)
}

/// 幂等加列：列不存在才执行 ALTER TABLE ADD COLUMN（存量库升级用）
fn ensure_column(
    conn: &crab_storage::Connection,
    table: &str,
    column: &str,
    column_def: &str,
) -> crab_storage::Result<()> {
    if !column_exists(conn, table, column)? {
        conn.execute_batch(&format!(
            "ALTER TABLE `{table}` ADD COLUMN `{column}` {column_def}"
        ))?;
        app_log(&format!("表 {table} 幂等加列 {column} 完成"));
    }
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

/// 幂等补齐服务端基础地址；已有非空用户配置不覆盖。
///
/// 不能使用 `INSERT OR IGNORE`：新库可能已有空的 `serverurl` 行，或固定 ID
/// 与其它种子冲突，二者都会让 SQLite 静默跳过插入，最终使首次登录缺少地址。
fn ensure_server_url(conn: &crab_storage::Connection) -> crab_storage::Result<()> {
    const DEFAULT_SERVER_URL: &str = "https://personai.chat/person-ai-index";
    conn.execute_batch(
        &format!(
            "INSERT INTO system_config \
             (id, config_key, config_value, config_desc, create_time, update_time) \
             SELECT lower(hex(randomblob(16))), 'serverurl', '{DEFAULT_SERVER_URL}', '服务端基础地址', CURRENT_TIMESTAMP, CURRENT_TIMESTAMP \
             WHERE NOT EXISTS (SELECT 1 FROM system_config WHERE config_key = 'serverurl'); \
             UPDATE system_config SET config_value = '{DEFAULT_SERVER_URL}', \
                 config_desc = '服务端基础地址', update_time = CURRENT_TIMESTAMP \
             WHERE config_key = 'serverurl' AND (config_value IS NULL OR trim(config_value) = '');"
        ),
    )?;
    Ok(())
}

#[cfg(test)]
mod migration_tests {
    use super::{ensure_server_url, migrate_obs_sources, migrate_ops_resource};

    /// V1_1_8：存量 Redis 数据源迁入 ops_resource（保留 id / 凭证 / 地址 / 库序号）、
    /// 数据源行删除、历史告警归档，且重复执行幂等；ops_alert 三列由 ensure 补齐。
    #[test]
    fn ops_resource_migration_moves_redis_datasource_and_archives_alerts() {
        let conn = config_db();
        conn.execute_batch(
            "CREATE TABLE ops_datasource (\
                id VARCHAR(60) PRIMARY KEY, name VARCHAR(200) NOT NULL DEFAULT '', \
                db_type VARCHAR(40) NOT NULL DEFAULT '', host VARCHAR(200) NOT NULL DEFAULT '', \
                port INTEGER DEFAULT 0, database_name VARCHAR(200) NOT NULL DEFAULT '', \
                username VARCHAR(200) NOT NULL DEFAULT '', credential_encrypted TEXT, \
                status VARCHAR(20) NOT NULL DEFAULT 'unknown', tags VARCHAR(500) DEFAULT '', \
                last_connected_at DATETIME, create_time DATETIME, update_time DATETIME\
            );",
        )
        .unwrap();
        // 实际列名是 database；上面先建基础表，再补列，避免与 SQLite 关键字冲突处理不一致
        conn.execute_batch("ALTER TABLE ops_datasource ADD COLUMN database VARCHAR(200) NOT NULL DEFAULT '';").unwrap();
        conn.execute_batch(
            "CREATE TABLE ops_alert (\
                id VARCHAR(60) PRIMARY KEY, server_id VARCHAR(60) NOT NULL DEFAULT '', \
                level VARCHAR(20) NOT NULL DEFAULT 'warning', message TEXT, \
                resolved INTEGER NOT NULL DEFAULT 0, resolved_at DATETIME, create_time DATETIME, update_time DATETIME\
            );",
        )
        .unwrap();
        conn.execute_batch(
            "INSERT INTO ops_datasource (id, name, db_type, host, port, database, credential_encrypted, status, tags, last_connected_at, create_time) \
             VALUES ('ds-redis-1', 'prod-cache', 'Redis', '10.0.0.9', 6379, '3', 'v1:cipher', 'online', '核心,缓存', '2026-10-20 10:00:00', '2026-09-01 08:00:00');",
        )
        .unwrap();
        conn.execute_batch(
            "INSERT INTO ops_datasource (id, name, db_type, host, port, database, credential_encrypted, status) \
             VALUES ('ds-mysql-1', 'prod-db', 'mysql', '10.0.0.10', 3306, 'app_db', 'v1:mysql', 'online');",
        )
        .unwrap();
        conn.execute_batch(
            "INSERT INTO ops_alert (id, server_id, level, message, resolved, create_time) \
             VALUES ('al-1', 'ds-redis-1', 'warning', '内存使用率 92% 超过阈值', 0, '2026-10-22 09:00:00');",
        )
        .unwrap();

        migrate_ops_resource(&conn).unwrap();
        // 二次执行：幂等（不重复迁入、不重复种配置、告警不会被二次追加后缀）
        migrate_ops_resource(&conn).unwrap();

        // 1) Redis 迁入资源表，id / 凭证 / 地址 / 库序号保留
        let rows: Vec<(String, String, String, String, String, String, String)> = conn
            .prepare("SELECT id, kind, type_code, name, address, credential, params_json FROM ops_resource")
            .unwrap()
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(rows.len(), 1, "只迁 Redis 一种类型");
        assert_eq!(rows[0].0, "ds-redis-1", "保留原数据源 id，保证告警/审计可追溯");
        assert_eq!(rows[0].1, "middleware");
        assert_eq!(rows[0].2, "redis");
        assert_eq!(rows[0].3, "prod-cache");
        assert_eq!(rows[0].4, "10.0.0.9:6379");
        assert_eq!(rows[0].5, "v1:cipher", "凭证密文原样搬运，不解密再加密");
        let plane: String = conn
            .query_row("SELECT data_plane FROM ops_resource WHERE id = 'ds-redis-1'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(plane, "collect", "Redis 应默认协议采集，而不是仅探活");
        assert_eq!(rows[0].6, "{\"source\":\"datasource\",\"database\":\"3\"}");

        // 2) 数据源侧 Redis 删除，MySQL 保留
        let ds: Vec<String> = conn
            .prepare("SELECT id FROM ops_datasource ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(ds, vec!["ds-mysql-1".to_string()]);

        // 3) 历史 Redis 告警归档（resolved=1 且标注原因，不重复追加）
        let (resolved, message): (i64, String) = conn
            .query_row("SELECT resolved, message FROM ops_alert WHERE id = 'al-1'", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(resolved, 1);
        assert!(message.contains("历史告警归档"), "message={message}");
        assert_eq!(message.matches("历史告警归档").count(), 1, "二次迁移不得重复追加后缀");

        // 4) 新增 8 个配置键，且幂等
        let keys: i64 = conn
            .query_row(
                "SELECT count(*) FROM system_config WHERE config_key LIKE 'opsResource%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(keys, 8, "八个采集/聚合配置键各一条");

        // 5) ops_alert 三列已补齐（ensure_alert_entity_columns）
        let cols: Vec<String> = conn
            .prepare("SELECT name FROM pragma_table_info('ops_alert')")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        for col in ["entity_type", "entity_id", "rule_key"] {
            assert!(cols.iter().any(|c| c == col), "缺少列 {col}: {cols:?}");
        }
    }

    fn config_db() -> crab_storage::Connection {
        let conn = crab_storage::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE system_config (\
                id VARCHAR(60) PRIMARY KEY, config_key VARCHAR(300) NOT NULL UNIQUE, \
                config_value TEXT, config_desc VARCHAR(500), create_time DATETIME, update_time DATETIME\
            );",
        ).unwrap();
        conn
    }

    #[test]
    fn default_server_url_repairs_empty_or_id_conflicted_config() {
        let conn = config_db();
        conn.execute_batch("INSERT INTO system_config (id, config_key, config_value) VALUES ('19', 'other', 'x');").unwrap();
        conn.execute_batch("INSERT INTO system_config (id, config_key, config_value) VALUES ('20', 'serverurl', '');").unwrap();
        ensure_server_url(&conn).unwrap();
        let url: String = conn.query_row("SELECT config_value FROM system_config WHERE config_key = 'serverurl'", [], |row| row.get(0)).unwrap();
        assert_eq!(url, "https://personai.chat/person-ai-index");
    }

    /// 旧单条全局配置 → ops_obs_source 各 1 条记录：字段原样搬运（含密文 token）、幂等、不复活
    #[test]
    fn obs_source_migration_copies_legacy_single_config_once() {
        let conn = config_db();
        conn.execute_batch(
            "INSERT INTO system_config (id, config_key, config_value) VALUES \
                ('m1', 'opsMetricSourceUrl', 'https://poseidon.example.com/api/monitor/prometheus/query_range/'), \
                ('m2', 'opsMetricSourceApiType', 'custom'), \
                ('m3', 'opsMetricSourceSeriesPath', 'data'), \
                ('m4', 'opsMetricSourceAuthScheme', 'bearer'), \
                ('m5', 'opsMetricSourceToken', 'v1:metric-cipher'), \
                ('m6', 'opsMetricSourceAllowlist', 'poseidon.example.com'), \
                ('m7', 'opsMetricSourceTagQueries', 'up\nnode_load1'), \
                ('t1', 'opsTraceSourceUrl', 'http://jaeger.example.com:16686/'), \
                ('t2', 'opsTraceSourceApiType', 'jaeger'), \
                ('t3', 'opsTraceSourceToken', 'v1:trace-cipher'), \
                ('t4', 'opsTraceSourceAllowlist', 'jaeger.example.com');",
        )
        .unwrap();

        migrate_obs_sources(&conn).unwrap();

        let rows: Vec<(String, String, String, String, String, String, String, i64)> = conn
            .prepare(
                "SELECT code, kind, name, tags, api_type, base_url, token, allow_intranet \
                 FROM ops_obs_source ORDER BY kind",
            )
            .unwrap()
            .query_map([], |r| {
                Ok((
                    r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?,
                    r.get(7)?,
                ))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(rows.len(), 2, "指标源 / 链路源各迁 1 条");
        // 指标源（kind 升序：metric 在前）
        assert_eq!(rows[0].0, "default");
        assert_eq!(rows[0].1, "metric");
        assert_eq!(rows[0].2, "默认指标源（迁移自原配置）");
        assert_eq!(rows[0].3, "迁移");
        assert_eq!(rows[0].4, "custom");
        assert_eq!(
            rows[0].5,
            "https://poseidon.example.com/api/monitor/prometheus/query_range/"
        );
        assert_eq!(rows[0].6, "v1:metric-cipher", "密文 token 原样搬，不解密再加密");
        // 链路源
        assert_eq!(rows[1].1, "trace");
        assert_eq!(rows[1].2, "默认链路源（迁移自原配置）");
        assert_eq!(rows[1].4, "jaeger");
        assert_eq!(rows[1].6, "v1:trace-cipher");
        // 旧 key 保留兜底（未删除）
        let kept: i64 = conn
            .query_row(
                "SELECT count(*) FROM system_config WHERE config_key LIKE 'opsMetricSource%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(kept, 7);
        // 迁移查询 / seriesPath / tagQueries 也搬过来
        let tag_queries: String = conn
            .query_row(
                "SELECT tag_queries FROM ops_obs_source WHERE kind = 'metric'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tag_queries, "up\nnode_load1");

        // 二次迁移：标记位 + 「该 kind 已有记录」双重保证 → 不重复插入
        migrate_obs_sources(&conn).unwrap();
        let count: i64 = conn
            .query_row("SELECT count(*) FROM ops_obs_source", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 2, "幂等：重复迁移不得再插一条");

        // 用户删除迁移出来的记录后重启：标记位存在 → 不把旧配置「复活」
        conn.execute_batch("DELETE FROM ops_obs_source;").unwrap();
        migrate_obs_sources(&conn).unwrap();
        let count: i64 = conn
            .query_row("SELECT count(*) FROM ops_obs_source", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 0, "已删除的源不得因重启被旧配置复活");
    }

    /// 全新库（无旧配置）：不插记录，但仍写标记位（幂等）
    #[test]
    fn obs_source_migration_no_legacy_config_inserts_nothing() {
        let conn = config_db();
        migrate_obs_sources(&conn).unwrap();
        let count: i64 = conn
            .query_row("SELECT count(*) FROM ops_obs_source", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 0);
        for key in ["opsObsSourceMigratedMetric", "opsObsSourceMigratedTrace"] {
            let marker: String = conn
                .query_row(
                    "SELECT config_value FROM system_config WHERE config_key = ?",
                    [key],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(marker, "1", "按 kind 的迁移标记应写入: {key}");
        }

        // 迁移后新增旧 key（异常场景）也不应再触发迁移
        conn.execute_batch(
            "INSERT INTO system_config (id, config_key, config_value) \
             VALUES ('x1', 'opsMetricSourceUrl', 'https://late.example.com');",
        )
        .unwrap();
        migrate_obs_sources(&conn).unwrap();
        let count: i64 = conn
            .query_row("SELECT count(*) FROM ops_obs_source", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 0, "标记位已写 → 不再迁移");
    }

    #[test]
    fn default_server_url_preserves_existing_user_value() {
        let conn = config_db();
        conn.execute_batch("INSERT INTO system_config (id, config_key, config_value) VALUES ('20', 'serverurl', 'https://intranet.example');").unwrap();
        ensure_server_url(&conn).unwrap();
        let url: String = conn.query_row("SELECT config_value FROM system_config WHERE config_key = 'serverurl'", [], |row| row.get(0)).unwrap();
        assert_eq!(url, "https://intranet.example");
    }
}

// ==================== 启动窗口适配 ====================

/// 主窗口启动尺寸适配：把窗口钳制到所在屏幕逻辑分辨率内并居中。
///
/// 不再使用 tauri.conf.json 的 `maximized: true`：macOS 上它经 tao 主线程
/// 异步 `zoom()` 实现，创建期窗口尚未落到目标屏幕，标准帧存在时序/多屏
/// 不确定性，实测会出现与配置和屏幕都对不上的超屏窗口（如 1428×937）。
/// 这里改为显式按显示器逻辑分辨率近似可用区（tao 不暴露 visibleFrame，
/// 预留菜单栏/标题栏/Dock 余量）钳制尺寸，行为跨平台跨屏幕确定。
fn fit_main_window_to_screen(app: &tauri::App) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    // 强制取消由 macOS 窗口状态恢复（或旧 maximized 配置）带来的最大化态，
    // 否则 set_size 可能被忽略，窗口仍会顶到菜单栏上方、超出屏幕。
    if window.is_maximized().unwrap_or(false) {
        let _ = window.unmaximize();
    }
    let Ok(Some(monitor)) = window.current_monitor() else {
        return;
    };
    let scale = monitor.scale_factor().max(1.0);
    let screen_w = monitor.size().width as f64 / scale;
    let screen_h = monitor.size().height as f64 / scale;
    // 可用区预留：宽 40（窗口边框），高 100（菜单栏 ~37 + 标题栏 ~28 + Dock 余量）
    let avail_w = (screen_w - 40.0).max(640.0);
    let avail_h = (screen_h - 100.0).max(480.0);
    let Ok(inner) = window.inner_size() else {
        return;
    };
    let (w, h) = (
        (inner.width as f64 / scale).min(avail_w),
        (inner.height as f64 / scale).min(avail_h),
    );
    // 未超屏时保持配置尺寸，不动用户窗口
    if (w - inner.width as f64 / scale).abs() > 0.5
        || (h - inner.height as f64 / scale).abs() > 0.5
    {
        let _ = window.set_size(tauri::LogicalSize::new(w, h));
    }
    let _ = window.center();
}

/// Windows 调试构建的 WebView2 用户数据目录。
///
/// dev 可执行文件未签名，直接写 `%LOCALAPPDATA%` 会被安全软件拦截（实测腾讯电脑管家会让
/// 新建目录/写文件返回“拒绝访问”），WebView2 初始化随之失败。本应用 data 目录是 dev 进程
/// 确定可写的位置（数据库、日志都在这里），因此把 profile 放在其下。发布构建返回 None，
/// 沿用 Tauri 默认的 `%LOCALAPPDATA%\<identifier>\EBWebView`。
pub(crate) fn dev_webview_data_dir() -> Option<std::path::PathBuf> {
    #[cfg(all(debug_assertions, target_os = "windows"))]
    {
        let dir = get_data_root().join("data").join("webview-dev");
        match std::fs::create_dir_all(&dir) {
            Ok(()) => Some(dir),
            Err(error) => {
                app_log(&format!(
                    "无法创建调试 WebView2 数据目录（{}），回退 Tauri 默认目录",
                    error
                ));
                None
            }
        }
    }
    #[cfg(not(all(debug_assertions, target_os = "windows")))]
    {
        None
    }
}

/// Tauri 默认 WebView2 profile 路径（仅用于日志与失败提示）
fn default_webview_profile(app: &tauri::App) -> std::path::PathBuf {
    app.path()
        .local_data_dir()
        .map(|dir| dir.join(&app.config().identifier).join("EBWebView"))
        .unwrap_or_default()
}

/// 创建主窗口。
///
/// 窗口仍使用 tauri.conf.json 的配置（main 窗口 `create` 设为 false，由这里显式 build），
/// 目的是在 Windows 调试构建里给 WebView2 指定**可写**的用户数据目录：未签名的 dev 可执行
/// 文件写 `%LOCALAPPDATA%` 会被安全软件拒绝，WebView2 因此报 0x800700AA（ERROR_BUSY）/
/// 0x8000FFFF / 拒绝访问，窗口创建失败。dev 改为放到本应用 data 目录下；发布构建不覆盖，
/// 沿用 Tauri 默认目录。
///
/// 返回实际使用的 WebView2 profile 路径（用于失败提示与日志）。
fn create_main_window(app: &tauri::App) -> Result<std::path::PathBuf, Box<dyn std::error::Error>> {
    let window_config = app
        .config()
        .app
        .windows
        .iter()
        .find(|window| window.label == "main")
        .ok_or("tauri.conf.json 缺少 label=main 的主窗口配置")?
        .clone();

    let mut builder = tauri::WebviewWindowBuilder::from_config(app.handle(), &window_config)?;
    let mut profile = default_webview_profile(app);

    if let Some(user_data_dir) = dev_webview_data_dir() {
        profile = user_data_dir.join("EBWebView");
        app_log(&format!("调试构建 WebView2 数据目录: {}", profile.display()));
        builder = builder.data_directory(user_data_dir);
    }

    builder.build()?;
    Ok(profile)
}

/// 主窗口健康检查：Tauri 把窗口创建消息投递给事件循环后立即返回，WebView2 环境初始化
/// 失败时只会在运行库里打一条 ERROR（如 0x800700AA ERROR_BUSY），setup 仍会成功，
/// 进程继续在后台运行成没有窗口的“幽灵实例”——它还占着单实例互斥体和数据库，用户再次
/// 双击只会被静默挡掉，看起来像“启动没反应”。这里在启动后多轮探测主窗口，只有始终无法
/// 与运行时窗口通信时才判定创建失败：弹窗说明原因并退出，避免留下后台僵尸进程。
fn spawn_main_window_health_check(app: tauri::AppHandle, profile: std::path::PathBuf) {
    std::thread::spawn(move || {
        // 首次启动/新建 WebView2 profile（或安全软件正在扫描新目录）可能较慢，
        // 1s × 20 = 20s 的探测窗口足够宽松，避免把“创建慢”误判成失败。
        const PROBES: usize = 20;
        let mut last_error = String::from("主窗口未创建");
        for _ in 0..PROBES {
            std::thread::sleep(Duration::from_millis(1000));
            let Some(window) = app.get_webview_window("main") else {
                return; // 窗口已被正常关闭（退出流程），无需告警
            };
            match window.is_visible() {
                Ok(_) => return, // 运行时窗口存在且可通信
                Err(error) => last_error = error.to_string(),
            }
        }

        let profile = profile.display().to_string();
        let message = format!(
            "主窗口创建失败，应用无法显示界面（WebView2 初始化失败）。\n\n\
             常见原因：另一个 axiom 实例或残留的 msedgewebview2.exe 正在使用 WebView2 用户数据目录：\n\
             {profile}\n\n\
             请结束全部 axiom-agent-desktop.exe / msedgewebview2.exe 后重新启动；\n\
             若仍失败，可重命名上述 EBWebView 目录后重试（会清空页面缓存与登录态，数据库不受影响）。\n\n\
             错误信息：{last_error}"
        );
        app_log(&format!(
            "主窗口不可用，准备退出：{}",
            message.replace('\n', " ")
        ));
        // 此时没有可用窗口，用阻塞弹窗把原因说明白后再退出
        let _ = app
            .dialog()
            .message(message)
            .title("axiom运维智能体 启动失败")
            .kind(tauri_plugin_dialog::MessageDialogKind::Error)
            .blocking_show();
        std::process::exit(1);
    });
}

// ==================== 应用入口 ====================

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_app_log();
    init_tracing();
    // crab-serverapi 及 MCP 使用 rustls 的 no-provider 变体，应用工作区统一选择 ring。
    // 必须在任何 reqwest Client 创建前安装，否则 SDK 0.2 启动后台 HTTP 客户端会 panic。
    let _ = rustls::crypto::ring::default_provider().install_default();
    // 主线程 panic（如 wry/RefCell 冲突）默认只打到 stderr，这里落盘便于排查界面卡死
    std::panic::set_hook(Box::new(|info| {
        let backtrace = std::backtrace::Backtrace::force_capture();
        // release 使用 panic=abort，异步 tracing 队列来不及落盘。独立文件同步写入，
        // 下次启动也不会覆盖崩溃现场。
        if let Some(log_dir) = get_log_dir() {
            if let Ok(mut file) = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(log_dir.join("crash.log"))
            {
                let _ = writeln!(
                    file,
                    "{} PANIC: {}\n{}",
                    chrono::Utc::now().to_rfc3339(),
                    info,
                    backtrace
                );
                let _ = file.sync_data();
            }
        }
        tracing::error!("PANIC: {}\n{}", info, backtrace);
    }));
    app_log("axiom运维智能体 桌面应用启动中 (Rust 原生后端)...");

    // 调试构建追加 ".dev" 后缀：单实例互斥体与安装版隔离，开发时可与安装版并存。
    // WebView2 用户数据目录不在这里处理（见 create_main_window：dev 可执行文件未签名，
    // 写 %LOCALAPPDATA% 会被安全软件拒绝）；发布构建仍用正式 identifier。
    #[allow(unused_mut)]
    let mut context = tauri::generate_context!();
    #[cfg(debug_assertions)]
    {
        context.config_mut().identifier = format!("{}.dev", context.config().identifier);
    }

    let app = tauri::Builder::default()
        // 单实例：必须最先注册，已有实例运行时再次启动只记录参数，不启动第二个进程
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            tracing::info!("[single-instance] 收到二次启动参数: {:?}", args);
            // 把已有主窗口带到前台：原实现只记日志，用户再次双击时看起来“没反应”。
            // 主窗口若创建失败（WebView2 未初始化），is_visible 会返回 Err，忽略即可，
            // 由启动后的主窗口健康检查负责提示并退出。
            if let Some(window) = app.get_webview_window("main") {
                if window.is_visible().is_ok() {
                    let _ = window.unminimize();
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        // 桌面通知：官方插件（macOS 走 UNUserNotificationCenter，署名=本应用）
        .plugin(tauri_plugin_notification::init())
        .setup(|app| {
            // 0. 显式创建主窗口（tauri.conf.json 中 main 窗口 create=false）：
            //    debug 构建给 WebView2 指定可写的数据目录，见 create_main_window 注释
            let webview_profile = create_main_window(app)?;
            // 0.1 主窗口启动尺寸适配（钳制到屏幕可用区并居中，见函数注释）
            fit_main_window_to_screen(app);

            // 1. 初始化路径（对应 Java RuntimePathUtils.initializeSystemProperties）
            // resources 与 .vite-dev-port 基于项目根（打包=安装目录，开发=仓库根）；
            // data 目录单独用 get_data_root()：打包=安装目录，开发固定 target/<profile>/data；
            // macOS 打包 .app 的安装目录不可写（安装到 /Applications 后 Contents 只读），
            // 数据必须放用户应用数据目录 ~/Library/Application Support/<identifier>，
            // 否则数据库退化为内存库、配置全部丢失。
            let project_root = get_project_root();
            cleanup_stale_update_files();
            let data_dir = get_data_root().join("data");
            #[cfg(target_os = "macos")]
            let data_dir = if cfg!(debug_assertions) {
                data_dir
            } else {
                app.path().app_data_dir().unwrap_or(data_dir)
            };
            // 资源目录必须来自当前运行环境：正式包使用 Tauri 的资源目录，开发环境使用项目目录。
            // 两种环境都禁止回退到其它路径，避免误加载编译机源码中的 vec0/libsimple。
            let resource_dir = if cfg!(debug_assertions) {
                project_root.join("resources")
            } else {
                match app.path().resource_dir() {
                    Ok(root) => root.join("resources"),
                    Err(error) => {
                        let message = format!("无法获取应用资源目录，无法启动：{}", error);
                        app_log(&format!("启动失败：{}", message));
                        let _ = app
                            .handle()
                            .dialog()
                            .message(&message)
                            .title("axiom运维智能体 启动失败")
                            .kind(tauri_plugin_dialog::MessageDialogKind::Error)
                            .blocking_show();
                        std::process::exit(1);
                    }
                }
            };
            if !resource_dir.is_dir() {
                let message = format!(
                    "应用资源目录不存在，无法启动。\n\n资源目录：{}\n\n请重新安装完整安装包。",
                    resource_dir.display()
                );
                app_log(&format!("启动失败：{}", message.replace('\n', " ")));
                let _ = app
                    .handle()
                    .dialog()
                    .message(&message)
                    .title("axiom运维智能体 启动失败")
                    .kind(tauri_plugin_dialog::MessageDialogKind::Error)
                    .blocking_show();
                std::process::exit(1);
            }

            app_log(&format!("项目根目录: {:?}", project_root));
            app_log(&format!("数据目录: {:?}", data_dir));
            app_log(&format!("资源目录: {:?}", resource_dir));

            // 采集日志桥：尽早注入 AppHandle，使采集器 / 扫描引擎的启动日志也能推送到前端
            config::ops_log_bridge::set_app_handle(app.handle().clone());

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
                    // 数据库打不开（多为安装目录无写入权限）：不降级内存库，
                    // 否则会造成“数据静默丢失”的误判；改为弹窗提示后退出。
                    let log_file = get_log_dir().map(|d| d.join("desktop.log"));
                    let log_str = log_file
                        .as_deref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "未知".to_string());
                    let msg = format!(
                        "数据库打开失败：{}\n\n数据目录：{}\n日志文件：{}\n\n请检查安装目录的写入权限后重新启动。",
                        e,
                        data_dir.display(),
                        log_str
                    );
                    app_log(&format!("数据库打开失败: {}，应用退出", e));
                    let _ = app
                        .handle()
                        .dialog()
                        .message(msg)
                        .title("axiom运维智能体 启动失败")
                        .kind(tauri_plugin_dialog::MessageDialogKind::Error)
                        .blocking_show();
                    std::process::exit(1);
                }
            };

            // 2.1 异步初始化数据库（加载扩展 + 执行迁移），不阻塞 setup 与事件循环，
            // 此期间的 IPC 查询会在 DbPool::query 中等待就绪信号
            {
                let init_db = db.clone();
                let init_data_dir = data_dir.clone();
                let init_resource_dir = resource_dir.clone();
                let init_app = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = init_db.initialize(init_resource_dir.clone(), run_migrations).await {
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

                    // 看板组件桌面窗口恢复（pinned=1 的组件重建独立窗口）
                    {
                        let widget_mapper = Arc::new(crab_storage::OpsWidgetMapperImpl::new(
                            Arc::new(init_db.clone()),
                        )) as Arc<dyn crab_storage::OpsWidgetMapper>;
                        commands::widget::restore_pinned_windows(&init_app, &widget_mapper).await;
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
            // 指标采集器注入事件发射器：采样轮次结束广播 ops-widget-data（看板组件推送刷新）
            app_state
                .ops_metric_collector
                .set_event_emitter(app.handle().clone());

            // 3.0.2 后台刷新模型上下文窗口缓存（远程网关模型列表 + 本地模型配置，
            // 供短期记忆压缩按真实窗口 × 触发占比计算预算；失败保留旧值不影响启动）
            {
                let system_config_mapper = app_state.system_config_mapper.clone();
                let window_cache = app_state.model_context_windows.clone();
                tauri::async_runtime::spawn(async move {
                    config::model_window::refresh_model_context_window_cache(
                        &system_config_mapper,
                        &window_cache,
                    )
                    .await;
                });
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
                                    // 使用等级守卫：定时任务引擎中级起开放，初级暂停触发
                                    // （任务数据保留，升级后自动恢复；等级切换即时生效）
                                    if !state
                                        .usage_level()
                                        .await
                                        .at_least(crab_chatagent::UsageLevel::Intermediate)
                                    {
                                        tracing::info!(
                                            "使用等级低于中级，定时巡检任务 {} 本轮跳过",
                                            task_id
                                        );
                                        return;
                                    }
                                    let po = match schedule_task_mapper
                                        .get_by_id(&task_id)
                                        .await
                                    {
                                        Ok(Some(po)) => po,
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
                                    // 脚本任务（task_type='script'）：先在本机执行脚本，
                                    // 执行结果包含匹配值才触发巡检，未命中或执行失败跳过本轮
                                    if po.task_type.as_deref() == Some("script") {
                                        let script = po
                                            .script_content
                                            .clone()
                                            .unwrap_or_default();
                                        let match_value = po
                                            .match_value
                                            .clone()
                                            .unwrap_or_default();
                                        if script.trim().is_empty()
                                            || match_value.trim().is_empty()
                                        {
                                            tracing::warn!(
                                                "脚本任务 {} 脚本或匹配值为空，跳过",
                                                task_id
                                            );
                                            return;
                                        }
                                        let executor =
                                            crab_chatagent::CommandExecutor::new().timeout(
                                                std::time::Duration::from_secs(60),
                                            );
                                        match executor.execute_shell(&script).await {
                                            Ok(result) => {
                                                let output = format!(
                                                    "{}\n{}",
                                                    result.stdout, result.stderr
                                                );
                                                if !output.contains(&match_value) {
                                                    tracing::info!(
                                                        "脚本任务 {} 执行输出未命中匹配值，跳过本轮巡检",
                                                        task_id
                                                    );
                                                    return;
                                                }
                                                tracing::info!(
                                                    "脚本任务 {} 执行输出命中匹配值，触发巡检",
                                                    task_id
                                                );
                                            }
                                            Err(e) => {
                                                tracing::warn!(
                                                    "脚本任务 {} 脚本执行失败: {}，跳过本轮巡检",
                                                    task_id,
                                                    e
                                                );
                                                return;
                                            }
                                        }
                                    }
                                    let content = po.task_content.unwrap_or_default();
                                    if content.trim().is_empty() {
                                        tracing::warn!(
                                            "定时巡检任务 {} 内容为空，跳过",
                                            task_id
                                        );
                                        return;
                                    }
                                    // 解析巡检目标：空 target_ids = 该类型全部目标（触发时实时取全量）
                                    let target_type = po
                                        .target_type
                                        .unwrap_or_else(|| "server".to_string());
                                    let raw_ids = po.target_ids.unwrap_or_default();
                                    let (server_ids, datasource_ids) = if target_type == "database" {
                                        let ids = if raw_ids.trim().is_empty() {
                                            state
                                                .ops_datasource_mapper
                                                .select_all()
                                                .await
                                                .map(|list| {
                                                    list.into_iter()
                                                        .map(|d| d.id)
                                                        .collect::<Vec<_>>()
                                                        .join(",")
                                                })
                                                .unwrap_or_default()
                                        } else {
                                            raw_ids
                                        };
                                        (String::new(), ids)
                                    } else {
                                        let ids = if raw_ids.trim().is_empty() {
                                            state
                                                .ops_server_mapper
                                                .select_all()
                                                .await
                                                .map(|list| {
                                                    list.into_iter()
                                                        .map(|s| s.id)
                                                        .collect::<Vec<_>>()
                                                        .join(",")
                                                })
                                                .unwrap_or_default()
                                        } else {
                                            raw_ids
                                        };
                                        (ids, String::new())
                                    };
                                    let quest_id =
                                        uuid::Uuid::new_v4().to_string();
                                    let title = format!("[定时巡检] {}", task_name);
                                    tracing::info!(
                                        "触发定时巡检: {} (quest={}, 目标类型={}, 服务器=[{}], 数据源=[{}])",
                                        task_name,
                                        quest_id,
                                        target_type,
                                        server_ids,
                                        datasource_ids
                                    );
                                    let timeout_min = state
                                        .get_config_value("opsInspectionTimeoutMin")
                                        .await
                                        .and_then(|v| v.parse::<i32>().ok())
                                        .unwrap_or(30)
                                        .max(1) as u64;
                                    match tokio::time::timeout(
                                        std::time::Duration::from_secs(timeout_min * 60),
                                        commands::ops::run_ops_agent_quest_full(
                                            app.clone(),
                                            state.inner(),
                                            quest_id,
                                            title,
                                            content,
                                            "agent-cron",
                                            server_ids,
                                            &datasource_ids,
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

            // 3.1.1b 启动数据源指标采集器与聚合器（03-后端模块设计 §4.13 / §4.13b）
            app_state.ops_db_metric_collector.start();
            app_state.db_metric_aggregator.start();

            // 3.1.1b-2 SQLite 空闲页巡检：每 5 分钟最多增量回收 1024 页（≈4 MiB），
            // 回收指标 / 聚合 / 采集日志按保留期删除后残留的 freelist；
            // 存量库的一次性 auto_vacuum 转换已在 run_migrations 末尾完成
            {
                let maintenance = Arc::new(crate::config::db_space::DbSpaceMaintenance::new(
                    app_state.db.clone(),
                ));
                maintenance.start();
            }

            // 3.1.1c 启动中间件 / 应用采集器（15-设计 §4：协议 / HTTP / SSH 三通道，
            // 周期读 opsResourceCollectIntervalSec，默认 60s；图库不可用时仅拓扑视图降级）
            {
                let collector = app_state.ops_resource_collector.clone();
                tauri::async_runtime::spawn(async move {
                    collector.run().await;
                });
            }

            // 3.1.1c-2 中间件 / 应用自动发现：服务基线 → 高置信度候选自动纳管
            // （默认开启，周期读 opsAutoDiscoverIntervalSec；页面「自动发现」仍可手工补充）
            {
                let discovery = app_state.ops_resource_discovery.clone();
                tauri::async_runtime::spawn(async move {
                    discovery.run().await;
                });
            }

            // 3.1.1c-3 依赖自动发现：运行期连接观测 → 图库 DEPENDS_ON(auto) 边
            // （人工登记只兜底；开关 opsAutoDependencyEnabled，周期 opsAutoDependencyIntervalSec）
            {
                let infer = app_state.ops_resource_dependency_infer.clone();
                tauri::async_runtime::spawn(async move {
                    infer.run().await;
                });
            }

            // 3.1.1c-4 K8s 业务负载依赖发现：pods / configmaps 里的地址引用 → 图库 k8s 边
            // （开关 opsK8sDependencyEnabled，周期 opsK8sDependencyIntervalSec）
            {
                let infer = app_state.ops_k8s_dependency_infer.clone();
                tauri::async_runtime::spawn(async move {
                    infer.run().await;
                });
            }

            // 3.1.1d 依赖拓扑启动对齐：补登记资源 / 服务器节点、清理已删除服务器与资源的悬挂图数据
            // （边以图库为权威，SQLite 只做节点来源；此处只修剪，不凭空造边）
            {
                let graph = app_state.resource_topology.clone();
                let resources = app_state.ops_resource_mapper.clone();
                let servers = app_state.ops_server_mapper.clone();
                tauri::async_runtime::spawn(async move {
                    let Some(graph) = graph else { return };
                    let servers = match servers.select_all().await {
                        Ok(list) => list,
                        Err(e) => {
                            tracing::warn!(error = %e, "[ops] 读取服务器清单失败，跳过拓扑对齐");
                            return;
                        }
                    };
                    match resources.select_all_for_graph().await {
                        Ok(list) => match graph.reconcile(&list, &servers) {
                            Ok((kept, pruned)) => {
                                tracing::info!(kept, pruned, "[ops] 依赖拓扑启动对齐完成")
                            }
                            Err(e) => tracing::warn!(error = %e, "[ops] 依赖拓扑启动对齐失败"),
                        },
                        Err(e) => tracing::warn!(error = %e, "[ops] 读取资源清单失败，跳过拓扑对齐"),
                    }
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

            // 3.1.5b 渠道运行时预加载：按 system_config 中已启用的渠道（微信/企微/飞书）创建并启动实例。
            // 此前 preload_enabled_agents 无任何调用点，进程内不创建渠道实例，
            // 表现为「渠道已启用、配置正确却收不到消息」，只有再保存一次渠道配置才会启动；
            // 单个渠道启动失败已在 preload 内部隔离并记录 last_error，这里只做整体兜底日志。
            {
                let channel_runtime = app_state.channel_runtime.clone();
                let handler: Arc<dyn crab_channels::ChannelHandler> = Arc::new(
                    config::channel_handler::AgentChannelHandler::new(
                        app.handle().clone(),
                        app_state.extract_run_data(),
                    ),
                );
                tauri::async_runtime::spawn(async move {
                    match channel_runtime
                        .preload_enabled_agents(config::DEFAULT_AGENT_ID, handler)
                        .await
                    {
                        Ok(list) if list.is_empty() => {
                            tracing::info!("[channel] 启动时无已启用渠道");
                            // 控制台层过滤为 WARN+（见 init_tracing），info 只进 desktop.log；
                            // app_log 同时进控制台与日志文件，便于确认启动预加载确实跑过
                            app_log("渠道运行时预加载完成：无已启用渠道");
                        }
                        Ok(list) => {
                            tracing::info!("[channel] 启动时已恢复渠道: {:?}", list);
                            app_log(&format!("渠道运行时预加载完成：已恢复渠道 {list:?}"));
                        }
                        Err(e) => {
                            tracing::error!("[channel] 启动时预加载渠道失败: {e}");
                            app_log(&format!("渠道运行时预加载失败：{e}"));
                        }
                    }
                });
            }

            // 3.1.5c 微信会话失效桌面通知
            //
            // 「Token 已保存但会话被网关拒绝（errcode=-14 session timeout）」此前对用户完全
            // 不可见：只在日志里写一行，面板仍显示「已绑定」。这里轮询渠道侧的类型化失效标志
            // （crab-channels 置位、成功拉取后自动复位），在**由可用变为失效**时弹一次系统通知，
            // 同一失效期内不重复弹；恢复后复位，允许下次再弹。
            // 发送为异步且不阻塞渠道主流程；失败只记 WARN（绝不静默）。
            {
                let channel_runtime = app_state.channel_runtime.clone();
                // 注入 AppHandle：桌面通知走官方插件（task-60），不再外部调用 osascript
                let notifier_app = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    use config::notify::channel::{DesktopNotifier, NotifyChannel};

                    let notifier = DesktopNotifier::new(notifier_app);
                    let mut state = config::notify::channel::SessionExpiryNotifier::default();
                    let mut ticker = tokio::time::interval(std::time::Duration::from_secs(10));
                    tracing::info!("[channel] 微信会话失效桌面通知监听已启动（10s 轮询渠道失效标志）");
                    loop {
                        ticker.tick().await;
                        let expired = channel_runtime
                            .session_expired(config::DEFAULT_AGENT_ID, "weixin")
                            .await;
                        if !state.should_notify(expired) {
                            continue;
                        }
                        // 逐字文案由纯函数产出（`channel.rs::weixin_session_expired_message` 单测锁定）
                        let message = config::notify::channel::weixin_session_expired_message(
                            chrono::Local::now()
                                .format("%Y-%m-%d %H:%M:%S")
                                .to_string(),
                        );
                        match notifier.send("{}", &message).await {
                            Ok(()) => {
                                tracing::warn!(
                                    "[channel] 微信会话已失效，已弹出桌面通知（需重新扫码）"
                                );
                                app_log("微信会话已失效，已弹出桌面通知：请重新扫码登录");
                            }
                            Err(e) => {
                                tracing::warn!("[channel] 微信会话已失效，但桌面通知发送失败: {e}");
                                app_log(&format!("微信会话已失效，但桌面通知发送失败：{e}"));
                            }
                        }
                    }
                });
            }

            app.manage(app_state);
            app_log("AppState 初始化完成");
            commands::server_auth::start_heartbeat(app.handle().clone());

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
            }

            // 3.1.6b 数据库 SQL 确认管理器（13 设计 §10.5）：注入 app.emit 事件 sink
            // （ops_db_command_* 事件），并按重启一致性原则清空残留待确认 SQL
            {
                use tauri::Emitter;
                let state = app.state::<config::AppState>();
                let app_handle = app.handle().clone();
                state.db_confirm_manager.set_event_sink(Some(Arc::new(
                    move |name: &str, payload: serde_json::Value| {
                        if let Err(e) = app_handle.emit(name, &payload) {
                            tracing::warn!(event = name, error = %e, "[ops-db] AGUI 事件推送失败");
                        }
                    },
                )));
                state.db_confirm_manager.cancel_all();
            }

            // 仅开发模式读取 Vite 实际端口，解决端口被占用时 Tauri 仍使用原端口的问题。
            // 生产包必须使用 frontendDist 内置资源，不能读取编译机残留的 .vite-dev-port。
            #[cfg(debug_assertions)]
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
                .tooltip("axiom运维智能体")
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

            app_log("axiom运维智能体 桌面应用启动完成");
            spawn_main_window_health_check(app.handle().clone(), webview_profile);

            Ok(())
        })
        .on_window_event(|window, event| {
            match event {
                tauri::WindowEvent::CloseRequested { api, .. } => {
                    if window.label() == "main" {
                        api.prevent_close();
                        let _ = window.hide();
                        return;
                    }
                    // 看板窗口（label = widget-<id>）被用户主动关闭：即视为取消固定。
                    // 应用退出（app.exit）只触发 Destroyed 不走 CloseRequested，
                    // 固定状态得以保留，供下次启动 restore_pinned_windows 恢复
                    let Some(id) = window.label().strip_prefix("widget-").map(str::to_string) else {
                        return;
                    };
                    let app = window.app_handle().clone();
                    tauri::async_runtime::spawn(async move {
                        let state = app.state::<config::AppState>();
                        if let Err(e) = state.ops_widget_mapper.set_pinned(&id, false).await {
                            tracing::warn!("[widget] 窗口关闭后回写固定状态失败 {}: {}", id, e);
                        }
                        use tauri::Emitter;
                        let _ = app.emit("ops-widget-changed", ());
                    });
                }
                // 看板窗口销毁（含应用退出时的批量销毁）：仅广播列表刷新，不动固定状态——
                // 退出销毁不等于用户取消固定，pinned 保留供启动恢复
                tauri::WindowEvent::Destroyed => {
                    if !window.label().starts_with("widget-") {
                        return;
                    }
                    use tauri::Emitter;
                    let _ = window.app_handle().emit("ops-widget-changed", ());
                }
                _ => {}
            }
        })
        // 5. 注册所有 command（对应原 19 个 Controller 的 78 个端点）
        .invoke_handler(tauri::generate_handler![
            // 基础命令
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
            commands::chat::confirm_tool_executions,
            commands::chat::get_console_output,
            commands::chat::stop_command,
            commands::chat::get_answering_status,
            // 系统配置 (ConfigController: 10 端点)
            commands::config::get_initialized_status,
            commands::config::get_system_id,
            commands::config::update_system_config,
            commands::config::get_config_list,
            commands::config::update_model_config,
            commands::config::test_local_model,
            commands::config::check_env_keys,
            commands::config::update_embedding_config,
            commands::config::get_chat_models,
            commands::config::get_embedding_vendors,
            commands::config::get_embedding_models,
            commands::config::test_embedding_config,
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
            // 渠道通用「消息展示」配置（与具体渠道无关）
            commands::agent_config::get_channel_display_config,
            commands::agent_config::update_channel_display_config,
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
            commands::skill::import_local_skill,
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
            commands::workspace::update_quest_model,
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
            commands::file::save_text_to_path,
            commands::file::save_binary_to_path,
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
            commands::ops::ops_overview_trends,
            commands::ops::ops_obs_source_list,
            // 中间件 / 应用管理（15-设计 §5）
            commands::ops::ops_resource_profiles,
            commands::ops::ops_resource_list,
            commands::ops::ops_resource_summary,
            commands::ops::ops_resource_get,
            commands::ops::ops_resource_topology,
            commands::ops::ops_resource_create,
            commands::ops::ops_resource_update,
            commands::ops::ops_resource_delete,
            commands::ops::ops_resource_set_enabled,
            commands::ops::ops_resource_test,
            commands::ops::ops_resource_probe_draft,
            commands::ops::ops_resource_discover,
            commands::ops::ops_resource_import,
            commands::ops::ops_resource_metric_trend,
            commands::ops::ops_resource_rules,
            commands::ops::ops_resource_rule_update,
            commands::ops::ops_resource_rule_reset,
            commands::ops::ops_resource_collect_logs,
            commands::ops::ops_resource_alerts,
            commands::ops::ops_resource_chat_context,
            commands::ops::ops_resource_dependency_add,
            commands::ops::ops_resource_dependency_remove,
            commands::ops::ops_resource_collect_all,
            commands::ops::ops_server_resources,
            commands::ops::ops_obs_source_save,
            commands::ops::ops_obs_source_delete,
            commands::ops::ops_obs_source_test,
            commands::ops::ops_obs_source_test_batch,
            commands::ops::ops_metric_tags_refresh,
            commands::ops::ops_metric_query,
            commands::ops::ops_metric_probe,
            commands::ops::ops_metric_tags,
            commands::ops::ops_trace_search,
            commands::ops::ops_trace_services,
            commands::ops::ops_alert_list,
            commands::ops::ops_alert_stats,
            commands::ops::ops_alert_retry_analysis,
            commands::ops::ops_service_list,
            commands::ops::ops_service_set_probe_url,
            // 服务器运维模式 (ops: 运维助手 + 对话运维)
            commands::ops::ops_agent_ensure,
            commands::ops::ops_chat_session_list,
            commands::ops::ops_chat_session_create,
            commands::ops::ops_chat_session_delete,
            commands::ops::ops_chat_session_archive,
            commands::ops::ops_chat_session_bind_servers,
            commands::ops::ops_chat_session_search,
            commands::ops::ops_chat_session_export,
            commands::ops::ops_chat_session_rename,
            commands::ops::ops_chat_history,
            commands::ops::ops_sub_agent_history,
            commands::ops::ops_chat_send,
            commands::ops::ops_chat_stop,
            commands::ops::ops_get_exec_output,
            commands::ops::ops_stop_exec,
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
            commands::ops_report::ops_alert_report_by_alert,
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
            // 数据库数据源管理 (05-Tauri命令与前端对接 §6.24b)
            commands::datasource::datasource_list,
            commands::datasource::datasource_export,
            commands::datasource::datasource_add,
            commands::datasource::datasource_update,
            commands::datasource::datasource_delete,
            commands::datasource::datasource_test_connection,
            commands::datasource::datasource_exec_sql,
            commands::datasource::datasource_sql_confirm,
            commands::datasource::datasource_sql_cancel,
            commands::datasource::datasource_sql_list,
            commands::datasource::datasource_table_list,
            commands::datasource::datasource_table_desc,
            commands::datasource::datasource_refresh,
            commands::datasource::datasource_metric_latest,
            commands::datasource::datasource_metric_series,
            commands::datasource::datasource_metric_agg_series,
            commands::datasource::datasource_master_key_status,
            commands::datasource::datasource_reset_master_key,
            // 授权认证 (ServerAuthController: 9 端点)
            commands::server_auth::get_server_auth_status,
            commands::server_auth::get_bootstrap_status,
            commands::server_auth::get_token_status,
            commands::external::open_external_url,
            commands::server_auth::create_auth_session,
            commands::server_auth::save_auth_result,
            commands::server_auth::logout_server_auth,
            commands::server_auth::refresh_auth_token,
            commands::server_auth::get_auth_session,
            commands::server_auth::cancel_auth_session,
            commands::server_auth::get_account_info,
            // Person-AI Provider 状态与能力
            commands::person_ai::get_person_ai_status,
            commands::person_ai::update_person_ai_provider,
            // 实时语音转写
            commands::voice::voice_transcribe_start,
            commands::voice::voice_transcribe_send,
            commands::voice::voice_transcribe_stop,
            // 音频文件转写
            commands::voice::transcribe_audio_file,
            // 渠道 (ChannelController: 2 端点)
            commands::channel::get_channel_by_id,
            commands::channel::list_channels,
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
            // 看板组件（AI 对话生成的自包含 HTML 组件）
            commands::widget::widget_list,
            commands::widget::widget_get,
            commands::widget::widget_delete,
            commands::widget::widget_rename,
            commands::widget::widget_set_pinned,
            commands::widget::widget_set_geometry,
            commands::widget::widget_set_always_on_top,
            commands::widget::widget_reorder,
            commands::widget::widget_open_desktop_window,
            commands::widget::widget_close_desktop_window,
            commands::widget::widget_http_fetch,
            // 检查更新
            commands::updater::get_app_version,
            commands::updater::check_update,
            commands::updater::start_download_update,
            commands::updater::apply_update,
            commands::updater::get_update_status,
            // 插件客户端（堡垒机 Linux / Windows 客户端）版本检查与下载
            commands::plugin_client::plugin_client_check,
            commands::plugin_client::plugin_client_download_url,
            // 反馈会话（crab-serverapi FeedbackClient：聊天式反馈）
            commands::feedback::feedback_unread_count,
            commands::feedback::feedback_messages,
            commands::feedback::feedback_send_message,
            // 积分中心（crab-serverapi UsageClient / CheckinClient：配额概览、消耗记录与每日签到）
            commands::credits::get_credits_quota,
            commands::credits::get_credits_history,
            commands::credits::get_checkin_status,
            commands::credits::daily_checkin,
            // 应用通知（服务端通知拉取与标记已读）
            commands::notifications::notification_unread,
            commands::notifications::notification_mark_read,
        ])
        .build(context)
        .expect("error while building tauri application");

    #[allow(unused_variables)]
    app.run(|app_handle, event| {
        if let tauri::RunEvent::Exit = event {
            let state = app_handle.state::<config::AppState>();
            // 退出路径的同步桥：此处可以安全 `block_on`，**不需要** `config::app_state::block_on_sync`
            // 那套 `Handle::try_current()`/`block_in_place` 保护。依据（已逐层核对上游源码）：
            // 1) `tauri::App::run` 先记录 `main_thread_id` 再直接进 tao 事件循环
            //    （tauri-2.11.5/src/app.rs:1366-1374），而本文件的调用点 `main.rs:32` 是从
            //    `fn main()` 直接调 `run()`（**没有** `#[tokio::main]`）→ 事件循环线程从未进入
            //    过 tokio 运行时上下文，`Handle::try_current()` 在此为 `Err`；
            // 2) `RunEvent::Exit` 由 tao `Event::LoopDestroyed` 在事件循环回调里同步发出
            //    （tauri-runtime-wry-2.11.4/src/lib.rs:4185-4187 → app.rs:1430-1433
            //    `make_run_event_loop_callback`），回调包装层不 enter 运行时；且 tauri-runtime-wry
            //    全文**没有**任何 `async_runtime` 引用；
            // 3) tauri 内唯一的 `.enter()` 是 `async_runtime.rs:110/207` 里 `spawn` 的局部守卫，
            //    立即释放，不会跨事件循环持有。
            // 于是这里走的是全局多线程运行时的 `Runtime::block_on`，不会触发
            // 「Cannot start a runtime from within a runtime」（task-50 修的正是相反情形：
            // 自建/嵌套运行时内再 block_on）。旁证：dev 日志 grep "Cannot start a runtime" = 0 命中。
            // ⚠️ 若将来把 `run()` 挪进运行时上下文（如 `#[tokio::main]`），上述结论立刻失效 ——
            // 那时必须改用 `config::app_state::block_on_sync`（现为模块私有，需同步放宽可见性）。
            tracing::info!("[exit] 开始优雅退出：断开全部数据源连接");
            tauri::async_runtime::block_on(state.datasource_pool.disconnect_all());
            tracing::info!("[exit] 优雅退出完成：数据源连接已全部断开");
        }
        #[cfg(target_os = "macos")]
        if let tauri::RunEvent::Reopen { .. } = event {
            if let Some(window) = app_handle.get_webview_window("main") {
                let _ = window.show();
                let _ = window.set_focus();
            }
        }
    });

}