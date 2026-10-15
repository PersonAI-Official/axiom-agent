//! 内置技能初始化与升级：扫描 `resources/skills/` 目录同步数据库（含资源文件入库）

use std::sync::Arc;

use crab_storage::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// 版本记录的 system_config key 前缀（完整 key：`builtinSkillVer.<skill_id>`）
const BUILTIN_SKILL_VER_PREFIX: &str = "builtinSkillVer.";

/// 本机制上线前已发布的历史内置版本正文哈希（skill_id → 旧版 SKILL.md sha256）。
///
/// 存量库没有版本记录时，库中正文哈希命中此表即视为「未被用户修改的旧内置版本」，允许整行升级
/// （含 name/description）。机制上线后的安装都会登记版本记录，后续比对走记录、无需维护此表；
/// 仅当发现某存量安装的记录缺口需要补齐时才在此追加旧哈希。
const LEGACY_CONTENT_HASHES: &[(&str, &str)] = &[(
    "widget-designer",
    "2afc2d664e0f265c02b8d4ef00fb025ad8605bec3b7b138458de24f9b0b2e400",
)];

/// 内置技能版本记录（持久化于 system_config，用于判定「用户是否改过」）
///
/// 记录的是安装/上次同步时库中各字段的内容哈希：库中哈希与记录一致 → 用户未改过 →
/// 允许用磁盘新版本覆盖；不一致 → 用户改过 → 保留用户版本（仅补装缺失资源）。
/// 哈希缺失（机制上线前的存量安装）按保守策略处理：仅当库内容与磁盘一致、
/// 或命中 [`LEGACY_CONTENT_HASHES`] 时才视为未改过。
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct BuiltinSkillVer {
    #[serde(default)]
    content: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    resources: std::collections::BTreeMap<String, String>,
}

/// 磁盘上的内置技能（SKILL.md 解析结果 + 资源文件内容）
struct BuiltinSkillDisk {
    name: String,
    description: String,
    content: String,
    /// (资源相对名, 类型 0=references/1=scripts, 文件内容)
    resources: Vec<(String, i32, String)>,
}

/// 内置技能同步：扫描目录、安装新技能、升级未被用户修改的存量技能
///
/// 每次启动调用，逐技能幂等：
/// - 技能不存在 → 插入技能与全部资源，登记版本记录
/// - 技能已存在 → 按版本记录判定「用户是否改过」：
///   未改过的字段用磁盘新版本覆盖升级（正文/name/desc/资源内容），改过的保留用户版本；
///   磁盘新增的资源文件始终补装；删除的资源不动（保留用户库中已有内容）
pub async fn initialize_builtin_skills(
    resource_dir: &std::path::Path,
    skill_mapper: &Arc<dyn SkillMapper>,
    skill_resource_mapper: &Arc<dyn SkillResourceMapper>,
    config_mapper: &Arc<dyn SystemConfigMapper>,
    now: &str,
) {
    let skills_dir = resource_dir.join("skills");
    if !skills_dir.exists() {
        return;
    }

    let entries = match std::fs::read_dir(&skills_dir) {
        Ok(e) => e,
        Err(e) => {
            tracing::warn!("[init] 读取内置技能目录失败: {}", e);
            return;
        }
    };

    for entry in entries.flatten() {
        if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        let skill_dir = entry.path();
        let skill_md = skill_dir.join("SKILL.md");
        if !skill_md.exists() {
            continue;
        }

        let skill_type = entry.file_name().to_string_lossy().to_string();
        let Some(disk) = read_builtin_skill(&skill_dir, &skill_type) else {
            continue;
        };
        let skill_id = skill_type.clone();
        let record = read_ver_record(config_mapper, &skill_id).await;

        match skill_mapper.get_by_id(&skill_id).await {
            Ok(Some(existing)) => {
                sync_existing_skill(
                    &skill_id,
                    existing,
                    &disk,
                    record,
                    skill_mapper,
                    skill_resource_mapper,
                    config_mapper,
                    now,
                )
                .await;
            }
            _ => {
                let po = SkillPo {
                    id: skill_id.clone(),
                    name: disk.name.clone(),
                    description: Some(disk.description.clone()),
                    content: Some(disk.content.clone()),
                    create_time: Some(now.to_string()),
                    update_time: Some(now.to_string()),
                };
                if let Err(e) = skill_mapper.insert(&po).await {
                    tracing::error!("[init] 插入内置技能失败 {}: {}", skill_type, e);
                    continue;
                }
                tracing::info!("[init] 已插入内置技能: {}", skill_type);
                let mut record = BuiltinSkillVer::default();
                insert_skill_resources(
                    &skill_id,
                    &disk.resources,
                    skill_resource_mapper,
                    now,
                )
                .await;
                register_record_hashes(&mut record, &disk);
                write_ver_record(config_mapper, &skill_id, &record, now).await;
            }
        }
    }
}

