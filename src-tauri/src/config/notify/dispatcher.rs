//! 通知调度器
//!
//! 对应 `docs/功能增强实施计划.md` Sprint 1 任务 1.1
//!
//! 告警通知出口的调度中枢：聚合 → 路由 → 限流/静默 → 发送 → 记录。
//!
//! ## 告警聚合与抑制策略
//!
//! - **critical**：首报即时发送；同服务器同指标在 `opsNotifySuppressCriticalMin`（默认 5 分钟）
//!   内重复触发仅抑制不延迟（不重复通知）
//! - **warning**：同服务器同指标在 `opsNotifyAggregationMin`（默认 5 分钟）内合并为一条通知
//! - **info**：仅记录到 `ops_notify_log`（status=suppressed），不发送
//!
//! ## 告警路由
//!
//! 按告警级别匹配渠道（来自 `opsNotifyRouteCritical/Warning/Info` 配置）：
//! - critical → 全部启用渠道（配置为空时）
//! - warning → 桌面 + IM（relay）；配置为空时取 desktop + relay
//! - info → 仅记录
//!
//! 服务器级覆盖：`ops_server.notify_channel_ids` 非空时按服务器配置，否则继承全局。

use std::collections::HashMap;
use std::sync::Arc;

use crab_storage::{
    OpsNotifyChannelMapper, OpsNotifyChannelPo, OpsNotifyLogMapper, OpsNotifyLogPo, OpsServerMapper,
    SystemConfigMapper,
};

use super::channel::{
    DesktopNotifier, NotifyChannel, NotifyChannelType, NotifyMessage, RelayNotifier,
};
use crate::config::relay_runtime::RelayRuntime;

/// 事件 sink 类型（与 OpsHandlers 共用同一 app.emit 闭包）
pub type NotifyEventSink = Arc<dyn Fn(&str, serde_json::Value) + Send + Sync>;

/// 通知调度器
///
/// 聚合所有渠道实现与 mapper，提供 `dispatch_alert` 入口。
pub struct NotifyDispatcher {
    channels: HashMap<NotifyChannelType, Arc<dyn NotifyChannel>>,
    /// 桌面通知渠道（持有类型化引用，便于注入事件 sink）
    desktop_notifier: Arc<DesktopNotifier>,
    /// Relay 通知渠道（持有类型化引用，便于注入事件 sink）
    relay_notifier: Arc<RelayNotifier>,
    channel_mapper: Arc<dyn OpsNotifyChannelMapper>,
    log_mapper: Arc<dyn OpsNotifyLogMapper>,
    server_mapper: Arc<dyn OpsServerMapper>,
    config_mapper: Arc<dyn SystemConfigMapper>,
}

impl NotifyDispatcher {
    pub fn new(
        channel_mapper: Arc<dyn OpsNotifyChannelMapper>,
        log_mapper: Arc<dyn OpsNotifyLogMapper>,
        server_mapper: Arc<dyn OpsServerMapper>,
        config_mapper: Arc<dyn SystemConfigMapper>,
    ) -> Self {
        let desktop_notifier = Arc::new(DesktopNotifier::new());
        let relay_notifier = Arc::new(RelayNotifier::new());
        let mut channels: HashMap<NotifyChannelType, Arc<dyn NotifyChannel>> = HashMap::new();
        channels.insert(desktop_notifier.channel_type(), desktop_notifier.clone());
        channels.insert(relay_notifier.channel_type(), relay_notifier.clone());
        channels.insert(
            NotifyChannelType::Webhook,
            Arc::new(super::channel::WebhookNotifier::new()),
        );
        channels.insert(
            NotifyChannelType::Email,
            Arc::new(super::channel::EmailNotifier::new()),
        );
        Self {
            channels,
            desktop_notifier,
            relay_notifier,
            channel_mapper,
            log_mapper,
            server_mapper,
            config_mapper,
        }
    }

    /// 注入事件 sink（app.emit 闭包），下发到桌面渠道
    pub async fn set_event_sink(&self, sink: NotifyEventSink) {
        self.desktop_notifier.set_event_sink(sink).await;
    }

    /// 注入中继运行时（relay 渠道推送通道）
    pub async fn set_relay_runtime(&self, runtime: Arc<RelayRuntime>) {
        self.relay_notifier.set_relay_runtime(runtime).await;
    }

