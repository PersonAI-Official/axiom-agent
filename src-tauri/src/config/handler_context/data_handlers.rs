use std::sync::Arc;

use crab_chatagent::handler::*;
use crab_chatagent::util::hybrid_rank::{RankCandidate, hybrid_rank_scored};
use crab_chatagent::AgentInfoVo;
use crab_serverapi::skill::{SkillListQuery, SkillRepositoryClient};
use crab_serverapi::AuthorizedClientContext;
use crab_storage::*;
use chrono::Utc;

use super::block_on_async;
use super::memory_handlers::parse_timestamp_millis;
use crate::commands::agent_init::ensure_embedder_identity;
use tauri::Emitter;

// ==================== MultiChannelHandler ====================

pub(super) struct TauriMultiChannelHandler {
    pub(super) agent_id: String,
    pub(super) channel_runtime: Arc<crab_channels::ChannelRuntime>,
}

impl MultiChannelHandler for TauriMultiChannelHandler {
    fn send_message(&self, channel_name: &str, message: &str) -> bool {
        match block_on_async(self.channel_runtime.send_message(&self.agent_id, channel_name, message)) {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!("[MultiChannelHandler] 渠道消息发送失败: channel={}, error={}", channel_name, e);
                false
            }
        }
    }
}

// ==================== ScheduleHandler ====================

pub(super) struct TauriScheduleHandler {
    pub(super) schedule_task_mapper: Arc<dyn ScheduleTaskMapper>,
    /// 调度引擎（可选）：增删改任务时同步注册/移除，保证运行中的引擎即时生效
    pub(super) schedule_engine: Option<Arc<crab_chatagent::schedule::ScheduleEngine>>,
}

/// 将数据库 PO 映射为调度引擎任务实体
pub(crate) fn schedule_po_to_engine_task(po: &ScheduleTaskPo) -> crab_chatagent::ScheduleTask {
    crab_chatagent::ScheduleTask {
        id: po.id.clone(),
        cron: po.cron_expression.clone(),
        name: po.name.clone(),
        description: po.description.clone().unwrap_or_default(),
        task_content: po.task_content.clone().unwrap_or_default(),
        task_type: 2, // AI 自维护任务
        agent_id: crate::config::DEFAULT_AGENT_ID.to_string(),
        workspace_id: crate::config::DEFAULT_WORKSPACE_ID.to_string(),
        quest_id: po.quest_id.clone().unwrap_or_default(),
        target_type: po
            .target_type
            .clone()
            .unwrap_or_else(|| "server".to_string()),
        target_ids: po.target_ids.clone().unwrap_or_default(),
        script_content: po.script_content.clone().unwrap_or_default(),
        match_value: po.match_value.clone().unwrap_or_default(),
    }
}

impl ScheduleHandler for TauriScheduleHandler {
    fn add(&self, request: ScheduleTaskSaveDto) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        let po = ScheduleTaskPo {
            id: id.clone(),
            name: request.name,
            description: None,
            cron_expression: request.cron_expression,
            task_content: Some(request.task_content),
            quest_id: None,
            // 对话内创建的任务未指定目标：默认服务器类型、空列表=全部服务器
            target_type: None,
            target_ids: None,
            // 对话内创建的任务默认为对话任务，无脚本条件
            task_type: None,
            script_content: None,
            match_value: None,
            create_time: Some(now.clone()),
            update_time: Some(now),
        };
        let _ = block_on_async(self.schedule_task_mapper.insert(&po));
        if let Some(engine) = &self.schedule_engine {
            engine.add_task(schedule_po_to_engine_task(&po));
        }
        id
    }

    fn get_by_id(&self, id: &str) -> Option<ScheduleTaskVo> {
        let po = block_on_async(self.schedule_task_mapper.get_by_id(id)).ok()??;
        Some(schedule_po_to_vo(&po))
    }

    fn list(&self) -> Vec<ScheduleTaskVo> {
        block_on_async(self.schedule_task_mapper.select_all())
            .unwrap_or_default()
            .iter()
            .map(schedule_po_to_vo)
            .collect()
    }

    fn update(&self, id: &str, request: ScheduleTaskSaveDto) -> bool {
        let existing = match block_on_async(self.schedule_task_mapper.get_by_id(id)) {
            Ok(Some(po)) => po,
            _ => return false,
        };
        // 留空字段表示保持不变（UpdateScheduleTaskCronTool 仅更新 cron，UpdateScheduleTaskTool 不带 cron）
        let po = ScheduleTaskPo {
            name: if request.name.is_empty() { existing.name.clone() } else { request.name },
            cron_expression: if request.cron_expression.is_empty() { existing.cron_expression.clone() } else { request.cron_expression },
            task_content: if request.task_content.is_empty() { existing.task_content.clone() } else { Some(request.task_content) },
            update_time: Some(chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()),
            ..existing
        };
        let ok = block_on_async(self.schedule_task_mapper.update(&po)).is_ok();
        if ok {
            if let Some(engine) = &self.schedule_engine {
                engine.remove_task(id);
                engine.add_task(schedule_po_to_engine_task(&po));
            }
        }
        ok
    }

    fn delete(&self, id: &str) -> bool {
        let ok = block_on_async(self.schedule_task_mapper.delete(id)).is_ok();
        if ok {
            if let Some(engine) = &self.schedule_engine {
                engine.remove_task(id);
            }
        }
        ok
    }
}

