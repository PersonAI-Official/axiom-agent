//! 技能管理 Tauri 命令
//! 对应 Java: `SkillController`

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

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
        .with_product_code(crate::updater::PRODUCT_CODE)
        .with_product_version(crate::updater::PRODUCT_VERSION);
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
    // 技能列表会在首次发送聊天消息前加载；提前幂等同步内置技能（安装/升级/补装），
    // 也能在已有自定义技能、但尚缺某个内置技能的情况下补齐候选。
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    crate::commands::agent_init::initialize_builtin_skills(
        &state.resource_dir,
        &state.skill_mapper,
        &state.skill_resource_mapper,
        &state.system_config_mapper,
        &now,
    )
    .await;
    let skills = state.skill_mapper.select_all().await?;
    Ok(Res::ok(skills))
}

/// 卸载（删除）技能及其资源、向量数据
#[tauri::command(rename_all = "camelCase")]
pub async fn delete_skill(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<()>, AppError> {
    if state.skill_mapper.get_by_id(&id).await?.is_none() {
        return Err(AppError::NotFound("技能不存在".into()));
    }
    let _ = state.skill_resource_mapper.delete_by_skill_id(&id).await;
    let _ = state.skill_vec_mapper.delete(&id).await;
    state.skill_mapper.delete(&id).await?;
    let _ = app.emit("skills-changed", ());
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
    app: AppHandle,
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

    let _ = app.emit("skills-changed", ());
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

// ─── 本地导入技能 ────────────────────────────────────────────

/// 本地技能导入结果 VO
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LocalSkillImportVo {
    /// 成功导入的技能名称
    pub imported: Vec<String>,
    /// 跳过的项及原因（如：同名技能已存在 / 缺少 SKILL.md / 读取失败）
    pub skipped: Vec<String>,
}

/// 本地导入技能（支持技能目录或 zip 压缩包）
///
/// - `path` 为目录：目录下直接含 `SKILL.md` 视为单个技能；否则扫描一级子目录中
///   含 `SKILL.md` 的作为技能（一次可导入多个）。
/// - `path` 为 .zip 文件：解压到临时目录后按上述规则解析，处理完自动清理。
///
/// 每个技能以 SKILL.md 正文入库 `skill` 表，其余文件按相对路径递归入库
/// `skill_resource` 表（顶层目录为 `scripts` 时 type=1，其余 type=0）。
#[tauri::command(rename_all = "camelCase")]
pub async fn import_local_skill(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Result<Res<LocalSkillImportVo>, AppError> {
    if path.trim().is_empty() {
        return Err(AppError::Validation("导入路径不能为空".into()));
    }
    let source = std::path::PathBuf::from(&path);
    if !source.exists() {
        return Err(AppError::NotFound("导入路径不存在".into()));
    }

    // 1. zip 解压到临时目录（处理完自动清理）；目录则直接使用
    let (skill_dirs, _guard) = if source.is_file() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "axiom_skill_import_{}",
            uuid::Uuid::new_v4().to_string().replace("-", "")
        ));
        unzip_to_dir(&source, &tmp_dir)?;
        (collect_skill_dirs(&tmp_dir), Some(TempDirGuard(tmp_dir)))
    } else {
        (collect_skill_dirs(&source), None)
    };

    if skill_dirs.is_empty() {
        return Err(AppError::Business(
            "未在所选路径下找到技能（需包含 SKILL.md 文件的目录）".into(),
        ));
    }

    // 2. 预取已存在的技能名，同名跳过（幂等）
    let mut existing: std::collections::HashSet<String> = state
        .skill_mapper
        .select_all()
        .await?
        .into_iter()
        .map(|po| po.name)
        .collect();

    let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let mut imported: Vec<String> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();

    for skill_dir in &skill_dirs {
        let dir_name = skill_dir
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();

        let content = match std::fs::read_to_string(skill_dir.join("SKILL.md")) {
            Ok(c) => c,
            Err(e) => {
                skipped.push(format!("{}: 读取 SKILL.md 失败 ({})", dir_name, e));
                continue;
            }
        };

        let (name, description) = crate::commands::agent_init::skills::parse_skill_front_matter(
            &content,
            &dir_name,
        );
        if existing.contains(&name) {
            skipped.push(format!("{}: 同名技能已存在", name));
            continue;
        }

        let skill_id = uuid::Uuid::new_v4().to_string().replace("-", "");
        let po = crab_storage::SkillPo {
            id: skill_id.clone(),
            name: name.clone(),
            description: Some(description),
            content: Some(content),
            create_time: Some(now.clone()),
            update_time: Some(now.clone()),
        };
        if let Err(e) = state.skill_mapper.insert(&po).await {
            skipped.push(format!("{}: 写入数据库失败 ({})", name, e));
            continue;
        }
        existing.insert(name.clone());
        imported.push(name.clone());

        if let Err(e) = insert_local_skill_resources(
            &state.skill_resource_mapper,
            &skill_id,
            skill_dir,
            &now,
        )
        .await
        {
            tracing::warn!("[skill] 本地导入技能资源失败 {}: {}", name, e);
        }
    }

    if !imported.is_empty() {
        let _ = app.emit("skills-changed", ());
    }
    Ok(Res::ok(LocalSkillImportVo { imported, skipped }))
}

