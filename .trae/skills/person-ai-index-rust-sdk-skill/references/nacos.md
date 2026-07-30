# 技能：Nacos 服务注册接入

> 源文件：`src/nacos.rs`

## 你将学会

- 将你的服务注册到 Nacos
- 启动心跳保活
- 优雅注销服务

## 前置条件

- 有可访问的 Nacos 服务端（默认 `http://127.0.0.1:8848`）
- 此模块独立于 Person-AI 认证体系，**不需要** `AuthorizedClientContext`

## 何时使用

当你的业务系统需要被其他服务发现时（微服务架构），使用此模块注册到 Nacos。如果你的系统只是作为客户端调用 Person-AI，**不需要**此模块。

## 接入步骤

### 第一步：配置并创建客户端

```rust
use crab_serverapi::nacos::{NacosClient, NacosConfig};

let config = NacosConfig {
    base_url: "http://nacos.internal:8848".to_string(),
    namespace: "production".to_string(),
    service_name: "my-service".to_string(),
    ip: "192.168.1.100".to_string(),
    port: 8080,
    ..Default::default()
};

let client = NacosClient::new(config);
```

### 第二步：注册服务

```rust
client.register().await?;
println!("已注册到 Nacos");
```

注册为**临时实例**（`ephemeral=true`），需要定期心跳。

### 第三步：启动心跳

```rust
client.start_heartbeat();
// 后台每 5 秒发送一次心跳，不会阻塞
```

### 第四步：优雅注销

```rust
// 应用退出时
client.stop_heartbeat().await;
client.deregister().await?;
println!("已从 Nacos 注销");
```

## 完整示例：服务启动时注册，退出时注销

```rust
use crab_serverapi::nacos::{NacosClient, NacosConfig};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = NacosConfig {
        base_url: "http://127.0.0.1:8848".to_string(),
        service_name: "my-service".to_string(),
        ip: "192.168.1.100".to_string(),
        port: 8080,
        metadata: vec![("version".to_string(), "1.0.0".to_string())],
        ..Default::default()
    };

    let client = NacosClient::new(config);

    // 注册
    client.register().await?;

    // 心跳
    client.start_heartbeat();

    // 模拟服务运行
    println!("服务运行中，按 Ctrl+C 退出");
    tokio::signal::ctrl_c().await?;

    // 优雅退出
    client.stop_heartbeat().await;
    client.deregister().await?;
    println!("已注销");

    Ok(())
}
```

## 常见问题

### Q: 心跳间隔是多少？

固定 5 秒，不可配置。Nacos 临时实例默认 15 秒无心跳则标记为不健康，30 秒则摘除。

### Q: `metadata` 格式是什么？

`Vec<(String, String)>`，SDK 会序列化为 `key1:val1,key2:val2` 格式传给 Nacos。

### Q: 返回类型为什么是 `Result<(), String>` 而不是 `ServerApiError`？

Nacos 模块独立于 Person-AI 的错误体系，使用简单的 `String` 错误信息，方便独立使用。