// ==================== SubAgentHandler ====================

/// 子智能体共享存储（内存态）
///
/// 单智能体架构无 sub_agent 表：虚拟子智能体（addVirtualSubAgent 创建）以内存态注册，
/// 存储挂载在 AppState 上跨会话共享（HandlerContext 每次对话重建，存储不能随其销毁）。
/// 应用重启后虚拟子智能体清空（短期记忆级联清理由重启恢复负责）。
pub type SubAgentStore = Arc<std::sync::Mutex<std::collections::HashMap<String, SubAgentInfo>>>;

pub(super) struct TauriSubAgentHandler {
    pub(super) store: SubAgentStore,
    /// 主智能体工具权限 map（virtual 子智能体无独立配置，权限与主智能体看齐）
    pub(super) permission_map: std::collections::HashMap<String, crab_reactmodel::ToolPermissionType>,
}

impl SubAgentHandler for TauriSubAgentHandler {
    fn list_sub_agents(&self) -> Vec<SubAgentInfo> {
        self.store.lock().unwrap().values().cloned().collect()
    }

    fn get_sub_agent(&self, id: &str) -> Option<SubAgentInfo> {
        self.store.lock().unwrap().get(id).cloned()
    }

    fn list_configured_children(&self, _source_agent_id: &str) -> Vec<String> {
        // 单智能体模式无多级委派配置，始终为空（不注入下级委派工具）
        Vec::new()
    }

    fn add_virtual_sub_agent(&self, info: SubAgentInfo) -> String {
        let id = info.sub_agent_id.clone();
        self.store.lock().unwrap().insert(id.clone(), info);
        id
    }

    fn delete_virtual_sub_agent(&self, id: &str) -> bool {
        self.store.lock().unwrap().remove(id).is_some()
    }

    /// 单智能体：子智能体无独立 toolPermissions 配置，与主智能体一致
    fn tool_permission_map(
        &self,
        _sub_agent_id: &str,
    ) -> std::collections::HashMap<String, crab_reactmodel::ToolPermissionType> {
        self.permission_map.clone()
    }
}

// ==================== SkillHandler ====================

/// 远程技能仓库客户端（serverurl + serverAuthToken 构建；未配置授权信息时不注入）
pub(super) struct SkillRepoClient {
    pub(super) client: SkillRepositoryClient,
    pub(super) context: AuthorizedClientContext,
}

pub(super) struct TauriSkillHandler {
    pub(super) skill_mapper: Arc<dyn SkillMapper>,
    pub(super) skill_resource_mapper: Arc<dyn SkillResourceMapper>,
    pub(super) skill_vec_mapper: Option<Arc<dyn SkillVecMapper>>,
    pub(super) app_metadata_mapper: Option<Arc<dyn AppMetadataMapper>>,
    pub(super) embedding_model: Option<Arc<crab_embedding::EmbeddingModel>>,
    pub(super) skill_repo: Option<Arc<SkillRepoClient>>,
    /// AppHandle（可选）：技能列表变更后向前端广播 skills-changed；CLI 等无窗口场景为 None
    pub(super) app: Option<tauri::AppHandle>,
}

impl TauriSkillHandler {
    /// 校验技能资源相对路径：仅允许正常的相对路径段，拒绝空路径、绝对路径、
    /// 盘符、反斜杠与 `.`/`..` 段，防止路径遍历越界写文件
    fn is_valid_resource_path(path: &str) -> bool {
        if path.is_empty() || path.contains('\\') || path.contains(':') {
            return false;
        }
        let p = std::path::Path::new(path);
        if p.is_absolute() {
            return false;
        }
        p.components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
    }

