# 技能：角色仓库接入

> 源文件：`src/agent_role.rs`

## 你将学会

- 按关键词和行业分页查询角色列表
- 获取角色完整详情（含角色内容）

## 前置条件

- 已完成 [auth.md](auth.md) 登录，持有 `AuthorizedClientContext`（仅需 `token`）
- 角色仓库接口使用 Bearer token 认证，**不需要** `client_id` 和 `public_key`

## 接入步骤

### 第一步：创建客户端

```rust
use crab_serverapi::agent_role::AgentRoleRepositoryClient;

let client = AgentRoleRepositoryClient::new(SERVER_URL)?;
```

### 第二步：查询角色列表

```rust
use crab_serverapi::agent_role::AgentRoleListQuery;

let query = AgentRoleListQuery {
    keyword: Some("律师".to_string()),
    industry: Some("法律".to_string()),
    ..AgentRoleListQuery::of(1, 10)
};

let result = client.list(&context, &query).await?;

for role in result.items.unwrap_or_default() {
    println!("- {:?} | 行业: {:?} | id={:?}", role.role_name, role.industry, role.id);
}
```

### 第三步：获取角色详情

```rust
let role_id = "role-uuid-xxx";
let detail = client.detail(&context, role_id).await?;

println!("角色: {:?}", detail.base.role_name);
println!("描述: {:?}", detail.base.description);
println!("下载次数: {:?}", detail.download_count);
println!("角色内容:\n{}", detail.content.unwrap_or_default());
```

`detail` 是 `AgentRoleDetail` 类型，通过 `detail.base` 访问基础字段（`AgentRoleItem`），`detail.content` 包含角色的完整 prompt 内容。

## 完整示例：按行业浏览并获取角色内容

```rust
use crab_serverapi::agent_role::{AgentRoleRepositoryClient, AgentRoleListQuery};

async fn browse_roles(context: &AuthorizedClientContext, server_url: &str) -> anyhow::Result<()> {
    let client = AgentRoleRepositoryClient::new(server_url)?;

    // 按行业查询
    let query = AgentRoleListQuery {
        industry: Some("法律".to_string()),
        ..AgentRoleListQuery::of(1, 20)
    };
    let list = client.list(context, &query).await?;

    for role in list.items.unwrap_or_default() {
        let role_id = role.id.as_ref().unwrap();
        let detail = client.detail(context, role_id).await?;
        println!("=== {:?} ===", detail.base.role_name);
        println!("{}", detail.content.as_deref().unwrap_or("(无内容)"));
    }

    Ok(())
}
```

## 常见问题

### Q: `AgentRoleDetail` 和 `AgentRoleItem` 的关系？

`AgentRoleDetail` 通过 `#[serde(flatten)]` 继承了 `AgentRoleItem` 的所有字段，并额外包含 `content`（角色内容）和 `download_count`。访问基础字段用 `detail.base.xxx`。

### Q: 行业参数有哪些可选值？

由服务端数据决定，常见值如"法律"、"医疗"、"教育"等。传 `None` 则不按行业筛选。
