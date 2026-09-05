//! CLI CRUD 操作（Quest 管理）

use super::args::QuestAction;
use super::init::{build_app_state, init_cli_logging, init_db, open_db};

fn print_json_ok<T: serde::Serialize>(data: &T) {
    let out = serde_json::json!({ "status": "ok", "data": data });
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
}

fn print_json_msg(msg: &str) {
    let out = serde_json::json!({ "status": "ok", "message": msg });
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
}

fn print_quest_list(list: &[crab_storage::entity::QuestInfoPo]) {
    let items: Vec<serde_json::Value> = list.iter().map(|q| {
        serde_json::json!({
            "id": q.id,
            "name": q.name,
        })
    }).collect();
    let out = serde_json::json!({ "status": "ok", "total": items.len(), "data": items });
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
}

fn print_err(msg: &str) {
    let out = serde_json::json!({ "status": "error", "message": msg });
    eprintln!("{}", serde_json::to_string_pretty(&out).unwrap());
    std::process::exit(1);
}

pub async fn run_quest_action(action: QuestAction) {
    let _log_guard = init_cli_logging();
    tracing::info!("[CLI] quest 命令开始执行, action={:?}", std::mem::discriminant(&action));
    let db = open_db();
    init_db(&db).await;
    let app_state = build_app_state(db);

    match action {
        QuestAction::List => {
            tracing::info!("[CLI] quest list");
            match app_state.quest_info_mapper.select_all().await {
                Ok(list) => {
                    tracing::info!("[CLI] quest list 成功, 数量={}", list.len());
                    print_quest_list(&list)
                }
                Err(e) => {
                    tracing::error!("[CLI] quest list 失败: {}", e);
                    print_err(&format!("查询失败: {}", e))
                }
            }
        }
        QuestAction::Get { id } => {
            tracing::info!("[CLI] quest get, id={}", id);
            match app_state.quest_info_mapper.get_by_id(&id).await {
                Ok(Some(q)) => {
                    tracing::info!("[CLI] quest get 成功: {}", q.name);
                    print_json_ok(&q)
                }
                Ok(None) => {
                    tracing::warn!("[CLI] quest get 不存在: {}", id);
                    print_err(&format!("任务不存在: {}", id))
                }
                Err(e) => {
                    tracing::error!("[CLI] quest get 失败: {}", e);
                    print_err(&format!("查询失败: {}", e))
                }
            }
        }
        QuestAction::Create { name, id } => {
            tracing::info!("[CLI] quest create, name={}", name);
            let po = crab_storage::QuestInfoPo {
                id: id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string().replace('-', "")),
                name,
                quest_type: None,
                model_code: None,
                model_type: None,
                create_time: Some(chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string()),
            };
            match app_state.quest_info_mapper.insert(&po).await {
                Ok(()) => {
                    tracing::info!("[CLI] quest create 成功, id={}", po.id);
                    print_json_ok(&po)
                }
                Err(e) => {
                    tracing::error!("[CLI] quest create 失败: {}", e);
                    print_err(&format!("创建失败: {}", e))
                }
            }
        }
        QuestAction::Update { id, name } => {
            tracing::info!("[CLI] quest update, id={}, name={}", id, name);
            match app_state.quest_info_mapper.update_name(&id, &name).await {
                Ok(()) => {
                    match app_state.quest_info_mapper.get_by_id(&id).await {
                        Ok(Some(q)) => {
                            tracing::info!("[CLI] quest update 成功, id={}", id);
                            print_json_ok(&q)
                        }
                        _ => {
                            tracing::info!("[CLI] quest update 成功(无详情), id={}", id);
                            print_json_msg(&format!("已更新任务: {}", id))
                        }
                    }
                }
                Err(e) => {
                    tracing::error!("[CLI] quest update 失败: {}", e);
                    print_err(&format!("更新失败: {}", e))
                }
            }
        }
        QuestAction::Delete { id } => {
            tracing::info!("[CLI] quest delete, id={}", id);
            match app_state.quest_info_mapper.delete(&id).await {
                Ok(()) => {
                    tracing::info!("[CLI] quest delete 成功");
                    print_json_msg("已删除任务")
                }
                Err(e) => {
                    tracing::error!("[CLI] quest delete 失败: {}", e);
                    print_err(&format!("删除失败: {}", e))
                }
            }
        }
    }
}