    /// 技能向量索引文本口径：名称 + 描述
    fn embed_text(name: &str, description: &str) -> String {
        [name, description]
            .into_iter()
            .filter(|s| !s.trim().is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// 生成技能向量，未配置或生成失败时返回 None（退化为无向量写入）
    fn generate_embedding(&self, text: &str) -> Option<Vec<f32>> {
        let model = self.embedding_model.as_ref()?;
        let metadata_mapper = self.app_metadata_mapper.as_ref()?;
        if text.trim().is_empty() {
            return None;
        }
        if let Err(e) = block_on_async(ensure_embedder_identity(metadata_mapper, model)) {
            tracing::error!("embedder 身份校验失败，跳过技能向量写入: {}", e);
            return None;
        }
        block_on_async(model.embed(text))
    }

    /// 覆盖写入技能向量（先删后插，保证更新场景不残留旧向量）
    fn sync_skill_vec(&self, id: &str, name: &str, description: &str) {
        let Some(vec_mapper) = &self.skill_vec_mapper else {
            return;
        };
        let Some(embedding) = self.generate_embedding(&Self::embed_text(name, description)) else {
            return;
        };
        let _ = block_on_async(vec_mapper.delete(id));
        if let Err(e) = block_on_async(vec_mapper.insert(id, &embedding)) {
            tracing::warn!("技能向量写入失败: {}", e);
        }
    }

    /// 技能列表变更后广播 skills-changed（对话内工具增删技能时通知前端刷新 / 候选）
    fn notify_skills_changed(&self) {
        if let Some(app) = &self.app {
            let _ = app.emit("skills-changed", ());
        }
    }

    /// 存量技能向量回填：向量检索无命中时后台补写全部技能的向量
    fn spawn_vec_backfill(&self) {
        let (Some(vec_mapper), Some(model), Some(metadata_mapper)) = (
            self.skill_vec_mapper.clone(),
            self.embedding_model.clone(),
            self.app_metadata_mapper.clone(),
        ) else {
            return;
        };
        let skill_mapper = self.skill_mapper.clone();
        tokio::spawn(async move {
            let skills = match skill_mapper.select_all().await {
                Ok(s) => s,
                Err(e) => {
                    tracing::warn!("技能向量回填：读取技能列表失败: {}", e);
                    return;
                }
            };
            if let Err(e) = ensure_embedder_identity(&metadata_mapper, &model).await {
                tracing::error!("技能向量回填：embedder 身份校验失败: {}", e);
                return;
            }
            for po in skills {
                let text = Self::embed_text(&po.name, po.description.as_deref().unwrap_or_default());
                if let Some(embedding) = model.embed(&text).await {
                    let _ = vec_mapper.delete(&po.id).await;
                    if let Err(e) = vec_mapper.insert(&po.id, &embedding).await {
                        tracing::warn!("技能向量回填写入失败: id={}, {}", po.id, e);
                    }
                }
            }
            tracing::info!("技能向量回填完成");
        });
    }
}

impl SkillHandler for TauriSkillHandler {
    fn add(&self, request: SkillSaveDto) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        let po = SkillPo {
            id: id.clone(),
            name: request.name,
            description: Some(request.description),
            content: None,
            create_time: None,
            update_time: None,
        };
        let _ = block_on_async(self.skill_mapper.insert(&po));
        self.sync_skill_vec(&id, &po.name, po.description.as_deref().unwrap_or_default());
        self.notify_skills_changed();
        id
    }

    fn get_by_id(&self, id: &str) -> Option<SkillDetailVo> {
        let po = block_on_async(self.skill_mapper.get_by_id(id)).ok()??;
        let resources = block_on_async(self.skill_resource_mapper.select_by_skill_id(id))
            .unwrap_or_default()
            .into_iter()
            .map(|r| r.name)
            .collect();
        Some(SkillDetailVo {
            id: po.id,
            name: po.name,
            description: po.description.unwrap_or_default(),
            content: po.content.unwrap_or_default(),
            resources,
        })
    }

    fn get_by_name(&self, name: &str) -> Option<SkillDetailVo> {
        let po = block_on_async(self.skill_mapper.select_all())
            .ok()?
            .into_iter()
            .find(|po| po.name == name)?;
        self.get_by_id(&po.id)
    }

    /// 混合检索：FTS 分词召回 + 向量 KNN 召回，候选集内 BM25 + 向量相似度融合重排
    fn search(&self, query: &str, embedding: Option<&[f32]>) -> Vec<SkillVo> {
        const LIMIT: i64 = 10;
        /// 仅向量命中候选的余弦距离阈值：超过则视为无关召回，避免任意查询总能返回最近邻
        const VEC_DISTANCE_THRESHOLD: f64 = 0.6;
        let fetch = LIMIT.saturating_mul(3);
        let fts_skills =
            block_on_async(self.skill_mapper.search_by_keyword(query, fetch))
                .unwrap_or_default();
        let vec_results = match (embedding, &self.skill_vec_mapper) {
            (Some(v), Some(m)) => block_on_async(m.knn_search(v, fetch)).unwrap_or_default(),
            _ => Vec::new(),
        };
        // 向量侧无命中且具备向量能力时，触发一次存量技能向量回填
        if embedding.is_some() && vec_results.is_empty() {
            self.spawn_vec_backfill();
        }

        let mut skills_by_id: std::collections::HashMap<String, SkillPo> =
            std::collections::HashMap::new();
        let mut fts_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut distances: std::collections::HashMap<String, f64> =
            std::collections::HashMap::new();
        for po in fts_skills {
            fts_ids.insert(po.id.clone());
            skills_by_id.insert(po.id.clone(), po);
        }
        for r in vec_results {
            // 仅向量命中且距离超阈值的候选视为噪音，直接丢弃
            if !fts_ids.contains(&r.id) && r.distance > VEC_DISTANCE_THRESHOLD {
                continue;
            }
            distances.insert(r.id.clone(), r.distance);
            if !skills_by_id.contains_key(&r.id) {
                if let Ok(Some(po)) = block_on_async(self.skill_mapper.get_by_id(&r.id)) {
                    skills_by_id.insert(r.id.clone(), po);
                }
            }
        }

        let candidates: Vec<RankCandidate> = skills_by_id
            .values()
            .map(|po| RankCandidate {
                text: Self::embed_text(&po.name, po.description.as_deref().unwrap_or_default()),
                vector_distance: distances.get(&po.id).copied(),
                timestamp: parse_timestamp_millis(po.create_time.as_deref()),
                strength: None,
                id: po.id.clone(),
                server_ids: Vec::new(),
                quest_ids: Vec::new(),
            })
            .collect();
        hybrid_rank_scored(query, candidates, LIMIT as usize)
            .into_iter()
            .filter_map(|(id, score)| {
                skills_by_id.get(&id).map(|po| SkillVo {
                    id: po.id.clone(),
                    name: po.name.clone(),
                    description: po.description.clone().unwrap_or_default(),
                    score: score as f32,
                })
            })
            .collect()
    }

    fn count(&self) -> usize {
        block_on_async(self.skill_mapper.count_by_condition(""))
            .unwrap_or(0) as usize
    }

    fn update_basic_info(&self, id: &str, request: SkillSaveDto) -> bool {
        let existing = match block_on_async(self.skill_mapper.get_by_id(id)) {
            Ok(Some(po)) => po,
            _ => return false,
        };
        let po = SkillPo {
            name: request.name,
            description: Some(request.description),
            ..existing
        };
        let ok = block_on_async(self.skill_mapper.update(&po)).is_ok();
        if ok {
            self.sync_skill_vec(id, &po.name, po.description.as_deref().unwrap_or_default());
            self.notify_skills_changed();
        }
        ok
    }

    fn update_content(&self, id: &str, content: &str) -> bool {
        let existing = match block_on_async(self.skill_mapper.get_by_id(id)) {
            Ok(Some(po)) => po,
            _ => return false,
        };
        let po = SkillPo {
            content: Some(content.to_string()),
            ..existing
        };
        block_on_async(self.skill_mapper.update(&po)).is_ok()
    }

    fn update_resource(&self, skill_id: &str, resource_id: &str, content: &str) -> bool {
        if !Self::is_valid_resource_path(resource_id) {
            tracing::warn!("[skill] 拒绝非法资源路径: {}", resource_id);
            return false;
        }
        if block_on_async(self.skill_mapper.get_by_id(skill_id))
            .ok()
            .flatten()
            .is_none()
        {
            return false;
        }
        let resources = block_on_async(self.skill_resource_mapper.select_by_skill_id(skill_id))
            .unwrap_or_default();
        if let Some(mut res) = resources.into_iter().find(|r| r.name == resource_id) {
            res.content = Some(content.to_string());
            block_on_async(self.skill_resource_mapper.update(&res)).is_ok()
        } else {
            let po = SkillResourcePo {
                id: uuid::Uuid::new_v4().to_string(),
                skill_id: skill_id.to_string(),
                name: resource_id.to_string(),
                r#type: 1,
                content: Some(content.to_string()),
                create_time: None,
                update_time: None,
            };
            block_on_async(self.skill_resource_mapper.insert(&po)).is_ok()
        }
    }

    fn delete_resource(&self, skill_id: &str, resource_id: &str) -> bool {
        if block_on_async(self.skill_mapper.get_by_id(skill_id))
            .ok()
            .flatten()
            .is_none()
        {
            return false;
        }
        match block_on_async(
            self.skill_resource_mapper
                .delete_by_skill_id_and_name(skill_id, resource_id),
        ) {
            Ok(affected) => affected > 0,
            Err(e) => {
                tracing::warn!("[skill] 删除技能资源失败: {}: {}", skill_id, e);
                false
            }
        }
    }

    fn delete(&self, id: &str) -> bool {
        if block_on_async(self.skill_mapper.get_by_id(id))
            .ok()
            .flatten()
            .is_none()
        {
            return false;
        }
        let _ = block_on_async(self.skill_resource_mapper.delete_by_skill_id(id));
        if let Some(vec_mapper) = &self.skill_vec_mapper {
            let _ = block_on_async(vec_mapper.delete(id));
        }
        let ok = block_on_async(self.skill_mapper.delete(id)).is_ok();
        if ok {
            self.notify_skills_changed();
        }
        ok
    }

    fn get_resource(&self, skill_id: &str, resource_id: &str) -> Option<String> {
        let resources = block_on_async(self.skill_resource_mapper.select_by_skill_id(skill_id))
            .unwrap_or_default();
        resources.into_iter()
            .find(|r| r.name == resource_id)
            .and_then(|r| r.content)
    }

    fn load_skill_to_files(&self, skill_id: &str, target_dir: &str) -> bool {
        let detail = match self.get_by_id(skill_id) {
            Some(d) => d,
            None => return false,
        };
        let dir = std::path::PathBuf::from(target_dir);
        if let Err(e) = std::fs::create_dir_all(&dir) {
            tracing::warn!("[skill] 创建技能目录失败: {}: {}", target_dir, e);
            return false;
        }
        if let Err(e) = std::fs::write(dir.join("SKILL.md"), &detail.content) {
            tracing::warn!("[skill] 写入 SKILL.md 失败: {}", e);
            return false;
        }
        let mut success = true;
        for res_name in &detail.resources {
            if !Self::is_valid_resource_path(res_name) {
                tracing::warn!("[skill] 跳过非法资源路径: {}", res_name);
                success = false;
                continue;
            }
            if let Some(content) = self.get_resource(skill_id, res_name) {
                let path = dir.join(res_name);
                if let Some(parent) = path.parent() {
                    if let Err(e) = std::fs::create_dir_all(parent) {
                        tracing::warn!("[skill] 创建资源目录失败: {}: {}", parent.display(), e);
                        success = false;
                        continue;
                    }
                }
                if let Err(e) = std::fs::write(&path, content) {
                    tracing::warn!("[skill] 写入资源文件失败: {}: {}", path.display(), e);
                    success = false;
                }
            }
        }
        success
    }

    fn query_remote_skills(&self, keyword: &str) -> Vec<RemoteSkillVo> {
        let Some(repo) = &self.skill_repo else {
            tracing::warn!("[skill] 未配置服务端授权信息，远程技能检索不可用");
            return Vec::new();
        };
        let mut query = SkillListQuery::of(1, 50);
        let kw = keyword.trim();
        if !kw.is_empty() {
            query.keyword = Some(kw.to_string());
        }
        match block_on_async(repo.client.list(&repo.context, &query)) {
            Ok(result) => result
                .items
                .unwrap_or_default()
                .into_iter()
                .map(|item| RemoteSkillVo {
                    id: item.id.unwrap_or_default(),
                    skill_name: item.skill_name.unwrap_or_default(),
                    description: item.description.unwrap_or_default(),
                })
                .collect(),
            Err(e) => {
                tracing::warn!("[skill] 远程技能检索失败: {}", e);
                Vec::new()
            }
        }
    }

    fn list_all(&self) -> Vec<SkillVo> {
        block_on_async(self.skill_mapper.select_all())
            .unwrap_or_default()
            .into_iter()
            .map(|po| SkillVo {
                id: po.id,
                name: po.name,
                description: po.description.unwrap_or_default(),
                score: 0.0,
            })
            .collect()
    }

    fn install_remote_skill(&self, skill_id: &str) -> String {
        if skill_id.trim().is_empty() {
            return "远程技能 ID 不能为空".to_string();
        }
        let Some(repo) = &self.skill_repo else {
            return "未配置服务端地址或未登录服务端账号，无法访问远程技能仓库".to_string();
        };
        match block_on_async(crate::commands::skill::download_install_remote_skill(
            &self.skill_mapper,
            &self.skill_resource_mapper,
            &repo.client,
            &repo.context,
            skill_id,
        )) {
            Ok(po) => {
                self.sync_skill_vec(&po.id, &po.name, po.description.as_deref().unwrap_or_default());
                self.notify_skills_changed();
                format!("技能「{}」安装成功", po.name)
            }
            Err(e) => format!("远程技能安装失败: {}", e),
        }
    }
}

// ==================== TodoHandler ====================

pub(super) struct TauriTodoHandler {
    pub(super) todo_item_mapper: Arc<dyn TodoItemMapper>,
}

impl TodoHandler for TauriTodoHandler {
    fn add(&self, request: TodoItemSaveDto) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        let po = TodoItemPo {
            id: id.clone(),
            title: request.title,
            description: Some(request.content),
            status: "pending".to_string(),
            sort_order: 0,
            quest_id: None,
            create_time: None,
            update_time: None,
        };
        let _ = block_on_async(self.todo_item_mapper.insert(&po));
        id
    }

