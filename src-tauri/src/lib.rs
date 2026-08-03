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
pub mod constants;
mod error;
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

/// 解析安装/项目根目录：系统生成文件（db、皮肤、工作空间、日志等）统一放在其 `data/` 下。
///
/// - exe 同级已存在 `resources/` 或 `data/` → exe 目录（打包/安装环境）
/// - exe 位于 cargo `target/` 构建输出内（target/{debug,release}[/deps]）→ 项目根（开发环境）
/// - 其余情况一律以 exe 所在目录为安装目录，绝不回退到编译期路径
///   （`CARGO_MANIFEST_DIR` 是构建机路径，在安装包用户机器上不存在）
pub(crate) fn get_project_root() -> std::path::PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            if exe_dir.join("resources").exists() || exe_dir.join("data").exists() {
                return exe_dir.to_path_buf();
            }
            if !is_cargo_target_dir(exe_dir) {
                return exe_dir.to_path_buf();
            }
        }
    }
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| std::path::PathBuf::from("."))
}

/// 判断目录是否位于 cargo `target/` 构建输出内（向上最多查两级，
/// 覆盖 target/debug、target/release、target/debug/deps 等布局）
fn is_cargo_target_dir(dir: &std::path::Path) -> bool {
    let mut current = Some(dir);
    for _ in 0..2 {
        match current {
            Some(p) if p.file_name() == Some(std::ffi::OsStr::new("target")) => return true,
            Some(p) => current = p.parent(),
            None => return false,
        }
    }
    false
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
/// 首启的 init.sql 含 FTS5 分词器虚拟表，必须在 libsimple 加载之后执行。
///
/// 单一基线 `V1_1_2_20260416__init.sql` 包含全部表结构与种子数据（含运维增强 + 技能表）。
/// 新库执行完整建表 + 种子；老库幂等执行（CREATE TABLE IF NOT EXISTS + INSERT OR IGNORE）。
pub fn run_migrations(conn: &crab_storage::Connection) -> crab_storage::Result<()> {
    let table_count: i64 = conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='system_config'",
        [],
        |row| row.get(0),
    )?;
    let is_fresh = table_count == 0;

    // 执行基线 SQL（新库建表+种子，老库幂等补表）
    let init_sql = include_str!("../../migrations/V1_1_2_20260416__init.sql");
    conn.execute_batch(init_sql)?;
    if is_fresh {
        app_log("数据库表结构初始化完成");
        init_system_id(conn)?;
        conn.execute_batch("PRAGMA user_version = 12")?;
        app_log("数据库初始化完成，user_version=12");
    }

    // 存量库幂等补列（init.sql 为单一基线，新增字段在此对老库生效）
    ensure_column(conn, "ops_chat_session", "archived", "INTEGER NOT NULL DEFAULT 0")?;
    ensure_column(conn, "ops_chat_session", "is_favorite", "INTEGER NOT NULL DEFAULT 0")?;
    ensure_column(conn, "ops_server", "group_id", "VARCHAR(60) NOT NULL DEFAULT ''")?;
    ensure_column(conn, "ops_server", "env", "VARCHAR(20) NOT NULL DEFAULT 'unknown'")?;
    ensure_column(conn, "ops_server", "notify_channel_ids", "TEXT NOT NULL DEFAULT ''")?;
    ensure_column(conn, "ops_alert", "resolved_at", "DATETIME")?;

    Ok(())
}

