//! 微信扫码登录会话管理
//!
//! 对应 Java: `WeixinClientLifecycleClient` 中的扫码登录会话管理。
//!
//! 按 `agent_id` 管理扫码登录会话，包含 `QrLoginManager` 和 `WechatClientWrapper`。

use std::collections::HashMap;
use std::sync::Arc;

use tokio::sync::{Mutex, RwLock};

use crab_channels::weixin::qr_login::{QrLoginManager, QrLoginStatus};
use crab_channels::weixin::{WechatClientWrapper, WeixinConfig};

/// 微信扫码登录会话
#[allow(dead_code)]
struct WeixinQrLoginSession {
    uuid: String,
    qr_login_manager: Arc<QrLoginManager>,
    client: Arc<RwLock<WechatClientWrapper>>,
    config: WeixinConfig,
}

/// 微信扫码登录会话管理器
pub struct WeixinQrLoginManager {
    sessions: Arc<Mutex<HashMap<String, WeixinQrLoginSession>>>,
    db: Arc<crab_storage::DbPool>,
}

impl WeixinQrLoginManager {
    pub fn new(db: Arc<crab_storage::DbPool>) -> Self {
        Self {
            sessions: Arc::new(Mutex::new(HashMap::new())),
            db,
        }
    }

    /// 发起扫码登录
    ///
    /// 创建会话、获取二维码 URL、启动后台轮询。
    /// 返回 (uuid, qr_url)。
    pub async fn start_login(
        &self,
        agent_id: &str,
        config: WeixinConfig,
    ) -> Result<(String, String), String> {
        let uuid = uuid::Uuid::new_v4().to_string();
        let wrapper = WechatClientWrapper::new(config.clone());
        let client = Arc::new(RwLock::new(wrapper));
        let qr_login_manager = Arc::new(QrLoginManager::new());

        let qr_url = {
            let mut w = client.write().await;
            let qr_url_holder = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
            let qr_url_clone = qr_url_holder.clone();
            qr_login_manager
                .start_login(&mut w, &config, |url| {
                    *qr_url_clone.lock().unwrap() = url.to_string();
                    Ok(())
                })
                .await
                .map_err(|e| e.to_string())?;
            let url = qr_url_holder.lock().unwrap().clone();
            url
        };

        {
            let mut sessions = self.sessions.lock().await;
            sessions.insert(
                agent_id.to_string(),
                WeixinQrLoginSession {
                    uuid: uuid.clone(),
                    qr_login_manager: qr_login_manager.clone(),
                    client: client.clone(),
                    config: config.clone(),
                },
            );
        }

        let poll_manager = qr_login_manager.clone();
        let poll_client = client.clone();
        let poll_config = config.clone();
        let poll_db = self.db.clone();
        let poll_agent_id = agent_id.to_string();

        tokio::spawn(async move {
            tracing::info!("[weixin] 启动扫码状态轮询: agent_id={}", poll_agent_id);
            if let Err(e) = poll_manager
                .poll_login_status(poll_client, poll_config, poll_db, poll_agent_id.clone())
                .await
            {
                tracing::error!(
                    "[weixin] 扫码登录轮询失败: agent_id={}, error={}",
                    poll_agent_id,
                    e
                );
            }
        });

        Ok((uuid, qr_url))
    }

    /// 获取扫码登录状态
    pub async fn get_status(&self, agent_id: &str) -> Option<(QrLoginStatus, String)> {
        let sessions = self.sessions.lock().await;
        if let Some(session) = sessions.get(agent_id) {
            let status = session.qr_login_manager.status().await;
            Some((status, session.uuid.clone()))
        } else {
            None
        }
    }

    /// 获取会话的客户端和配置（用于获取二维码图片等）
    #[allow(dead_code)]
    pub async fn get_client_and_config(
        &self,
        agent_id: &str,
    ) -> Option<(Arc<RwLock<WechatClientWrapper>>, WeixinConfig, String)> {
        let sessions = self.sessions.lock().await;
        if let Some(session) = sessions.get(agent_id) {
            Some((
                session.client.clone(),
                session.config.clone(),
                session.uuid.clone(),
            ))
        } else {
            None
        }
    }

    /// 移除会话
    #[allow(dead_code)]
    pub async fn remove_session(&self, agent_id: &str) {
        let mut sessions = self.sessions.lock().await;
        sessions.remove(agent_id);
    }
}