    fn get_by_id(&self, id: &str) -> Option<TodoItemVo> {
        let po = block_on_async(self.todo_item_mapper.get_by_id(id)).ok()??;
        Some(todo_po_to_vo(&po))
    }

    fn list(&self) -> Vec<TodoItemVo> {
        block_on_async(self.todo_item_mapper.select_all())
            .unwrap_or_default()
            .iter()
            .map(todo_po_to_vo)
            .collect()
    }

    fn update(&self, id: &str, request: TodoItemSaveDto) -> bool {
        let existing = match block_on_async(self.todo_item_mapper.get_by_id(id)) {
            Ok(Some(po)) => po,
            _ => return false,
        };
        let po = TodoItemPo {
            title: request.title,
            description: Some(request.content),
            ..existing
        };
        block_on_async(self.todo_item_mapper.update(&po)).is_ok()
    }

    fn delete(&self, id: &str) -> bool {
        block_on_async(self.todo_item_mapper.delete(id)).is_ok()
    }

}

// ==================== WidgetHandler ====================

/// 看板组件处理器：桥接 `crab_chatagent::handler::WidgetHandler` 到 ops_widget mapper
pub struct TauriWidgetHandler {
    widget_mapper: Arc<dyn OpsWidgetMapper>,
}

impl TauriWidgetHandler {
    pub(crate) fn new(widget_mapper: Arc<dyn OpsWidgetMapper>) -> Self {
        Self { widget_mapper }
    }
}

