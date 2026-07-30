//! Person-Ai 桌面应用主库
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
mod error;
mod handler;
mod a2a_server;
pub mod browser;
pub mod computer_use;
pub mod cli;
mod service;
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

fn get_log_dir() -> Option<std::path::PathBuf> {
    Some(get_project_root().join("data").join("logs"))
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
        conn.execute_batch("PRAGMA user_version = 8")?;
        app_log("数据库初始化完成，user_version=8");
    }

    let user_version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if user_version < 9 {
        let upgrade_sql = include_str!("../../migrations/V1_1_3_20260724__memory_upgrade.sql");
        conn.execute_batch(upgrade_sql)?;
        conn.execute_batch("PRAGMA user_version = 9")?;
        app_log("数据库迁移完成，user_version=9");
    }

    let has_source_ref: bool = conn.query_row(
        "SELECT COUNT(*) > 0 FROM pragma_table_info('kg_entities') WHERE name = 'source_ref'",
        [],
        |row| row.get(0),
    )?;
    if !has_source_ref {
        conn.execute_batch("ALTER TABLE kg_entities ADD COLUMN source_ref TEXT")?;
        app_log("kg_entities 补充 source_ref 列");
    }

    let user_version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if user_version < 10 {
        let upgrade_sql = include_str!("../../migrations/V1_1_4_20260724__memory_lifecycle.sql");
        conn.execute_batch(upgrade_sql)?;
        conn.execute_batch("PRAGMA user_version = 10")?;
        app_log("数据库迁移完成，user_version=10");
    }

    let user_version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if user_version < 11 {
        let upgrade_sql = include_str!("../../migrations/V1_1_5_20260729__app_version.sql");
        conn.execute_batch(upgrade_sql)?;
        conn.execute_batch("PRAGMA user_version = 11")?;
        app_log("数据库迁移完成，user_version=11");
    }

    let user_version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if user_version < 12 {
        let upgrade_sql = include_str!("../../migrations/V1_1_6_20260729__ops_mode.sql");
        conn.execute_batch(upgrade_sql)?;
        conn.execute_batch("PRAGMA user_version = 12")?;
        app_log("数据库迁移完成，user_version=12");
    }

    for (column, ddl) in [
        ("valid_from", "ALTER TABLE kg_entities ADD COLUMN valid_from TEXT"),
        ("valid_to", "ALTER TABLE kg_entities ADD COLUMN valid_to TEXT"),
        ("deleted_at", "ALTER TABLE kg_entities ADD COLUMN deleted_at TEXT"),
        ("strength", "ALTER TABLE kg_entities ADD COLUMN strength REAL DEFAULT 1.0"),
        ("access_count", "ALTER TABLE kg_entities ADD COLUMN access_count INTEGER DEFAULT 0"),
        ("last_accessed_at", "ALTER TABLE kg_entities ADD COLUMN last_accessed_at TEXT"),
    ] {
        let has_column: bool = conn.query_row(
            "SELECT COUNT(*) > 0 FROM pragma_table_info('kg_entities') WHERE name = ?",
            [column],
            |row| row.get(0),
        )?;
        if !has_column {
            conn.execute_batch(ddl)?;
            app_log(&format!("kg_entities 补充 {} 列", column));
        }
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

// ==================== 应用入口 ====================

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_app_log();
    init_tracing();
    app_log("Person-Ai 桌面应用启动中 (Rust 原生后端)...");

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            // 1. 初始化路径（对应 Java RuntimePathUtils.initializeSystemProperties）
            // 打包后基于 exe 所在目录，开发时回退到 CARGO_MANIFEST_DIR 父目录
            let project_root = get_project_root();
            let data_dir = project_root.join("data");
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
            let db_path = data_dir.join("person-ai.db");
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
                let db_arc = Arc::new(db.clone());
                let stm_mapper = Arc::new(crab_storage::ShortTermMemoryMapperImpl::new(db_arc.clone()))
                    as Arc<dyn crab_storage::ShortTermMemoryMapper>;
                let event_mapper = Arc::new(crab_storage::EventRecordMapperImpl::new(db_arc))
                    as Arc<dyn crab_storage::EventRecordMapper>;
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = init_db.initialize(run_migrations).await {
                        app_log(&format!("数据库异步初始化失败: {}", e));
                        return;
                    }
                    // 重启恢复（§7 跨重启恢复）：迁移完成后扫描被进程终止打断的委派会话，
                    // 补「执行被应用重启中断」tool 结果，不自动重建续跑
                    if let Err(e) = commands::chat::resume::recover_interrupted_delegations(
                        &stm_mapper,
                        &event_mapper,
                    )
                    .await
                    {
                        tracing::warn!("重启恢复扫描失败: {}", e);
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
                let ai_agent_mapper = app_state.ai_agent_mapper.clone();
                let app_handle = app.handle().clone();

                tauri::async_runtime::spawn(async move {
                    // 加载所有定时任务
                    if let Ok(tasks) = schedule_task_mapper.select_all().await {
                        for task_po in &tasks {
                            let schedule_task = crab_chatagent::ScheduleTask {
                                id: task_po.id.clone(),
                                cron: task_po.cron_expression.clone(),
                                description: task_po.name.clone(),
                                task_type: 2, // AI 自维护任务
                                agent_id: task_po.agent_id.clone(),
                                workspace_id: task_po.workspace_id.clone().unwrap_or_default(),
                                quest_id: task_po.quest_id.clone().unwrap_or_default(),
                            };
                            schedule_engine.add_task(schedule_task);
                        }
                        tracing::info!("已加载 {} 个定时任务", tasks.len());
                    }

                    // 启动定时任务引擎
                    let callback = Arc::new(move |task: &crab_chatagent::ScheduleTask| {
                        tracing::info!("执行定时任务: {} (agent={})", task.id, task.agent_id);
                        match task.task_type {
                            2 => {
                                // AI 自维护任务；agent 为运维助手时为定时巡检（§4.7），
                                // 驱动运维智能体跑巡检会话（operator='agent-cron'）
                                let app = app_handle.clone();
                                let ai_agent_mapper = ai_agent_mapper.clone();
                                let schedule_task_mapper = schedule_task_mapper.clone();
                                let task_id = task.id.clone();
                                let agent_id = task.agent_id.clone();
                                let task_name = task.description.clone();
                                tokio::spawn(async move {
                                    let is_ops_assistant = ai_agent_mapper
                                        .get_by_id(&agent_id)
                                        .await
                                        .map(|a| {
                                            a.map(|a| {
                                                a.role_name
                                                    == commands::ops::OPS_ASSISTANT_ROLE
                                            })
                                            .unwrap_or(false)
                                        })
                                        .unwrap_or(false);
                                    if !is_ops_assistant {
                                        // 非运维助手保持原逻辑：仅记录日志
                                        tracing::info!("触发 AI 自维护任务: {}", task_name);
                                        return;
                                    }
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
                                    let state = app.state::<config::AppState>();
                                    if let Err(e) = commands::ops::run_ops_agent_quest(
                                        app.clone(),
                                        state.inner(),
                                        quest_id,
                                        title,
                                        content,
                                        "agent-cron",
                                    )
                                    .await
                                    {
                                        tracing::warn!(
                                            "定时巡检任务 {} 驱动失败: {}",
                                            task_id,
                                            e
                                        );
                                    }
                                });
                            }
                            3 => {
                                // 清空短期记忆
                                let mapper = short_term_memory_mapper.clone();
                                let agent_id = task.agent_id.clone();
                                tokio::spawn(async move {
                                    let _ = mapper.delete_by_agent_id(&agent_id).await;
                                    tracing::info!("已清空智能体 {} 的短期记忆", agent_id);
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

            // 3.2 启动运维指标采集器（服务器运维模式 §4.2，默认每 60s 采样非离线服务器）
            {
                let ops_metric_collector = app_state.ops_metric_collector.clone();
                tauri::async_runtime::spawn(async move {
                    ops_metric_collector.run().await;
                });
            }

            // 3.2.1 告警联动排查器（§4.3）：注入 AppHandle，并做启动恢复扫描
            // （analyzing 补录「排查被应用重启中断」置 failed，pending 重新触发排查）
            {
                let ops_alert_analyzer = app_state.ops_alert_analyzer.clone();
                ops_alert_analyzer.set_app_handle(app.handle().clone());
                tauri::async_runtime::spawn(async move {
                    ops_alert_analyzer.recover_on_startup().await;
                });
            }

            // 5. 启动 A2A HTTP 服务器 (仅在系统配置开启 A2A 功能时启动)
            {
                let a2a_shared = Arc::new(a2a_server::A2aSharedState {
                    ai_agent_mapper: app_state.ai_agent_mapper.clone(),
                    system_config_mapper: app_state.system_config_mapper.clone(),
                });
                let sys_mapper = app_state.system_config_mapper.clone();
                tauri::async_runtime::spawn(async move {
                    let a2a_enabled = sys_mapper.select_by_key("a2aEnabled").await
                        .ok().flatten()
                        .map(|p| p.config_value.as_deref() == Some("true") || p.config_value.as_deref() == Some("1"))
                        .unwrap_or(false);
                    if a2a_enabled {
                        tracing::info!("A2A 功能已开启，启动 A2A HTTP 服务器 (端口 8090)");
                        a2a_server::start_a2a_server(a2a_shared, 8090).await;
                    } else {
                        tracing::info!("A2A 功能未开启，跳过 A2A HTTP 服务器启动");
                    }
                });
            }

            app.manage(app_state);
            app_log("AppState 初始化完成");

            // 3.3 运维模式（4b2）：注入 AGUI 事件 sink（app.emit，事件名为 ops_command_* 常量），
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

            // 初始化浏览器处理器（应用启动即完成，避免未发起对话时浏览器面板不可用）
            {
                let state = app.state::<config::AppState>();
                let handler: Arc<dyn crab_chatagent::handler::BrowserHandler> = {
                    #[cfg(target_os = "windows")]
                    { Arc::new(crate::browser::EmbeddedBrowserHandler::new(app.handle().clone())) }
                    #[cfg(not(target_os = "windows"))]
                    { Arc::new(crate::browser::ExternalBrowserHandler::new(app.handle().clone())) }
                };
                *state.browser_handler.lock().unwrap() = Some(handler);
                app_log("浏览器处理器初始化完成");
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
                            match crate::commands::mcp::po_to_config(&po) {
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

            // 3.3 若已启用移动端中继且已登录服务端，后台自动连接
            {
                let app_handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let state = app_handle.state::<config::AppState>();
                    let enabled = state
                        .get_config_value("relayEnabled")
                        .await
                        .map(|v| v == "true")
                        .unwrap_or(false);
                    if enabled {
                        let run_data = state.extract_run_data();
                        let device_name = state
                            .get_config_value("relayDeviceName")
                            .await
                            .unwrap_or_default();
                        // 预设设备名，再启动
                        {
                            let rt = state.relay_runtime.clone();
                            let app_clone = app_handle.clone();
                            let run_data_clone = run_data.clone();
                            tauri::async_runtime::spawn(async move {
                                // 先写入设备名到 inner，再 start
                                // update_config 会处理启停
                                rt.update_config(app_clone, run_data_clone, true, &device_name)
                                    .await;
                            });
                        }
                        tracing::info!("[relay] 应用启动时自动连接移动端中继");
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
                .tooltip("Person-Ai")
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

            app_log("Person-Ai 桌面应用启动完成");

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
            // 对话 (ChatController: 10 端点)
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
            // 智能体管理 (AiAgentController: 12 端点)
            commands::agent::create::create_agent,
            commands::agent::update_agent,
            commands::agent::delete_agent,
            commands::agent::get_agent,
            commands::agent::list_agents,
            commands::agent::get_memory_graph_node,
            commands::agent::get_memory_graph_all,
            commands::agent::list_extend_roles,
            commands::agent::get_extend_role_detail,
            commands::agent::generate_description,
            commands::agent::archive::export_agent_archive,
            commands::agent::archive::import_agent_archive,
            commands::agent::list_agent_relations,
            commands::agent::batch_save_agent_relations,
            // 智能体配置 (AiAgentConfigController + ToolPermissionController: 18 端点)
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
            commands::agent_config::get_a2a_api_key,
            commands::agent_config::start_weixin_qr_login,
            commands::agent_config::get_weixin_qr_login_status,
            commands::agent_config::get_weixin_qr_login_image,
            // 技能管理 (SkillController: 3 端点)
            commands::skill::get_skill_by_id,
            commands::skill::list_skills,
            commands::skill::page_skills,
            // MCP Server 管理
            commands::mcp::list_mcp_servers,
            commands::mcp::add_mcp_server,
            commands::mcp::update_mcp_server,
            commands::mcp::delete_mcp_server,
            commands::mcp::set_mcp_server_enabled,
            commands::mcp::test_mcp_connection,
            commands::mcp::refresh_mcp_server,
            commands::mcp::authorize_mcp_server,
            commands::mcp::list_mcp_server_tools,
            // 定时任务 (ScheduleTaskController: 6 端点)
            commands::schedule::get_schedule_task_by_id,
            commands::schedule::list_schedule_tasks,
            commands::schedule::page_schedule_tasks,
            commands::schedule::create_schedule_task,
            commands::schedule::update_schedule_task,
            commands::schedule::delete_schedule_task,
            // 服务器运维模式 (ops: 资产 CRUD + SSH 连接测试)
            commands::ops::ops_server_list,
            commands::ops::ops_server_add,
            commands::ops::ops_server_update,
            commands::ops::ops_server_delete,
            commands::ops::ops_server_test_connection,
            // 服务器运维模式 (ops: 指标采集 + 告警)
            commands::ops::ops_server_refresh,
            commands::ops::ops_metric_series,
            commands::ops::ops_metric_latest,
            commands::ops::ops_alert_list,
            // 服务器运维模式 (ops: 运维助手 + 对话运维)
            commands::ops::ops_agent_ensure,
            commands::ops::ops_chat_session_list,
            commands::ops::ops_chat_session_create,
            commands::ops::ops_chat_session_delete,
            commands::ops::ops_chat_session_bind_servers,
            commands::ops::ops_chat_send,
            commands::ops::ops_chat_confirm,
            commands::ops::ops_chat_cancel,
            commands::ops::ops_get_exec_output,
            // 服务器运维模式 (ops: 审计 / 备份 / 场景模式 / 网关状态)
            commands::ops::ops_audit_list,
            commands::ops::ops_backup_list,
            commands::ops::ops_backup_content,
            commands::ops::ops_backup_restore,
            commands::ops::get_scene_mode,
            commands::ops::set_scene_mode,
            commands::ops::ops_gateway_status,
            // 工作空间+任务 (WorkspaceInfoController + QuestInfoController: 4 端点)
            commands::workspace::create_workspace,
            commands::workspace::get_workspace_tree,
            commands::workspace::create_quest,
            commands::workspace::delete_quest,
            commands::workspace::list_workspace_files,
            // 代码知识图谱
            commands::code_graph::reindex_workspace,
            commands::code_graph::get_code_graph_status,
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
            // 子智能体 (SubAgentController: 1 端点)
            commands::sub_agent::list_sub_agents,
            // A2A 协议 (A2aController + A2aAgentInfoController: 2 端点)
            commands::a2a::list_a2a_agent_infos,
            commands::a2a::get_a2a_card_info,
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
            // 浏览器操作
            commands::browser::browser_open_tab,
            commands::browser::browser_close_tab,
            commands::browser::browser_list_tabs,
            commands::browser::browser_activate_tab,
            commands::browser::browser_relocate,
            commands::browser::browser_navigate_to,
            commands::browser::browser_click_element,
            commands::browser::browser_type_text,
            commands::browser::browser_get_page_text,
            commands::browser::browser_execute_script,
            commands::browser::browser_take_screenshot,
            commands::browser::browser_enter_pick_mode,
            commands::browser::browser_exit_pick_mode,
            commands::browser::browser_get_element_info,
            commands::browser::browser_get_type,
            commands::browser::browser_stop_screencast,
            // 移动端中继
            commands::relay::get_relay_config,
            commands::relay::update_relay_config,
            commands::relay::get_relay_status,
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