/// 读取磁盘内置技能：SKILL.md 正文 + front matter + 资源文件。
///
/// 资源收集与本地导入（commands/skill.rs）共用同一约定：递归收集技能目录下
/// 除 SKILL.md 外的全部文件，资源名 = 相对路径（如 `references/discovery.md`、
/// `assets/session.template.json`），顶层目录为 `scripts` 时 type=1，其余 type=0。
fn read_builtin_skill(skill_dir: &std::path::Path, skill_type: &str) -> Option<BuiltinSkillDisk> {
    let content = match std::fs::read_to_string(skill_dir.join("SKILL.md")) {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!("[init] 读取技能文件失败 {}: {}", skill_type, e);
            return None;
        }
    };
    let (name, description) = parse_skill_front_matter(&content, skill_type);

    let resources: Vec<(String, i32, String)> = crate::commands::skill::collect_skill_resource_files(skill_dir)
        .into_iter()
        .map(|(relative_name, file_content)| {
            let top_dir = relative_name.split('/').next().unwrap_or_default();
            let resource_type = if top_dir == "scripts" { 1 } else { 0 };
            (relative_name, resource_type, file_content)
        })
        .collect();
    Some(BuiltinSkillDisk {
        name,
        description,
        content,
        resources,
    })
}

/// 存量技能同步：未改字段升级、改过字段保留、缺失资源补装，最后落版本记录
async fn sync_existing_skill(
    skill_id: &str,
    existing: SkillPo,
    disk: &BuiltinSkillDisk,
    record: Option<BuiltinSkillVer>,
    skill_mapper: &Arc<dyn SkillMapper>,
    skill_resource_mapper: &Arc<dyn SkillResourceMapper>,
    config_mapper: &Arc<dyn SystemConfigMapper>,
    now: &str,
) {
    let mut record = record.unwrap_or_default();
    let legacy = record.content.is_empty();
    let mut po = existing;

    // ── 正文 / name / description ──
    let db_content = po.content.clone().unwrap_or_default();
    let db_content_hash = sha256_hex(db_content.as_bytes());
    let disk_content_hash = sha256_hex(disk.content.as_bytes());
    // 未改判定：有记录 → 与记录一致；无记录（存量）→ 与磁盘一致或命中历史哈希表
    let content_unmodified = if legacy {
        db_content_hash == disk_content_hash || legacy_hash_matches(skill_id, &db_content_hash)
    } else {
        record.content == db_content_hash
    };

    if content_unmodified {
        if db_content_hash != disk_content_hash {
            // 正文升级。名称/描述仅在能确认未被用户改动时一并跟进：
            // 有记录 → 与记录比对；存量无记录但命中历史哈希 → 整行即旧内置版本，一并升级
            let name_unmodified = if legacy {
                legacy_hash_matches(skill_id, &db_content_hash)
            } else {
                !record.name.is_empty() && record.name == sha256_hex(po.name.as_bytes())
            };
            let desc_unmodified = if legacy {
                legacy_hash_matches(skill_id, &db_content_hash)
            } else {
                !record.description.is_empty()
                    && record.description == sha256_hex(po.description.as_deref().unwrap_or("").as_bytes())
            };
            if name_unmodified {
                po.name = disk.name.clone();
            }
            if desc_unmodified {
                po.description = Some(disk.description.clone());
            }
            po.content = Some(disk.content.clone());
            po.update_time = Some(now.to_string());
            if let Err(e) = skill_mapper.update(&po).await {
                tracing::error!("[init] 升级内置技能失败 {}: {}", skill_id, e);
            } else {
                tracing::info!("[init] 已升级内置技能正文: {}", skill_id);
            }
        }
        // 登记库中现状哈希（升级后 = 新版本，未变 = 当前版本）
        record.content = disk_content_hash;
        record.name = sha256_hex(po.name.as_bytes());
        record.description = sha256_hex(po.description.as_deref().unwrap_or("").as_bytes());
    }
    // 用户改过正文：不覆盖、不登记（保持未知，后续启动仍按用户版本保留）

    // ── 资源：缺失补装、未改升级、改过保留 ──
    let existing_resources: std::collections::HashMap<String, SkillResourcePo> =
        skill_resource_mapper
            .select_by_skill_id(skill_id)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|r| (r.name.clone(), r))
            .collect();

    let mut new_resources: Vec<(String, i32, String)> = Vec::new();
    for (relative_name, resource_type, file_content) in &disk.resources {
        let Some(mut res) = existing_resources.get(relative_name).cloned() else {
            new_resources.push((relative_name.clone(), *resource_type, file_content.clone()));
            // 补装的资源直接登记磁盘哈希
            record
                .resources
                .insert(relative_name.clone(), sha256_hex(file_content.as_bytes()));
            continue;
        };
        let db_hash = sha256_hex(res.content.as_deref().unwrap_or("").as_bytes());
        let disk_hash = sha256_hex(file_content.as_bytes());
        let unmodified = match record.resources.get(relative_name) {
            // 有记录：与记录一致 → 未改
            Some(recorded) => recorded == &db_hash,
            // 无记录（存量）：仅当库内容与磁盘一致时登记；不一致视为用户改过
            None => db_hash == disk_hash,
        };
        if unmodified {
            if db_hash != disk_hash {
                res.content = Some(file_content.clone());
                res.update_time = Some(now.to_string());
                if let Err(e) = skill_resource_mapper.update(&res).await {
                    tracing::error!("[init] 升级技能资源失败 {}: {}", relative_name, e);
                } else {
                    tracing::info!("[init] 已升级技能资源: {}", relative_name);
                }
            }
            record.resources.insert(relative_name.clone(), disk_hash);
        } else {
            // 用户改过：保留用户版本，移除记录项（视为未知，后续不覆盖）
            record.resources.remove(relative_name);
        }
    }
    if !new_resources.is_empty() {
        insert_skill_resources(skill_id, &new_resources, skill_resource_mapper, now).await;
    }

    write_ver_record(config_mapper, skill_id, &record, now).await;
}

