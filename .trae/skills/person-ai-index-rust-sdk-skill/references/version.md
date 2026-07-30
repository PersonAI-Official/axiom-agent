# 技能：版本查询与下载接入

> 源文件：`src/version.rs`

## 你将学会

- 查询最新版本及各平台安装包（检查更新）
- 列出指定版本的全部安装包
- 按平台获取签名下载地址
- 上报下载计数

## 前置条件

- 已完成 [auth.md](auth.md) 登录，持有 `AuthorizedClientContext`（仅需 `token`）
- 版本接口使用 Bearer token 认证，**不需要** `client_id` 和 `public_key`

## 平台编码（os_type）

安装包按 `os_type` 区分平台，SDK 提供常量模块 `os_type`：

```rust
use crab_serverapi::version::os_type;

os_type::GENERIC         // 0   通用
os_type::WINDOWS_X86     // 110 Windows x86 32-bit
os_type::WINDOWS_X64     // 120 Windows x86_64 64-bit
os_type::WINDOWS_ARM64   // 130 Windows arm64 64-bit
os_type::MACOS_X64       // 220 macOS x86_64 64-bit
os_type::MACOS_ARM64     // 230 macOS arm64 64-bit
os_type::LINUX_X86       // 310 Linux x86 32-bit
os_type::LINUX_X64       // 320 Linux x86_64 64-bit
os_type::LINUX_ARM64     // 330 Linux arm64 64-bit
os_type::ANDROID_ARM     // 410 Android arm 32-bit
os_type::ANDROID_ARM64   // 420 Android arm64 64-bit
os_type::ANDROID_X64     // 430 Android x86_64 64-bit
os_type::IOS_ARM64       // 510 iOS arm64 64-bit
```

## 接入步骤

### 第一步：创建客户端

```rust
use crab_serverapi::version::VersionClient;

let client = VersionClient::new(SERVER_URL)?;
```

### 第二步：查询最新版本（检查更新）

```rust
let latest = client.latest(&context).await?;

println!("最新版本: {:?}, 发布于 {:?}", latest.version_number, latest.release_date);

for pkg in latest.packages.unwrap_or_default() {
    println!("- os_type={:?}, file={:?}", pkg.os_type, pkg.file_name);
}
```

> 服务端按发布日期倒序取最新一条；无可用版本时返回 404 错误。

### 第三步：获取当前平台的下载地址

```rust
use crab_serverapi::version::os_type;

let version_id = latest.id.as_ref().unwrap();

// 已知版本 ID + 平台编码，直接获取签名下载地址
// 注意：此接口成功后下载计数自动 +1
let dl = client.download(&context, version_id, os_type::WINDOWS_X64).await?;

let url = dl.download_url.unwrap();
println!("下载地址: {url}");
```

> `download_url` 是对象存储的**带签名临时地址**，应实时获取后立即使用，不要缓存复用。

### 第四步：下载安装包

拿到 URL 后用任意 HTTP 客户端拉取文件即可（该地址是对象存储直链，无需鉴权头）：

```rust
let bytes = reqwest::get(&url).await?.bytes().await?;
std::fs::write("person-ai-setup.exe", &bytes)?;
```

### 第五步：上报下载计数（按需）

通过 `latest` / `packages` 拿到地址完成下载后，需单独上报一次计数；
通过 `download` 接口获取的地址已自动计数，**无需重复上报**：

```rust
client.report_download_count(&context, version_id).await?;
```

## 完整示例：检查更新并下载

```rust
use crab_serverapi::version::{os_type, VersionClient};

async fn check_update(context: &AuthorizedClientContext, server_url: &str) -> anyhow::Result<()> {
    let client = VersionClient::new(server_url)?;

    // 1. 查询最新版本
    let latest = client.latest(context).await?;
    let version_id = latest.id.as_ref().unwrap().clone();
    println!("最新版本: {:?}", latest.version_number);

    // 2. 也可以先列出全部安装包，自己挑选平台
    let packages = client.packages(context, &version_id).await?;
    let has_win64 = packages.iter().any(|p| p.os_type == Some(os_type::WINDOWS_X64));

    // 3. 按平台获取签名下载地址（自动计数 +1）
    if has_win64 {
        let dl = client.download(context, &version_id, os_type::WINDOWS_X64).await?;
        let url = dl.download_url.unwrap();

        // 4. 下载安装包
        let bytes = reqwest::get(&url).await?.bytes().await?;
        std::fs::write("person-ai-setup.exe", &bytes)?;
        println!("已下载 {} 字节", bytes.len());
        // download 接口已自动计数，无需再调用 report_download_count
    }

    Ok(())
}
```

## 常见问题

### Q: `download` 和 `report_download_count` 会不会重复计数？

不会，只要按规则使用：通过 `download` 接口（按平台取地址）获取的 URL，服务端已自动 +1；通过 `latest` / `packages` 拿到的地址完成下载后，才需要调用 `report_download_count` 补报一次。

### Q: `download_url` 可以直接缓存吗？

不可以。它是带签名的临时地址，有效期受存储服务签名策略控制，过期后会 403。每次需要下载时实时获取。