/// 收集技能目录：root 下直接含 SKILL.md 视为单个技能；否则返回一级子目录中含 SKILL.md 的
fn collect_skill_dirs(root: &std::path::Path) -> Vec<std::path::PathBuf> {
    if root.join("SKILL.md").is_file() {
        return vec![root.to_path_buf()];
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| {
            entry.file_type().map(|t| t.is_dir()).unwrap_or(false)
                && entry.path().join("SKILL.md").is_file()
        })
        .map(|entry| entry.path())
        .collect()
}

/// 递归收集技能目录下的资源文件（相对路径使用 `/` 分隔，跳过 SKILL.md）。
/// 内置技能初始化（agent_init/skills.rs）与本地导入共用此约定，保证两侧资源名一致。
pub(crate) fn collect_skill_resource_files(skill_dir: &std::path::Path) -> Vec<(String, String)> {
    let mut files = Vec::new();
    let mut stack = vec![skill_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.is_file() {
                let rel = path
                    .strip_prefix(skill_dir)
                    .unwrap_or(&path)
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().to_string())
                    .collect::<Vec<_>>()
                    .join("/");
                if rel == "SKILL.md" {
                    continue;
                }
                match std::fs::read_to_string(&path) {
                    Ok(content) => files.push((rel, content)),
                    Err(e) => tracing::warn!("[skill] 读取本地技能资源失败 {}: {}", rel, e),
                }
            }
        }
    }
    files
}

/// 将技能资源文件批量写入 skill_resource 表（顶层目录为 scripts 时 type=1，其余 type=0）
async fn insert_local_skill_resources(
    skill_resource_mapper: &std::sync::Arc<dyn crab_storage::SkillResourceMapper>,
    skill_id: &str,
    skill_dir: &std::path::Path,
    now: &str,
) -> Result<(), crab_storage::StorageError> {
    for (rel_path, content) in collect_skill_resource_files(skill_dir) {
        let top_dir = rel_path.split('/').next().unwrap_or_default();
        let resource_type = if top_dir == "scripts" { 1 } else { 0 };
        let res_po = crab_storage::SkillResourcePo {
            id: uuid::Uuid::new_v4().to_string().replace("-", ""),
            skill_id: skill_id.to_string(),
            name: rel_path.clone(),
            r#type: resource_type,
            content: Some(content),
            create_time: Some(now.to_string()),
            update_time: Some(now.to_string()),
        };
        if let Err(e) = skill_resource_mapper.insert(&res_po).await {
            tracing::warn!("[skill] 插入本地导入技能资源失败 {}: {}", rel_path, e);
        }
    }
    Ok(())
}

/// 解压 zip 到目标目录（跳过目录项，`enclosed_name` 防路径穿越，不安全路径直接跳过）
fn unzip_to_dir(zip_path: &std::path::Path, out_dir: &std::path::Path) -> Result<(), AppError> {
    let file = std::fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| {
        AppError::Business(format!("zip 解压失败: {}", e))
    })?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| {
            AppError::Business(format!("zip 读取失败: {}", e))
        })?;
        if entry.is_dir() {
            continue;
        }
        let Some(rel_path) = entry.enclosed_name() else {
            // 路径穿越等不安全路径直接跳过
            tracing::warn!("[skill] 跳过不安全的 zip 条目: {:?}", entry.name());
            continue;
        };
        let target = out_dir.join(&rel_path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut reader = std::io::BufReader::new(&mut entry);
        let mut writer = std::io::BufWriter::new(std::fs::File::create(&target)?);
        std::io::copy(&mut reader, &mut writer)?;
    }
    Ok(())
}