    /// 测试指定渠道（绕过限流/静默/聚合，直接发送一条测试通知）
    ///
    /// 供「通知设置」页面的测试按钮调用：按 `channel_type` 取已注册的渠道实现，
    /// 用传入的 `config_json` 发送一条测试消息，返回发送结果。
    pub async fn test_channel(
        &self,
        channel_type: &str,
        config_json: &str,
    ) -> Result<(), String> {
        let t = NotifyChannelType::from_str(channel_type)
            .ok_or_else(|| format!("未知渠道类型: {channel_type}"))?;
        let channel = self
            .channels
            .get(&t)
            .ok_or_else(|| format!("渠道类型 {channel_type} 未注册"))?;
        let test_msg = NotifyMessage {
            alert_id: "test".to_string(),
            level: "info".to_string(),
            server_name: "测试服务器".to_string(),
            title: "通知渠道测试".to_string(),
            message: format!(
                "这是一条测试通知，发送时间：{}",
                chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
            ),
            triggered_at: chrono::Local::now()
                .format("%Y-%m-%d %H:%M:%S")
                .to_string(),
        };
        channel.send(config_json, &test_msg).await
    }

    /// 分发告警通知
    ///
    /// 在告警写入 `ops_alert` 后调用。按级别执行聚合/抑制/路由/限流/静默/发送。
    pub async fn dispatch_alert(
        &self,
        alert_id: &str,
        server_id: &str,
        level: &str,
        title: &str,
        message: &str,
        triggered_at: &str,
    ) {
        if let Err(e) = self
            .dispatch_alert_inner(alert_id, server_id, level, title, message, triggered_at)
            .await
        {
            tracing::warn!(
                alert_id,
                server_id,
                level,
                error = %e,
                "[notify] 告警通知分发失败"
            );
        }
    }

    async fn dispatch_alert_inner(
        &self,
        alert_id: &str,
        server_id: &str,
        level: &str,
        title: &str,
        message: &str,
        triggered_at: &str,
    ) -> Result<(), String> {
        // 服务器名称
        let server_name = self
            .server_mapper
            .get_by_id(server_id)
            .await
            .map_err(|e| e.to_string())?
            .map(|po| po.name)
            .unwrap_or_else(|| server_id.to_string());

        let notify_msg = NotifyMessage {
            alert_id: alert_id.to_string(),
            level: level.to_string(),
            server_name: server_name.clone(),
            title: title.to_string(),
            message: message.to_string(),
            triggered_at: triggered_at.to_string(),
        };

        // 解析目标渠道
        let target_channels = self.resolve_target_channels(server_id, level).await?;

        if target_channels.is_empty() {
            tracing::debug!(alert_id, level, "[notify] 无匹配渠道，跳过");
            return Ok(());
        }

        // info 级别仅记录
        if level == "info" {
            for ch in &target_channels {
                self.write_log(
                    Some(alert_id),
                    &ch.id,
                    &ch.channel_type,
                    level,
                    "suppressed",
                    None,
                )
                .await;
            }
            return Ok(());
        }

        // 聚合/抑制检查
        if self.should_suppress(level, server_id, message, &target_channels).await? {
            for ch in &target_channels {
                self.write_log(
                    Some(alert_id),
                    &ch.id,
                    &ch.channel_type,
                    level,
                    "suppressed",
                    Some("聚合/抑制窗口内".to_string()),
                )
                .await;
            }
            return Ok(());
        }

        // 逐渠道发送（限流 + 静默）
        for ch in target_channels {
            // 静默时段检查
            if self.in_silent_period(ch.silent_periods.as_deref()) {
                self.write_log(
                    Some(alert_id),
                    &ch.id,
                    &ch.channel_type,
                    level,
                    "suppressed",
                    Some("静默时段内".to_string()),
                )
                .await;
                continue;
            }

            // 限流检查
            let recent = self
                .channel_mapper
                .count_recent_sent(&ch.id, 1)
                .await
                .map_err(|e| e.to_string())?;
            if recent >= ch.rate_limit_per_min {
                self.write_log(
                    Some(alert_id),
                    &ch.id,
                    &ch.channel_type,
                    level,
                    "rate_limited",
                    Some(format!(
                        "超过每分钟 {} 条上限",
                        ch.rate_limit_per_min
                    )),
                )
                .await;
                continue;
            }

            // 发送
            let channel_impl = NotifyChannelType::from_str(&ch.channel_type)
                .and_then(|t| self.channels.get(&t).cloned());
            match channel_impl {
                Some(impl_arc) => {
                    let config_json = ch.config.as_deref().unwrap_or("");
                    match impl_arc.send(config_json, &notify_msg).await {
                        Ok(()) => {
                            self.write_log(
                                Some(alert_id),
                                &ch.id,
                                &ch.channel_type,
                                level,
                                "success",
                                None,
                            )
                            .await;
                        }
                        Err(err) => {
                            tracing::warn!(
                                alert_id,
                                channel_id = %ch.id,
                                error = %err,
                                "[notify] 渠道发送失败"
                            );
                            self.write_log(
                                Some(alert_id),
                                &ch.id,
                                &ch.channel_type,
                                level,
                                "failed",
                                Some(err),
                            )
                            .await;
                        }
                    }
                }
                None => {
                    self.write_log(
                        Some(alert_id),
                        &ch.id,
                        &ch.channel_type,
                        level,
                        "failed",
                        Some(format!(
                            "未注册 {:?} 渠道实现",
                            ch.channel_type
                        )),
                    )
                    .await;
                }
            }
        }
        Ok(())
    }

