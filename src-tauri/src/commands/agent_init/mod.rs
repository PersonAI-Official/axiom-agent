//! 智能体首次启动初始化模块
//!
//! 对应 Java: `ChatAgent` 构造函数中的初始化流程：
//! - 图谱初始化（固定节点 + 关系边 + embedding 向量）
//! - 内置技能加载（SKILL.md 解析 + 资源文件入库）
//! - 已存在智能体的默认配置补全（迁移兼容）
//!
//! 注意：灵魂内容在创建智能体时已从 resources/ai/soul.txt 加载到配置表

pub(crate) mod embedding;
pub(crate) mod graph;
pub(crate) mod migration;
pub(crate) mod skills;

use std::sync::Arc;

use crab_embedding::EmbeddingModel;
use crab_storage::*;

pub use embedding::build_embedding_model;
pub use embedding::{TauriEmbeddingProvider, ensure_embedder_identity};

/// 初始化上下文，聚合所有初始化所需的 mapper 和路径
pub struct AgentInitContext {
    pub agent_id: String,
    pub ai_agent_config_mapper: Arc<dyn AiAgentConfigMapper>,
    pub app_metadata_mapper: Arc<dyn AppMetadataMapper>,
    pub kg_entities_mapper: Arc<dyn KgEntitiesMapper>,
    pub kg_entity_content_mapper: Arc<dyn KgEntityContentMapper>,
    pub kg_relations_mapper: Arc<dyn KgRelationsMapper>,
    pub skill_mapper: Arc<dyn SkillMapper>,
    pub skill_resource_mapper: Arc<dyn SkillResourceMapper>,
    pub data_dir: std::path::PathBuf,
    pub resource_dir: std::path::PathBuf,
}

/// 智能体首次启动初始化入口
///
/// 对应 Java: `ChatAgent` 构造函数中的 4 个 initialize 调用
pub async fn initialize_agent(ctx: &AgentInitContext, embedding_model: Option<&EmbeddingModel>) {
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();

    // 确保工作空间目录及相关数据子目录存在
    let workspace_dir = ctx.data_dir.join("workspaces").join(&ctx.agent_id);
    let _ = std::fs::create_dir_all(&workspace_dir);
    if cfg!(debug_assertions) {
        let chat_log_dir = ctx.data_dir.join("chatLog");
        let _ = std::fs::create_dir_all(&chat_log_dir);
    }

    graph::initialize_graph(ctx, &now, embedding_model).await;
    skills::initialize_builtin_skills(ctx, &now).await;
    migration::ensure_existing_agent_default_configs(ctx, &now).await;
}
