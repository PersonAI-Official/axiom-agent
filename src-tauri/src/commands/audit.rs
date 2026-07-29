//! 审计日志查询。

use crate::db;
use crate::state::AppState;
use crate::types::AuditLog;
use tauri::State;

#[tauri::command]
pub fn list_audit_logs(
    state: State<'_, AppState>,
    keyword: Option<String>,
    server: Option<String>,
    risk: Option<String>,
    status: Option<String>,
) -> Vec<AuditLog> {
    state
        .db
        .with_conn(|c| {
            db::list_audit_logs(
                c,
                keyword.as_deref(),
                server.as_deref(),
                risk.as_deref(),
                status.as_deref(),
                200,
            )
        })
        .unwrap_or_else(|e| {
            tracing::error!("list_audit_logs 失败: {}", e);
            Vec::new()
        })
}