/// 插入资源文件（新安装与缺失补装共用）
async fn insert_skill_resources(
    skill_id: &str,
    resources: &[(String, i32, String)],
    skill_resource_mapper: &Arc<dyn SkillResourceMapper>,
    now: &str,
) {
    for (relative_name, resource_type, file_content) in resources {
        let res_po = SkillResourcePo {
            id: uuid::Uuid::new_v4().to_string().replace("-", ""),
            skill_id: skill_id.to_string(),
            name: relative_name.clone(),
            r#type: *resource_type,
            content: Some(file_content.clone()),
            create_time: Some(now.to_string()),
            update_time: Some(now.to_string()),
        };
        if let Err(e) = skill_resource_mapper.insert(&res_po).await {
            tracing::error!("[init] 插入技能资源失败 {}: {}", relative_name, e);
        } else {
            tracing::info!("[init] 已插入技能资源: {}", relative_name);
        }
    }
}

/// 新安装时登记版本记录（全部按磁盘当前内容）
fn register_record_hashes(record: &mut BuiltinSkillVer, disk: &BuiltinSkillDisk) {
    record.content = sha256_hex(disk.content.as_bytes());
    record.name = sha256_hex(disk.name.as_bytes());
    record.description = sha256_hex(disk.description.as_bytes());
    for (name, _, content) in &disk.resources {
        record
            .resources
            .insert(name.clone(), sha256_hex(content.as_bytes()));
    }
}

