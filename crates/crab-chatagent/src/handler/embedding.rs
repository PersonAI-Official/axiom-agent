//! 向量嵌入处理器模块
//!
//! 对应 Java: `EmbeddingModel`
//!
//! 提供文本向量嵌入能力，用于语义检索。

/// 向量嵌入处理器
///
/// 对应 Java: `EmbeddingModel`
///
/// 提供文本向量嵌入能力，用于技能检索和图谱检索的向量相似度计算。
/// 由上层模块提供具体实现并注入。
#[async_trait::async_trait]
pub trait EmbeddingProvider: Send + Sync {
    /// 生成文本的向量嵌入
    ///
    /// # 参数
    /// - `text` - 待嵌入的文本
    ///
    /// # 返回
    /// 向量嵌入结果
    async fn embed(&self, text: &str) -> Result<Vec<f32>, String>;
}
