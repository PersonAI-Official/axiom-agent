//! 扫码登录流程管理
//!
//! 调用 SDK `start_qr_login` + `poll_qr_login_status` + 持久化 token。

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use super::client::{WechatClientWrapper, WeixinConfig};
use crate::{ChannelError, Result};
use crab_storage::{ChannelMapper, SystemConfigMapper};

/// 扫码登录状态
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QrLoginStatus {
    Idle,
    /// 等待扫码：`qrcode` 用于轮询状态，`content` 是给用户扫描的二维码内容
    WaitingForScan { qrcode: String, content: String },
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
        *self.status.write().await = QrLoginStatus::WaitingForScan {
            qrcode: String::new(),
            content: String::new(),
        };

        // 确保有 SDK 客户端可用于扫码与后续状态轮询。
        // 注意：未登录时 wrapper 尚无客户端，这里创建的实例必须写回 wrapper，
        // 否则 poll_login_status 拿不到客户端，永远无法感知扫码结果。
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
            let login_client = wx_aibot_rust_sdk::weixin::WeixinClient::new(options)
                .map_err(|e| ChannelError::Other(format!("创建扫码客户端失败: {e}")))?;
            wrapper.set_sdk_client(login_client);
        }

        let client = wrapper
            .sdk_client()
            .ok_or_else(|| ChannelError::Other("扫码客户端未初始化".into()))?;
        let qr_result = client
            .start_qr_login()
            .await
            .map_err(|e| ChannelError::Other(format!("获取二维码失败: {e}")))?;

        // 关键：`qrcode` 才是轮询扫码状态的标识，`qrcode_img_content` 是给用户扫描的
        // 二维码内容（SDK README/示例均以 qrcode 调用 poll_qr_login_status）。
        // 之前把两者混用，导致扫码确认后状态永远查不到。
        let qr_content = qr_result
            .qrcode_img_content
            .clone()
            .filter(|s| !s.is_empty())
            .or_else(|| qr_result.qrcode.clone().filter(|s| !s.is_empty()))
            .ok_or_else(|| ChannelError::Other("未获取到二维码内容".into()))?;
        let qrcode = qr_result
            .qrcode
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                tracing::warn!(
                    "[weixin] 扫码响应缺少 qrcode 字段，回退用二维码内容轮询，可能无法感知扫码结果"
                );
                qr_content.clone()
            });

        *self.status.write().await = QrLoginStatus::WaitingForScan {
            qrcode,
            content: qr_content.clone(),
        };
        on_qr_url(&qr_content)?;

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
                QrLoginStatus::WaitingForScan { ref qrcode, .. } => {
                    let qrcode = qrcode.clone();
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

        self.persist_system_config(db, config).await;
    }

    async fn persist_system_config(
        &self,
        db: &Arc<crab_storage::DbPool>,
        config: &WeixinConfig,
    ) {
        let key = "weixinConfig";
        let mapper = crab_storage::SystemConfigMapperImpl::new(db.clone());
        let mut value: serde_json::Value = match mapper.select_by_key(key).await {
            Ok(Some(po)) => po
                .config_value
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or(serde_json::json!({})),
            _ => serde_json::json!({}),
        };
        if let Some(obj) = value.as_object_mut() {
            if let Some(token) = &config.bot_token {
                obj.insert("botToken".into(), token.as_str().into());
            }
            if let Some(account_id) = &config.account_id {
                obj.insert("accountId".into(), account_id.as_str().into());
            }
            if let Some(user_id) = &config.user_id {
                obj.insert("userId".into(), user_id.as_str().into());
            }
            if !config.base_url.is_empty() {
                obj.insert("baseUrl".into(), config.base_url.as_str().into());
            }
            if let Some(buf) = &config.get_updates_buf {
                if !buf.is_empty() {
                    obj.insert("getUpdatesBuf".into(), buf.as_str().into());
                }
            }
        }

        let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
        match mapper.select_by_key(key).await {
            Ok(Some(mut po)) => {
                po.config_value = Some(value.to_string());
                po.update_time = Some(now);
                if let Err(e) = mapper.update(&po).await {
                    tracing::error!("持久化微信配置失败: {e}");
                }
            }
            Ok(None) => {
                let po = crab_storage::SystemConfigPo {
                    id: uuid::Uuid::new_v4().to_string(),
                    config_key: key.to_string(),
                    config_value: Some(value.to_string()),
                    config_desc: Some("微信通道配置(JSON)".into()),
                    create_time: Some(now.clone()),
                    update_time: Some(now),
                };
                if let Err(e) = mapper.insert(&po).await {
                    tracing::error!("持久化微信配置失败: {e}");
                }
            }
            Err(e) => {
                tracing::error!("查询微信配置失败: {e}");
            }
        }
    }
}

impl Default for QrLoginManager {
    fn default() -> Self {
        Self::new()
    }
}
