//! 扫码登录流程管理
//!
//! 调用 SDK `start_qr_login` + `poll_qr_login_status` + 持久化 token。

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use super::client::{WechatClientWrapper, WeixinConfig};
use crate::{ChannelError, Result};
use crab_storage::ChannelMapper;

/// 扫码登录状态
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QrLoginStatus {
    Idle,
    WaitingForScan(String),
    Scanned,
    Success,
    Failed(String),
    Cancelled,
}

/// 扫码登录结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QrLoginResult {
    pub qr_url: String,
    pub session_id: String,
}

/// 扫码登录管理器
pub struct QrLoginManager {
    status: Arc<RwLock<QrLoginStatus>>,
}

impl QrLoginManager {
    pub fn new() -> Self {
        Self {
            status: Arc::new(RwLock::new(QrLoginStatus::Idle)),
        }
    }

    pub async fn status(&self) -> QrLoginStatus {
        self.status.read().await.clone()
    }

    /// 发起扫码登录，使用 SDK 的 start_qr_login
    pub async fn start_login<F>(
        &self,
        wrapper: &mut WechatClientWrapper,
        config: &WeixinConfig,
        on_qr_url: F,
    ) -> Result<()>
    where
        F: FnOnce(&str) -> Result<()>,
    {
        *self.status.write().await = QrLoginStatus::WaitingForScan(String::new());

        // 确保有 SDK 客户端可用于扫码
        if wrapper.sdk_client().is_none() {
            // 未配置协议服务地址时使用 SDK 官方默认地址（ilinkai.weixin.qq.com）
            let base_url = if config.base_url.is_empty() {
                wx_aibot_rust_sdk::weixin::WeixinClientOptions::DEFAULT_BASE_URL.to_string()
            } else {
                config.base_url.clone()
            };
            let options = wx_aibot_rust_sdk::weixin::WeixinClientOptions::builder()
                .base_url(base_url)
                .build();
            let temp_client = wx_aibot_rust_sdk::weixin::WeixinClient::new(options)
                .map_err(|e| ChannelError::Other(format!("创建扫码客户端失败: {e}")))?;

            let qr_result = temp_client
                .start_qr_login()
                .await
                .map_err(|e| ChannelError::Other(format!("获取二维码失败: {e}")))?;

            let qr_url = qr_result
                .qrcode_img_content
                .or(qr_result.qrcode)
                .ok_or_else(|| ChannelError::Other("未获取到二维码内容".into()))?;

            *self.status.write().await = QrLoginStatus::WaitingForScan(qr_url.clone());
            on_qr_url(&qr_url)?;
        } else {
            let client = wrapper.sdk_client().unwrap();
            let qr_result = client
                .start_qr_login()
                .await
                .map_err(|e| ChannelError::Other(format!("获取二维码失败: {e}")))?;

            let qr_url = qr_result
                .qrcode_img_content
                .or(qr_result.qrcode)
                .ok_or_else(|| ChannelError::Other("未获取到二维码内容".into()))?;

            *self.status.write().await = QrLoginStatus::WaitingForScan(qr_url.clone());
            on_qr_url(&qr_url)?;
        }

        Ok(())
    }

    /// 轮询扫码登录状态
    pub async fn poll_login_status(
        &self,
        wrapper: Arc<RwLock<WechatClientWrapper>>,
        config: WeixinConfig,
        db: Arc<crab_storage::DbPool>,
        agent_id: String,
    ) -> Result<()> {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;

            let current_status = self.status.read().await.clone();
            match current_status {
                QrLoginStatus::Idle
                | QrLoginStatus::Success
                | QrLoginStatus::Failed(_)
                | QrLoginStatus::Cancelled => break,
                QrLoginStatus::WaitingForScan(ref qr_url) => {
                    let qrcode = qr_url.clone();
                    if qrcode.is_empty() {
                        continue;
                    }

                    let result = {
                        let w = wrapper.read().await;
                        match w.sdk_client() {
                            Some(c) => match c.poll_qr_login_status(&qrcode).await {
                                Ok(result) => Some(result),
                                Err(e) => {
                                    tracing::warn!("轮询扫码状态失败: {e}");
                                    None
                                }
                            },
                            None => None,
                        }
                    };

                    if let Some(result) = result {
                        if result.confirmed() {
                            let token = result.bot_token.unwrap_or_default();
                            let account_id = result.ilink_bot_id.unwrap_or_default();
                            let user_id = result.ilink_user_id.unwrap_or_default();

                            if token.is_empty() {
                                *self.status.write().await =
                                    QrLoginStatus::Failed("token 为空".into());
                                break;
                            }

                            let mut new_config = config.clone();
                            new_config.bot_token = Some(token);
                            new_config.account_id = Some(account_id);
                            new_config.user_id = Some(user_id);
                            new_config.get_updates_buf = None;

                            if let Some(baseurl) = result.baseurl {
                                if !baseurl.is_empty() {
                                    new_config.base_url = baseurl;
                                }
                            }

                            self.persist_config(&db, &agent_id, &new_config).await;

                            let mut w = wrapper.write().await;
                            if let Err(e) = w.reinit(&new_config) {
                                *self.status.write().await =
                                    QrLoginStatus::Failed(e.to_string());
                                break;
                            }

                            *self.status.write().await = QrLoginStatus::Success;
                            tracing::info!("微信扫码登录成功: agent_id={}", agent_id);
                            break;
                        } else if result.expired() {
                            *self.status.write().await =
                                QrLoginStatus::Failed("二维码已过期".into());
                            break;
                        }
                    }
                }
                QrLoginStatus::Scanned => {
                    continue;
                }
            }
        }

        Ok(())
    }

    pub async fn cancel(&self) {
        *self.status.write().await = QrLoginStatus::Cancelled;
    }

    async fn persist_config(
        &self,
        db: &Arc<crab_storage::DbPool>,
        agent_id: &str,
        config: &WeixinConfig,
    ) {
        let mapper = crab_storage::ChannelMapperImpl::new(db.clone());
        match mapper
            .select_by_type("weixin")
            .await
        {
            Ok(Some(po)) => {
                let mut existing_config: serde_json::Value =
                    serde_json::from_str(po.config.as_deref().unwrap_or("{}"))
                        .unwrap_or(serde_json::json!({}));
                if let Some(obj) = existing_config.as_object_mut() {
                    if let Some(token) = &config.bot_token {
                        obj.insert("bot_token".into(), token.as_str().into());
                    }
                    if let Some(account_id) = &config.account_id {
                        obj.insert("account_id".into(), account_id.as_str().into());
                    }
                    if let Some(user_id) = &config.user_id {
                        obj.insert("user_id".into(), user_id.as_str().into());
                    }
                    obj.insert("base_url".into(), config.base_url.as_str().into());
                    if let Some(buf) = &config.get_updates_buf {
                        obj.insert("get_updates_buf".into(), buf.as_str().into());
                    }
                }

                let mut updated_po = po;
                updated_po.config = Some(existing_config.to_string());
                let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
                updated_po.update_time = Some(now);

                if let Err(e) = mapper.update(&updated_po).await {
                    tracing::error!("持久化微信配置失败: {e}");
                }
            }
            Ok(None) => {
                tracing::warn!("微信渠道记录不存在，跳过持久化: agent_id={}", agent_id);
            }
            Err(e) => {
                tracing::error!("查询微信渠道记录失败: {e}");
            }
        }
    }
}

impl Default for QrLoginManager {
    fn default() -> Self {
        Self::new()
    }
}
