//! EmbeddingModel 远程服务模式 (ServerRemote) 使用示例。
//!
//! 对应 Java: `EmbeddingsClientSample.java` (ServerRemote 模式)
//!
//! 演示流程：
//! 1. 通过用户名密码登录获取 token
//! 2. 通过 EmbeddingModelBuilder 构建嵌入模型 (server_remote 模式)
//! 3. 嵌入单个文本，输出向量维度与前 5 维
//! 4. 批量嵌入多段文本
//!
//! 运行前请设置以下环境变量（可选，有默认值）：
//! - CRAB_SAMPLE_SERVER_URL       - 网关服务基础地址
//! - CRAB_SAMPLE_EMBEDDING_MODEL_CODE - 模型编码

use crab_embedding::{EmbeddingModelBuilder, EmbeddingVendor};
use crab_serverapi::auth::{LoginClient, PasswordLoginRequest};
use crab_serverapi::base::AuthorizedClientContext;

/// 运行配置 (通过环境变量提供)
struct Config {
    /// 网关服务基础地址
    server_url: String,
    /// 模型编码 (server_remote 模式下默认 "default")
    model_code: String,
}

impl Config {
    fn from_env() -> Self {
        Self {
            server_url: std::env::var("CRAB_SAMPLE_SERVER_URL")
                .unwrap_or_else(|_| "https://personai.chat/person-ai-index".to_string()),
            model_code: std::env::var("CRAB_SAMPLE_EMBEDDING_MODEL_CODE")
                .unwrap_or_else(|_| "default".to_string()),
        }
    }
}

/// 通过用户名密码登录，返回授权上下文
async fn login(server_url: &str) -> Result<AuthorizedClientContext, Box<dyn std::error::Error>> {
    let login_client = LoginClient::new(server_url)?;

    let req = PasswordLoginRequest {
        account: "testuser".to_string(),
        password: "test1234".to_string(),
        client_name: "crab-embedding-sample".to_string(),
        os_type: Some(LoginClient::detect_os_type().to_string()),
        computer_name: Some(LoginClient::detect_computer_name()),
        device_id: Some(crab_serverapi::device::detect_device_id()),
    };

    let result = login_client.password_login(&req).await?;

    println!("登录成功: client_id={}", result.client_id);

    Ok(AuthorizedClientContext::default()
        .with_token(result.token)
        .with_refresh_token(result.refresh_token)
        .with_client_id(result.client_id)
        .with_public_key(result.public_key))
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt::init();

    let config = Config::from_env();

    // 1. 通过用户名密码登录获取 token
    println!("=== 登录服务端 ===");
    println!("服务地址: {}", config.server_url);
    let context = match login(&config.server_url).await {
        Ok(ctx) => ctx,
        Err(e) => {
            eprintln!("登录失败: {}", e);
            return;
        }
    };

    let token = context.token.as_ref().unwrap();
    let client_id = context.client_id.as_ref().unwrap();
    let public_key = context.public_key.as_ref().unwrap();

    // 2. 构建嵌入模型 (远程服务模式)
    let model = EmbeddingModelBuilder::new()
        .vendor(EmbeddingVendor::ServerRemote.code())
        .model_code(&config.model_code)
        .custom_url(&config.server_url)
        .remote_server_api_key(token)
        .client_id(client_id)
        .public_key(public_key)
        .build();

    let model = match model {
        Ok(m) => m,
        Err(e) => {
            eprintln!("构建嵌入模型失败: {}", e);
            return;
        }
    };

    println!("=== 远程服务模式 (ServerRemote) ===");
    println!("模型编码: {}", config.model_code);
    println!("模型可用: {}", model.is_available());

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
            println!("嵌入失败 (返回 None)，请检查配置是否正确");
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
                let preview: Vec<String> = embedding
                    .iter()
                    .take(3)
                    .map(|v| format!("{:.6}", v))
                    .collect();
                println!("  [{}] 维度: {}, 前 3 维: {}", i, embedding.len(), preview.join(", "));
            }
            None => {
                println!("  [{}] 嵌入失败", i);
            }
        }
    }

    // 4. 计算文本相似度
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