    /// 解析目标渠道：服务器级覆盖 > 全局路由配置 > 级别默认
    async fn resolve_target_channels(
        &self,
        server_id: &str,
        level: &str,
    ) -> Result<Vec<OpsNotifyChannelPo>, String> {
        // 1. 服务器级覆盖
        let server_override = self
            .server_mapper
            .get_by_id(server_id)
            .await
            .map_err(|e| e.to_string())?
            .and_then(|po| {
                if po.notify_channel_ids.is_empty() {
                    None
                } else {
                    Some(po.notify_channel_ids)
                }
            });

        let channel_ids: Vec<String> = if let Some(json) = server_override {
            serde_json::from_str::<Vec<String>>(&json).unwrap_or_default()
        } else {
            // 2. 全局路由配置
            let config_key = match level {
                "critical" => "opsNotifyRouteCritical",
                "warning" => "opsNotifyRouteWarning",
                "info" => "opsNotifyRouteInfo",
                _ => "",
            };
            if config_key.is_empty() {
                Vec::new()
            } else {
                self.config_mapper
                    .select_by_key(config_key)
                    .await
                    .map_err(|e| e.to_string())?
                    .and_then(|c| c.config_value)
                    .and_then(|v| serde_json::from_str::<Vec<String>>(&v).ok())
                    .unwrap_or_default()
            }
        };

        let enabled_channels = self
            .channel_mapper
            .select_enabled()
            .await
            .map_err(|e| e.to_string())?;

        // 按指定 ID 过滤；ID 列表为空时按级别默认
        if channel_ids.is_empty() {
            Ok(self.default_channels_for_level(level, enabled_channels))
        } else {
            Ok(enabled_channels
                .into_iter()
                .filter(|c| channel_ids.iter().any(|id| id == &c.id))
                .collect())
        }
    }

    /// 级别默认渠道
    fn default_channels_for_level(
        &self,
        level: &str,
        channels: Vec<OpsNotifyChannelPo>,
    ) -> Vec<OpsNotifyChannelPo> {
        match level {
            "critical" => channels, // 全部启用渠道
            "warning" => channels
                .into_iter()
                .filter(|c| matches!(c.channel_type.as_str(), "desktop" | "relay"))
                .collect(),
            "info" => Vec::new(), // 仅记录，不发渠道
            _ => Vec::new(),
        }
    }

