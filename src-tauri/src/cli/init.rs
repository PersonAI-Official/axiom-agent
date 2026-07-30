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
    let db_path = data_dir.join("person-ai.db");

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
    if let Err(e) = db.initialize(crate::run_migrations).await {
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

pub async fn resolve_agent_id(app_state: &AppState, requested: Option<&str>) -> String {
    if let Some(id) = requested {
        match app_state.ai_agent_mapper.get_by_id(id).await {
            Ok(Some(agent)) => {
                eprintln!("[CLI] 使用智能体: {} ({})", agent.name, agent.id);
                return agent.id;
            }
            Ok(None) => {
                eprintln!("[CLI] 智能体不存在: {}", id);
                std::process::exit(1);
            }
            Err(e) => {
                eprintln!("[CLI] 查询智能体失败: {}", e);
                std::process::exit(1);
            }
        }
    }
    match app_state.ai_agent_mapper.select_all().await {
        Ok(agents) if !agents.is_empty() => {
            let agent = &agents[0];
            eprintln!("[CLI] 使用智能体: {} ({})", agent.name, agent.id);
            agent.id.clone()
        }
        _ => {
            eprintln!("[CLI] 未找到智能体，请先创建智能体（agent create）");
            std::process::exit(1);
        }
    }
}

pub async fn resolve_workspace_id(app_state: &AppState, quest_id: &str) -> String {
    match app_state.quest_info_mapper.get_by_id(quest_id).await {
        Ok(Some(quest)) => quest.workspace_id,
        _ => {
            eprintln!("[CLI] 任务 {} 不存在或查询失败，使用默认工作空间 cli-workspace", quest_id);
            "cli-workspace".to_string()
        }
    }
}
