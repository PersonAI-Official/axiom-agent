//! CLI CRUD 操作（Agent / Workspace / Quest 管理）
//!
//! 通过 service 共享业务层与桌面端保持核心逻辑一致。

use super::args::{AgentAction, QuestAction, WorkspaceAction};
use super::init::{build_app_state, init_cli_logging, init_db, open_db};

fn print_json_ok<T: serde::Serialize>(data: &T) {
    let out = serde_json::json!({ "status": "ok", "data": data });
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
}

fn print_json_msg(msg: &str) {
    let out = serde_json::json!({ "status": "ok", "message": msg });
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
}

fn print_agent_list(agents: &[crab_storage::entity::AiAgentPo]) {
    let items: Vec<serde_json::Value> = agents.iter().map(|a| {
        serde_json::json!({
            "id": a.id,
            "name": a.name,
            "roleName": a.role_name,
            "description": a.description
        })
    }).collect();
    let out = serde_json::json!({ "status": "ok", "total": items.len(), "data": items });
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
}

fn print_workspace_list(list: &[crab_storage::entity::WorkspaceInfoPo]) {
    let items: Vec<serde_json::Value> = list.iter().map(|w| {
        serde_json::json!({
            "id": w.id,
            "name": w.name,
            "agentId": w.agent_id,
            "path": w.absolute_path
        })
    }).collect();
    let out = serde_json::json!({ "status": "ok", "total": items.len(), "data": items });
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
}