/// 读取版本记录（缺失/损坏 JSON 按 None 处理）
async fn read_ver_record(
    config_mapper: &Arc<dyn SystemConfigMapper>,
    skill_id: &str,
) -> Option<BuiltinSkillVer> {
    let value = config_mapper
        .select_by_key(&format!("{}{}", BUILTIN_SKILL_VER_PREFIX, skill_id))
        .await
        .ok()
        .flatten()
        .and_then(|c| c.config_value)?;
    serde_json::from_str(&value).ok()
}

/// 写回版本记录（失败仅告警，不影响技能同步本身）
async fn write_ver_record(
    config_mapper: &Arc<dyn SystemConfigMapper>,
    skill_id: &str,
    record: &BuiltinSkillVer,
    now: &str,
) {
    let key = format!("{}{}", BUILTIN_SKILL_VER_PREFIX, skill_id);
    let Ok(value) = serde_json::to_string(record) else {
        return;
    };
    let result = match config_mapper.select_by_key(&key).await.ok().flatten() {
        Some(mut po) => {
            po.config_value = Some(value);
            po.update_time = Some(now.to_string());
            config_mapper.update(&po).await
        }
        None => {
            let po = SystemConfigPo {
                id: uuid::Uuid::new_v4().to_string().replace("-", ""),
                config_key: key,
                config_value: Some(value),
                config_desc: Some("内置技能版本记录（内容哈希基线，判定用户是否修改）".to_string()),
                create_time: Some(now.to_string()),
                update_time: Some(now.to_string()),
            };
            config_mapper.insert(&po).await
        }
    };
    if let Err(e) = result {
        tracing::warn!("[init] 写入内置技能版本记录失败 {}: {}", skill_id, e);
    }
}

/// 库中内容哈希是否命中历史内置版本哈希表
fn legacy_hash_matches(skill_id: &str, content_hash: &str) -> bool {
    LEGACY_CONTENT_HASHES
        .iter()
        .any(|&(id, hash)| id == skill_id && hash == content_hash)
}

/// SHA-256 十六进制摘要（小写）
fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    let out = hasher.finalize();
    let mut s = String::with_capacity(out.len() * 2);
    for b in out {
        use std::fmt::Write as _;
        let _ = write!(s, "{:02x}", b);
    }
    s
}

/// 解析 SKILL.md 的 YAML front matter，提取 name 和 description
pub fn parse_skill_front_matter(content: &str, default_name: &str) -> (String, String) {
    let mut name = String::new();
    let mut description = String::new();
    let mut in_front_matter = false;

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed == "---" {
            if !in_front_matter {
                in_front_matter = true;
                continue;
            }
            break;
        }
        if !in_front_matter {
            continue;
        }
        if let Some(val) = trimmed.strip_prefix("name:") {
            name = strip_yaml_quotes(val.trim());
        } else if let Some(val) = trimmed.strip_prefix("description:") {
            description = strip_yaml_quotes(val.trim());
        }
    }

    if name.is_empty() {
        name = default_name.to_string();
    }
    (name, description)
}

