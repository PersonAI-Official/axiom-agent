# 技能：皮肤市场接入

> 源文件：`src/skin.rs`

## 你将学会

- 按关键词和标签浏览皮肤市场
- 获取皮肤详情
- 下载皮肤包（zip 文件）

## 前置条件

- 已完成 [auth.md](auth.md) 登录，持有 `AuthorizedClientContext`（仅需 `token`）
- 皮肤市场接口使用 Bearer token 认证，**不需要** `client_id` 和 `public_key`

## 接入步骤

### 第一步：创建客户端

```rust
use crab_serverapi::skin::SkinMarketClient;

let client = SkinMarketClient::new(SERVER_URL)?;
```

### 第二步：浏览皮肤列表

```rust
use crab_serverapi::skin::SkinMarketQuery;

let query = SkinMarketQuery {
    keyword: Some("暗色".to_string()),
    tags: Some("dark".to_string()),
    ..SkinMarketQuery::of(1, 20)
};

let result = client.list(&context, &query).await?;

for skin in result.items.unwrap_or_default() {
    println!("- {:?} by {:?} | {}KB | 下载 {} 次",
        skin.name, skin.author,
        skin.file_size.unwrap_or(0) / 1024,
        skin.download_count.unwrap_or(0));
}
```

### 第三步：获取皮肤详情

```rust
let skin_id = "skin-uuid-xxx";
let detail = client.detail(&context, skin_id).await?;

println!("名称: {:?}", detail.name);
println!("描述: {:?}", detail.description);
println!("文件大小: {:?} 字节", detail.file_size);
println!("文件地址: {:?}", detail.file_url);
```

### 第四步：下载皮肤包

下载分两步：先调用 `download` 接口（下载次数 +1，返回临时 URL），再用 URL 拉取 zip 字节。

```rust
// 1. 获取临时下载 URL（下载次数 +1）
let dl = client.download(&context, skin_id).await?;

// 2. 拉取 zip 内容（上限 20MB）
let zip_bytes = client.download_zip(&dl.file_url.unwrap()).await?;

// 3. 保存到文件
std::fs::write("my-skin.zip", &zip_bytes)?;
println!("已保存 {} 字节", zip_bytes.len());
```

> SDK 内置 20MB 大小校验，超过会返回错误。

## 完整示例：搜索并下载皮肤

```rust
use crab_serverapi::skin::{SkinMarketClient, SkinMarketQuery};

async fn download_skin(context: &AuthorizedClientContext, server_url: &str) -> anyhow::Result<()> {
    let client = SkinMarketClient::new(server_url)?;

    // 搜索
    let query = SkinMarketQuery {
        tags: Some("dark".to_string()),
        ..SkinMarketQuery::of(1, 5)
    };
    let list = client.list(context, &query).await?;

    let skin = list.items.unwrap_or_default().first().ok_or("没有皮肤")?;
    let skin_id = skin.id.as_ref().unwrap();

    // 下载
    let dl = client.download(context, skin_id).await?;
    let zip = client.download_zip(&dl.file_url.unwrap()).await?;

    std::fs::write("downloaded_skin.zip", &zip)?;
    println!("已下载 {:?} ({} 字节)", skin.name, zip.len());

    Ok(())
}
```

## 常见问题

### Q: 下载的文件是什么格式？

zip 压缩包，内含皮肤资源文件。

### Q: `download` 和 `download_zip` 有什么区别？

`download` 是 API 调用，让服务端生成临时下载 URL 并增加下载计数。`download_zip` 是用该 URL 拉取实际 zip 文件字节。两步必须配合使用。
