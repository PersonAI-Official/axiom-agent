# 技能：实时音频转写接入

> 源文件：`src/audio.rs`

## 你将学会

- 建立 WebSocket 连接到音频转写服务
- 发送开始指令和音频数据
- 通过监听器接收实时转写结果
- 正常停止和关闭连接

## 前置条件

- 已完成 [auth.md](auth.md) 登录，持有完整的网关授权上下文（`token` + `client_id` + `public_key`）
- 音频数据需要提前编码为 Base64 字符串

## 接入步骤

### 第一步：实现事件监听器

创建一个结构体实现 `AudioTranscriptionListener` trait，按需覆盖回调方法：

```rust
use crab_serverapi::audio::AudioTranscriptionListener;

struct MyTranscriptionListener;

#[async_trait::async_trait]
impl AudioTranscriptionListener for MyTranscriptionListener {
    async fn on_connected(&self) {
        println!("已连接服务端");
    }

    async fn on_started(&self, _msg: serde_json::Value) {
        println!("转写已开始");
    }

    async fn on_realtime_event(&self, event: serde_json::Value) {
        // 实时转写结果在这里
        if let Some(text) = event.get("text").and_then(|t| t.as_str()) {
            println!("转写: {}", text);
        }
    }

    async fn on_error(&self, message: &str, _payload: serde_json::Value) {
        eprintln!("错误: {}", message);
    }

    async fn on_closed(&self, code: u16, reason: &str) {
        println!("连接关闭: {} {}", code, reason);
    }
}
```

所有方法都有默认空实现，只需覆盖你关心的回调。

### 第二步：建立 WebSocket 连接

```rust
use crab_serverapi::audio::AudioTranscriptionsClient;

let client = AudioTranscriptionsClient::new(SERVER_URL)?;
let mut session = client.connect(&context).await?;
// 连接后 session 可用于发送指令和接收事件
```

### 第三步：发送开始指令

```rust
session.start(
    "zh",              // 源语言
    None,              // 目标语言（None 表示不翻译）
    None,              // 提示词（可选，帮助模型理解上下文）
    true,              // 启用 VAD（语音活动检测）
    None,              // 延迟（可选）
).await?;
```

### 第四步：发送音频数据

将音频分块编码为 Base64 后发送：

```rust
use base64::Engine;

let audio_chunk = std::fs::read("audio_chunk.pcm")?;
let base64_audio = base64::engine::general_purpose::STANDARD.encode(&audio_chunk);

session.send_audio(&base64_audio).await?;
```

> 实际使用中，你应该在录音循环中持续读取音频块并发送。

### 第五步：提交并停止

```rust
session.commit().await?;  // 提交当前音频段
session.stop().await?;    // 停止转写
```

### 第六步：监听事件

```rust
session.listen(&MyTranscriptionListener).await?;
// 阻塞直到连接关闭
```

## 完整示例：录音转写

```rust
use crab_serverapi::audio::{AudioTranscriptionsClient, AudioTranscriptionListener};
use base64::Engine;

struct Listener;
#[async_trait::async_trait]
impl AudioTranscriptionListener for Listener {
    async fn on_connected(&self) { println!("已连接"); }
    async fn on_realtime_event(&self, event: serde_json::Value) {
        if let Some(text) = event.get("text").and_then(|t| t.as_str()) {
            print!("{}", text);
            std::io::Write::flush(&mut std::io::stdout()).ok();
        }
    }
    async fn on_error(&self, msg: &str, _: serde_json::Value) {
        eprintln!("\n错误: {}", msg);
    }
}

async fn transcribe(context: &crab_serverapi::base::AuthorizedClientContext, server_url: &str) -> anyhow::Result<()> {
    let client = AudioTranscriptionsClient::new(server_url)?;
    let mut session = client.connect(context).await?;

    // 开始
    session.start("zh", None, None, true, None).await?;

    // 模拟发送音频块（实际应从麦克风读取）
    for chunk in audio_chunks {
        let b64 = base64::engine::general_purpose::STANDARD.encode(chunk);
        session.send_audio(&b64).await?;
    }

    // 提交停止
    session.commit().await?;
    session.stop().await?;

    // 接收剩余结果
    session.listen(&Listener).await?;
    Ok(())
}
```

## 常见问题

### Q: 音频格式有什么要求？

由服务端决定，通常为 PCM 16kHz 16-bit 单声道。具体格式参考服务端文档。

### Q: `listen` 会阻塞吗？

是的，`listen` 会阻塞当前任务直到 WebSocket 关闭。建议在独立的 `tokio::spawn` 任务中运行，或者与发送逻辑使用不同的 channel 协调。

### Q: 所有发送的消息都会被加密吗？

是的，`send_encrypted` 会自动使用 `public_key` 加密消息。`start`、`send_audio`、`commit`、`stop` 内部都调用了 `send_encrypted`。
