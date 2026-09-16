//! 技能管理 Tauri 命令
//! 对应 Java: `SkillController`

use serde::Serialize;
use tauri::State;

use crab_serverapi::skill::{SkillRepositoryClient, SkillResourceItem};
use crab_serverapi::AuthorizedClientContext;

use crate::config::AppState;
use crate::error::{AppError, Res};

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct SkillPageVo {
    pub records: Vec<crab_storage::SkillPo>,
    pub total: i64,
    pub page: i32,
    pub size: i32,
}

/// 远程技能项 VO
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSkillVo {
    pub id: String,
    pub skill_name: String,
    pub description: String,
    pub tags: String,
    pub source_type: String,
    pub source_git_url: String,
    pub download_count: i64,
    pub installed: bool,
}

/// 远程技能分页 VO
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSkillPageVo {
    pub records: Vec<RemoteSkillVo>,
    pub total: i64,
    pub page: i32,
    pub size: i32,
}

/// 构建远程技能仓库客户端（仅需 serverurl + serverAuthToken）
async fn build_skill_repo_client(
    state: &State<'_, AppState>,
) -> Result<(SkillRepositoryClient, AuthorizedClientContext), AppError> {
    let server_url = state.get_config_value("serverurl").await.unwrap_or_default();
    let token = state.get_config_value("serverAuthToken").await.unwrap_or_default();
    if server_url.trim().is_empty() {
        return Err(AppError::Business("未配置服务端地址，无法访问远程技能仓库".into()));
    }
    if token.trim().is_empty() {
        return Err(AppError::Business("未登录服务端账号，无法访问远程技能仓库".into()));
    }
    let client = SkillRepositoryClient::new(server_url)?;
    let context = AuthorizedClientContext::new()
        .with_token(&token)
        .with_product_code(crate::updater::PRODUCT_CODE);
    Ok((client, context))
}

