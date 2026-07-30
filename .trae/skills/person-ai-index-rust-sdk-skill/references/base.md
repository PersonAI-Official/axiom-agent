# 技能：高级定制 — 上下文管理与 HTTP 客户端

> 源文件：`src/base.rs`

## 你将学会

- 正确管理 `AuthorizedClientContext` 的生命周期
- 自定义 HTTP 客户端（代理、超时、TLS）
- 实现 401 自动刷新 Token 重试
- 理解三级请求认证模型

## AuthorizedClientContext 生命周期

`AuthorizedClientContext` 是贯穿所有客户端的认证上下文，持有四个字段：

| 字段 | 用途 | 哪些接口需要 |
| --- | --- | --- |
| `token` | Bearer 认证 | 所有已授权接口 |
| `refresh_token` | 刷新 token | 401 自动重试 |
| `client_id` | 网关请求头 | 对话/检索/嵌入/仓库上传下载 |
| `public_key` | 请求体加密 | 对话/检索/嵌入/音频转写 |

### 构建上下文

```rust
use crab_serverapi::base::AuthorizedClientContext;

let context = AuthorizedClientContext::default()
    .with_token(result.token)
    .with_refresh_token(result.refresh_token)
    .with_client_id(result.client_id)
    .with_public_key(result.public_key);
```

### 持久化与恢复

建议将凭证保存到本地（如 JSON 文件），启动时恢复：

```rust
#[derive(serde::Serialize, serde::Deserialize)]
struct StoredCredentials {
    token: String,
    refresh_token: String,
    client_id: String,
    public_key: String,
}

// 保存
let stored = StoredCredentials { /* ... */ };
std::fs::write("credentials.json", serde_json::to_string(&stored)?)?;

// 恢复
let stored: StoredCredentials = serde_json::from_str(&std::fs::read_to_string("credentials.json")?)?;
let context = AuthorizedClientContext::default()
    .with_token(stored.token)
    .with_refresh_token(stored.refresh_token)
    .with_client_id(stored.client_id)
    .with_public_key(stored.public_key);
```

## 三级请求认证

SDK 的所有业务客户端都基于 `AuthorizedClientApi`，它提供三级请求构建：

| 级别 | 方法 | 认证头 | 用哪些客户端 |
| --- | --- | --- | --- |
| 普通 | `new_api_request` | 无 | `LoginClient`（登录） |
| 授权 | `new_authorized_request` | `Authorization: Bearer {token}` | Skill/AgentRole/Skin/Multimedia |
| 网关 | `new_gateway_request` | `Authorization` + `X-Client-Id` | Chat/Search/Embeddings/Repository |

你通常不需要直接调用这些方法 — 业务客户端已封装好了。了解这个模型有助于理解为什么某些接口报 `Validation` 错误。

## 401 自动刷新 Token

当请求返回 401 时，SDK 会尝试使用 `refresh_token` 获取新 token。需要你实现回调：

```rust
use std::sync::Arc;
use crab_serverapi::base::TokenRefreshCallback;
use crab_serverapi::auth::LoginClient;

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
```

设置到客户端（需通过 `with_client` 方式创建）：

```rust
use crab_serverapi::base::{AuthorizedClientApi, AuthorizedClientContext};

// 1. 创建底层 api 并设置回调
let mut api = AuthorizedClientApi::new(SERVER_URL)?;
api.set_token_refresh_callback(Arc::new(MyRefreshCallback {
    login_client: Arc::new(login_client),
}));

// 2. 用此 api 创建业务客户端
// 注意：标准客户端构造函数内部会创建新的 api，
// 如需自定义 api 需要在客户端创建后通过其他方式注入
```

> SDK 使用 `Mutex` 防止并发刷新，同一时间只有一个刷新请求。

## 自定义 HTTP 客户端

如果需要配置代理、自定义超时或 TLS：

```rust
use crab_serverapi::base::AuthorizedClientApi;

let http_client = reqwest::Client::builder()
    .timeout(std::time::Duration::from_secs(60))
    .proxy(reqwest::Proxy::all("http://proxy.local:8080")?)
    .build()?;

let api = AuthorizedClientApi::with_client(SERVER_URL, http_client);
```

> SDK 默认创建信任所有证书的客户端（`danger_accept_invalid_certs(true)`），超时 120 秒。

## 统一响应格式

所有 API 返回遵循信封格式，SDK 自动解析：

```json
{ "code": 0, "message": "OK", "data": { ... } }
```

- `code == 0` 或 `200` → 成功，提取 `data`
- 其他 → 返回 `ServerApiError::Business { code, message }`

网关接口（对话/检索/嵌入）返回原始 JSON，不走信封解析。

## 常见问题

### Q: 报 `Validation("缺少 token")` 错误？

授权接口调用前 SDK 会校验 `context.token` 非空。检查是否正确构建了上下文。

### Q: 报 `Validation("缺少 clientId")` 错误？

网关接口需要 `client_id`。确认登录返回的 `client_id` 已设置到上下文。

### Q: 刷新 Token 后如何更新上下文？

SDK 当前版本在 401 刷新后会返回特定错误提示，需要上层重新构建请求并使用更新后的 token。建议在应用层管理 token 更新逻辑。
