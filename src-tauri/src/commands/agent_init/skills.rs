//! 内置技能初始化：扫描 `resources/skills/` 目录并插入数据库（含资源文件入库）

use std::sync::Arc;

use crab_storage::*;

/// 内置技能初始化：扫描 `resources/skills/` 目录并插入数据库（含资源文件入库）
///
/// 每次启动调用，逐技能幂等：数据库已存在同名技能（含用户修改过的）跳过不覆盖，
/// 新增的内置技能自动补装，保证应用升级后存量用户也能拿到新内置技能；
/// 已存在技能缺失的资源文件（如升级新增的模板）同样按名补装，已有资源不覆盖。
pub async fn initialize_builtin_skills(
    resource_dir: &std::path::Path,
    skill_mapper: &Arc<dyn SkillMapper>,
    skill_resource_mapper: &Arc<dyn SkillResourceMapper>,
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

        let content = match std::fs::read_to_string(&skill_md) {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!("[init] 读取技能文件失败 {}: {}", skill_type, e);
                continue;
            }
        };

        let (name, description) = parse_skill_front_matter(&content, &skill_type);

        let skill_id = skill_type.clone();

        // 逐技能幂等：已存在（内置或用户安装/修改）的跳过，不覆盖；
        // 仍补装缺失的资源文件，让升级新增的模板等到达存量用户
        if matches!(skill_mapper.get_by_id(&skill_id).await, Ok(Some(_))) {
            insert_skill_resources(&skill_id, &skill_dir, skill_resource_mapper, now).await;
            continue;
        }

        let po = SkillPo {
            id: skill_id.clone(),
            name,
            description: Some(description),
            content: Some(content),
            create_time: Some(now.to_string()),
            update_time: Some(now.to_string()),
        };

        if let Err(e) = skill_mapper.insert(&po).await {
            tracing::error!("[init] 插入内置技能失败 {}: {}", skill_type, e);
        } else {
            tracing::info!("[init] 已插入内置技能: {}", skill_type);
            insert_skill_resources(&skill_id, &skill_dir, skill_resource_mapper, now).await;
        }
    }
}

/// 扫描技能子目录中的 references/ 和 scripts/ 并将文件内容入库
///
/// 按资源名幂等：数据库已存在的资源（含用户修改过的）跳过不覆盖，
/// 仅补装缺失的资源文件。
async fn insert_skill_resources(
    skill_id: &str,
    skill_dir: &std::path::Path,
    skill_resource_mapper: &Arc<dyn SkillResourceMapper>,
    now: &str,
) {
    let existing: std::collections::HashSet<String> = skill_resource_mapper
        .select_by_skill_id(skill_id)
        .await
        .map(|rows| rows.into_iter().map(|r| r.name).collect())
        .unwrap_or_default();
    let resource_dirs: Vec<(&str, i32)> = vec![("references", 0), ("scripts", 1)];
    for (dir_name, resource_type) in &resource_dirs {
        let dir_path = skill_dir.join(dir_name);
        if !dir_path.exists() || !dir_path.is_dir() {
            continue;
        }
        let files = match std::fs::read_dir(&dir_path) {
            Ok(f) => f,
            Err(e) => {
                tracing::warn!("[init] 读取技能资源目录失败 {}: {}", dir_name, e);
                continue;
            }
        };
        for file_entry in files.flatten() {
            let file_path = file_entry.path();
            if !file_path.is_file() {
                continue;
            }
            let file_name = file_entry.file_name().to_string_lossy().to_string();
            let relative_name = format!("{}/{}", dir_name, file_name);
            if existing.contains(&relative_name) {
                continue;
            }
            let file_content = match std::fs::read_to_string(&file_path) {
                Ok(c) => c,
                Err(e) => {
                    tracing::warn!("[init] 读取技能资源文件失败 {}: {}", relative_name, e);
                    continue;
                }
            };
            let res_po = SkillResourcePo {
                id: uuid::Uuid::new_v4().to_string().replace("-", ""),
                skill_id: skill_id.to_string(),
                name: relative_name.clone(),
                r#type: *resource_type,
                content: Some(file_content),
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
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: widget-designer\ndescription: d\n---\n# v1",
        )
        .unwrap();
        std::fs::write(skill_dir.join("references").join("a.md"), "A-v1").unwrap();

        let skill_mem = std::sync::Arc::new(MemSkillMapper::default());
        let res_mem = std::sync::Arc::new(MemSkillResourceMapper::default());
        let skill_mapper: std::sync::Arc<dyn SkillMapper> = skill_mem.clone();
        let res_mapper: std::sync::Arc<dyn SkillResourceMapper> = res_mem.clone();

        initialize_builtin_skills(&dir, &skill_mapper, &res_mapper, "t0").await;
        assert!(skill_mapper.get_by_id("widget-designer").await.unwrap().is_some());
        assert_eq!(
            res_mapper
                .select_by_skill_id("widget-designer")
                .await
                .unwrap()
                .len(),
            1
        );

        // 模拟存量用户：库中正文与资源 a 已被用户改过，升级后磁盘新增 references/b.md
        {
            let mut skills = skill_mem.skills.lock().unwrap();
            skills[0].content = Some("# 用户改过".to_string());
        }
        {
            let mut resources = res_mem.resources.lock().unwrap();
            resources[0].content = Some("A-用户改过".to_string());
        }
        std::fs::write(skill_dir.join("references").join("b.md"), "B-v2").unwrap();

        initialize_builtin_skills(&dir, &skill_mapper, &res_mapper, "t1").await;

        // 技能正文与已有资源不覆盖，新增资源补装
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
        initialize_builtin_skills(&dir, &skill_mapper, &res_mapper, "t2").await;
        assert_eq!(
            res_mapper
                .select_by_skill_id("widget-designer")
                .await
                .unwrap()
                .len(),
            2
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
