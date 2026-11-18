//! 智能体首次启动初始化模块（单运维智能体）
//!
//! 对应 Java: `ChatAgent` 构造函数中的初始化流程：
//! - 默认工作空间目录生成（data/workspaces/default）+ workspacePath 回填
//! - soulContent 为空时从 resources/ai/ops/soul.txt 回填
//! - 图谱初始化（固定节点 + 关系边 + embedding 向量）
//! - 默认配置补全（迁移兼容）
//! - 内置技能初始化（逐技能幂等，已存在跳过）

pub(crate) mod embedding;
pub(crate) mod graph;
pub(crate) mod migration;
pub(crate) mod skills;

use std::sync::Arc;

use crab_embedding::EmbeddingModel;
use crab_storage::*;

pub use embedding::build_embedding_model;
pub use embedding::{
    is_custom_vendor, resolve_embedding_config, EmbeddingOverrides, EMBEDDING_VENDOR_CUSTOM,
    EMBEDDING_VENDOR_REMOTE,
};
pub use embedding::{TauriEmbeddingProvider, ensure_embedder_identity};
pub use skills::initialize_builtin_skills;

/// 初始化上下文，聚合所有初始化所需的 mapper 和路径
pub struct AgentInitContext {
    pub app_metadata_mapper: Arc<dyn AppMetadataMapper>,
    pub system_config_mapper: Arc<dyn SystemConfigMapper>,
    pub kg_entities_mapper: Arc<dyn KgEntitiesMapper>,
    pub kg_entity_content_mapper: Arc<dyn KgEntityContentMapper>,
    pub kg_relations_mapper: Arc<dyn KgRelationsMapper>,
    pub skill_mapper: Arc<dyn SkillMapper>,
    pub skill_resource_mapper: Arc<dyn SkillResourceMapper>,
    pub data_dir: std::path::PathBuf,
    pub resource_dir: std::path::PathBuf,
}

impl AgentInitContext {
    /// 默认工作空间目录：data/workspaces/default
    pub fn default_workspace_dir(&self) -> std::path::PathBuf {
        self.data_dir.join("workspaces").join("default")
    }

    /// upsert system_config 配置项
    pub(crate) async fn upsert_system_config(&self, key: &str, value: &str, desc: &str) {
        let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
        let existing = self
            .system_config_mapper
            .select_by_key(key)
            .await
            .ok()
            .flatten();
        let result = match existing {
            Some(mut po) => {
                po.config_value = Some(value.to_string());
                po.update_time = Some(now);
                self.system_config_mapper.update(&po).await
            }
            None => {
                let po = SystemConfigPo {
                    id: uuid::Uuid::new_v4().to_string(),
                    config_key: key.to_string(),
                    config_value: Some(value.to_string()),
                    config_desc: Some(desc.to_string()),
                    create_time: Some(now.clone()),
                    update_time: Some(now),
                };
                self.system_config_mapper.insert(&po).await
            }
        };
        if let Err(e) = result {
            tracing::warn!("[init] 写入系统配置失败 {}: {}", key, e);
        }
    }

    pub(crate) async fn get_system_config(&self, key: &str) -> Option<String> {
        self.system_config_mapper
            .select_by_key(key)
            .await
            .ok()
            .flatten()
            .and_then(|c| c.config_value)
    }
}

/// 进程内初始化完成标记
///
/// 图谱固定节点、内置技能同步、默认配置补全都是**启动级**工作：内置技能同步要递归
/// 读盘并对每个文件算哈希，图谱要逐节点查库。这些工作幂等，但过去挂在「每次构建智能体」
/// 上（每条消息都跑一次），把几段纯 I/O 塞进了发送后到首个 token 之间的关键路径，
/// 用户侧的体感就是「AI 正在回复中」长时间空转。
/// 这里收敛为「进程内首个调用者执行，其余调用者等待其完成」：
/// 语义等同于每次启动初始化一次，不改变各步骤的幂等性。
static INIT_ONCE: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();

/// 单运维智能体首次启动初始化入口
///
/// 对应 Java: `ChatAgent` 构造函数中的 initialize 调用
///
/// 幂等：进程内只真正执行一次（后续调用直接返回），供「页面预热」与
/// 「运行前兜底」两个入口共用。
pub async fn initialize_agent(ctx: &AgentInitContext, embedding_model: Option<&EmbeddingModel>) {
    INIT_ONCE
        .get_or_init(|| async move {
            initialize_agent_inner(ctx, embedding_model).await;
        })
        .await;
}

/// 初始化实现（只由 [`initialize_agent`] 在进程内首个调用时执行一次）
async fn initialize_agent_inner(ctx: &AgentInitContext, embedding_model: Option<&EmbeddingModel>) {
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();

    // 1. 生成默认工作空间目录；workspacePath 为空时回填 system_config
    let workspace_dir = ctx.default_workspace_dir();
    let _ = std::fs::create_dir_all(&workspace_dir);
    if cfg!(debug_assertions) {
        let chat_log_dir = ctx.data_dir.join("chatLog");
        let _ = std::fs::create_dir_all(&chat_log_dir);
    }
    let workspace_path = ctx.get_system_config("workspacePath").await.unwrap_or_default();
    if workspace_path.trim().is_empty() {
        ctx.upsert_system_config(
            "workspacePath",
            &workspace_dir.to_string_lossy(),
            "默认工作空间绝对路径（为空时由运行时生成）",
        )
        .await;
        tracing::info!("[init] workspacePath 已回填默认工作空间目录");
    }

    // 2. soulContent 为空时从 resources/ai/ops/soul.txt 回填
    let soul_content = ctx.get_system_config("soulContent").await.unwrap_or_default();
    if soul_content.trim().is_empty() {
        let soul_path = ctx.resource_dir.join("ai").join("ops").join("soul.txt");
        if let Ok(content) = std::fs::read_to_string(&soul_path) {
            if !content.trim().is_empty() {
                ctx.upsert_system_config("soulContent", &content, "运维智能体系统提示词")
                    .await;
                tracing::info!("[init] soulContent 已从 soul.txt 回填");
            }
        }
    }

    // 3. 图谱初始化 + 默认配置补全
    graph::initialize_graph(ctx, &now, embedding_model).await;
    migration::ensure_existing_agent_default_configs(ctx, &now).await;

    // 4. 内置技能初始化与升级（按版本记录判定用户是否改过：未改升级、改过保留、缺失补装）
    skills::initialize_builtin_skills(
        &ctx.resource_dir,
        &ctx.skill_mapper,
        &ctx.skill_resource_mapper,
        &ctx.system_config_mapper,
        &now,
    )
    .await;
}