/// 去除 YAML 标量首尾的成对引号（单引号或双引号）
fn strip_yaml_quotes(value: &str) -> String {
    let bytes = value.as_bytes();
    if bytes.len() >= 2 {
        let first = bytes[0];
        let last = bytes[bytes.len() - 1];
        if (first == b'"' && last == b'"') || (first == b'\'' && last == b'\'') {
            return value[1..value.len() - 1].to_string();
        }
    }
    value.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn test_parse_skill_front_matter_basic() {
        let content = "---\nname: Playwright\ndescription: 浏览器自动化技能\n---\n# Skill Content";
        let (name, desc) = parse_skill_front_matter(content, "default");
        assert_eq!(name, "Playwright");
        assert_eq!(desc, "浏览器自动化技能");
    }

    #[test]
    fn test_parse_skill_front_matter_no_name() {
        let content = "---\ndescription: 仅描述\n---\n内容";
        let (name, desc) = parse_skill_front_matter(content, "fallback-name");
        assert_eq!(name, "fallback-name");
        assert_eq!(desc, "仅描述");
    }

    #[test]
    fn test_parse_skill_front_matter_no_front_matter() {
        let content = "# 没有 front matter 的内容";
        let (name, desc) = parse_skill_front_matter(content, "default");
        assert_eq!(name, "default");
        assert_eq!(desc, "");
    }

    #[test]
    fn test_parse_skill_front_matter_with_quotes() {
        let content = r#"---
name: "My Skill"
description: "A test skill"
---
"#;
        let (name, desc) = parse_skill_front_matter(content, "default");
        assert_eq!(name, "My Skill");
        assert_eq!(desc, "A test skill");
    }

    #[test]
    fn test_parse_skill_front_matter_with_single_quotes() {
        let content = "---\nname: 'meituan-coupon'\ndescription: '优惠券技能'\n---\n";
        let (name, desc) = parse_skill_front_matter(content, "default");
        assert_eq!(name, "meituan-coupon");
        assert_eq!(desc, "优惠券技能");
    }

    #[test]
    fn test_parse_skill_front_matter_empty_content() {
        let (name, desc) = parse_skill_front_matter("", "default");
        assert_eq!(name, "default");
        assert_eq!(desc, "");
    }

    #[derive(Default)]
    struct MemSkillMapper {
        skills: Mutex<Vec<SkillPo>>,
    }

    #[async_trait::async_trait]
    impl SkillMapper for MemSkillMapper {
        async fn select_all(&self) -> Result<Vec<SkillPo>> {
            Ok(self.skills.lock().unwrap().clone())
        }
        async fn select_page(&self, _: &str, _: i64, _: i64) -> Result<Vec<SkillPo>> {
            Ok(vec![])
        }
        async fn count_by_condition(&self, _: &str) -> Result<i64> {
            Ok(0)
        }
        async fn search_by_keyword(&self, _: &str, _: i64) -> Result<Vec<SkillPo>> {
            Ok(vec![])
        }
        async fn get_by_id(&self, id: &str) -> Result<Option<SkillPo>> {
            Ok(self
                .skills
                .lock()
                .unwrap()
                .iter()
                .find(|s| s.id == id)
                .cloned())
        }
        async fn insert(&self, po: &SkillPo) -> Result<()> {
            self.skills.lock().unwrap().push(po.clone());
            Ok(())
        }
        async fn update(&self, po: &SkillPo) -> Result<()> {
            let mut skills = self.skills.lock().unwrap();
            if let Some(s) = skills.iter_mut().find(|s| s.id == po.id) {
                *s = po.clone();
            }
            Ok(())
        }
        async fn delete(&self, id: &str) -> Result<()> {
            self.skills.lock().unwrap().retain(|s| s.id != id);
            Ok(())
        }
    }

    #[derive(Default)]
    struct MemSkillResourceMapper {
        resources: Mutex<Vec<SkillResourcePo>>,
    }

    #[derive(Default)]
    struct MemSystemConfigMapper {
        configs: Mutex<Vec<SystemConfigPo>>,
    }

    #[async_trait::async_trait]
    impl SystemConfigMapper for MemSystemConfigMapper {
        async fn select_by_key(&self, key: &str) -> Result<Option<SystemConfigPo>> {
            Ok(self
                .configs
                .lock()
                .unwrap()
                .iter()
                .find(|c| c.config_key == key)
                .cloned())
        }
        async fn select_all(&self) -> Result<Vec<SystemConfigPo>> {
            Ok(self.configs.lock().unwrap().clone())
        }
        async fn insert(&self, po: &SystemConfigPo) -> Result<()> {
            self.configs.lock().unwrap().push(po.clone());
            Ok(())
        }
        async fn update(&self, po: &SystemConfigPo) -> Result<()> {
            let mut configs = self.configs.lock().unwrap();
            if let Some(c) = configs.iter_mut().find(|c| c.id == po.id) {
                *c = po.clone();
            }
            Ok(())
        }
        async fn delete_by_key(&self, key: &str) -> Result<()> {
            self.configs.lock().unwrap().retain(|c| c.config_key != key);
            Ok(())
        }
    }

    #[async_trait::async_trait]
    impl SkillResourceMapper for MemSkillResourceMapper {
        async fn select_by_skill_id(&self, skill_id: &str) -> Result<Vec<SkillResourcePo>> {
            Ok(self
                .resources
                .lock()
                .unwrap()
                .iter()
                .filter(|r| r.skill_id == skill_id)
                .cloned()
                .collect())
        }
        async fn select_by_skill_id_and_type(
            &self,
            skill_id: &str,
            type_: i32,
        ) -> Result<Vec<SkillResourcePo>> {
            Ok(self
                .resources
                .lock()
                .unwrap()
                .iter()
                .filter(|r| r.skill_id == skill_id && r.r#type == type_)
                .cloned()
                .collect())
        }
        async fn insert(&self, po: &SkillResourcePo) -> Result<()> {
            self.resources.lock().unwrap().push(po.clone());
            Ok(())
        }
        async fn update(&self, po: &SkillResourcePo) -> Result<()> {
            let mut resources = self.resources.lock().unwrap();
            if let Some(r) = resources
                .iter_mut()
                .find(|r| r.id == po.id && r.skill_id == po.skill_id)
            {
                *r = po.clone();
            }
            Ok(())
        }
        async fn delete_by_skill_id(&self, skill_id: &str) -> Result<()> {
            self.resources
                .lock()
                .unwrap()
                .retain(|r| r.skill_id != skill_id);
            Ok(())
        }
        async fn delete_by_skill_id_and_name(&self, skill_id: &str, name: &str) -> Result<usize> {
            let mut resources = self.resources.lock().unwrap();
            let before = resources.len();
            resources.retain(|r| !(r.skill_id == skill_id && r.name == name));
            Ok(before - resources.len())
        }
    }

    #[tokio::test]
    async fn test_initialize_builtin_skills_backfills_new_resources() {
        let dir = std::env::temp_dir().join(format!("axiom-skill-test-{}", uuid::Uuid::new_v4()));
        let skill_dir = dir.join("skills").join("widget-designer");
        std::fs::create_dir_all(skill_dir.join("references")).unwrap();
        // assets 等非 references/scripts 顶层目录同样作为资源收集（与本地导入约定一致）
        std::fs::create_dir_all(skill_dir.join("assets")).unwrap();
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: widget-designer\ndescription: d\n---\n# v1",
        )
        .unwrap();
        std::fs::write(skill_dir.join("references").join("a.md"), "A-v1").unwrap();
        std::fs::write(skill_dir.join("assets").join("t.json"), "T-v1").unwrap();

        let skill_mem = std::sync::Arc::new(MemSkillMapper::default());
        let res_mem = std::sync::Arc::new(MemSkillResourceMapper::default());
        let cfg_mem = std::sync::Arc::new(MemSystemConfigMapper::default());
        let skill_mapper: std::sync::Arc<dyn SkillMapper> = skill_mem.clone();
        let res_mapper: std::sync::Arc<dyn SkillResourceMapper> = res_mem.clone();
        let cfg_mapper: std::sync::Arc<dyn SystemConfigMapper> = cfg_mem.clone();

        initialize_builtin_skills(&dir, &skill_mapper, &res_mapper, &cfg_mapper, "t0").await;
        assert!(skill_mapper.get_by_id("widget-designer").await.unwrap().is_some());
        assert_eq!(
            res_mapper
                .select_by_skill_id("widget-designer")
                .await
                .unwrap()
                .len(),
            2
        );
        // assets 资源以相对路径入库，type=0（非 scripts 顶层目录）
        let asset = res_mapper
            .select_by_skill_id("widget-designer")
            .await
            .unwrap()
            .into_iter()
            .find(|r| r.name == "assets/t.json")
            .expect("assets 资源应被收集入库");
        assert_eq!(asset.r#type, 0);
        assert_eq!(asset.content.as_deref(), Some("T-v1"));

        // 模拟用户改过：库中正文与资源 a 均被用户修改，升级后磁盘新增 references/b.md
        {
            let mut skills = skill_mem.skills.lock().unwrap();
            skills[0].content = Some("# 用户改过".to_string());
        }
        {
            let mut resources = res_mem.resources.lock().unwrap();
            resources
                .iter_mut()
                .find(|r| r.name == "references/a.md")
                .unwrap()
                .content = Some("A-用户改过".to_string());
        }
        std::fs::write(skill_dir.join("references").join("b.md"), "B-v2").unwrap();

        initialize_builtin_skills(&dir, &skill_mapper, &res_mapper, &cfg_mapper, "t1").await;

        // 用户改过的正文与资源不覆盖，新增资源补装
        let skill = skill_mapper
            .get_by_id("widget-designer")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(skill.content.as_deref(), Some("# 用户改过"));
        let resources = res_mapper
            .select_by_skill_id("widget-designer")
            .await
            .unwrap();
        let a = resources.iter().find(|r| r.name == "references/a.md").unwrap();
        assert_eq!(a.content.as_deref(), Some("A-用户改过"));
        assert!(resources
            .iter()
            .any(|r| r.name == "references/b.md" && r.content.as_deref() == Some("B-v2")));

        // 幂等：再次启动不重复插入
        initialize_builtin_skills(&dir, &skill_mapper, &res_mapper, &cfg_mapper, "t2").await;
        assert_eq!(
            res_mapper
                .select_by_skill_id("widget-designer")
                .await
                .unwrap()
                .len(),
            3
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_initialize_builtin_skills_upgrades_unmodified() {
        let dir = std::env::temp_dir().join(format!("axiom-skill-upg-{}", uuid::Uuid::new_v4()));
        let skill_dir = dir.join("skills").join("widget-designer");
        std::fs::create_dir_all(skill_dir.join("references")).unwrap();
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: widget-designer\ndescription: d1\n---\n# v1",
        )
        .unwrap();
        std::fs::write(skill_dir.join("references").join("a.md"), "A-v1").unwrap();

        let skill_mapper: std::sync::Arc<dyn SkillMapper> =
            std::sync::Arc::new(MemSkillMapper::default());
        let res_mapper: std::sync::Arc<dyn SkillResourceMapper> =
            std::sync::Arc::new(MemSkillResourceMapper::default());
        let cfg_mapper: std::sync::Arc<dyn SystemConfigMapper> =
            std::sync::Arc::new(MemSystemConfigMapper::default());

        // 首次安装：登记 v1 版本记录
        initialize_builtin_skills(&dir, &skill_mapper, &res_mapper, &cfg_mapper, "t0").await;

        // 升级：磁盘正文与资源都更新到 v2，用户未改过 → 应整体升级
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: widget-designer\ndescription: d2\n---\n# v2",
        )
        .unwrap();
        std::fs::write(skill_dir.join("references").join("a.md"), "A-v2").unwrap();

        initialize_builtin_skills(&dir, &skill_mapper, &res_mapper, &cfg_mapper, "t1").await;

        let skill = skill_mapper
            .get_by_id("widget-designer")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(skill.content.as_deref(), Some("---\nname: widget-designer\ndescription: d2\n---\n# v2"));
        assert_eq!(skill.description.as_deref(), Some("d2"));
        let resources = res_mapper
            .select_by_skill_id("widget-designer")
            .await
            .unwrap();
        assert_eq!(
            resources
                .iter()
                .find(|r| r.name == "references/a.md")
                .unwrap()
                .content
                .as_deref(),
            Some("A-v2")
        );

        // 幂等：再次启动内容不变、不重复
        initialize_builtin_skills(&dir, &skill_mapper, &res_mapper, &cfg_mapper, "t2").await;
        assert_eq!(
            res_mapper
                .select_by_skill_id("widget-designer")
                .await
                .unwrap()
                .len(),
            1
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_initialize_builtin_skills_legacy_without_record() {
        // 存量安装：无版本记录（机制上线前），库内容与磁盘一致 → 登记记录不更新；
        // 之后磁盘升级 → 视为未改过 → 升级
        let dir = std::env::temp_dir().join(format!("axiom-skill-legacy-{}", uuid::Uuid::new_v4()));
        let skill_dir = dir.join("skills").join("widget-designer");
        std::fs::create_dir_all(skill_dir.join("references")).unwrap();
        std::fs::write(skill_dir.join("SKILL.md"), "---\nname: widget-designer\ndescription: d\n---\n# v1").unwrap();

        let skill_mem = std::sync::Arc::new(MemSkillMapper::default());
        let res_mem = std::sync::Arc::new(MemSkillResourceMapper::default());
        let cfg_mem = std::sync::Arc::new(MemSystemConfigMapper::default());
        let skill_mapper: std::sync::Arc<dyn SkillMapper> = skill_mem.clone();
        let res_mapper: std::sync::Arc<dyn SkillResourceMapper> = res_mem.clone();
        let cfg_mapper: std::sync::Arc<dyn SystemConfigMapper> = cfg_mem.clone();

        // 首次安装（会产生记录）
        initialize_builtin_skills(&dir, &skill_mapper, &res_mapper, &cfg_mapper, "t0").await;

        // 模拟机制上线前的存量库：抹掉版本记录
        cfg_mem
            .configs
            .lock()
            .unwrap()
            .retain(|c| !c.config_key.starts_with("builtinSkillVer."));

        // 存量无记录 + 库内容与磁盘一致 → 不动内容，但重新登记记录
        initialize_builtin_skills(&dir, &skill_mapper, &res_mapper, &cfg_mapper, "t1").await;
        let skill = skill_mapper.get_by_id("widget-designer").await.unwrap().unwrap();
        assert_eq!(skill.content.as_deref(), Some("---\nname: widget-designer\ndescription: d\n---\n# v1"));

        // 磁盘升级到 v2 → 已登记 → 升级
        std::fs::write(skill_dir.join("SKILL.md"), "---\nname: widget-designer\ndescription: d\n---\n# v2").unwrap();
        initialize_builtin_skills(&dir, &skill_mapper, &res_mapper, &cfg_mapper, "t2").await;
        let skill = skill_mapper.get_by_id("widget-designer").await.unwrap().unwrap();
        assert_eq!(skill.content.as_deref(), Some("---\nname: widget-designer\ndescription: d\n---\n# v2"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_initialize_builtin_skills_legacy_modified_content_preserved() {
        // 存量安装：无版本记录，库内容既不等于磁盘内容、也不命中历史哈希 → 视为用户改过 → 保留
        let dir = std::env::temp_dir().join(format!("axiom-skill-mod-{}", uuid::Uuid::new_v4()));
        let skill_dir = dir.join("skills").join("widget-designer");
        std::fs::create_dir_all(skill_dir.join("references")).unwrap();
        std::fs::write(skill_dir.join("SKILL.md"), "---\nname: widget-designer\ndescription: d\n---\n# 磁盘新版").unwrap();

        let skill_mem = std::sync::Arc::new(MemSkillMapper::default());
        let res_mem = std::sync::Arc::new(MemSkillResourceMapper::default());
        let cfg_mem = std::sync::Arc::new(MemSystemConfigMapper::default());
        // 预置无记录的存量库：技能存在、内容是用户改过的版本、无任何 builtinSkillVer 记录
        skill_mem.skills.lock().unwrap().push(SkillPo {
            id: "widget-designer".into(),
            name: "widget-designer".into(),
            description: Some("d".into()),
            content: Some("# 用户自定义".into()),
            create_time: None,
            update_time: None,
        });
        let skill_mapper: std::sync::Arc<dyn SkillMapper> = skill_mem.clone();
        let res_mapper: std::sync::Arc<dyn SkillResourceMapper> = res_mem.clone();
        let cfg_mapper: std::sync::Arc<dyn SystemConfigMapper> = cfg_mem.clone();

        initialize_builtin_skills(&dir, &skill_mapper, &res_mapper, &cfg_mapper, "t0").await;
        let skill = skill_mapper.get_by_id("widget-designer").await.unwrap().unwrap();
        assert_eq!(skill.content.as_deref(), Some("# 用户自定义"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_legacy_hash_matches_table() {
        // 历史哈希表：命中相同 skill_id + 哈希才判定为旧内置版本
        let (_, hash) = LEGACY_CONTENT_HASHES[0];
        assert!(legacy_hash_matches("widget-designer", hash));
        assert!(!legacy_hash_matches("widget-designer", "deadbeef"));
        assert!(!legacy_hash_matches("skin-designer", hash));
    }

    #[test]
    fn test_sha256_hex_format() {
        let h = sha256_hex(b"");
        assert_eq!(h.len(), 64);
        assert!(h.chars().all(|c| c.is_ascii_hexdigit()));
        // 空串的 SHA-256 已知值
        assert_eq!(
            h,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }
}
