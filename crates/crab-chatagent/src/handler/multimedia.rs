//! 多媒体生成处理器
//!
//! 提供图片生成和任务进度查询能力的抽象接口。
//! 由上层模块（如 `src-tauri`）实现并注入到工具构建上下文。

/// 图片生成结果
#[derive(Debug, Clone)]
pub struct ImageGenerationResult {
    /// 任务 ID
    pub task_id: String,
    /// 任务状态（0=待处理, 1=处理中, 2=已完成, 3=失败）
    pub status: i32,
    /// 进度百分比（0-100）
    pub progress: i32,
    /// 生成结果 URL（完成后可用）
    pub result_url: Option<String>,
    /// 错误信息（失败时可用）
    pub error_message: Option<String>,
}

/// 多媒体生成处理器
///
/// 抽象图片生成和任务进度查询能力，由上层模块实现。
pub trait MultimediaHandler: Send + Sync {
    /// 提交图片生成任务
    ///
    /// # 参数
    /// - `prompt` - 生成提示词
    /// - `size` - 图片尺寸（如 "1024x1024"）
    /// - `n` - 生成数量
    /// - `quality` - 质量等级（如 "hd"）
    ///
    /// # 返回
    /// 任务初始信息（status=0）
    fn generate_image(
        &self,
        prompt: &str,
        size: Option<&str>,
        n: Option<i32>,
        quality: Option<&str>,
    ) -> std::result::Result<ImageGenerationResult, String>;

    /// 查询任务进度
    ///
    /// # 参数
    /// - `task_id` - 任务 ID
    ///
    /// # 返回
    /// 任务当前进度信息
    fn get_task_progress(&self, task_id: &str) -> std::result::Result<ImageGenerationResult, String>;
}
