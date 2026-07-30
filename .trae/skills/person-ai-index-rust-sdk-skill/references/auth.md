# 技能：登录认证接入

> 源文件：`src/auth.rs`

## 你将学会

- 使用密码登录获取授权凭证
- 使用浏览器扫码登录
- 使用短信验证码登录
- 查询 Token 状态与自动刷新
- 获取当前用户账户信息

所有后续业务调用都依赖本步骤产出的 `AuthorizedClientContext`。

## 前置条件

1. 在 `Cargo.toml` 中引入 SDK：

```toml
[dependencies]
crab-serverapi = "0.1"
tokio = { version = "1", features = ["full"] }
```

2. 确认服务端地址（下文以 `SERVER_URL` 代指，例如 `https://personai.chat/person-ai-index`）。

## 接入步骤

### 第一步：创建 LoginClient

```rust
use crab_serverapi::auth::LoginClient;

let login_client = LoginClient::new(SERVER_URL)?;
```

### 第二步：选择登录方式

#### 方式 A — 密码登录（推荐桌面端使用）

```rust
use crab_serverapi::auth::PasswordLoginRequest;

let req = PasswordLoginRequest {
    account: "your_account".to_string(),
    password: "your_password".to_string(),
    client_name: "my-desktop-app".to_string(),
    os_type: Some(LoginClient::detect_os_type().to_string()),
    computer_name: Some(LoginClient::detect_computer_name()),
};

let result = login_client.password_login(&req).await?;
```

`result` 包含 `token`、`refresh_token`、`client_id`、`public_key` 四个字段，全部需要保存。

#### 方式 B — 浏览器扫码登录（推荐 Web / 移动端使用）

```rust
use crab_serverapi::auth::SessionRequest;

// 1. 创建会话
let session = login_client.create_session(&SessionRequest {
    client_id: None,
    client_name: "my-app".to_string(),
    callback_url: None,
}).await?;

// 2. 生成登录 URL 并引导用户打开
let url = login_client.build_login_url(
    &session.session_id,
    Some(LoginClient::detect_os_type()),
    Some(&LoginClient::detect_computer_name()),
);
println!("请在浏览器打开: {}", url);

// 3. 轮询直到用户完成登录（或超时/取消）
loop {
    let s = login_client.get_session(&session.session_id).await?;
    if s.is_finished() { break; }
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
}

// 4. 重新查询获取 token
let final_session = login_client.get_session(&session.session_id).await?;
```

#### 方式 C — 短信验证码登录

```rust
// 1. 发送验证码（需要先通过图形验证码）
login_client.send_sms_code("13800138000", Some("login"), &captcha_id, &captcha_answer).await?;

// 2. 验证码登录
use crab_serverapi::auth::SmsLoginRequest;
let result = login_client.sms_login(&SmsLoginRequest {
    phone: "13800138000".to_string(),
    code: "123456".to_string(),
    client_name: "my-app".to_string(),
    os_type: None,
    computer_name: None,
}).await?;
```

### 第三步：构建 AuthorizedClientContext

登录成功后，将返回的凭证组装为上下文，后续所有业务客户端都需要它：

```rust
use crab_serverapi::base::AuthorizedClientContext;

let context = AuthorizedClientContext::default()
    .with_token(result.token)
    .with_refresh_token(result.refresh_token)
    .with_client_id(result.client_id)
    .with_public_key(result.public_key);
```

> **关键**：`token` 和 `refresh_token` 会过期，建议持久化存储并在启动时恢复。

### 第四步（可选）：配置 Token 自动刷新

当业务客户端遇到 401 时，SDK 会尝试自动刷新。需要实现 `TokenRefreshCallback`：

```rust
use std::sync::Arc;
use crab_serverapi::base::{AuthorizedClientApi, TokenRefreshCallback};

struct MyRefreshCallback {
    login_client: Arc<LoginClient>,
}

#[async_trait::async_trait]
impl TokenRefreshCallback for MyRefreshCallback {
    async fn refresh(&self, refresh_token: &str)
        -> crab_serverapi::error::Result<(String, Option<String>)>
    {
        let result = self.login_client.refresh_token(refresh_token).await?;
        Ok((result.token, result.refresh_token))
    }
}

// 设置到具体客户端的底层 api 上
// （具体设置方式见 base.md 指南）
```

### 第五步（可选）：查询账户信息

```rust
use crab_serverapi::auth::AccountClient;

let account_client = AccountClient::new(SERVER_URL)?;
let info = account_client.get_info(&context).await?;

println!("用户: {:?}, VIP: {:?}, 剩余: {:?}", info.username, info.vip_level, info.remaining_tokens);
```

## 完整示例：密码登录并获取用户信息

```rust
use crab_serverapi::auth::{LoginClient, PasswordLoginRequest, AccountClient};
use crab_serverapi::base::AuthorizedClientContext;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let server_url = "https://personai.chat/person-ai-index";

    // 登录
    let login_client = LoginClient::new(server_url)?;
    let result = login_client.password_login(&PasswordLoginRequest {
        account: "xxx".to_string(),
        password: "xxx".to_string(),
        client_name: "my-app".to_string(),
        os_type: Some("windows".to_string()),
        computer_name: Some("MY-PC".to_string()),
    }).await?;

    // 构建上下文
    let context = AuthorizedClientContext::default()
        .with_token(result.token)
        .with_refresh_token(result.refresh_token)
        .with_client_id(result.client_id)
        .with_public_key(result.public_key);

    // 查询账户
    let account_client = AccountClient::new(server_url)?;
    let info = account_client.get_info(&context).await?;
    println!("登录成功，用户: {:?}", info.username);

    Ok(())
}
```

## 常见问题

### Q: Token 过期了怎么办？

调用 `login_client.refresh_token(&refresh_token)` 获取新 token。如果 refresh_token 也过期，需要重新登录。

### Q: `public_key` 有什么用？

网关接口（对话/检索/嵌入）需要用它加密请求体。如果是纯仓库类调用（技能/角色/皮肤），不需要 public_key。

### Q: `client_name` 有什么限制？

建议使用唯一的名称标识你的应用实例。并发测试时加入随机后缀避免覆盖同一条授权记录。
