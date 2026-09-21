//! 应用通知 Tauri 命令（基于 crab-serverapi `notification` 模块）
//!
//! 通知由服务端管理端配置，客户端启动时拉取当前用户未读通知弹窗展示：
//! - `sticky` 固定通知：常驻展示给全部用户（如产品介绍），不受已读影响，按产品编码检索；
//! - `all` 全部用户广播 / `selected` 选定用户定向：展示后标记已读，下次不再返回。
//!
//! 固定通知统一按本产品编码（`PRODUCT_CODE`）检索，服务端仅返回该产品的固定通知。
//!
//! 两条命令均按 plugin_client_check 的优雅降级模式处理异常：
//! 未配置服务端 / 未登录 / 网络失败时记 warn 日志并返回空结果，不在启动时打扰用户
//! （已读标记幂等且自愈，下次拉取未读会重新返回未标记成功的通知）。

use crab_serverapi::notification::{NotificationClient, NotificationReadRequest};
use crab_serverapi::AuthorizedClientContext;
use serde::Serialize;
use tauri::State;

use crate::config::AppState;
use crate::error::{AppError, Res};

/// 每次拉取的固定通知（sticky）条数上限（服务端随机轮换抽取）
pub const STICKY_LOAD_LIMIT: u32 = 3;

/// 通知项 VO（serde camelCase，与前端 NotificationItem 一致）
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct NotificationVo {
    /// 通知 ID
    pub id: String,
    /// 通知内容（文本）
    pub content: String,
    /// 通知图片（带时效的签名临时地址，实时获取后立即展示，不要缓存复用）
    pub image_urls: Vec<String>,
    /// 目标类型：`all` 全部用户广播 / `selected` 选定用户定向 / `sticky` 固定通知
    pub target_type: String,
    /// 创建时间
    pub created_at: Option<String>,
}

/// 构建通知客户端（仅需 serverurl + serverAuthToken，未就绪时返回 None）
async fn build_notification_client(
    state: &State<'_, AppState>,
) -> Option<(NotificationClient, AuthorizedClientContext)> {
    let server_url = state.get_config_value("serverurl").await.unwrap_or_default();
    let token = state.get_config_value("serverAuthToken").await.unwrap_or_default();
    if server_url.trim().is_empty() {
        tracing::warn!("服务端地址未配置，通知拉取跳过");
        return None;
    }
    if token.trim().is_empty() {
        tracing::warn!("未登录服务端账号，通知拉取跳过");
        return None;
    }
    let client = match NotificationClient::new(server_url) {
        Ok(client) => client,
        Err(e) => {
            tracing::warn!(error = %e, "创建通知客户端失败，通知拉取跳过");
            return None;
        }
    };
    let context = AuthorizedClientContext::new()
        .with_token(&token)
        .with_product_code(crate::updater::PRODUCT_CODE)
        .with_product_version(crate::updater::PRODUCT_VERSION);
    Some((client, context))
}

/// 查询当前用户的未读通知（固定通知按产品编码检索，随机轮换 `stickyLimit` 条，默认 3）
#[tauri::command(rename_all = "camelCase")]
pub async fn notification_unread(
    state: State<'_, AppState>,
    sticky_limit: Option<u32>,
) -> Result<Res<Vec<NotificationVo>>, AppError> {
    let Some((client, context)) = build_notification_client(&state).await else {
        return Ok(Res::ok(Vec::new()));
    };
    let items = match client
        .unread_by_product(
            &context,
            crate::updater::PRODUCT_CODE,
            Some(sticky_limit.unwrap_or(STICKY_LOAD_LIMIT)),
        )
        .await
    {
        Ok(items) => items,
        Err(e) => {
            tracing::warn!(error = %e, "查询未读通知失败，按无通知处理");
            return Ok(Res::ok(Vec::new()));
        }
    };
    Ok(Res::ok(
        items
            .into_iter()
            .map(|item| {
                // 先解析图片列表再移动其余字段（image_urls 需整体借用 item）
                let image_urls = item.image_urls();
                NotificationVo {
                    id: item.id.unwrap_or_default(),
                    content: item.content.unwrap_or_default(),
                    image_urls,
                    target_type: item.target_type.unwrap_or_default(),
                    created_at: item.created_at,
                }
            })
            .collect(),
    ))
}

/// 批量标记通知已读（幂等，服务端自动忽略不存在/非本人可见/已读的通知）
///
/// 后台静默执行：失败仅记 warn 不报错，未标记成功的通知下次拉取时仍会返回。
#[tauri::command(rename_all = "camelCase")]
pub async fn notification_mark_read(
    state: State<'_, AppState>,
    ids: Vec<String>,
) -> Result<Res<()>, AppError> {
    let valid_ids: Vec<String> = ids.into_iter().filter(|id| !id.trim().is_empty()).collect();
    if valid_ids.is_empty() {
        return Ok(Res::ok(()));
    }
    let Some((client, context)) = build_notification_client(&state).await else {
        return Ok(Res::ok(()));
    };
    if let Err(e) = client
        .mark_read(&context, &NotificationReadRequest::of(valid_ids))
        .await
    {
        tracing::warn!(error = %e, "标记通知已读失败，下次拉取未读时会重新返回");
    }
    Ok(Res::ok(()))
}
