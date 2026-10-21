//! 飞书消息事件处理
//!
//! 对应 Java: `FeishuSendMsgClient.handleMessageReceive(event)` +
//! `EventDispatcher.onP2MessageReceiveV1`

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use crate::{ChannelError, ChannelHandler, Result, UnifiedMessage};

use super::FeishuChannel;

// ─── 配置 ────────────────────────────────────────────────────

/// 飞书渠道配置（对应 channel 表 config JSON）
///
/// 对应 Java: `FeishuSendMsgClient` 配置键
/// `feishu_app_id`、`feishu_app_secret`、`feishu_verification_token`、
/// `feishu_encrypt_key`、`feishu_receive_id_type`、`feishu_receive_id`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeishuConfig {
    /// 飞书应用 App ID
    pub app_id: String,
    /// 飞书应用 App Secret
    pub app_secret: String,
    /// 事件校验 Token
    pub verification_token: String,
    /// 事件加密 Key
    pub encrypt_key: String,
    /// 接收者 ID 类型（默认 "chat_id"）
    pub receive_id_type: Option<String>,
    /// 接收者 ID
    pub receive_id: Option<String>,
}

// ─── 事件类型映射 ────────────────────────────────────────────

/// 飞书消息接收事件（对应 `P2MessageReceiveV1`）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct P2MessageReceiveV1 {
    /// 事件数据
    pub event: MessageReceiveEvent,
}

/// 消息接收事件体
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessageReceiveEvent {
    /// 消息信息
    pub message: MessageInfo,
    /// 发送者信息
    pub sender: SenderInfo,
}

/// 消息信息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessageInfo {
    /// 消息 ID
    pub message_id: String,
    /// 会话 ID
    pub chat_id: String,
    /// 消息内容（JSON 字符串）
    pub content: String,
    /// 消息类型
    pub msg_type: String,
}

/// 发送者信息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SenderInfo {
    /// 发送者类型（"user" / "app"）
    pub sender_type: String,
    /// 发送者 ID
    pub sender_id: SenderId,
}

/// 发送者 ID
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SenderId {
    /// Open ID
    pub open_id: String,
}

// ─── 事件处理 ────────────────────────────────────────────────

/// 飞书消息事件处理
///
/// 对应 Java: `FeishuSendMsgClient.handleMessageReceive(event)`
pub async fn handle_message_receive(
    event: &P2MessageReceiveV1,
    handler: &Arc<dyn ChannelHandler>,
    channel: &Arc<FeishuChannel>,
    agent_id: &str,
    last_chat_id: &Arc<RwLock<Option<String>>>,
    last_message_id: &Arc<RwLock<Option<String>>>,
) -> Result<()> {
    let msg = &event.event.message;
    let sender = &event.event.sender;

    // 1. 过滤应用自身发送的消息（避免回环）
    if sender.sender_type == "app" {
        return Ok(());
    }

    // 记录最近会话上下文
    *last_chat_id.write().await = Some(msg.chat_id.clone());
    *last_message_id.write().await = Some(msg.message_id.clone());

    // 2. 提取文本内容
    let content: serde_json::Value =
        serde_json::from_str(&msg.content).unwrap_or(serde_json::json!({}));
    let text = content
        .get("text")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if text.is_empty() {
        return Ok(());
    }

    // 3. 构建统一消息，交给 AI 引擎
    let unified = UnifiedMessage {
        channel_name: "feishu".into(),
        agent_id: agent_id.to_string(),
        content: text.to_string(),
        sender_id: sender.sender_id.open_id.clone(),
        // 飞书暂不透传群 ID（后续需要按群拆会话时在这里填 chat_id）
        group_id: None,
        msg_id: msg.message_id.clone(),
        files: extract_feishu_files(msg),
    };

    // 4. 先发送"思考中..."占位卡片（streaming_mode: true）
    let card_id = create_streaming_card(channel, &msg.chat_id).await?;

    // 5. AI 处理，AGUI 事件实时渲染并节流更新卡片
    let renderer = Arc::new(std::sync::Mutex::new(
        crate::event_format::EventRenderer::new(),
    ));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let flusher = {
        let channel = channel.clone();
        let card_id = card_id.clone();
        tokio::spawn(async move {
            while let Some(mut content) = rx.recv().await {
                // 合并丢弃过期快照，只发最新内容
                while let Ok(newer) = rx.try_recv() {
                    content = newer;
                }
                if content.is_empty() {
                    continue;
                }
                let _ = update_card_content(&channel, &card_id, &content).await;
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            }
        })
    };

    let sink: crate::ChannelEventSink = {
        let renderer = renderer.clone();
        Arc::new(move |event| {
            let mut r = match renderer.lock() {
                Ok(r) => r,
                Err(_) => return,
            };
            if r.on_event(&event) {
                let _ = tx.send(r.content());
            }
        })
    };

    match handler.handle_message(unified, sink).await {
        Ok(reply) => {
            flusher.abort();
            let content = {
                let r = renderer.lock().map(|r| r.content()).unwrap_or_default();
                if r.is_empty() { reply } else { r }
            };
            let content = if content.is_empty() {
                "（无回复）".to_string()
            } else {
                content
            };
            // 更新为最终内容并关闭卡片流式状态
            update_card_content(channel, &card_id, &content).await?;
            close_card(channel, &card_id).await?;
        }
        Err(e) => {
            flusher.abort();
            tracing::error!("飞书消息处理失败: {e}");
            // 更新卡片为错误信息
            update_card_content(channel, &card_id, "处理失败，请稍后重试").await?;
            close_card(channel, &card_id).await?;
        }
    }

    Ok(())
}