/// 临时目录守卫：Drop 时递归删除
struct TempDirGuard(std::path::PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 在系统临时目录下创建一次性测试目录（自动清理）
    struct TestDir(std::path::PathBuf);

    impl TestDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "skill_import_test_{}_{}",
                tag,
                uuid::Uuid::new_v4().to_string().replace("-", "")
            ));
            std::fs::create_dir_all(&dir).unwrap();
            TestDir(dir)
        }

        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write_file(root: &std::path::Path, rel: &str, content: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    #[test]
    fn test_collect_skill_dirs_single() {
        let dir = TestDir::new("single");
        write_file(dir.path(), "SKILL.md", "---\nname: A\n---\n");
        let dirs = collect_skill_dirs(dir.path());
        assert_eq!(dirs.len(), 1);
        assert_eq!(dirs[0], dir.path());
    }

    #[test]
    fn test_collect_skill_dirs_multi() {
        let dir = TestDir::new("multi");
        write_file(dir.path(), "s1/SKILL.md", "---\nname: A\n---\n");
        write_file(dir.path(), "s2/SKILL.md", "---\nname: B\n---\n");
        write_file(dir.path(), "s3/other.txt", "x"); // 无 SKILL.md，忽略
        let mut names: Vec<String> = collect_skill_dirs(dir.path())
            .into_iter()
            .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
            .collect();
        names.sort();
        assert_eq!(names, vec!["s1".to_string(), "s2".to_string()]);
    }

    #[test]
    fn test_collect_skill_dirs_empty() {
        let dir = TestDir::new("empty");
        write_file(dir.path(), "nested/a.txt", "x");
        assert!(collect_skill_dirs(dir.path()).is_empty());
    }

    #[test]
    fn test_collect_skill_resource_files() {
        let dir = TestDir::new("res");
        write_file(dir.path(), "SKILL.md", "# skill");
        write_file(dir.path(), "references/a.md", "ref-a");
        write_file(dir.path(), "scripts/sub/run.py", "print(1)");
        write_file(dir.path(), "other/notes.txt", "note");
        let files = collect_skill_resource_files(dir.path());
        let mut names: Vec<&String> = files.iter().map(|(n, _)| n).collect();
        names.sort();
        assert_eq!(
            names,
            vec![
                &"other/notes.txt".to_string(),
                &"references/a.md".to_string(),
                &"scripts/sub/run.py".to_string(),
            ]
        );
        // 内容与相对路径对应
        let map: std::collections::HashMap<&str, &str> = files
            .iter()
            .map(|(n, c)| (n.as_str(), c.as_str()))
            .collect();
        assert_eq!(map["references/a.md"], "ref-a");
    }

    #[test]
    fn test_unzip_to_dir_roundtrip() {
        use std::io::Write;
        let dir = TestDir::new("zip_roundtrip");
        let zip_path = dir.path().join("skill.zip");
        let out = dir.path().join("out");

        let mut writer = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        let opts = zip::write::SimpleFileOptions::default();
        writer.start_file("SKILL.md", opts).unwrap();
        writer.write_all(b"---\nname: ZipSkill\n---\n").unwrap();
        writer.start_file("references/a.md", opts).unwrap();
        writer.write_all(b"ref").unwrap();
        writer.finish().unwrap();

        unzip_to_dir(&zip_path, &out).unwrap();
        assert!(out.join("SKILL.md").is_file());
        assert!(out.join("references/a.md").is_file());
        assert_eq!(
            std::fs::read_to_string(out.join("references/a.md")).unwrap(),
            "ref"
        );
    }

    #[test]
    fn test_unzip_to_dir_skips_path_traversal() {
        use std::io::Write;
        let dir = TestDir::new("traversal");
        let zip_path = dir.path().join("evil.zip");
        let out = dir.path().join("out");
        let outside = dir.path().join("evil.txt");

        let mut writer = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        let opts = zip::write::SimpleFileOptions::default();
        writer.start_file("../evil.txt", opts).unwrap();
        writer.write_all(b"pwned").unwrap();
        writer.finish().unwrap();

        unzip_to_dir(&zip_path, &out).unwrap();

        assert!(!outside.exists(), "路径穿越文件不应被写出");
        // 目录内也不应残留任何文件
        assert!(!out.exists() || std::fs::read_dir(&out).unwrap().next().is_none());
    }
}
