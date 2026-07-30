//! CLI CodeGraph 操作（代码图谱重建 / 状态查询 / 符号搜索）

use super::args::CodeGraphAction;
use super::init::{build_app_state, init_cli_logging, init_db, open_db};

fn print_err(msg: &str) {
    let out = serde_json::json!({ "status": "error", "message": msg });
    eprintln!("{}", serde_json::to_string_pretty(&out).unwrap());
    std::process::exit(1);
}

pub async fn run_codegraph_action(action: CodeGraphAction) {
    let _log_guard = init_cli_logging();
    tracing::info!("[CLI] codegraph 命令开始执行");
    let db = open_db();
    init_db(&db).await;
    let app_state = build_app_state(db);
    let service = &app_state.code_graph_service;

    match action {
        CodeGraphAction::Reindex { workspace_id } => {
            tracing::info!("[CLI] codegraph reindex, workspace_id={}", workspace_id);
            eprintln!("[CLI] 开始重建代码图谱...");
            match service.rebuild_workspace(&workspace_id).await {
                Ok(()) => {
                    let status = service.workspace_status(&workspace_id).await;
                    let out = serde_json::json!({
                        "status": "ok",
                        "message": "代码图谱重建完成",
                        "indexedFiles": status.indexed_files,
                        "dirtyFiles": status.dirty_files,
                    });
                    println!("{}", serde_json::to_string_pretty(&out).unwrap());
                }
                Err(e) => {
                    print_err(&format!("重建失败: {}", e));
                }
            }
        }
        CodeGraphAction::Status { workspace_id } => {
            tracing::info!("[CLI] codegraph status, workspace_id={}", workspace_id);
            let status = service.workspace_status(&workspace_id).await;
            let out = serde_json::json!({
                "status": "ok",
                "data": {
                    "workspaceId": workspace_id,
                    "indexedFiles": status.indexed_files,
                    "dirtyFiles": status.dirty_files,
                }
            });
            println!("{}", serde_json::to_string_pretty(&out).unwrap());
        }
        CodeGraphAction::Search { workspace_id, query, symbol_type, limit } => {
            tracing::info!("[CLI] codegraph search, workspace_id={}, query={}", workspace_id, query);
            let hits = service
                .search_symbols_fts(&workspace_id, &query, symbol_type.as_deref(), limit)
                .await;
            let items: Vec<serde_json::Value> = hits
                .iter()
                .map(|s| {
                    serde_json::json!({
                        "id": s.id,
                        "name": s.name,
                        "qualifiedName": s.qualified_name,
                        "symbolType": s.symbol_type,
                        "filePath": s.file_path,
                        "startLine": s.start_line,
                        "endLine": s.end_line,
                        "signature": s.signature,
                        "doc": s.doc,
                    })
                })
                .collect();
            let out = serde_json::json!({
                "status": "ok",
                "total": items.len(),
                "data": items,
            });
            println!("{}", serde_json::to_string_pretty(&out).unwrap());
        }
    }
}