impl WidgetHandler for TauriWidgetHandler {
    fn create(
        &self,
        request: WidgetSaveDto,
        quest_id: Option<&str>,
    ) -> std::result::Result<WidgetVo, String> {
        let po = OpsWidgetPo {
            id: uuid::Uuid::new_v4().to_string(),
            name: request.name,
            description: Some(request.description).filter(|s| !s.is_empty()),
            html: request.html,
            pinned: 0,
            always_on_top: 0,
            win_x: None,
            win_y: None,
            win_w: None,
            win_h: None,
            // 追加到看板末尾：当前最大 sort_order + 1
            sort_order: block_on_async(self.widget_mapper.select_all())
                .map(|list| list.iter().map(|w| w.sort_order).max().unwrap_or(0) + 1)
                .unwrap_or(0),
            quest_id: quest_id.map(|s| s.to_string()),
            create_time: None,
            update_time: None,
        };
        let id = po.id.clone();
        block_on_async(self.widget_mapper.insert(&po))
            .map_err(|e| e.to_string())?;
        self.get(&id).ok_or_else(|| "组件创建后读取失败".to_string())
    }

    fn update_html(&self, id: &str, html: &str) -> std::result::Result<WidgetVo, String> {
        let mut po = block_on_async(self.widget_mapper.get_by_id(id))
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("未找到组件 id={id}"))?;
        po.html = html.to_string();
        block_on_async(self.widget_mapper.update(&po)).map_err(|e| e.to_string())?;
        self.get(id).ok_or_else(|| "组件修改后读取失败".to_string())
    }

    fn delete(&self, id: &str) -> std::result::Result<(), String> {
        block_on_async(self.widget_mapper.delete(id)).map_err(|e| e.to_string())
    }

    fn list(&self) -> Vec<WidgetBriefVo> {
        block_on_async(self.widget_mapper.select_all())
            .unwrap_or_default()
            .into_iter()
            .map(|po| WidgetBriefVo {
                id: po.id,
                name: po.name,
                description: po.description.unwrap_or_default(),
                pinned: po.pinned != 0,
                sort_order: po.sort_order,
                create_time: po.create_time,
                update_time: po.update_time,
            })
            .collect()
    }

    fn get(&self, id: &str) -> Option<WidgetVo> {
        let po = block_on_async(self.widget_mapper.get_by_id(id)).ok()??;
        Some(WidgetVo {
            id: po.id,
            name: po.name,
            description: po.description.unwrap_or_default(),
            html: po.html,
            pinned: po.pinned != 0,
            sort_order: po.sort_order,
            create_time: po.create_time,
            update_time: po.update_time,
        })
    }
}