fn print_quest_list(list: &[crab_storage::entity::QuestInfoPo]) {
    let items: Vec<serde_json::Value> = list.iter().map(|q| {
        serde_json::json!({
            "id": q.id,
            "name": q.name,
            "workspaceId": q.workspace_id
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

pub async fn run_agent_action(action: AgentAction) {
    let _log_guard = init_cli_logging();
    tracing::info!("[CLI] agent 命令开始执行, action={:?}", std::mem::discriminant(&action));
    let db = open_db();
    init_db(&db).await;
    let app_state = build_app_state(db);

    match action {
        AgentAction::List { keyword } => {
            tracing::info!("[CLI] agent list, keyword={:?}", keyword);
            let result = if let Some(kw) = &keyword {
                app_state.ai_agent_mapper.select_by_keyword(kw).await
            } else {
                app_state.ai_agent_mapper.select_all().await
            };
            match result {
                Ok(agents) => {
                    tracing::info!("[CLI] agent list 成功, 数量={}", agents.len());
                    print_agent_list(&agents)
                }
                Err(e) => {
                    tracing::error!("[CLI] agent list 失败: {}", e);
                    print_err(&format!("查询失败: {}", e))
                }
            }
        }
        AgentAction::Get { id } => {
            tracing::info!("[CLI] agent get, id={}", id);
            match app_state.ai_agent_mapper.get_by_id(&id).await {
                Ok(Some(agent)) => {
                    tracing::info!("[CLI] agent get 成功: {}", agent.name);
                    print_json_ok(&agent)
                }
                Ok(None) => {
                    tracing::warn!("[CLI] agent get 不存在: {}", id);
                    print_err(&format!("智能体不存在: {}", id))
                }
                Err(e) => {
                    tracing::error!("[CLI] agent get 失败: {}", e);
                    print_err(&format!("查询失败: {}", e))
                }
            }
        }
        AgentAction::Create { name, role_name, description, id } => {
            tracing::info!("[CLI] agent create, name={}, role_name={}", name, role_name);
            match crate::service::agent::create_agent(
                &app_state,
                role_name,
                description,
                Some(false),
                Some(true),
                Some(name),
                id,
            ).await {
                Ok(agent_id) => {
                    tracing::info!("[CLI] agent create 成功, id={}", agent_id);
                    match app_state.ai_agent_mapper.get_by_id(&agent_id).await {
                        Ok(Some(agent)) => print_json_ok(&agent),
                        _ => print_json_msg(&format!("已创建智能体: {}", agent_id)),
                    }
                }
                Err(e) => {
                    tracing::error!("[CLI] agent create 失败: {}", e);
                    print_err(&format!("创建失败: {}", e))
                }
            }
        }
        AgentAction::Update { id, name, role_name, description } => {
            tracing::info!("[CLI] agent update, id={}", id);
            if name.is_none() && role_name.is_none() && description.is_none() {
                print_err("没有需要更新的字段（请至少指定 --name / --role-name / --description 之一）");
            }
            match crate::service::agent::update_agent(
                &app_state, id, name, role_name, description,
            ).await {
                Ok(po) => {
                    tracing::info!("[CLI] agent update 成功, id={}", po.id);
                    print_json_ok(&po)
                }
                Err(e) => {
                    tracing::error!("[CLI] agent update 失败: {}", e);
                    print_err(&format!("更新失败: {}", e))
                }
            }
        }
        AgentAction::Delete { id } => {
            tracing::info!("[CLI] agent delete, id={}", id);
            match crate::service::agent::delete_agent(&app_state, id).await {
                Ok(()) => {
                    tracing::info!("[CLI] agent delete 成功");
                    print_json_msg("已删除智能体及其关联数据")
                }
                Err(e) => {
                    tracing::error!("[CLI] agent delete 失败: {}", e);
                    print_err(&format!("删除失败: {}", e))
                }
            }
        }
        AgentAction::RelationList => {
            tracing::info!("[CLI] agent relation-list");
            match crate::service::agent::list_relations(&app_state).await {
                Ok(relations) => {
                    tracing::info!("[CLI] agent relation-list 成功, 数量={}", relations.len());
                    let items: Vec<serde_json::Value> = relations.iter().map(|r| {
                        serde_json::json!({
                            "id": r.id,
                            "sourceAgentId": r.source_agent_id,
                            "targetAgentId": r.target_agent_id,
                            "createTime": r.create_time
                        })
                    }).collect();
                    let out = serde_json::json!({ "status": "ok", "total": items.len(), "data": items });
                    println!("{}", serde_json::to_string_pretty(&out).unwrap());
                }
                Err(e) => {
                    tracing::error!("[CLI] agent relation-list 失败: {}", e);
                    print_err(&format!("查询失败: {}", e))
                }
            }
        }
        AgentAction::RelationSave { relations } => {
            tracing::info!("[CLI] agent relation-save, count={}", relations.len());
            // 解析 JSON 参数
            let mut pos = Vec::new();
            for json_str in &relations {
                match serde_json::from_str::<serde_json::Value>(json_str) {
                    Ok(v) => {
                        let source = v["sourceAgentId"].as_str().or(v["source_agent_id"].as_str());
                        let target = v["targetAgentId"].as_str().or(v["target_agent_id"].as_str());
                        if let (Some(s), Some(t)) = (source, target) {
                            pos.push(crab_storage::AiAgentRelationPo {
                                id: uuid::Uuid::new_v4().to_string().replace("-", ""),
                                source_agent_id: s.to_string(),
                                target_agent_id: t.to_string(),
                                create_time: None,
                            });
                        } else {
                            tracing::warn!("[CLI] agent relation-save 跳过无效 JSON: {}", json_str);
                        }
                    }
                    Err(e) => {
                        tracing::error!("[CLI] agent relation-save JSON 解析失败: {}", e);
                        print_err(&format!("JSON 解析失败: {} (输入: {})", e, json_str));
                    }
                }
            }
            // 调用 service 层保存
            match crate::service::agent::batch_save_relations(&app_state, pos).await {
                Ok(count) => {
                    tracing::info!("[CLI] agent relation-save 成功, count={}", count);
                    print_json_msg(&format!("已保存 {} 条关系", count))
                }
                Err(e) => {
                    tracing::error!("[CLI] agent relation-save 失败: {}", e);
                    print_err(&format!("保存失败: {}", e))
                }
            }
        }
    }
}

pub async fn run_workspace_action(action: WorkspaceAction) {
    let _log_guard = init_cli_logging();
    tracing::info!("[CLI] workspace 命令开始执行, action={:?}", std::mem::discriminant(&action));
    let db = open_db();
    init_db(&db).await;
    let app_state = build_app_state(db);

    match action {
        WorkspaceAction::List { agent_id } => {
            tracing::info!("[CLI] workspace list, agent_id={}", agent_id);
            match app_state.workspace_info_mapper.select_by_agent_id(&agent_id).await {
                Ok(list) => {
                    tracing::info!("[CLI] workspace list 成功, 数量={}", list.len());
                    print_workspace_list(&list)
                }
                Err(e) => {
                    tracing::error!("[CLI] workspace list 失败: {}", e);
                    print_err(&format!("查询失败: {}", e))
                }
            }
        }
        WorkspaceAction::Get { id } => {
            tracing::info!("[CLI] workspace get, id={}", id);
            match app_state.workspace_info_mapper.get_by_id(&id).await {
                Ok(Some(ws)) => {
                    tracing::info!("[CLI] workspace get 成功: {}", ws.name);
                    print_json_ok(&ws)
                }
                Ok(None) => {
                    tracing::warn!("[CLI] workspace get 不存在: {}", id);
                    print_err(&format!("工作空间不存在: {}", id))
                }
                Err(e) => {
                    tracing::error!("[CLI] workspace get 失败: {}", e);
                    print_err(&format!("查询失败: {}", e))
                }
            }
        }
        WorkspaceAction::Create { agent_id, name, path, id: _ } => {
            tracing::info!("[CLI] workspace create, agent_id={}, name={}", agent_id, name);
            let absolute_path = path.unwrap_or_default();
            match crate::service::workspace::create_workspace(
                &app_state, agent_id, Some(name), absolute_path,
            ).await {
                Ok(po) => {
                    tracing::info!("[CLI] workspace create 成功, id={}", po.id);
                    print_json_ok(&po);

                    if let Some(ref abs_path) = po.absolute_path {
                        if !abs_path.is_empty() && std::path::Path::new(abs_path).is_dir() {
                            eprintln!("[CLI] 触发代码图谱全量索引...");
                            match app_state.code_graph_service.rebuild_workspace(&po.id).await {
                                Ok(()) => {
                                    let status = app_state.code_graph_service.workspace_status(&po.id).await;
                                    eprintln!("[CLI] 代码图谱索引完成: 已索引 {} 个文件, {} 个待重建", status.indexed_files, status.dirty_files);
                                }
                                Err(e) => {
                                    eprintln!("[CLI] 代码图谱索引失败: {}", e);
                                }
                            }
                        }
                    }
                }
                Err(e) => {
                    tracing::error!("[CLI] workspace create 失败: {}", e);
                    print_err(&format!("创建失败: {}", e))
                }
            }
        }
        WorkspaceAction::Update { id, name, path } => {
            tracing::info!("[CLI] workspace update, id={}", id);
            if name.is_none() && path.is_none() {
                print_err("没有需要更新的字段（请至少指定 --name / --path 之一）");
            }
            match app_state.workspace_info_mapper.update(&id, name.as_deref(), path.as_deref()).await {
                Ok(()) => {
                    match app_state.workspace_info_mapper.get_by_id(&id).await {
                        Ok(Some(ws)) => {
                            tracing::info!("[CLI] workspace update 成功, id={}", id);
                            print_json_ok(&ws)
                        }
                        _ => {
                            tracing::info!("[CLI] workspace update 成功(无详情), id={}", id);
                            print_json_msg(&format!("已更新工作空间: {}", id))
                        }
                    }
                }
                Err(e) => {
                    tracing::error!("[CLI] workspace update 失败: {}", e);
                    print_err(&format!("更新失败: {}", e))
                }
            }
        }
        WorkspaceAction::Delete { id } => {
            tracing::info!("[CLI] workspace delete, id={}", id);
            match app_state.workspace_info_mapper.delete(&id).await {
                Ok(()) => {
                    tracing::info!("[CLI] workspace delete 成功, id={}", id);
                    print_json_msg(&format!("已删除工作空间: {}", id))
                }
                Err(e) => {
                    tracing::error!("[CLI] workspace delete 失败: {}", e);
                    print_err(&format!("删除失败: {}", e))
                }
            }
        }
    }
}

pub async fn run_quest_action(action: QuestAction) {
    let _log_guard = init_cli_logging();
    tracing::info!("[CLI] quest 命令开始执行, action={:?}", std::mem::discriminant(&action));
    let db = open_db();
    init_db(&db).await;
    let app_state = build_app_state(db);

    match action {
        QuestAction::List { workspace_id } => {
            tracing::info!("[CLI] quest list, workspace_id={}", workspace_id);
            match app_state.quest_info_mapper.select_by_workspace_id(&workspace_id).await {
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
        QuestAction::Create { workspace_id, name, id: _ } => {
            tracing::info!("[CLI] quest create, workspace_id={}, name={}", workspace_id, name);
            match crate::service::workspace::create_quest(
                &app_state, workspace_id, name,
            ).await {
                Ok(po) => {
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
            match crate::service::workspace::delete_quest(&app_state, id).await {
                Ok(()) => {
                    tracing::info!("[CLI] quest delete 成功");
                    print_json_msg("已删除任务及其关联数据（含备份和短期记忆）")
                }
                Err(e) => {
                    tracing::error!("[CLI] quest delete 失败: {}", e);
                    print_err(&format!("删除失败: {}", e))
                }
            }
        }
    }
}
