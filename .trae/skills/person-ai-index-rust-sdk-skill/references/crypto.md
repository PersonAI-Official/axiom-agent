# 技能：理解与使用混合加密

> 源文件：`src/crypto.rs`

## 你将学会

- 理解 SDK 的混合加密协议
- 何时需要关注加密、何时由 SDK 自动处理
- 手动加密/解密（用于调试或自定义场景）

## 什么时候需要关注加密？

**大多数情况下你不需要手动处理加密。** 网关客户端（对话补全、检索、向量嵌入）和音频转写客户端会在内部自动调用加密器。

| 场景 | 需要手动加密吗 |
| --- | --- |
| 对话补全 `ChatCompletionsClient::create` | 不需要，SDK 自动加密 |
| 检索 `SearchClient::search` | 不需要，SDK 自动加密 |
| 向量嵌入 `EmbeddingsClient::create` | 不需要，SDK 自动加密 |
| 音频转写 `session.send_audio` | 不需要，SDK 自动加密 |
| 自定义 WebSocket 消息 | 需要调用 `encrypt` |
| 调试 / 验证服务端解密 | 需要调用 `decrypt` |

## 加密协议说明

```
明文 JSON
  │
  ├── 1. 生成随机 32 字节 AES-256 密钥
  ├── 2. 生成随机 12 字节 IV
  ├── 3. AES-256-GCM 加密明文 → ciphertext
  ├── 4. RSA-OAEP-SHA256 加密 AES 密钥 → encrypted_key
  │
  └── 输出 ClientEncryptedEnvelope { encrypted_key, iv, ciphertext } (Base64)
```

- **RSA**: OAEP 填充，SHA-256 哈希 + SHA-1 MGF，密钥长度 2048 位
- **AES**: AES-256-GCM，12 字节 IV，认证加密

公钥来自登录返回的 `AuthorizedClientContext.public_key`，是 X.509 PEM 格式。

## 手动加密（自定义场景）

如果你需要自行构造加密请求（例如发送自定义 WebSocket 消息）：

```rust
use crab_serverapi::crypto::ClientEnvelopeEncryptor;

// 方式 1：使用授权上下文中的公钥
let envelope = ClientEnvelopeEncryptor::encrypt_with_context(&context, raw_json)?;

// 方式 2：直接传入公钥 PEM 字符串
let envelope = ClientEnvelopeEncryptor::encrypt(&public_key_pem, raw_json)?;
```

`envelope` 可序列化为 JSON 后发送：

```rust
let json = serde_json::to_string(&envelope)?;
ws_stream.send(Message::Text(json.into())).await?;
```

## 解密（仅用于测试/调试）

SDK 包含解密能力，主要用于验证加密是否正确。实际服务端解密在服务端完成。

```rust
use crab_serverapi::crypto::{ClientEnvelopeEncryptor, ClientCrypto};

// 加密
let envelope = ClientEnvelopeEncryptor::encrypt(&public_key_pem, r#"{"hello":"world"}"#)?;

// 解密
let plaintext = ClientCrypto::decrypt_to_string(
    &private_key_pem,
    &envelope.encrypted_key,
    &envelope.iv,
    &envelope.ciphertext,
)?;

assert_eq!(plaintext, r#"{"hello":"world"}"#);
```

## 常见问题

### Q: 服务端返回 `DecryptFailed` 错误？

表示本地 `public_key` 与服务端存储的密钥对不匹配。原因通常是：
- Token 过期后重新登录但未更新 `public_key`
- 多设备使用同一个 `client_id` 导致密钥被覆盖

**解决方案**：重新登录，使用新的凭证构建 `AuthorizedClientContext`。

### Q: 公钥格式是什么？

X.509 SubjectPublicKeyInfo PEM 格式：
```
-----BEGIN PUBLIC KEY-----
MIIBIjANBgkqhkiG9w0BAQE...
-----END PUBLIC KEY-----
```

登录时服务端返回，无需自行生成。

### Q: 每次加密的密钥和 IV 会重复吗？

不会。AES 密钥和 IV 均使用 `rand::thread_rng()` 生成随机数，每次调用都是全新的。
