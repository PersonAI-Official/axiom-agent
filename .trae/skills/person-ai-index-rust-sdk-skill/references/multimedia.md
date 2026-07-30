# 技能：AI 图片生成接入

> 源文件：`src/multimedia.rs`

## 你将学会

- 提交图片生成任务
- 轮询任务进度直到完成
- 获取生成结果 URL

## 前置条件

- 已完成 [auth.md](auth.md) 登录，持有 `AuthorizedClientContext`（仅需 `token`）
- 多媒体接口**不使用加密信封**，请求体为普通 JSON
- 图片生成是异步任务，需要轮询进度

## 接入步骤

### 第一步：创建客户端

```rust
use crab_serverapi::multimedia::MultimediaClient;

let client = MultimediaClient::new(SERVER_URL)?;
```

### 第二步：提交图片生成任务

```rust
use crab_serverapi::multimedia::ImageGenerationRequest;

let req = ImageGenerationRequest {
    prompt: "一只在月球上奔跑的猫，赛博朋克风格".to_string(),
    model_id: None,                    // 使用默认模型
    size: Some("1024x1024".to_string()), // 图片尺寸
    n: Some(1),                         // 生成数量
    quality: None,                      // 质量
};

let task = client.generate_image(&context, &req).await?;
println!("任务已提交: id={}, status={}", task.id, task.status);
```

任务提交后 `status` 通常为 `0`（等待中），需要轮询直到状态变为成功或失败。

### 第三步：轮询任务进度

```rust
use crab_serverapi::multimedia::TaskStatus;

let result_url = loop {
    let progress = client.get_task_progress(&context, &task.id).await?;
    println!("进度: {}%", progress.progress);

    match progress.status {
        TaskStatus::SUCCEEDED => {
            println!("生成成功!");
            break progress.result_url;
        }
        TaskStatus::FAILED => {
            let msg = progress.error_message.unwrap_or_else(|| "未知错误".to_string());
            anyhow::bail!("生成失败: {}", msg);
        }
        _ => {
            // PENDING 或 PROCESSING，继续等待
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        }
    }
};

if let Some(url) = result_url {
    println!("图片地址: {}", url);
    // 下载图片
    let bytes = client.api().http_client().get(&url).send().await?.bytes().await?;
    std::fs::write("generated.png", &bytes)?;
}
```

### 查询任务详情（可选）

如果需要完整任务信息（包含开始时间、完成时间等）：

```rust
let task_detail = client.get_task(&context, &task.id).await?;
println!("创建: {:?}, 完成: {:?}", task_detail.created_at, task_detail.completed_at);
```

## 完整示例：提交并等待结果

```rust
use crab_serverapi::multimedia::{MultimediaClient, ImageGenerationRequest, TaskStatus};

async fn generate_image(
    context: &crab_serverapi::base::AuthorizedClientContext,
    server_url: &str,
    prompt: &str,
) -> anyhow::Result<Vec<u8>> {
    let client = MultimediaClient::new(server_url)?;

    // 提交任务
    let req = ImageGenerationRequest {
        prompt: prompt.to_string(),
        size: Some("1024x1024".to_string()),
        n: Some(1),
        ..Default::default()
    };
    let task = client.generate_image(context, &req).await?;
    println!("任务 ID: {}", task.id);

    // 轮询
    loop {
        let p = client.get_task_progress(context, &task.id).await?;
        println!("  进度: {}%", p.progress);

        match p.status {
            TaskStatus::SUCCEEDED => {
                let url = p.result_url.ok_or("无结果 URL")?;
                let bytes = client.api().http_client().get(&url).send().await?.bytes().await?;
                return Ok(bytes.to_vec());
            }
            TaskStatus::FAILED => {
                anyhow::bail!("生成失败: {}", p.error_message.unwrap_or_default());
            }
            _ => tokio::time::sleep(std::time::Duration::from_secs(3)).await,
        }
    }
}
```

## 状态码速查

| 常量 | 值 | 含义 |
| --- | --- | --- |
| `TaskStatus::PENDING` | 0 | 等待中 |
| `TaskStatus::PROCESSING` | 1 | 生成中 |
| `TaskStatus::SUCCEEDED` | 2 | 成功 |
| `TaskStatus::FAILED` | 3 | 失败 |

## 常见问题

### Q: 轮询间隔建议多少？

建议 3-5 秒。太频繁会增加服务端压力，太慢影响用户体验。`get_task_progress` 是精简接口，适合高频查询。

### Q: 任务会过期吗？

服务端可能对长期未完成的任务做超时处理。建议设置最大轮询次数（如 60 次 × 3 秒 = 3 分钟）。
