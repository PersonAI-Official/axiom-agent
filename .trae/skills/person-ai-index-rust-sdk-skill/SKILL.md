---
name: person-ai-index-rust-sdk
description: 指导业务系统开发者引入并使用 crab-serverapi SDK，接入 Person-AI 平台的登录认证、AI 对话、技能市场、多智能体仓库、角色仓库、皮肤市场、图片生成、实时音频转写、消息中继、版本更新等服务端 API。
---

# Skills 技能接入指南

本目录是面向**业务系统开发者**的实战接入指南，指导你如何在自己的项目中引入并使用 `crab-serverapi` SDK。

每份指南围绕一个业务场景展开，包含前置条件、接入步骤、完整代码示例和常见问题。所有指南文档位于 [references/](references/) 目录。

## 接入流程总览

```
业务系统接入 Person-AI 的典型路径：

1. 引入 SDK 依赖 (Cargo.toml)
2. 登录认证，获取 AuthorizedClientContext (auth)
3. 按业务需求选择客户端调用：
   ├── AI 对话 / 检索 / 向量嵌入  → gateway
   ├── 技能市场                   → skill
   ├── 多智能体仓库               → repository
   ├── 角色仓库                   → agent_role
   ├── 皮肤市场                   → skin
   ├── 图片生成                   → multimedia
   ├── 实时音频转写               → audio
   ├── 手机远程对话               → relay
   └── 检查更新 / 安装包下载      → version
```

## 技能指南索引

| 指南 | 你将学会 | 适用场景 |
| --- | --- | --- |
| [references/auth.md](references/auth.md) | 密码登录、扫码登录、Token 自动刷新 | 所有业务接入的第一步 |
| [references/gateway.md](references/gateway.md) | 非流式/流式对话、网络检索、向量嵌入 | AI 对话、知识检索 |
| [references/repository.md](references/repository.md) | 上传/下载多智能体配置 | 多智能体分发 |
| [references/agent-role.md](references/agent-role.md) | 按行业查询角色、获取角色详情 | 角色市场 |
| [references/skin.md](references/skin.md) | 浏览皮肤市场、下载皮肤包 | UI 皮肤系统 |
| [references/multimedia.md](references/multimedia.md) | 提交图片生成任务、轮询进度 | AI 图片生成 |
| [references/audio.md](references/audio.md) | 建立 WebSocket、发送音频、接收转写 | 实时语音转文字 |
| [references/relay.md](references/relay.md) | 注册设备、接收手机端任务、上行事件 | 手机远程控制桌面端 |
| [references/version.md](references/version.md) | 查询最新版本、按平台下载安装包、上报下载计数 | 客户端检查更新 |
| [references/crypto.md](references/crypto.md) | 理解混合加密协议、自定义加密 | 网关调试、安全审计 |
| [references/base.md](references/base.md) | 授权上下文管理、自定义 HTTP 客户端、401 重试 | 高级定制 |
| [references/nacos.md](references/nacos.md) | 服务注册、心跳保活 | 微服务注册发现 |

## 源码对应

| 指南 | 源文件 |
| --- | --- |
| auth.md | `src/auth.rs` |
| gateway.md | `src/gateway.rs` |
| repository.md | `src/repository.rs` |
| agent-role.md | `src/agent_role.rs` |
| skin.md | `src/skin.rs` |
| multimedia.md | `src/multimedia.rs` |
| audio.md | `src/audio.rs` |
| relay.md | `src/relay.rs` |
| version.md | `src/version.rs` |
| crypto.md | `src/crypto.rs` |
| base.md | `src/base.rs` |
| nacos.md | `src/nacos.rs` |
