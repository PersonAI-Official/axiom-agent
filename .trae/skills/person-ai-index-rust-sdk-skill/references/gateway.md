# 技能：AI 对话、检索与向量嵌入接入

> 源文件：`src/gateway.rs`

## 你将学会

- 发起非流式对话补全
- 发起 SSE 流式对话补全（逐字输出）
- 发起网络检索
- 创建向量嵌入
- 理解请求体混合加密机制

## 前置条件

已完成 [auth.md](auth.md) 中的登录步骤，持有包含 `token` + `client_id` + `public_key` 的 `AuthorizedClientContext`。

> **注意**：网关接口需要完整的网关授权上下文，缺少任一字段会报 `Validation` 错误。

## 接入步骤

### 对话补全（非流式）

适用于一次性获取完整回复的场景。

```rust
use crab_serverapi::gateway::{ChatCompletionsClient, QualityType};

let client = ChatCompletionsClient::new(SERVER_URL)?;

// raw_json 使用 OpenAI 兼容格式
let raw_json = serde_json::json!({
    "model": "default",
    "messages": [
        {"role": "system", "content": "你是一个助手"},
        {"role": "user", "content": "用一句话介绍 Rust"}
    ]
}).to_string();

let result = client
    .create(&context, &raw_json, Some(QualityType::High))
    .await?;

// result 是原始 JSON，按 OpenAI 格式解析
let content = result["choices"][0]["message"]["content"].as_str().unwrap();
println!("{}", content);
```

质量级别 `QualityType`：
- `High` — 高质量，适合需要高质量回答的场景
- `Middle` — 中等
- `Low` — 低质量，适合简单问答

### 对话补全（流式）

适用于聊天界面逐字输出的场景。SDK 通过回调逐条返回 SSE 事件。

```rust
let raw_json = serde_json::json!({
    "model": "default",
    "messages": [
        {"role": "user", "content": "写一首关于秋天的诗"}
    ]
}).to_string();

let mut full_content = String::new();

client.create_stream(&context, &raw_json, QualityType::High, |data| {
    // data 是每个 SSE 事件的 data 载荷（JSON 字符串）
    if let Ok(json) = serde_json::from_str::<serde_json::Value>(data) {
        if let Some(delta) = json["choices"][0]["delta"]["content"].as_str() {
            full_content.push_str(delta);
            print!("{}", delta); // 实时输出
        }
    }
    Ok(())
}).await?;

println!("\n完整内容: {}", full_content);
```

> SDK 自动处理 `data:` 前缀和 `[DONE]` 结束标记，你只需关注 `data` 内容。

### 网络检索

```rust
use crab_serverapi::gateway::SearchClient;

let client = SearchClient::new(SERVER_URL)?;

let response = client.search(&context, "Rust 异步编程最佳实践", Some(5)).await?;

for item in response.results.unwrap_or_default() {
    println!("标题: {}", item.title.unwrap_or_default());
    println!("链接: {}", item.url.unwrap_or_default());
    println!("摘要: {}\n", item.snippet.unwrap_or_default());
}
```

`count` 参数范围 1-20，默认 10。

### 向量嵌入

```rust
use crab_serverapi::gateway::EmbeddingsClient;

let client = EmbeddingsClient::new(SERVER_URL)?;

let raw_json = serde_json::json!({
    "model": "default",
    "input": "这是一段需要向量化的文本"
}).to_string();

let result = client.create(&context, &raw_json).await?;
// result["data"][0]["embedding"] 为向量数组
```

## 完整示例：流式聊天

```rust
use crab_serverapi::gateway::{ChatCompletionsClient, QualityType};
use crab_serverapi::base::AuthorizedClientContext;

async fn chat(context: &AuthorizedClientContext, server_url: &str, message: &str) -> anyhow::Result<String> {
    let client = ChatCompletionsClient::new(server_url)?;

    let raw_json = serde_json::json!({
        "model": "default",
        "messages": [{"role": "user", "content": message}]
    }).to_string();

    let mut full = String::new();
    client.create_stream(context, &raw_json, QualityType::High, |data| {
        if let Ok(json) = serde_json::from_str::<serde_json::Value>(data) {
            if let Some(content) = json["choices"][0]["delta"]["content"].as_str() {
                full.push_str(content);
            }
        }
        Ok(())
    }).await?;

    Ok(full)
}
```

## 加密机制说明

网关客户端的请求体**不是明文 JSON**，而是经过混合加密的信封：

```
你的 raw_json
  → ClientEnvelopeEncryptor.encrypt_with_context(context, &raw_json)
  → ClientEncryptedEnvelope { encrypted_key, iv, ciphertext }
  → 作为 POST body 发送
```

这一步由 SDK 自动完成，你只需传入原始 JSON 字符串即可。

服务端返回的 `DecryptFailed` 错误表示本地公钥与服务端密钥对不匹配，需要重新登录。

## 常见问题

### Q: 对话补全返回 401？

Token 过期了。配置 `TokenRefreshCallback` 可自动刷新（见 [base.md](base.md)）。

### Q: 流式回调中如何区分内容块和结束？

`data == "[DONE]"` 时 SDK 会自动结束，不会传给回调。回调收到的每条 `data` 都是一个 JSON 对象，包含 `choices[0].delta.content`。

### Q: `quality_type` 是什么？

控制模型质量等级，SDK 会自动注入到请求体中（如果 raw_json 中未指定）。
