//! Axiom Agent 桌面应用主库：Tauri 2 + SQLite + SSH 的 Linux 服务维护智能体后端。

pub mod commands;
pub mod db;
pub mod llm;
pub mod safety;
pub mod ssh;
pub mod state;
pub mod types;

use state::AppState;
use tauri::Manager;

fn init_tracing() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .try_init();
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_tracing();
    tracing::info!("Axiom Agent 桌面应用启动中...");

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            // 初始化数据库：app_data_dir()/axiom.db，跑 migrations
            let data_dir = app
                .path()
                .app_data_dir()
                .map_err(|e| format!("获取应用数据目录失败: {}", e))?;
            std::fs::create_dir_all(&data_dir).map_err(|e| format!("创建数据目录失败: {}", e))?;
            let db_path = data_dir.join("axiom.db");
            tracing::info!("数据库路径: {:?}", db_path);

            let db = db::Db::open(&db_path)?;
            app.manage(AppState::new(db));

            tracing::info!("Axiom Agent 初始化完成");
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            // 服务器管理
            commands::servers::list_servers,
            commands::servers::get_server_detail,
            commands::servers::add_server,
            commands::servers::update_server,
            commands::servers::delete_server,
            commands::servers::test_ssh_connection,
            commands::servers::refresh_metrics,
            // 对话
            commands::chat::list_chat_sessions,
            commands::chat::create_chat_session,
            commands::chat::delete_chat_session,
            commands::chat::chat_send,
            commands::chat::confirm_command,
            commands::chat::cancel_command,
            // 审计
            commands::audit::list_audit_logs,
            // 仪表盘
            commands::dashboard::list_alerts,
            commands::dashboard::get_metric_series,
            // 设置
            commands::settings::get_settings,
            commands::settings::update_settings,
        ])
        .run(tauri::generate_context!())
        .expect("error while running axiom-agent application");
}
