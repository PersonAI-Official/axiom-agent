//! 反馈会话 Tauri 命令 — 基于 crab-serverapi `FeedbackClient` 的聊天式反馈
//!
//! 每个用户一条会话流：用户发送消息后由官方在管理端回复，用户可继续追问。
//! 未读数在拉取消息时由服务端自动清零。

use serde::Serialize;
use tauri::State;

use crab_serverapi::feedback::{
    FeedbackClient, FeedbackMessageRequest, MAX_CONTENT_LENGTH, MAX_IMAGE_LENGTH, MAX_IMAGES,
};
use crab_serverapi::AuthorizedClientContext;

use crate::config::AppState;
use crate::error::{AppError, Res};

/// 构建反馈客户端（仅需 serverurl + serverAuthToken，与远程技能仓库一致）
async fn build_feedback_client(
    state: &State<'_, AppState>,
) -> Result<(FeedbackClient, AuthorizedClientContext), AppError> {
    let server_url = state.get_config_value("serverurl").await.unwrap_or_default();
    let token = state.get_config_value("serverAuthToken").await.unwrap_or_default();
    if server_url.trim().is_empty() {
        return Err(AppError::Business("未配置服务端地址，无法使用反馈".into()));
    }
    if token.trim().is_empty() {
        return Err(AppError::Business("未登录服务端账号，无法使用反馈".into()));
    }
    let client = FeedbackClient::new(server_url)?;
    let context = AuthorizedClientContext::new()
        .with_token(&token)
        .with_product_code(crate::updater::PRODUCT_CODE)
        .with_product_version(crate::updater::PRODUCT_VERSION);
    Ok((client, context))
}

/// 反馈会话消息 VO（与 SDK FeedbackMessage 字段对齐）
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackMessageVo {
    pub id: Option<String>,
    /// 发送方类型：0=用户，1=管理员
    pub message_type: Option<i32>,
    pub content: Option<String>,
    /// 图片 base64 列表（服务端 JSON 数组文本已经 `image_list` 解析）
    pub images: Vec<String>,
    pub created_at: Option<String>,
    /// 反馈来源（仅用户消息有值）：public=官网，其余为客户端产品编码；管理员回复为空
    pub source: Option<String>,
}

impl From<crab_serverapi::feedback::FeedbackMessage> for FeedbackMessageVo {
    fn from(m: crab_serverapi::feedback::FeedbackMessage) -> Self {
        let images = m.image_list();
        Self {
            id: m.id,
            message_type: m.message_type,
            content: m.content,
            images,
            created_at: m.created_at,
            source: m.source,
        }
    }
}

/// 反馈会话消息分页 VO（第 1 页为最新一页，items 按时间升序）
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackMessagesPageVo {
    pub items: Vec<FeedbackMessageVo>,
    pub total: i64,
    /// 是否存在更早历史（递增页码加载并前插展示）
    pub has_more: bool,
}

/// 查询当前用户的未读回复数（启动/回到前台低频轮询，>0 时反馈入口显示红点）
#[tauri::command(rename_all = "camelCase")]
pub async fn feedback_unread_count(state: State<'_, AppState>) -> Result<Res<i64>, AppError> {
    let (client, context) = build_feedback_client(&state).await?;
    let count = client.unread_count(&context).await?;
    Ok(Res::ok(count))
}

/// 分页拉取当前用户的会话历史消息（查看即已读，管理员回复自动置为已读）
#[tauri::command(rename_all = "camelCase")]
pub async fn feedback_messages(
    state: State<'_, AppState>,
    page: Option<u32>,
    page_size: Option<u32>,
) -> Result<Res<FeedbackMessagesPageVo>, AppError> {
    let (client, context) = build_feedback_client(&state).await?;
    let page = page.unwrap_or(1).max(1);
    let page_size = page_size.unwrap_or(20).clamp(1, 50);
    let result = client.messages(&context, page, page_size).await?;

    let page_no = result.page.unwrap_or(page as i32) as i64;
    let size = result.page_size.unwrap_or(page_size as i32) as i64;
    let total = result.total.unwrap_or(0);
    Ok(Res::ok(FeedbackMessagesPageVo {
        has_more: page_no * size < total,
        total,
        items: result.items.unwrap_or_default().into_iter().map(Into::into).collect(),
    }))
}

/// 发送反馈会话消息，返回已保存的消息（前端直接追加到会话尾部）
#[tauri::command(rename_all = "camelCase")]
pub async fn feedback_send_message(
    state: State<'_, AppState>,
    content: String,
    images: Option<Vec<String>>,
) -> Result<Res<FeedbackMessageVo>, AppError> {
    let (client, context) = build_feedback_client(&state).await?;

    let content = content.trim().to_string();
    if content.is_empty() {
        return Err(AppError::Validation("反馈内容不能为空".into()));
    }
    if content.chars().count() > MAX_CONTENT_LENGTH {
        return Err(AppError::Validation(format!("反馈内容最长 {} 字", MAX_CONTENT_LENGTH)));
    }

    // 图片限制与 SDK 一致：最多 9 张、单张 base64 最长 50KB（超限时服务端返回 422，这里提前拦截）
    let images = images.unwrap_or_default();
    if images.len() > MAX_IMAGES {
        return Err(AppError::Validation(format!("单条消息最多 {} 张图片", MAX_IMAGES)));
    }
    for img in &images {
        if img.len() > MAX_IMAGE_LENGTH {
            return Err(AppError::Validation(format!("单张图片最大 {}KB，请压缩后重试", MAX_IMAGE_LENGTH / 1024)));
        }
    }

    let mut req = FeedbackMessageRequest::of(content);
    if !images.is_empty() {
        req = req.with_images(images);
    }
    let msg = client.send_message(&context, &req).await?;
    Ok(Res::ok(msg.into()))
}
