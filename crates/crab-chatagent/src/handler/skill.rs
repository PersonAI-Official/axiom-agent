//! 技能处理器模块
//!
//! 提供技能的增删改查、检索、远程技能安装等操作。

use serde::{Deserialize, Serialize};

// ─── 技能处理器 ──────────────────────────────────────────────

/// 技能处理器
///
/// 提供对技能的增删改查操作，支持本地技能管理和远程技能仓库检索。
pub trait SkillHandler: Send + Sync {
    /// 添加技能，返回创建的技能 ID
    fn add(&self, request: SkillSaveDto) -> String;

    /// 根据 ID 获取技能详情（包含技能内容）
    fn get_by_id(&self, id: &str) -> Option<SkillDetailVo>;

    /// 混合检索技能（分词检索 + 向量检索 + RRF 融合）
    fn search(&self, query: &str, embedding: Option<&[f32]>) -> Vec<SkillVo>;

    /// 统计当前智能体下的技能总数
    fn count(&self) -> usize;

    /// 更新技能基本信息（名称和描述）
    fn update_basic_info(&self, id: &str, request: SkillSaveDto) -> bool;

    /// 更新技能详情内容
    fn update_content(&self, id: &str, content: &str) -> bool;

    /// 更新技能资源文件内容
    fn update_resource(&self, id: &str, resource_id: &str, content: &str) -> bool;

    /// 删除技能
    fn delete(&self, id: &str) -> bool;

    /// 根据技能 ID 和资源路径获取资源文件内容
    fn get_resource(&self, skill_id: &str, resource_id: &str) -> Option<String>;

    /// 把数据库技能的所有资源保存到文件中
    fn load_skill_to_files(&self, skill_id: &str, target_dir: &str) -> bool;

    /// 查询远程技能仓库中的可用技能列表
    fn query_remote_skills(&self, keyword: &str) -> Vec<RemoteSkillVo>;

    /// 列出当前智能体下的全部技能（仅名称和描述，不含详情内容）
    fn list_all(&self) -> Vec<SkillVo>;

    /// 安装指定的远程技能到本地
    fn install_remote_skill(&self, skill_id: &str) -> String;
}

// ─── 技能 DTO ────────────────────────────────────────────────

/// 技能创建/更新请求 DTO
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillSaveDto {
    pub name: String,
    pub description: String,
}

/// 技能详情 VO（包含技能内容）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillDetailVo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub content: String,
    pub resources: Vec<String>,
}

/// 技能视图 VO（检索列表，不含技能详情内容）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillVo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub score: f32,
}

/// 远程技能视图 VO
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RemoteSkillVo {
    pub id: String,
    pub skill_name: String,
    pub description: String,
}