/// 从飞书消息中提取附件文件
fn extract_feishu_files(msg: &MessageInfo) -> Vec<crate::InboundFile> {
    let mut files = vec![];

    // 根据消息类型提取附件
    match msg.msg_type.as_str() {
        "image" => {
            let content: serde_json::Value =
                serde_json::from_str(&msg.content).unwrap_or(serde_json::json!({}));
            if let Some(image_key) = content.get("image_key").and_then(|v| v.as_str()) {
                files.push(crate::InboundFile {
                    name: image_key.to_string(),
                    url: None,
                    file_type: "image".to_string(),
                });
            }
        }
        "file" => {
            let content: serde_json::Value =
                serde_json::from_str(&msg.content).unwrap_or(serde_json::json!({}));
            if let Some(file_key) = content.get("file_key").and_then(|v| v.as_str()) {
                let file_name = content
                    .get("file_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or(file_key)
                    .to_string();
                files.push(crate::InboundFile {
                    name: file_name,
                    url: None,
                    file_type: "file".to_string(),
                });
            }
        }
        _ => {}
    }

    files
}

// ─── 卡片操作 ────────────────────────────────────────────────

/// 创建流式占位卡片（"思考中..."）
///
/// 对应 Java: `FeishuSendMsgClient.prepareReplyCard(messageId)`
async fn create_streaming_card(channel: &FeishuChannel, chat_id: &str) -> Result<String> {
    let token = channel.get_tenant_access_token().await?;

    // 创建卡片
    let card_url = "https://open.feishu.cn/open-apis/cardkit/v1/cards";
    let card_body = serde_json::json!({
        "type": "raw",
        "data": {
            "template_variable": {},
            "type": "card",
            "elements": [{
                "tag": "markdown",
                "content": "思考中...",
                "text_align": "left",
                "text_size": "normal"
            }],
            "header": {
                "title": { "content": "axiom运维智能体", "tag": "plain_text" }
            },
            "streaming_mode": true,
            "config": { "update_multi": true }
        }
    });

    let resp: serde_json::Value = channel
        .http()
        .post(card_url)
        .header("Authorization", format!("Bearer {}", token))
        .json(&card_body)
        .send()
        .await
        .map_err(|e| ChannelError::Other(format!("创建飞书卡片失败: {e}")))?
        .json()
        .await
        .map_err(|e| ChannelError::Other(format!("解析飞书卡片响应失败: {e}")))?;

    let card_id = resp
        .get("data")
        .and_then(|d| d.get("card_id"))
        .and_then(|v| v.as_str())
        .ok_or_else(|| ChannelError::Other("未获取到 card_id".into()))?
        .to_string();

    // 将卡片作为 interactive 消息回复到会话
    let reply_url = "https://open.feishu.cn/open-apis/im/v1/messages";
    let reply_body = serde_json::json!({
        "receive_id": chat_id,
        "msg_type": "interactive",
        "content": serde_json::to_string(&serde_json::json!({
            "type": "raw",
            "data": { "card_id": card_id }
        }))?,
    });

    channel
        .http()
        .post(reply_url)
        .header("Authorization", format!("Bearer {}", token))
        .query(&[("receive_id_type", "chat_id")])
        .json(&reply_body)
        .send()
        .await
        .map_err(|e| ChannelError::Other(format!("回复飞书卡片消息失败: {e}")))?;

    Ok(card_id)
}

/// 更新卡片元素内容
///
/// 对应 Java: `FeishuSendMsgClient.updateCardContent()`
async fn update_card_content(
    channel: &FeishuChannel,
    card_id: &str,
    markdown: &str,
) -> Result<()> {
    let token = channel.get_tenant_access_token().await?;

    let url = format!(
        "https://open.feishu.cn/open-apis/cardkit/v1/cards/{}/elements/markdown_1/content",
        card_id
    );

    let body = serde_json::json!({
        "content": markdown,
        "element": {
            "tag": "markdown"
        }
    });

    channel
        .http()
        .patch(&url)
        .header("Authorization", format!("Bearer {}", token))
        .json(&body)
        .send()
        .await
        .map_err(|e| ChannelError::Other(format!("更新飞书卡片内容失败: {e}")))?;

    Ok(())
}

/// 关闭卡片流式状态
///
/// 对应 Java: `FeishuSendMsgClient.closeCard()`
async fn close_card(channel: &FeishuChannel, card_id: &str) -> Result<()> {
    let token = channel.get_tenant_access_token().await?;

    let url = format!(
        "https://open.feishu.cn/open-apis/cardkit/v1/cards/{}/settings",
        card_id
    );

    let body = serde_json::json!({
        "streaming_mode": false
    });

    channel
        .http()
        .patch(&url)
        .header("Authorization", format!("Bearer {}", token))
        .json(&body)
        .send()
        .await
        .map_err(|e| ChannelError::Other(format!("关闭飞书卡片流式失败: {e}")))?;

    Ok(())
}
