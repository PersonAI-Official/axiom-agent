//! 飞书卡片流式回复管理
//!
//! 对应 Java: `FeishuSendMsgClient` 中的卡片流式回复逻辑：
//! 占位卡片 -> 批量更新 -> 关闭流式

use crate::Result;

use super::FeishuChannel;

/// 飞书卡片 JSON 模板
///
/// 对应 Java: `FeishuSendMsgClient.FEISHU_CARD_JSON_TEMPLATE`
pub const FEISHU_CARD_TEMPLATE: &str = r#"{
    "type": "raw",
    "data": {
        "type": "card",
        "elements": [{
            "tag": "markdown",
            "content": "思考中...",
            "text_align": "left",
            "text_size": "normal"
        }],
        "header": {
            "title": { "content": "Axiom-Agent", "tag": "plain_text" }
        },
        "streaming_mode": true,
        "config": { "update_multi": true }
    }
}"#;

/// 流式卡片管理器
pub struct CardStream {
    /// 卡片 ID
    card_id: String,
    /// 当前已发送的行数
    sent_lines: usize,
    /// 完整内容
    full_content: String,
}

impl CardStream {
    /// 创建新的流式卡片
    pub async fn create(channel: &FeishuChannel, chat_id: &str) -> Result<Self> {
    let card_id = create_streaming_card_inner(channel, chat_id).await?;
        Ok(Self {
            card_id,
            sent_lines: 0,
            full_content: String::new(),
        })
    }

    /// 追加内容并按 3 行一批更新卡片
    pub async fn append_and_flush(
        &mut self,
        channel: &FeishuChannel,
        chunk: &str,
    ) -> Result<()> {
        self.full_content.push_str(chunk);

        let lines: Vec<&str> = self.full_content.lines().collect();
        let new_lines = &lines[self.sent_lines..];

        // 每 3 行一批更新
        for batch in new_lines.chunks(3) {
            let batch_content = lines[..self.sent_lines + batch.len()].join("\n");
            update_card_content_inner(channel, &self.card_id, &batch_content).await?;
            self.sent_lines += batch.len();
        }

        Ok(())
    }

    /// 发送完整内容并关闭流式
    pub async fn finish(&self, channel: &FeishuChannel) -> Result<()> {
        // 更新为完整内容
        update_card_content_inner(channel, &self.card_id, &self.full_content).await?;
        // 关闭流式
        close_card_inner(channel, &self.card_id).await?;
        Ok(())
    }

    /// 获取卡片 ID
    pub fn card_id(&self) -> &str {
        &self.card_id
    }
}

/// 创建流式占位卡片
async fn create_streaming_card_inner(
    channel: &FeishuChannel,
    chat_id: &str,
) -> Result<String> {
    let token = channel.get_tenant_access_token().await?;

    // 创建卡片
    let card_url = "https://open.feishu.cn/open-apis/cardkit/v1/cards";
    let card_body: serde_json::Value = serde_json::from_str(FEISHU_CARD_TEMPLATE)?;

    let resp: serde_json::Value = channel
        .http()
        .post(card_url)
        .header("Authorization", format!("Bearer {}", token))
        .json(&card_body)
        .send()
        .await
        .map_err(|e| crate::ChannelError::Other(format!("创建飞书卡片失败: {e}")))?
        .json()
        .await
        .map_err(|e| crate::ChannelError::Other(format!("解析飞书卡片响应失败: {e}")))?;

    let card_id = resp
        .get("data")
        .and_then(|d| d.get("card_id"))
        .and_then(|v| v.as_str())
        .ok_or_else(|| crate::ChannelError::Other("未获取到 card_id".into()))?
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
        .map_err(|e| crate::ChannelError::Other(format!("回复飞书卡片消息失败: {e}")))?;

    Ok(card_id)
}

/// 更新卡片内容
async fn update_card_content_inner(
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
        "element": { "tag": "markdown" }
    });

    channel
        .http()
        .patch(&url)
        .header("Authorization", format!("Bearer {}", token))
        .json(&body)
        .send()
        .await
        .map_err(|e| crate::ChannelError::Other(format!("更新飞书卡片内容失败: {e}")))?;

    Ok(())
}

/// 关闭卡片流式状态
async fn close_card_inner(channel: &FeishuChannel, card_id: &str) -> Result<()> {
    let token = channel.get_tenant_access_token().await?;

    let url = format!(
        "https://open.feishu.cn/open-apis/cardkit/v1/cards/{}/settings",
        card_id
    );

    let body = serde_json::json!({ "streaming_mode": false });

    channel
        .http()
        .patch(&url)
        .header("Authorization", format!("Bearer {}", token))
        .json(&body)
        .send()
        .await
        .map_err(|e| crate::ChannelError::Other(format!("关闭飞书卡片流式失败: {e}")))?;

    Ok(())
}