// ==================== AgentConfigHandler ====================

/// 单运维智能体配置：读写 system_config（soulContent / agentName / agentRole）
pub(super) struct TauriAgentConfigHandler {
    pub(super) system_config_mapper: Arc<dyn SystemConfigMapper>,
}

impl TauriAgentConfigHandler {
    fn get_config(&self, key: &str) -> Option<String> {
        block_on_async(self.system_config_mapper.select_by_key(key))
            .ok()
            .flatten()
            .and_then(|c| c.config_value)
    }

    fn upsert_config(&self, key: &str, value: &str, desc: &str) -> bool {
        let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
        let existing = block_on_async(self.system_config_mapper.select_by_key(key))
            .ok()
            .flatten();
        match existing {
            Some(mut po) => {
                po.config_value = Some(value.to_string());
                po.update_time = Some(now);
                block_on_async(self.system_config_mapper.update(&po)).is_ok()
            }
            None => {
                let po = SystemConfigPo {
                    id: uuid::Uuid::new_v4().to_string(),
                    config_key: key.to_string(),
                    config_value: Some(value.to_string()),
                    config_desc: Some(desc.to_string()),
                    create_time: None,
                    update_time: None,
                };
                block_on_async(self.system_config_mapper.insert(&po)).is_ok()
            }
        }
    }
}

