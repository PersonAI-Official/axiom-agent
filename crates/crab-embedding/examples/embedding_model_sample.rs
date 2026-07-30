//! EmbeddingModel 嵌入模型使用示例。
//!
//! 对应 Java: `EmbeddingsClientSample.java`
//!
//! 演示流程：
//! 1. 通过 EmbeddingModelBuilder 构建嵌入模型 (直连模式)
//! 2. 嵌入单个文本，输出向量维度与前 5 维
//! 3. 批量嵌入多段文本，输出各文本的向量维度
//! 4. 校验模型配置是否可用

use crab_embedding::{EmbeddingModelBuilder, EmbeddingVendor};

/// 运行配置 (可通过环境变量覆盖)
struct Config {
    /// 嵌入 API 地址 (直连模式)
    embedding_url: String,
    /// 模型编码
    model_code: String,
    /// API 密钥
    api_key: String,
    /// 向量维度 (0 表示不指定)
    dimension: i32,
}

impl Config {
    fn from_env() -> Self {
        Self {
            embedding_url: std::env::var("CRAB_SAMPLE_EMBEDDING_URL")
                .unwrap_or_else(|_| "https://api.deepseek.com/embeddings".to_string()),
            model_code: std::env::var("CRAB_SAMPLE_EMBEDDING_MODEL_CODE")
                .unwrap_or_else(|_| "text-embedding-3-large".to_string()),
            api_key: std::env::var("CRAB_SAMPLE_API_KEY")
                .unwrap_or_else(|_| "sk-your-api-key".to_string()),
            dimension: std::env::var("CRAB_SAMPLE_EMBEDDING_DIMENSION")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0),
        }
    }
}

#[tokio::main]
async fn main() {
    let config = Config::from_env();

    // 1. 构建嵌入模型 (直连模式)
    let mut builder = EmbeddingModelBuilder::new()
        .vendor(EmbeddingVendor::OpenAi.code())
        .model_code(&config.model_code)
        .api_key(&config.api_key)
        .custom_url(&config.embedding_url);

    if config.dimension > 0 {
        builder = builder.dimension(config.dimension);
    }

    let model = match builder.build() {
        Ok(m) => m,
        Err(e) => {
            eprintln!("构建嵌入模型失败: {}", e);
            return;
        }
    };

    println!("模型可用: {}", model.is_available());
    println!("向量维度: {}", model.get_dimension());

    // 2. 嵌入单个文本
    let text = "crab ai engine";
    println!("\n=== 单文本嵌入 ===");
    println!("输入: {}", text);

    match model.embed(text).await {
        Some(embedding) => {
            println!("向量维度: {}", embedding.len());
            let preview: Vec<String> = embedding
                .iter()
                .take(5)
                .map(|v| format!("{:.6}", v))
                .collect();
            println!("前 5 维: {}", preview.join(", "));
        }
        None => {
            println!("嵌入失败 (返回 None)");
        }
    }

    // 3. 批量嵌入多段文本
    let texts = vec![
        "人工智能是计算机科学的一个分支".to_string(),
        "机器学习是人工智能的核心技术".to_string(),
        "深度学习使用多层神经网络".to_string(),
    ];

    println!("\n=== 批量文本嵌入 ===");
    println!("输入文本数: {}", texts.len());

    let results = model.embed_batch(&texts).await;
    for (i, result) in results.iter().enumerate() {
        match result {
            Some(embedding) => {
                println!(
                    "  [{}] 维度: {}, 前 3 维: {:?}",
                    i,
                    embedding.len(),
                    &embedding[..embedding.len().min(3)]
                );
            }
            None => {
                println!("  [{}] 嵌入失败", i);
            }
        }
    }

    // 4. 计算两个文本向量的余弦相似度 (简单演示)
    println!("\n=== 文本相似度计算 ===");
    if results.len() >= 2 {
        if let (Some(vec_a), Some(vec_b)) = (&results[0], &results[1]) {
            let similarity = cosine_similarity(vec_a, vec_b);
            println!("文本 0 与文本 1 的余弦相似度: {:.6}", similarity);
        }
    }
    if results.len() >= 3 {
        if let (Some(vec_a), Some(vec_c)) = (&results[0], &results[2]) {
            let similarity = cosine_similarity(vec_a, vec_c);
            println!("文本 0 与文本 2 的余弦相似度: {:.6}", similarity);
        }
    }
}

/// 计算余弦相似度
fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.is_empty() || b.is_empty() || a.len() != b.len() {
        return 0.0;
    }

    let dot_product: f32 = a.iter().zip(b.iter()).map(|(x, y)| x * y).sum();
    let norm_a: f32 = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let norm_b: f32 = b.iter().map(|x| x * x).sum::<f32>().sqrt();

    if norm_a == 0.0 || norm_b == 0.0 {
        return 0.0;
    }

    dot_product / (norm_a * norm_b)
}
