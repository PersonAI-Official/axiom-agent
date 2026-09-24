//! CLI 初始化函数

use std::io;
use std::path::PathBuf;

use crab_storage::DbPool;

use crate::config::AppState;

pub fn get_project_root() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            if exe_dir.join("resources").exists() || exe_dir.join("data").exists() {
                return exe_dir.to_path_buf();
            }
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

pub fn init_cli_logging() -> Option<tracing_appender::non_blocking::WorkerGuard> {
    let log_dir = get_project_root().join("data").join("logs");
    let _ = std::fs::create_dir_all(&log_dir);
    let log_path = log_dir.join("desktop.log");

    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .ok();

    use tracing_subscriber::prelude::*;
    if let Some(f) = file {
        let (nb, guard) = tracing_appender::non_blocking(f);
        let file_layer = tracing_subscriber::fmt::layer()
            .with_writer(nb)
            .with_ansi(false);
        tracing_subscriber::registry()
            .with(file_layer)
            .init();
        Some(guard)
    } else {
        eprintln!("[CLI] 日志文件打开失败 {:?}，日志输出到 stderr", log_path);
        let stderr_layer = tracing_subscriber::fmt::layer()
            .with_writer(io::stderr)
            .with_ansi(false);
        tracing_subscriber::registry()
            .with(stderr_layer)
            .init();
        None
    }
}

pub fn open_db() -> DbPool {
    let project_root = get_project_root();
    let data_dir = project_root.join("data");
    let _ = std::fs::create_dir_all(&data_dir);
    let db_path = data_dir.join("axiom-agent.db");

    match DbPool::open(&db_path) {
        Ok(db) => {
            eprintln!("[CLI] 数据库已打开: {:?}", db_path);
            db
        }
        Err(e) => {
            eprintln!("[CLI] 数据库打开失败 {:?}: {}", db_path, e);
            std::process::exit(1);
        }
    }
}

pub async fn init_db(db: &DbPool) {
    let resource_root = get_project_root().join("resources");
    if let Err(e) = db.initialize(resource_root, crate::run_migrations).await {
        eprintln!("[CLI] 数据库初始化失败: {}", e);
        std::process::exit(1);
    }
}

pub fn build_app_state(db: DbPool) -> AppState {
    let project_root = get_project_root();
    let data_dir = project_root.join("data");
    let resource_dir = project_root.join("resources");
    AppState::new(db, data_dir, resource_dir)
}

/// 单运维智能体：agent_id 恒为 default
pub fn resolve_agent_id() -> String {
    crate::config::DEFAULT_AGENT_ID.to_string()
}

/// 单默认工作空间：workspace_id 恒为 default
pub fn resolve_workspace_id() -> String {
    crate::config::DEFAULT_WORKSPACE_ID.to_string()
}