/// 幂等为已存在的表补列：列缺失时 ALTER TABLE ADD COLUMN，已存在则跳过
fn ensure_column(
    conn: &crab_storage::Connection,
    table: &str,
    column: &str,
    definition: &str,
) -> crab_storage::Result<()> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({})", table))?;
    let exists = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .any(|name| name.map(|n| n == column).unwrap_or(false));
    if !exists {
        conn.execute_batch(&format!(
            "ALTER TABLE {} ADD COLUMN {} {}",
            table, column, definition
        ))?;
        app_log(&format!("表 {} 补充列 {} 完成", table, column));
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

            // 2. 打开数据库（只建立连接，扩展加载与迁移在 setup 中同步等待完成）
            let db_path = data_dir.join("person-ai.db");
            app_log(&format!("数据库路径: {:?}", db_path));

            let db = crab_storage::DbPool::open(&db_path).map_err(|e| {
                let msg = format!("数据库打开失败: {}", e);
                app_log(&msg);
                msg
            })?;
            app_log("数据库打开成功");

            // 2.1 初始化数据库（加载扩展 + 执行迁移）并执行重启恢复。
            // 数据库是后续所有功能的基础，初始化失败作为致命错误返回，
            // 避免以未建表/未加载扩展状态继续运行。
            {
                let db_arc = Arc::new(db.clone());
                let stm_mapper = Arc::new(crab_storage::ShortTermMemoryMapperImpl::new(db_arc.clone()))
                    as Arc<dyn crab_storage::ShortTermMemoryMapper>;
                let event_mapper = Arc::new(crab_storage::EventRecordMapperImpl::new(db_arc))
                    as Arc<dyn crab_storage::EventRecordMapper>;
                if let Err(e) = tauri::async_runtime::block_on(async {
                    db.initialize(run_migrations).await?;
                    // 重启恢复（§7 跨重启恢复）：迁移完成后扫描被进程终止打断的委派会话，
                    // 补「执行被应用重启中断」tool 结果，不自动重建续跑
                    commands::chat::resume::recover_interrupted_delegations(&stm_mapper, &event_mapper)
                        .await
                        .map_err(|e| crab_storage::StorageError::Other(e.to_string()))?;
                    Ok::<(), crab_storage::StorageError>(())
                }) {
                    let msg = format!("数据库初始化失败，应用无法启动: {}", e);
                    app_log(&msg);
                    return Err(msg.into());
                }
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
                                let schedule_task_mapper = schedule_task_mapper.clone();
                                let task_id = task.id.clone();
                                let agent_id = task.agent_id.clone();
                                let task_name = task.description.clone();
                                tokio::spawn(async move {
                                    // 单智能体：agent_id 与内置运维助手常量比较
                                    let is_ops_assistant =
                                        agent_id == constants::OPS_AGENT_ID;
                                    if !is_ops_assistant {
                                        // 非运维助手保持原逻辑：仅记录日志
                                        tracing::info!("触发 AI 自维护任务: {}", task_name);
                                        return;
                                    }
                                    // 读取全局巡检开关（默认开启）
                                    let state = app.state::<config::AppState>();
                                    let inspection_enabled = state
                                        .get_config_value("opsInspectionEnabled")
                                        .await
                                        .map(|v| v == "true")
                                        .unwrap_or(true);
                                    if !inspection_enabled {
                                        tracing::info!(
                                            "定时巡检全局开关已关闭，跳过任务: {}",
                                            task_name
                                        );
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
                                                "定时巡检任务 {} 执行超时（{} 分钟），已终止",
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
                                let agent_id = task.agent_id.clone();
                                tokio::spawn(async move {
                                    match mapper.delete_by_agent_id(&agent_id).await {
                                        Ok(n) => tracing::info!(
                                            "已清空智能体 {} 的短期记忆 (删除 {} 条)",
                                            agent_id,
                                            n
                                        ),
                                        Err(e) => tracing::warn!(
                                            "清空智能体 {} 的短期记忆失败: {}",
                                            agent_id,
                                            e
                                        ),
                                    }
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

            // 3.2.2 Sprint 2~3 运维增强引擎：指标聚合 / 预测 / 报表（后台循环）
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

                // 通知调度器注入事件 sink（桌面渠道）+ 中继运行时（relay 渠道）
                let notify_app_handle = app.handle().clone();
                let dispatcher = state.notify_dispatcher.clone();
                let relay_runtime = state.relay_runtime.clone();
                tauri::async_runtime::spawn(async move {
                    dispatcher
                        .set_event_sink(Arc::new(
                            move |name: &str, payload: serde_json::Value| {
                                if let Err(e) = notify_app_handle.emit(name, &payload) {
                                    tracing::warn!(event = name, error = %e, "[notify] 事件推送失败");
                                }
                            },
                        ))
                        .await;
                    dispatcher.set_relay_runtime(relay_runtime).await;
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

            app_log("Axiom Agent 桌面应用启动完成");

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
        // 5. 注册所有 command（纯服务器运维转型后的保留集合）
        .invoke_handler(tauri::generate_handler![
            // 基础命令
            select_directory,
            write_app_log,
            read_desktop_log,
            // 系统配置
            commands::config::get_initialized_status,
            commands::config::get_system_id,
            commands::config::update_system_config,
            commands::config::get_config_list,
            commands::config::update_model_config,
            commands::config::update_embedding_config,
            commands::config::get_chat_models,
            commands::config::get_embedding_vendors,
            // 智能体配置（运维助手：soul / 工作空间；工具权限已写死）
            commands::agent_config::get_agent_initialized_status,
            commands::agent_config::set_agent_initialized,
            commands::agent_config::update_workspace_config,
            commands::agent_config::get_workspace_config,
            commands::agent_config::get_agent_soul_content,
            commands::agent_config::update_agent_soul_content,
            // 定时任务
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
            commands::ops::ops_chat_session_archive,
            commands::ops::ops_chat_session_bind_servers,
            commands::ops::ops_chat_session_search,
            commands::ops::ops_session_set_favorite,
            commands::ops::ops_chat_session_export,
            // 会话历史回放（从 event_record 重放 AGUI 事件重建消息流）
            commands::ops::ops_chat_history,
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
            commands::ops_server_group::ops_server_update_env,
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
            // 服务器运维模式 (ops: 文件版本控制 Sprint 3)
            commands::ops_file_version::ops_file_snapshot,
            commands::ops_file_version::ops_file_history,
            commands::ops_file_version::ops_file_version_content,
            commands::ops_file_version::ops_file_diff,
            commands::ops_file_version::ops_file_rollback,
            commands::ops_file_version::ops_list_remote_dir,
            // 服务器运维模式 (ops: 报表与运营统计 Sprint 3)
            commands::ops_report::ops_report_list,
            commands::ops_report::ops_report_get,
            commands::ops_report::ops_report_generate,
            commands::ops_report::ops_report_export_excel,
            // 授权认证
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
            // 备份管理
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
            // 移动端中继
            commands::relay::get_relay_config,
            commands::relay::update_relay_config,
            commands::relay::get_relay_status,
            // 技能管理
            commands::skill::page_skills,
            commands::skill::list_skills,
            commands::skill::get_skill_by_id,
            commands::skill::create_skill,
            commands::skill::update_skill,
            commands::skill::update_skill_content,
            commands::skill::delete_skill,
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

#[cfg(test)]
mod migration_tests {
    /// 全新数据库执行基线迁移：所有表/索引/触发器/vec 虚拟表创建成功，
    /// kg_entities 含生命周期列，user_version=12，重复执行幂等。
    #[test]
    fn fresh_db_baseline_migration_succeeds() {
        let conn = crab_storage::Connection::open_in_memory().unwrap();
        crab_storage::ffi::sqlite_vec::load_sqlite_vec(&conn).unwrap();
        crab_storage::ffi::libsimple::load_libsimple(&conn).unwrap();

        super::run_migrations(&conn).unwrap();

        for table in [
            "raw_memory",
            "short_term_memory",
            "kg_entities",
            "kg_entity_content",
            "kg_entities_fts",
            "kg_relations",
            "app_metadata",
            "system_config",
            "sub_agent",
            "entities_vec",
            "schedule_task",
            "quest_info",
            "event_record",
            "ops_server",
            "ops_server_metric",
            "ops_alert",
            "ops_chat_session",
            "ops_audit_log",
            "ops_notify_channel",
            "ops_notify_log",
            "ops_metric_hourly",
            "ops_metric_daily",
            "ops_prediction_result",
            "ops_server_group",
            "ops_dynamic_group_rule",
            "ops_file_version",
            "ops_file_snapshot",
            "ops_report",
            "ops_server_status_log",
            "skill",
            "skill_fts",
            "skill_resource",
            "skill_vec",
        ] {
            let n: i64 = conn
                .query_row(
                    "SELECT count(*) FROM sqlite_master WHERE type='table' AND name=?",
                    [table],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(n, 1, "表 {table} 应存在");
        }

        // 已删除的表不应存在（单智能体转型移除 + 历史移除）
        for table in [
            "ai_agent_relation",
            "ai_agent",
            "ai_agent_config",
            "mutil_work_secret_key",
            "workspace_info",
        ] {
            let n: i64 = conn
                .query_row(
                    "SELECT count(*) FROM sqlite_master WHERE type='table' AND name=?",
                    [table],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(n, 0, "{table} 应已移除");
        }
        for (table, column) in [
            ("raw_memory", "upload_file_content"),
            ("short_term_memory", "upload_file_content"),
            ("short_term_memory", "answer_score"),
            ("sub_agent", "chat_url"),
            ("sub_agent", "agent_card_url"),
            ("sub_agent", "friend_impression"),
            ("sub_agent", "skills_content"),
            ("ops_server", "secret_key_id"),
        ] {
            let n: i64 = conn
                .query_row(
                    &format!(
                        "SELECT count(*) FROM pragma_table_info('{table}') WHERE name = '{column}'"
                    ),
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(n, 0, "{table}.{column} 应已移除");
        }

        // ops_server 凭证直存列应存在
        let n: i64 = conn
            .query_row(
                "SELECT count(*) FROM pragma_table_info('ops_server') WHERE name = 'credential'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 1, "ops_server.credential 应存在");

        // kg_entities 生命周期列齐全
        for column in [
            "source_ref",
            "valid_from",
            "valid_to",
            "deleted_at",
            "strength",
            "access_count",
            "last_accessed_at",
        ] {
            let n: i64 = conn
                .query_row(
                    &format!("SELECT count(*) FROM pragma_table_info('kg_entities') WHERE name = '{column}'"),
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(n, 1, "kg_entities.{column} 应存在");
        }

        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, 12);

        // 种子数据：appVersion 存在，userAgreementAccepted 已移除
        let seeded: i64 = conn
            .query_row(
                "SELECT count(*) FROM system_config WHERE config_key = 'appVersion'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(seeded, 1);
        let removed: i64 = conn
            .query_row(
                "SELECT count(*) FROM system_config WHERE config_key = 'userAgreementAccepted'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(removed, 0);

        // 幂等：重复执行不报错
        super::run_migrations(&conn).unwrap();
    }
}
