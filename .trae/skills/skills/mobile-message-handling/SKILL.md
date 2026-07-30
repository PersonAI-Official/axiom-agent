---
name: mobile-message-handling
description: 指导业务系统服务端在收到 Person-AI 移动端发来的消息后如何正确返回响应。覆盖 REST 接口响应与 WebSocket 消息应答的完整规则：每条入站消息对应的出站消息、字段结构、配对规则、错误码与事件流推送。
---

# 移动端消息应答指南

本 Skill 面向业务系统服务端开发者：当服务端收到 Person-AI 移动端发来的消息（REST 请求或 WebSocket 帧）时，应按什么格式、什么规则返回什么内容。

通用约定：

- REST 响应统一信封 `{ code, message, data }`，`code` 为 `0` 或 `200` 表示成功，其余为失败；`data` 内字段一律 snake_case。
- WebSocket 帧为 JSON 文本，每条消息必含 `type` 字段。
- 请求/响应配对：入站消息带 `reqId` 的，响应原样带回；`chat.send` 用 `clientMsgId` 配对。出错一律返回 `error` 消息并带上对应的 `reqId` 或 `clientMsgId`。

## 一、REST 请求的应答

### 1.1 密码登录 `POST /api/v1/auth/client-sessions/password-login`

收到 `{ account, password, client_name, os_type }`（`os_type` ∈ `ios`/`android`/`h5`）。

校验通过后返回：

```json
{
  "code": 0,
  "message": "ok",
  "data": {
    "client_id": "c_xxx",
    "token": "jwt...",
    "refresh_token": "rt...",
    "public_key": "..."
  }
}
```

规则：

- `client_id`、`token`、`refresh_token` 三者缺一不可，缺任何一个移动端按登录失败处理。
- `token` 必须是 JWT，且 payload 中含 `sub` 声明（用户 ID），移动端会解析它用于 WebSocket 路由。
- 校验失败返回非 0/200 的 `code` 并在 `message` 中给出原因。

### 1.2 图形验证码 `GET /api/v1/auth/captcha`

无入参。返回：

```json
{ "code": 0, "data": { "captcha_id": "cap_xxx", "image": "data:image/png;base64,...", "expires_in": 120 } }
```

`image` 为可直接展示的图片（data URL）；`expires_in` 单位秒。`captcha_id` 与 `image` 均必填。

### 1.3 发送短信验证码 `POST /api/v1/auth/otp/sms/send`

收到 `{ phone, scene: "login", captcha_id, captcha_answer }`。先校验图形验证码，成功则发送短信并返回 `{ code: 0, data: {} }`；图形验证码错误返回失败信封。

### 1.4 短信验证码登录 `POST /api/v1/auth/client-sessions/sms-login`

收到 `{ phone, code, client_name, os_type }`。应答规则与 1.1 完全相同。

### 1.5 Token 刷新 `POST /api/v1/auth/token/refresh`

收到 `{ refresh_token }`。返回：

```json
{ "code": 0, "data": { "token": "new-jwt...", "expires_in": 7200, "refresh_token": "rt..." } }
```

规则：

- 触发时机：WebSocket 鉴权失败（`unauthorized`）后，移动端会自动调本接口换新 token 再重连。
- `token` 必填。`refresh_token` 也失效时**必须返回失败**——移动端收到失败后会停止重连、回到登录页；若错误地返回成功，移动端会带着无效 token 反复重连。

### 1.6 版本检查（App 端更新）

`GET /api/v1/versions/latest`（需 `Authorization: Bearer {token}`）：

```json
{
  "code": 0,
  "data": {
    "id": "v_id",
    "version_number": "1.1.0",
    "release_date": "2026-07-30",
    "packages": [{ "id": "pkg_id", "os_type": 420, "download_url": "...", "file_name": "app.apk" }]
  }
}
```

- 无可用版本时返回 **HTTP 404**（移动端视为"已是最新"，不是错误）。
- `os_type` 编码：Android arm=410、arm64=420、x64=430；iOS arm64=510。`packages` 中缺少当前平台的包时移动端会提示"当前平台暂无更新包"。

`GET /api/v1/versions/{versionId}/download?os_type={code}`：返回 `{ code: 0, data: { "download_url": "..." } }`。`download_url` 必须是**临时签名地址**，实时生成、立即使用；每次成功调用计为一次下载。

## 二、WebSocket 消息的应答

### 2.1 `auth` → `auth.ok` 或 `error`

