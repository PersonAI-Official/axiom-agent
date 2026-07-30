# 技能：消息中继接入（手机远程对话）

> 源文件：`src/relay.rs`

## 你将学会

- 桌面端建立 WebSocket 中继连接
- 注册设备与智能体
- 接收手机端下发的任务指令
- 上行执行事件与查询响应
- 心跳保活

## 前置条件

- 已完成 [auth.md](auth.md) 登录，持有 `AuthorizedClientContext`（`token` + `client_id`）
- 桌面端应用需要长期运行（后台服务）

## 业务模型

```
手机端 App  ←→  服务端  ←→  桌面端 (你的应用)
  发任务          中继           执行任务
  收回复          透传           上行事件
```

桌面端作为被动方，通过 WebSocket 长连接接收手机端的指令。

## 接入步骤

### 第一步：实现事件监听器

```rust
use crab_serverapi::relay::{RelayListener, QuestNewMessage, ChatSendMessage};

struct MyRelayListener {
    sender: tokio::sync::mpsc::Sender<String>, // 用于向 WebSocket 发送消息
}

#[async_trait::async_trait]
impl RelayListener for MyRelayListener {
    /// 收到新任务
    async fn on_quest_new(&self, msg: QuestNewMessage) {
        println!("新任务: quest={}, content={}", msg.quest_id, msg.content);
        // TODO: 执行任务逻辑...
        // 完成后上行 quest.done
        let done = crab_serverapi::relay::build_quest_done(&msg.quest_id, "succeeded", None);
        self.sender.send(done).await.ok();
    }

    /// 收到手机端聊天消息
    async fn on_chat_send(&self, msg: ChatSendMessage) {
        println!("聊天: {}", msg.content);
        // TODO: 将消息交给 AI 处理...

        // 回复收到确认
        let ack = crab_serverapi::relay::build_chat_send_result(&msg.client_msg_id, msg.quest_id.as_deref().unwrap_or(""));
        self.sender.send(ack).await.ok();
    }

    /// 收到取消任务
    async fn on_quest_cancel(&self, quest_id: String) {
        println!("取消任务: {}", quest_id);
    }

    /// 连接异常
    async fn on_failure(&self, error: String) {
        eprintln!("WebSocket 异常: {}", error);
    }
}
```

### 第二步：建立连接并注册设备

```rust
use crab_serverapi::relay::{RelayClient, build_register, split_stream, run_writer, relay_listen};

let client = RelayClient::new(SERVER_URL)?;
let stream = client.connect(&context).await?;

// 拆分读写流
let (sink, reader) = split_stream(stream);
let (tx, rx) = tokio::sync::mpsc::channel::<String>(100);
let stop_flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));

// 启动写入器（从 channel 取消息发到 WebSocket）
tokio::spawn(run_writer(sink, rx, stop_flag.clone()));

// 注册设备和智能体
tx.send(build_register("MY-PC", &[
    ("agent-001", "助手A"),
    ("agent-002", "助手B"),
])).await?;
```

### 第三步：启动心跳

```rust
use crab_serverapi::relay::build_ping;

let ping_tx = tx.clone();
tokio::spawn(async move {
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        if ping_tx.send(build_ping()).await.is_err() {
            break;
        }
    }
});
```

### 第四步：接收并处理消息

```rust
let listener = MyRelayListener { sender: tx };
relay_listen(reader, &listener).await?;
// 阻塞直到连接关闭
```

## 上行消息工具函数

SDK 提供了一组 `build_*` 函数构造出站 JSON 消息：

| 函数 | 用途 |
| --- | --- |
| `build_register(device_name, agents)` | 注册设备和智能体列表 |
| `build_chat_event(quest_id, seq, event)` | 上行对话事件（流式片段） |
| `build_chat_send_result(client_msg_id, quest_id)` | 回复 chat.send 的执行确认 |
| `build_quest_done(quest_id, status, error)` | 任务完成通知 |
| `build_ping()` | 心跳 |
| `build_workspaces_list_result(req_id, workspaces)` | 回复工作空间列表查询 |
| `build_quests_list_result(req_id, quests)` | 回复任务列表查询 |
| `build_quest_messages_result(req_id, quest_id, messages, has_more)` | 回复任务消息历史查询 |

## 完整示例：桌面端中继服务

```rust
use crab_serverapi::relay::*;
use crab_serverapi::base::AuthorizedClientContext;

struct RelayHandler {
    tx: tokio::sync::mpsc::Sender<String>,
}

#[async_trait::async_trait]
impl RelayListener for RelayHandler {
    async fn on_quest_new(&self, msg: QuestNewMessage) {
        println!("[任务] {}: {}", msg.quest_id, msg.content);

        // 模拟处理：将 chat 事件上行
        let event = serde_json::json!({"type": "text", "content": "处理中..."});
        self.tx.send(build_chat_event(&msg.quest_id, 1, &event)).await.ok();

        // 任务完成
        self.tx.send(build_quest_done(&msg.quest_id, "succeeded", None)).await.ok();
    }

    async fn on_chat_send(&self, msg: ChatSendMessage) {
        println!("[聊天] {}", msg.content);
        self.tx.send(build_chat_send_result(&msg.client_msg_id, msg.quest_id.as_deref().unwrap_or(""))).await.ok();
    }

    async fn on_pong(&self) {
        // 心跳响应，可记录存活状态
    }

    async fn on_closed(&self, code: u16, reason: String) {
        println!("[关闭] {} {}", code, reason);
    }

    async fn on_failure(&self, error: String) {
        eprintln!("[异常] {}", error);
    }
}

async fn run_relay(context: &AuthorizedClientContext, server_url: &str) -> anyhow::Result<()> {
    let client = RelayClient::new(server_url)?;
    let stream = client.connect(context).await?;
    let (sink, reader) = split_stream(stream);
    let (tx, rx) = tokio::sync::mpsc::channel(100);
    let stop_flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));

    // 写入器
    tokio::spawn(run_writer(sink, rx, stop_flag.clone()));

    // 注册
    tx.send(build_register("MY-PC", &[("agent-1", "助手")])).await?;

    // 心跳
    let ping_tx = tx.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            if ping_tx.send(build_ping()).await.is_err() { break; }
        }
    });

    // 接收循环
    relay_listen(reader, &RelayHandler { tx }).await?;
    Ok(())
}
```

## 常见问题

### Q: 连接断开怎么办？

`relay_listen` 返回后需要重新建立连接。建议用重试循环包裹：

```rust
loop {
    if let Err(e) = run_relay(&context, server_url).await {
        eprintln!("中继断开: {}, 5秒后重连", e);
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    }
}
```

### Q: 消息需要加密吗？

不需要。Relay 模块使用握手头鉴权（`Authorization` + `X-Client-Id`），消息体是明文 JSON 透传。

### Q: `seq` 字段是什么？

`build_chat_event` 中的 `seq` 是事件序号，用于排序同一任务内的多个流式片段。建议递增使用。