    /// 判断是否应抑制（critical 重复抑制 / warning 聚合）
    async fn should_suppress(
        &self,
        level: &str,
        server_id: &str,
        message: &str,
        channels: &[OpsNotifyChannelPo],
    ) -> Result<bool, String> {
        if channels.is_empty() {
            return Ok(false);
        }
        // 提取指标关键字（取消息中第一个 "xxx 使用率" 或整段）
        let keyword = extract_metric_keyword(message);

        match level {
            "critical" => {
                let suppress_min = self
                    .config_mapper
                    .select_by_key("opsNotifySuppressCriticalMin")
                    .await
                    .map_err(|e| e.to_string())?
                    .and_then(|c| c.config_value)
                    .and_then(|v| v.trim().parse::<i64>().ok())
                    .filter(|&v| v > 0)
                    .unwrap_or(5);
                // 任一渠道在抑制窗口内已发送过同指标 critical 通知 → 抑制
                for ch in channels {
                    let count = self
                        .log_mapper
                        .count_recent_critical_by_keyword(&ch.id, server_id, &keyword, suppress_min)
                        .await
                        .map_err(|e| e.to_string())?;
                    if count > 0 {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            "warning" => {
                let agg_min = self
                    .config_mapper
                    .select_by_key("opsNotifyAggregationMin")
                    .await
                    .map_err(|e| e.to_string())?
                    .and_then(|c| c.config_value)
                    .and_then(|v| v.trim().parse::<i64>().ok())
                    .filter(|&v| v > 0)
                    .unwrap_or(5);
                // warning 聚合：任一渠道在聚合窗口内已发送过 warning 通知 → 抑制
                for ch in channels {
                    let count = self
                        .log_mapper
                        .count_recent_warning_by_channel(&ch.id, server_id, agg_min)
                        .await
                        .map_err(|e| e.to_string())?;
                    if count > 0 {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
            _ => Ok(false),
        }
    }

    /// 静默时段检查
    ///
    /// `silent_periods` 为 JSON 数组，每个元素 `{"start":"HH:MM","end":"HH:MM"}`。
    /// 当前时间落在任一静默时段内时返回 true。
    fn in_silent_period(&self, silent_periods: Option<&str>) -> bool {
        let periods_json = match silent_periods.filter(|s| !s.is_empty()) {
            Some(s) => s,
            None => return false,
        };
        let periods: Vec<SilentPeriod> = match serde_json::from_str(periods_json) {
            Ok(v) => v,
            Err(_) => return false,
        };
        let now = chrono::Local::now().time();
        periods.iter().any(|p| p.contains(now))
    }

    /// 写入通知日志
    async fn write_log(
        &self,
        alert_id: Option<&str>,
        channel_id: &str,
        channel_type: &str,
        level: &str,
        status: &str,
        error: Option<String>,
    ) {
        let po = OpsNotifyLogPo {
            id: uuid::Uuid::new_v4().to_string(),
            alert_id: alert_id.map(|s| s.to_string()),
            channel_id: channel_id.to_string(),
            channel_type: channel_type.to_string(),
            level: level.to_string(),
            status: status.to_string(),
            error,
            send_time: None,
        };
        if let Err(e) = self.log_mapper.insert(&po).await {
            tracing::warn!(error = %e, "[notify] 写入通知日志失败");
        }
    }
}

#[derive(Debug, Deserialize)]
struct SilentPeriod {
    /// 开始时间 "HH:MM"
    start: String,
    /// 结束时间 "HH:MM"
    end: String,
}

impl SilentPeriod {
    /// 判断给定时间是否落在静默时段内
    ///
    /// 支持跨天（如 22:00 - 06:00）。
    fn contains(&self, time: chrono::NaiveTime) -> bool {
        let start = parse_hhmm(&self.start);
        let end = parse_hhmm(&self.end);
        let (start, end) = match (start, end) {
            (Some(s), Some(e)) => (s, e),
            _ => return false,
        };
        if start <= end {
            // 同一天内：start <= time < end
            time >= start && time < end
        } else {
            // 跨天：time >= start 或 time < end
            time >= start || time < end
        }
    }
}

fn parse_hhmm(s: &str) -> Option<chrono::NaiveTime> {
    chrono::NaiveTime::parse_from_str(s, "%H:%M").ok()
}

/// 从告警消息中提取指标关键字（用于同指标抑制判定）
fn extract_metric_keyword(message: &str) -> String {
    // 常见指标关键字：CPU / 内存 / 磁盘 / 网络 / 主机失联
    let indicators = ["CPU 使用率", "内存使用率", "磁盘使用率", "网络", "主机失联", "服务"];
    for ind in &indicators {
        if message.contains(ind) {
            return ind.to_string();
        }
    }
    // 兜底：取前 20 字符
    message.chars().take(20).collect()
}

use serde::Deserialize;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_silent_period_same_day() {
        let p = SilentPeriod {
            start: "09:00".to_string(),
            end: "18:00".to_string(),
        };
        assert!(p.contains(chrono::NaiveTime::from_hms_opt(10, 0, 0).unwrap()));
        assert!(p.contains(chrono::NaiveTime::from_hms_opt(17, 59, 59).unwrap()));
        assert!(!p.contains(chrono::NaiveTime::from_hms_opt(8, 59, 59).unwrap()));
        assert!(!p.contains(chrono::NaiveTime::from_hms_opt(18, 0, 0).unwrap()));
    }

    #[test]
    fn test_silent_period_cross_day() {
        let p = SilentPeriod {
            start: "22:00".to_string(),
            end: "06:00".to_string(),
        };
        // 跨天时段
        assert!(p.contains(chrono::NaiveTime::from_hms_opt(23, 0, 0).unwrap()));
        assert!(p.contains(chrono::NaiveTime::from_hms_opt(2, 0, 0).unwrap()));
        assert!(p.contains(chrono::NaiveTime::from_hms_opt(5, 59, 59).unwrap()));
        assert!(!p.contains(chrono::NaiveTime::from_hms_opt(6, 0, 0).unwrap()));
        assert!(!p.contains(chrono::NaiveTime::from_hms_opt(21, 59, 59).unwrap()));
        assert!(p.contains(chrono::NaiveTime::from_hms_opt(22, 0, 0).unwrap()));
    }

    #[test]
    fn test_extract_metric_keyword() {
        assert_eq!(extract_metric_keyword("CPU 使用率 96% 超过阈值 90%"), "CPU 使用率");
        assert_eq!(extract_metric_keyword("内存使用率 91% 超过阈值"), "内存使用率");
        assert_eq!(extract_metric_keyword("磁盘使用率 88%"), "磁盘使用率");
        assert_eq!(extract_metric_keyword("主机失联"), "主机失联");
        // 兜底
        let kw = extract_metric_keyword("自定义异常消息");
        assert_eq!(kw, "自定义异常消息");
    }
}