连接建立后 5 秒内收到首帧：

```json
{ "type": "auth", "token": "jwt...", "clientId": "c_xxx" }
```

- 校验通过：回复 `{ "type": "auth.ok", "clientId": "c_xxx" }`，之后该连接进入已认证状态。
- 校验失败：先回复 `{ "type": "error", "code": "unauthorized", "message": "..." }`，**随后关闭连接**。移动端收到后会尝试刷新 token 再重连。
- 超时未收到 auth 帧也应关闭连接。

### 2.2 `ping` → `pong`

收到 `{ "type": "ping" }`（移动端每 30s 一次），必须回复 `{ "type": "pong" }`。移动端 90s 收不到任何消息即判定连接死亡并重连。

### 2.3 `clients.list` → `clients.list.result`

收到 `{ "type": "clients.list", "reqId": "..." }`。返回当前账号下的设备列表：

```json
{
  "type": "clients.list.result",
  "reqId": "（原样带回）",
  "clients": [{ "clientId": "c_xxx", "deviceName": "我的电脑", "online": true }]
}
```

### 2.4 `workspaces.list` → `workspaces.list.result`

收到 `{ "type": "workspaces.list", "reqId", "clientId", "agentId? }`。返回指定设备的工作区列表：

```json
{
  "type": "workspaces.list.result",
  "reqId": "（原样带回）",
  "workspaces": [{ "workspaceId": "w_1", "name": "默认工作区", "agentId": "a_1", "agentName": "主智能体" }]
}
```

### 2.5 `quests.list` → `quests.list.result`

收到 `{ "type": "quests.list", "reqId", "clientId", "agentId?", "workspaceId?", "limit?", "before?" }`。返回任务（会话）列表，`before` 为翻页游标（返回早于该值的数据）：

```json
{
  "type": "quests.list.result",
  "reqId": "（原样带回）",
  "quests": [
    {
      "questId": "q_1",
      "title": "帮我分析日志",
      "status": "finished",
      "workspaceId": "w_1",
      "createdAt": "2026-07-30T01:00:00Z",
      "updatedAt": "2026-07-30T01:05:00Z"
    }
  ]
}
```

`status` 取值固定为 `running` / `finished` / `error` / `cancelled`。

### 2.6 `chat.send` → `chat.send.result` + `chat.event` 事件流

收到：

```json
{ "type": "chat.send", "clientMsgId": "msg_xxx", "clientId": "c_xxx", "agentId": "a_1", "content": "用户输入", "workspaceId": "w_1", "questId": "q_1?" }
```

无 `questId` 表示开启新任务，有 `questId` 表示在已有任务中继续对话。

第一步——立即应答受理结果：

```json
{ "type": "chat.send.result", "clientMsgId": "（原样带回）", "questId": "q_1", "status": "running" }
```

`questId` 由服务端（或桌面端智能体）确定并返回，后续该任务的所有事件都以此 `questId` 归属。

第二步——持续推送 AGUI 事件，每条一个 `chat.event` 帧：

```json
{ "type": "chat.event", "questId": "q_1", "seq": 12, "event": { "type": "TEXT_MESSAGE_CHUNK", "delta": "..." } }
```

- `seq` 按 quest 单调递增，移动端用它排序和去重，**必须保证同一 quest 内 seq 严格递增**。
- `event` 的结构见第三节。

异常应答：

- 目标桌面端离线、无法投递：`{ "type": "error", "code": "agentOffline", "message": "...", "clientMsgId": "msg_xxx" }`，**不要挂起不回复**。
- 内容非法：`invalidContent`；消息格式非法：`invalidMessage`；触发限流：`rateLimited`。均带回 `clientMsgId`。

### 2.7 `chat.confirm` / `chat.askUser.answer` / `chat.cancel` → 转发，无直接应答

这三条是用户对进行中任务的操作，服务端**不需要直接回复结果消息**，转发给对应的桌面端智能体即可。操作的结果通过后续 `chat.event` 事件流体现（如任务继续、任务取消）。

- `chat.confirm`：`{ clientId, questId, toolCallId, confirmed }`——用户同意/拒绝一次工具权限请求（对应事件 `CUSTOM/TOOL_PERMISSION_REQUEST`）。
- `chat.askUser.answer`：`{ clientId, questId, agentId, workspaceId?, answers: [{ toolCallId, answer }] }`——用户回答了智能体的提问（对应挂起事件 `CUSTOM/RUN_SUSPENDED`）。
- `chat.cancel`：`{ clientId, questId }`——用户取消任务。

