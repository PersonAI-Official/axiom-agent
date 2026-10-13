//! 技能处理器模块
//!
//! 对应 Java: `handler/skill/` 包
//!
//! 提供技能的增删改查、检索、远程技能安装等操作。

use serde::{Deserialize, Serialize};

// ─── 技能处理器 ──────────────────────────────────────────────

/// 技能处理器
///
/// 对应 Java: `SkillHandler`
///
/// 提供对技能的增删改查操作，支持本地技能管理和远程技能仓库检索。
pub trait SkillHandler: Send + Sync {
    /// 添加技能
    ///
    /// 对应 Java: `add`
    ///
    /// # 参数
    /// - `request` - 技能创建请求
    ///
    /// # 返回
    /// 创建的技能 ID
    fn add(&self, request: SkillSaveDto) -> String;

    /// 根据 ID 获取技能详情（包含技能内容）
    ///
    /// 对应 Java: `getById`
    ///
    /// # 参数
    /// - `id` - 技能 ID
    ///
    /// # 返回
    /// 技能详情，未找到时返回 None
    fn get_by_id(&self, id: &str) -> Option<SkillDetailVo>;

    /// 根据名称获取技能详情（包含技能内容）
    ///
    /// # 参数
    /// - `name` - 技能名称
    ///
    /// # 返回
    /// 技能详情，未找到时返回 None
    fn get_by_name(&self, name: &str) -> Option<SkillDetailVo>;

    /// 混合检索技能（分词检索 + 向量检索 + RRF 融合）
    ///
    /// 对应 Java: `search`
    ///
    /// # 参数
    /// - `query` - 检索词
    /// - `embedding` - 检索词的向量（可选，为 None 则仅使用分词检索）
    ///
    /// # 返回
    /// 技能列表，最多返回 10 条
    fn search(&self, query: &str, embedding: Option<&[f32]>) -> Vec<SkillVo>;

    /// 统计当前智能体下的技能总数
    ///
    /// 对应 Java: `count`
    ///
    /// # 返回
    /// 技能总数
    fn count(&self) -> usize;

    /// 更新技能基本信息（名称和描述）
    ///
    /// 对应 Java: `updateBasicInfo`
    ///
    /// # 参数
    /// - `id` - 技能 ID
    /// - `request` - 更新请求
    ///
    /// # 返回
    /// 更新是否成功
    fn update_basic_info(&self, id: &str, request: SkillSaveDto) -> bool;

    /// 更新技能详情内容
    ///
    /// 对应 Java: `updateContent`
    ///
    /// # 参数
    /// - `id` - 技能 ID
    /// - `content` - 技能详情内容
    ///
    /// # 返回
    /// 更新是否成功
    fn update_content(&self, id: &str, content: &str) -> bool;

    /// 更新技能资源文件内容
    ///
    /// 对应 Java: `updateSkillResourceContent`
    ///
    /// # 参数
    /// - `id` - 技能 ID
    /// - `resource_id` - 资源文件相对路径
    /// - `content` - 资源文件内容
    ///
    /// # 返回
    /// 更新是否成功
    fn update_resource(&self, id: &str, resource_id: &str, content: &str) -> bool;

    /// 删除技能资源文件
    ///
    /// # 参数
    /// - `id` - 技能 ID
    /// - `resource_id` - 资源文件相对路径
    ///
    /// # 返回
    /// 删除是否成功；技能或资源不存在时返回 false
    fn delete_resource(&self, id: &str, resource_id: &str) -> bool;

    /// 删除技能
    ///
    /// 对应 Java: `delete`
    ///
    /// # 参数
    /// - `id` - 技能 ID
    ///
    /// # 返回
    /// 删除是否成功
    fn delete(&self, id: &str) -> bool;

    /// 根据技能 ID 和资源路径获取资源文件内容
    ///
    /// 对应 Java: `getSkillResourceContent`
    ///
    /// # 参数
    /// - `skill_id` - 技能 ID
    /// - `resource_id` - 资源文件相对路径
    ///
    /// # 返回
    /// 资源文件内容，不存在时返回 None
    fn get_resource(&self, skill_id: &str, resource_id: &str) -> Option<String>;

    /// 把数据库技能的所有资源保存到文件中
    ///
    /// 对应 Java: `loadSkillToFiles`
    ///
    /// # 参数
    /// - `skill_id` - 技能唯一标识
    /// - `target_dir` - 目标目录，由调用方决定布局（工具层约定为 `工作空间/.skills/<技能名>/`，实现按原样写入该目录）
    ///
    /// # 返回
    /// 是否保存成功
    fn load_skill_to_files(&self, skill_id: &str, target_dir: &str) -> bool;

    /// 查询远程技能仓库中的可用技能列表
    ///
    /// 对应 Java: `queryRemoteSkills`
    ///
    /// # 参数
    /// - `keyword` - 搜索关键字，为空时返回全部远程技能
    ///
    /// # 返回
    /// 远程技能列表
    fn query_remote_skills(&self, keyword: &str) -> Vec<RemoteSkillVo>;

    /// 列出当前智能体下的全部技能（仅名称和描述，不含详情内容）
    ///
    /// # 返回
    /// 技能列表
    fn list_all(&self) -> Vec<SkillVo>;

    /// 安装指定的远程技能到本地
    ///
    /// 对应 Java: `installRemoteSkill`
    ///
    /// # 参数
    /// - `skill_id` - 远程技能在多智能体仓库中的唯一标识
    ///
    /// # 返回
    /// 安装结果说明，包括本地落地路径或失败原因
    fn install_remote_skill(&self, skill_id: &str) -> String;
}

// ─── 技能 DTO ────────────────────────────────────────────────

/// 技能创建/更新请求 DTO
///
/// 对应 Java: `SkillHandler.SkillSaveDto`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillSaveDto {
    /// 技能名称
    pub name: String,
    /// 技能描述
    pub description: String,
}

/// 技能详情 VO
///
/// 对应 Java: `SkillHandler.SkillDetailVo`
///
/// 用于根据 ID 查询单个技能，包含技能详情内容。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillDetailVo {
    /// 技能唯一标识
    pub id: String,
    /// 技能名称
    pub name: String,
    /// 技能描述
    pub description: String,
    /// 技能详情内容（SKILL.md 正文）
    pub content: String,
    /// 技能资源文件的相对路径列表
    pub resources: Vec<String>,
}

/// 技能视图 VO
///
/// 对应 Java: `SkillHandler.SkillVo`
///
/// 用于检索列表，不含技能详情内容。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillVo {
    /// 技能唯一标识
    pub id: String,
    /// 技能名称
    pub name: String,
    /// 技能描述
    pub description: String,
    /// 检索相关性得分
    pub score: f32,
}

/// 远程技能视图 VO
///
/// 对应 Java: `SkillHandler.RemoteSkillVo`
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RemoteSkillVo {
    /// 远程技能唯一标识
    pub id: String,
    /// 技能名称
    pub skill_name: String,
    /// 技能描述
    pub description: String,
}