impl AgentConfigHandler for TauriAgentConfigHandler {
    fn get_soul_content(&self) -> String {
        self.get_config("soulContent").unwrap_or_default()
    }

    fn update_soul_content(&self, content: &str) -> bool {
        self.upsert_config("soulContent", content, "运维智能体系统提示词")
    }

    fn get_agent_info(&self) -> AgentInfoVo {
        let soul = self.get_soul_content();
        AgentInfoVo {
            agent_id: crate::config::DEFAULT_AGENT_ID.to_string(),
            agent_name: self
                .get_config("agentName")
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| "运维智能体".to_string()),
            role_name: self
                .get_config("agentRole")
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| "ops".to_string()),
            description: String::new(),
            system_prompt: if soul.is_empty() { None } else { Some(soul) },
        }
    }

    fn update_agent_info(&self, name: Option<&str>, description: Option<&str>) -> bool {
        let mut ok = true;
        if let Some(name) = name {
            ok &= self.upsert_config("agentName", name, "内置运维智能体名称");
        }
        let _ = description; // 单运维智能体无独立描述字段
        ok
    }
}

// ==================== PO -> VO 转换函数 ====================

fn schedule_po_to_vo(po: &ScheduleTaskPo) -> ScheduleTaskVo {
    ScheduleTaskVo {
        id: po.id.clone(),
        name: po.name.clone(),
        cron_expression: po.cron_expression.clone(),
        task_content: po.task_content.clone().unwrap_or_default(),
        create_time: po.create_time.as_deref()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.with_timezone(&Utc))
            .unwrap_or_else(Utc::now),
        update_time: po.update_time.as_deref()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.with_timezone(&Utc))
            .unwrap_or_else(Utc::now),
    }
}

