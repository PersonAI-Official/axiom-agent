# 技能：多智能体仓库接入

> 源文件：`src/repository.rs`

## 你将学会

- 查询多智能体仓库列表（无需登录）
- 上传多智能体配置文件
- 获取下载地址并下载

## 前置条件

- `list` 接口**无需认证**，可直接调用
- `upload` / `download` 接口需要完整的网关授权上下文（`token` + `client_id` + `public_key`）

## 接入步骤

### 第一步：创建客户端

```rust
use crab_serverapi::repository::MultiAgentRepositoryClient;

let client = MultiAgentRepositoryClient::new(SERVER_URL)?;
```

### 第二步：查询列表（无需登录）

```rust
// 浏览仓库，不需要 context
let items = client.list(Some("关键词")).await?;

for item in &items {
    println!("- {:?} (id={:?}, 下载 {} 次)", item.cluster_name, item.id, item.download_count.unwrap_or(0));
}
```

### 第三步：上传多智能体配置

```rust
use crab_serverapi::repository::UploadRequest;

let req = UploadRequest {
    cluster_name: "my-agent-cluster".to_string(),
    file_name: "config.json".to_string(),
    file_bytes: std::fs::read("config.json")?,
    content_type: Some("application/json".to_string()),
    description: Some("我的多智能体配置".to_string()),
    preview_image_url: Some("https://example.com/preview.png".to_string()),
};

let result = client.upload(&context, &req).await?;
println!("上传成功，id={:?}", result.id);
```

上传使用 `multipart/form-data`，字段包含 `cluster_name`、`file`（文件）、可选的 `description` 和 `preview_image_url`。

### 第四步：下载

```rust
let repository_id = "repo-uuid-xxx";

// 获取临时下载地址
let dl = client.download(&context, repository_id).await?;

// 用下载地址拉取文件
let bytes = client.api().http_client()
    .get(&dl.download_url)
    .send().await?
    .bytes().await?;

std::fs::write("downloaded_config.json", &bytes)?;
```

## 完整示例：上传后立即下载

```rust
use crab_serverapi::repository::{MultiAgentRepositoryClient, UploadRequest};

async fn upload_and_download(context: &AuthorizedClientContext, server_url: &str) -> anyhow::Result<()> {
    let client = MultiAgentRepositoryClient::new(server_url)?;

    // 上传
    let req = UploadRequest {
        cluster_name: "test-cluster".to_string(),
        file_name: "config.json".to_string(),
        file_bytes: b"{\"agents\":[]}".to_vec(),
        content_type: Some("application/json".to_string()),
        description: None,
        preview_image_url: None,
    };
    let uploaded = client.upload(context, &req).await?;
    let repo_id = uploaded.id.unwrap();

    // 下载
    let dl = client.download(context, &repo_id).await?;
    let bytes = client.api().http_client().get(&dl.download_url).send().await?.bytes().await?;
    println!("下载了 {} 字节", bytes.len());

    Ok(())
}
```

## 常见问题

### Q: 上传文件大小有限制吗？

由服务端控制，SDK 层面无限制。

### Q: 下载地址是永久的吗？

不是，`download_url` 是临时 URL，建议获取后立即下载。