/// 按 ID 查询技能
#[tauri::command(rename_all = "camelCase")]
pub async fn get_skill_by_id(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<crab_storage::SkillPo>, AppError> {
    let po = state.skill_mapper.get_by_id(&id).await?
        .ok_or_else(|| AppError::NotFound("技能不存在".into()))?;
    Ok(Res::ok(po))
}

/// 查询技能列表
#[tauri::command(rename_all = "camelCase")]
pub async fn list_skills(
    state: State<'_, AppState>,
) -> Result<Res<Vec<crab_storage::SkillPo>>, AppError> {
    let skills = state.skill_mapper.select_all().await?;
    Ok(Res::ok(skills))
}

/// 卸载（删除）技能及其资源、向量数据
#[tauri::command(rename_all = "camelCase")]
pub async fn delete_skill(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<()>, AppError> {
    if state.skill_mapper.get_by_id(&id).await?.is_none() {
        return Err(AppError::NotFound("技能不存在".into()));
    }
    let _ = state.skill_resource_mapper.delete_by_skill_id(&id).await;
    let _ = state.skill_vec_mapper.delete(&id).await;
    state.skill_mapper.delete(&id).await?;
    Ok(Res::ok(()))
}

/// 分页搜索技能
#[tauri::command(rename_all = "camelCase")]
pub async fn page_skills(
    state: State<'_, AppState>,
    keyword: Option<String>,
    page: Option<i32>,
    size: Option<i32>,
) -> Result<Res<SkillPageVo>, AppError> {
    let page = page.unwrap_or(1);
    let size = size.unwrap_or(20);
    let kw = keyword.unwrap_or_default();

    let offset = ((page - 1) as i64) * (size as i64);
    let limit = size as i64;

    let (records, total) = if kw.is_empty() {
        let all = state.skill_mapper.select_all().await?;
        let total = all.len() as i64;
        let records = all.into_iter().skip(offset as usize).take(limit as usize).collect();
        (records, total)
    } else {
        let total = state.skill_mapper.count_by_condition(&kw).await?;
        let records = state.skill_mapper.select_page(&kw, offset, limit).await?;
        (records, total)
    };

    Ok(Res::ok(SkillPageVo { records, total, page, size }))
}

/// 分页检索远程技能仓库
///
/// 对应 Java: `SkillRepositoryClient.list`
#[tauri::command(rename_all = "camelCase")]
pub async fn search_remote_skills(
    state: State<'_, AppState>,
    keyword: Option<String>,
    page: Option<i32>,
    size: Option<i32>,
) -> Result<Res<RemoteSkillPageVo>, AppError> {
    let (client, context) = build_skill_repo_client(&state).await?;
    let page = page.unwrap_or(1);
    let size = size.unwrap_or(20);

    let mut query = crab_serverapi::skill::SkillListQuery::of(page, size);
    query.keyword = keyword.map(|k| k.trim().to_string()).filter(|k| !k.is_empty());

    let result = client.list(&context, &query).await?;

    let installed_ids: std::collections::HashSet<String> = state
        .skill_mapper
        .select_all()
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|po| po.id)
        .collect();

    let records = result
        .items
        .unwrap_or_default()
        .into_iter()
        .map(|item| {
            let id = item.id.unwrap_or_default();
            RemoteSkillVo {
                installed: installed_ids.contains(&id),
                id,
                skill_name: item.skill_name.unwrap_or_default(),
                description: item.description.unwrap_or_default(),
                tags: item.tags.unwrap_or_default(),
                source_type: item.source_type.unwrap_or_default(),
                source_git_url: item.source_git_url.unwrap_or_default(),
                download_count: i64::from(item.download_count.unwrap_or(0)),
            }
        })
        .collect();

    Ok(Res::ok(RemoteSkillPageVo {
        records,
        total: result.total.unwrap_or(0),
        page,
        size,
    }))
}

/// 下载并安装远程技能到本地（写入 skill / skill_resource 表）
///
/// 对应 Java: `SkillRepositoryClient.download` + `SkillHandler.save`
#[tauri::command(rename_all = "camelCase")]
pub async fn install_remote_skill(
    state: State<'_, AppState>,
    skill_id: String,
) -> Result<Res<String>, AppError> {
    if skill_id.trim().is_empty() {
        return Err(AppError::Validation("远程技能 ID 不能为空".into()));
    }

    let (client, context) = build_skill_repo_client(&state).await?;
    let po = download_install_remote_skill(
        &state.skill_mapper,
        &state.skill_resource_mapper,
        &client,
        &context,
        &skill_id,
    )
    .await?;

    Ok(Res::ok(format!("技能「{}」安装成功", po.name)))
}

/// 下载远程技能并写入本地 skill / skill_resource 表
///
/// 供 Tauri 命令与 `SkillHandler::install_remote_skill` 共用
pub(crate) async fn download_install_remote_skill(
    skill_mapper: &std::sync::Arc<dyn crab_storage::SkillMapper>,
    skill_resource_mapper: &std::sync::Arc<dyn crab_storage::SkillResourceMapper>,
    client: &SkillRepositoryClient,
    context: &AuthorizedClientContext,
    skill_id: &str,
) -> Result<crab_storage::SkillPo, AppError> {
    if skill_mapper.get_by_id(skill_id).await?.is_some() {
        return Err(AppError::Business("该技能已安装，请勿重复安装".into()));
    }

    let result = client.download(context, skill_id).await?;
    let remote_skill = result
        .skill
        .ok_or_else(|| AppError::NotFound("远程技能不存在或已下架".into()))?;
    let resources = result.resources.unwrap_or_default();

    let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();

    // 重建资源相对路径（parent_id 树形结构 → references/xxx.md 形式）
    let by_id: std::collections::HashMap<String, &SkillResourceItem> = resources
        .iter()
        .filter_map(|r| r.id.clone().map(|id| (id, r)))
        .collect();
    let build_path = |item: &SkillResourceItem| -> String {
        let mut parts = vec![item.resource_name.clone().unwrap_or_default()];
        let mut parent_id = item.parent_id.clone();
        let mut depth = 0;
        while let Some(pid) = parent_id {
            if depth >= 32 {
                break;
            }
            match by_id.get(&pid) {
                Some(parent) => {
                    parts.push(parent.resource_name.clone().unwrap_or_default());
                    parent_id = parent.parent_id.clone();
                }
                None => break,
            }
            depth += 1;
        }
        parts.reverse();
        parts.join("/")
    };

    let files: Vec<(&SkillResourceItem, String)> = resources
        .iter()
        .filter(|r| r.is_file())
        .map(|r| (r, build_path(r)))
        .collect();

    // 主文件：根目录下的 SKILL.md（找不到则取任意 SKILL.md）
    let skill_md_id = files
        .iter()
        .find(|(r, path)| {
            path == "SKILL.md" && r.resource_name.as_deref() == Some("SKILL.md")
        })
        .or_else(|| files.iter().find(|(_, path)| path.ends_with("SKILL.md")))
        .and_then(|(r, _)| r.id.clone());
    let content = files
        .iter()
        .find(|(r, _)| r.id.is_some() && r.id == skill_md_id)
        .and_then(|(r, _)| r.content.clone())
        .unwrap_or_default();

    let (mut name, mut description) =
        crate::commands::agent_init::skills::parse_skill_front_matter(&content, "");
    if name.is_empty() {
        name = remote_skill.skill_name.clone().unwrap_or_else(|| skill_id.to_string());
    }
    if description.is_empty() {
        description = remote_skill.description.clone().unwrap_or_default();
    }

    let po = crab_storage::SkillPo {
        id: skill_id.to_string(),
        name,
        description: Some(description),
        content: Some(content),
        create_time: Some(now.clone()),
        update_time: Some(now.clone()),
    };
    skill_mapper.insert(&po).await?;

    // 其余文件资源入库（type: 顶层目录 scripts → 1，其余 → 0，对齐内置技能约定）
    for (r, path) in &files {
        if r.id.is_some() && r.id == skill_md_id {
            continue;
        }
        let file_content = match r.content.clone() {
            Some(c) => c,
            None => continue,
        };
        let top_dir = path.split('/').next().unwrap_or_default();
        let resource_type = if top_dir == "scripts" { 1 } else { 0 };
        let res_po = crab_storage::SkillResourcePo {
            id: uuid::Uuid::new_v4().to_string().replace("-", ""),
            skill_id: skill_id.to_string(),
            name: path.clone(),
            r#type: resource_type,
            content: Some(file_content),
            create_time: Some(now.clone()),
            update_time: Some(now.clone()),
        };
        if let Err(e) = skill_resource_mapper.insert(&res_po).await {
            tracing::warn!("[skill] 插入远程技能资源失败 {}: {}", path, e);
        }
    }

    Ok(po)
}
