//! 智能体页面发布处理器
//!
//! 桥接服务端 `agent-sites` API：将智能体生成的静态页面发布到用户二级域名下，
//! 对外提供可访问的在线服务地址。
//! 由上层模块（如 `src-tauri`，基于 `crab-serverapi::agent_site`）实现并注入到工具构建上下文。

/// 待发布的静态资源文件
#[derive(Debug, Clone)]
pub struct SiteFileDto {
    /// 文件相对路径，支持多层目录（如 `index.html`、`css/theme/dark.css`）
    pub path: String,
    /// 文件文本内容
    pub content: String,
}

/// 页面发布结果
#[derive(Debug, Clone, Default)]
pub struct PublishSiteResultVo {
    /// 项目名称（服务端自动生成，格式 `年月日_6位小写字母`）
    pub project_name: String,
    /// 项目访问地址
    pub url: String,
    /// 当前登录用户名（二级域名前缀）
    pub username: String,
    /// 发布时间 (ISO8601)
    pub created_at: String,
}

/// 已发布项目信息
#[derive(Debug, Clone, Default)]
pub struct SiteProjectVo {
    /// 项目名称
    pub project_name: String,
    /// 项目访问地址
    pub url: String,
    /// 发布时间 (ISO8601)
    pub created_at: String,
}

/// 已发布项目列表查询结果
#[derive(Debug, Clone, Default)]
pub struct SiteProjectListVo {
    /// 当前登录用户名（二级域名前缀）
    pub username: String,
    /// 用户二级域名根地址
    pub url: String,
    /// 已发布项目列表
    pub projects: Vec<SiteProjectVo>,
}

/// 智能体页面发布处理器
///
/// 抽象静态页面发布能力，由上层模块实现。
pub trait AgentSiteHandler: Send + Sync {
    /// 发布静态页面到用户二级域名下
    ///
    /// # 参数
    /// - `files` - 静态资源文件列表（相对路径 + 文本内容），不能为空
    ///
    /// # 返回
    /// 发布结果（项目名、访问地址等），失败时返回错误说明
    fn publish_site(&self, files: Vec<SiteFileDto>) -> std::result::Result<PublishSiteResultVo, String>;

    /// 查询当前用户已发布的全部项目列表
    fn list_sites(&self) -> std::result::Result<SiteProjectListVo, String>;

    /// 删除当前用户下指定名称的已发布项目
    fn delete_site(&self, project_name: &str) -> std::result::Result<(), String>;
}