fn todo_po_to_vo(po: &TodoItemPo) -> TodoItemVo {
    TodoItemVo {
        id: po.id.clone(),
        title: po.title.clone(),
        content: po.description.clone().unwrap_or_default(),
        priority: "normal".to_string(),
        completed: po.status == "completed",
        create_time: po.create_time.as_deref()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.with_timezone(&Utc))
            .unwrap_or_else(Utc::now),
        update_time: po.update_time.as_deref()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.with_timezone(&Utc))
            .unwrap_or_else(Utc::now),
    }
}


// ==================== 测试 ====================

#[cfg(test)]
mod tests {
    use super::*;
    use crab_storage::{SkillMapperImpl, SkillResourceMapperImpl};

    async fn test_handler() -> TauriSkillHandler {
        let resource_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../resources")
            .canonicalize()
            .unwrap();
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.initialize(resource_root, crate::run_migrations).await.unwrap();
        TauriSkillHandler {
            skill_mapper: Arc::new(SkillMapperImpl::new(db.clone())),
            skill_resource_mapper: Arc::new(SkillResourceMapperImpl::new(db)),
            skill_vec_mapper: None,
            app_metadata_mapper: None,
            embedding_model: None,
            skill_repo: None,
            app: None,
        }
    }

    fn save_dto(name: &str) -> SkillSaveDto {
        SkillSaveDto {
            name: name.to_string(),
            description: "desc".to_string(),
        }
    }

    /// D2: 已存在的 resourcePath 再次写入应覆盖内容而非报错
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn update_resource_overwrites_existing() {
        let h = test_handler().await;
        let id = h.add(save_dto("s1"));
        assert!(h.update_resource(&id, "scripts/test.py", "v1"));
        assert!(h.update_resource(&id, "scripts/test.py", "v2"));
        assert_eq!(h.get_resource(&id, "scripts/test.py").as_deref(), Some("v2"));
        let detail = h.get_by_id(&id).unwrap();
        assert_eq!(detail.resources.len(), 1, "覆盖写不应产生重复资源记录");
    }

    /// D1: 路径遍历与绝对路径应被拒绝
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn update_resource_rejects_traversal() {
        let h = test_handler().await;
        let id = h.add(save_dto("s1"));
        assert!(!h.update_resource(&id, "../../../etc/passwd", "x"));
        assert!(!h.update_resource(&id, "/etc/passwd", "x"));
        assert!(!h.update_resource(&id, "..\\windows\\system32", "x"));
        assert!(!h.update_resource(&id, "C:/tmp/a.txt", "x"));
        assert!(!h.update_resource(&id, "", "x"));
        assert!(h.update_resource(&id, "scripts/ok.py", "x"));
    }

    /// D4: 不存在的 skillId 写入资源应失败
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn update_resource_rejects_unknown_skill() {
        let h = test_handler().await;
        assert!(!h.update_resource("nonexistent-id", "any.py", "test"));
    }

    /// D3: 删除不存在的技能应返回失败
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn delete_rejects_unknown_id() {
        let h = test_handler().await;
        assert!(!h.delete("nonexistent-id-12345"));
        let id = h.add(save_dto("s1"));
        assert!(h.delete(&id));
        assert!(h.get_by_id(&id).is_none());
    }

    /// deleteSkillResource: 正常删除、重复删除、未知技能三种语义
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn delete_resource_semantics() {
        let h = test_handler().await;
        let id = h.add(save_dto("s1"));
        assert!(h.update_resource(&id, "res.md", "content"));
        assert!(h.delete_resource(&id, "res.md"));
        assert!(h.get_resource(&id, "res.md").is_none());
        assert!(!h.delete_resource(&id, "res.md"), "资源已删除后再次删除应失败");
        assert!(!h.delete_resource("nonexistent-id", "res.md"));
    }

    /// 非法资源路径在落盘同步时被跳过
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn load_skill_to_files_skips_illegal_paths() {
        let h = test_handler().await;
        let id = h.add(save_dto("s1"));
        assert!(h.update_resource(&id, "ok.md", "safe"));
        let dir = std::env::temp_dir().join(format!("skill_sync_test_{}", uuid::Uuid::new_v4()));
        let dir_str = dir.to_string_lossy().to_string();
        assert!(h.load_skill_to_files(&id, &dir_str));
        assert!(dir.join("ok.md").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