### 2.8 `quest.messages` → `quest.messages.result`

收到 `{ "type": "quest.messages", "reqId", "clientId", "agentId?", "questId", "limit?", "page?", "before?" }`，返回该任务的历史事件：

```json
{
  "type": "quest.messages.result",
  "reqId": "（原样带回）",
  "questId": "q_1",
  "messages": [
    { "eventType": "TEXT_MESSAGE_CONTENT", "payload": "{\"type\":\"TEXT_MESSAGE_CONTENT\",...}", "seq": 3 }
  ],
  "hasMore": true
}
```

规则：

- `payload` 是 AGUI 事件的 **JSON 字符串**（二次序列化），`eventType` 是事件的 type。
- `before` 为 seq 游标：只返回 `seq` 小于该值的更旧历史。移动端用游标而非 offset 翻页，避免分页漂移，服务端必须按此语义过滤。
- `seq` 尽量返回（旧版桌面端产生的事件可能缺失，移动端已做兼容）。

### 2.9 错误消息 `error` 的返回规则

任何入站消息处理失败，统一返回：

```json
{ "type": "error", "code": "invalidMessage", "message": "可读的错误描述", "reqId": "...", "clientMsgId": "..." }
```

- `code` 只能是：`unauthorized` / `agentOffline` / `invalidContent` / `invalidMessage` / `rateLimited`。
- `reqId` / `clientMsgId` 按入站消息所带的原样带回，移动端据此定位失败的请求。

## 三、AGUI 事件流（chat.event 的 event 载荷）

`chat.send` 被受理后，服务端要把桌面端智能体的执行过程以 AGUI 事件逐条推给移动端。`event.type` 为 PascalCase，每条事件可带 `timestamp`。

一次对话的典型推送顺序：

```
RUN_STARTED → MODEL_RUN_STARTED
  → REASONING_START → REASONING_MESSAGE_CHUNK* → REASONING_END   （可选，思维链）
  → TOOL_CALL_START → TOOL_CALL_CHUNK* → TOOL_CALL_END           （每个工具调用一组）
  → TEXT_MESSAGE_START → TEXT_MESSAGE_CHUNK* → TEXT_MESSAGE_END
→ MODEL_RUN_FINISHED → RUN_FINISHED（失败时为 RUN_ERROR）
```

各事件的字段要求：

| type | 必填字段 | 说明 |
|------|----------|------|
| `RUN_STARTED` / `RUN_FINISHED` | —（可带 `input`/`result`） | 任务开始/结束 |
| `RUN_ERROR` | `message`（可带 `code`） | 任务失败，事件流终止 |
| `MODEL_RUN_STARTED` / `MODEL_RUN_FINISHED` | —（可带 `result`） | 单次模型调用边界 |
| `TEXT_MESSAGE_START` | —（可带 `messageId`、`role`） | 一条回复消息开始 |
| `TEXT_MESSAGE_CHUNK` | `delta`（可带 `messageId`） | 流式增量，移动端直接追加渲染 |
| `TEXT_MESSAGE_CONTENT` | `content`（可带 `messageId`） | 全量内容（非流式场景用） |
| `TEXT_MESSAGE_END` | —（可带 `messageId`） | 一条消息结束 |
| `TOOL_CALL_START` | `toolCallId`（可带 `toolCallName`、`toolArgs`） | 工具调用开始 |
| `TOOL_CALL_CHUNK` | `toolCallId`（可带 `toolCallName`、`delta`） | 工具参数流式片段 |
| `TOOL_CALL_END` | `toolCallId`（可带 `result`、`success`） | 工具调用结束 |
| `REASONING_START` / `REASONING_END` | —（可带 `messageId`/`content`） | 思维链边界 |
| `REASONING_MESSAGE_CHUNK` | `delta`（可带 `messageId`） | 思维链增量 |
| `RAW` | — | 原始事件透传 |
| `CUSTOM` | `name`（可带 `value`） | 自定义事件 |

`CUSTOM` 事件有两个约定 `name`，推送后需要等待用户操作：

- `TOOL_PERMISSION_REQUEST`：`value` 为 `{ toolCallId, toolName?, arguments?, rawExpression? }`。推送后暂停执行，等待移动端发来 `chat.confirm`。
- `RUN_SUSPENDED`：任务挂起（如等待用户回答问题），等待移动端发来 `chat.askUser.answer`。
