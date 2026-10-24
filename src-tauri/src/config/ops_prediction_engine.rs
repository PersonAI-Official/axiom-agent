//! 智能预测引擎（Sprint 2 任务 2.2）
//!
//! - 线性回归预测：磁盘等单调趋势型指标 → 预计达到阈值（100%）的天数
//! - 3σ 异常检测：CPU / 内存 / 网络等波动型指标 → 标记近期突增异常
//! - 周期运行全量服务器预测（默认每天一次，`opsPredictionIntervalSec` 可配、每轮重读即时生效），
//!   结果写入 `ops_prediction_result`
//! - 预测告警联动：磁盘将在阈值天数内耗尽时产生告警，结论未显著变化（< 1 天）不重复告警
//!
//! 冷启动说明：预测依赖 daily 聚合数据积累（≥ 7 天），不足时标注「数据积累中」。

use std::sync::Arc;

use crab_storage::{
    OpsAlertMapper, OpsAlertPo, OpsMetricDailyMapper, OpsPredictionResultMapper,
    OpsPredictionResultPo, OpsServerMapper, OpsServerPo, SystemConfigMapper,
};

/// 趋势型指标（线性回归预测耗尽天数）
const TREND_METRICS: &[&str] = &["disk"];
/// 波动型指标（3σ 异常检测）
const FLUCTUATION_METRICS: &[&str] = &["cpu", "memory", "net_in", "net_out"];
/// 磁盘耗尽告警阈值（预计在 N 天内达到 100%）
const DISK_EXHAUST_THRESHOLD_DAYS: f64 = 7.0;
/// 磁盘满阈值（百分比）
const DISK_FULL_THRESHOLD: f64 = 100.0;
/// 预测所需最少历史天数
const MIN_HISTORY_DAYS: usize = 7;
/// 预测告警去重窗口（分钟）：结论未显著变化时不重复告警
const PREDICT_ALERT_DEDUP_MIN: i64 = 1440;
/// 预测结果默认保留天数
const DEFAULT_PREDICTION_RETENTION_DAYS: i64 = 90;
/// 默认预测周期（秒）
const DEFAULT_PREDICTION_INTERVAL_SECS: i64 = 86400;

/// 智能预测引擎
pub struct OpsPredictionEngine {
    ops_server_mapper: Arc<dyn OpsServerMapper>,
    ops_metric_daily_mapper: Arc<dyn OpsMetricDailyMapper>,
    ops_prediction_result_mapper: Arc<dyn OpsPredictionResultMapper>,
    ops_alert_mapper: Arc<dyn OpsAlertMapper>,
    system_config_mapper: Arc<dyn SystemConfigMapper>,
}

impl OpsPredictionEngine {
    pub fn new(
        ops_server_mapper: Arc<dyn OpsServerMapper>,
        ops_metric_daily_mapper: Arc<dyn OpsMetricDailyMapper>,
        ops_prediction_result_mapper: Arc<dyn OpsPredictionResultMapper>,
        ops_alert_mapper: Arc<dyn OpsAlertMapper>,
        system_config_mapper: Arc<dyn SystemConfigMapper>,
    ) -> Self {
        Self {
            ops_server_mapper,
            ops_metric_daily_mapper,
            ops_prediction_result_mapper,
            ops_alert_mapper,
            system_config_mapper,
        }
    }

    /// 后台周期运行：每轮先重读 `opsPredictionIntervalSec`（默认 86400s）sleep，
    /// 再跑全量预测 + 保留清理（周期修改即时生效无需重启）
    pub async fn run(self: &Arc<Self>) {
        tracing::info!("[ops] 智能预测引擎已启动");
        // 启动时先跑一次，便于联调（使用等级守卫：预测链路仅高级运行）
        if self.usage_level_advanced().await {
            if let Err(e) = self.predict_all().await {
                tracing::warn!(error = %e, "[ops] 启动预测失败");
            }
            if let Err(e) = self.cleanup_retention().await {
                tracing::warn!(error = %e, "[ops] 启动预测结果保留清理失败");
            }
        }
        loop {
            // tokio::time::interval 创建后周期不可变，改用 sleep 循环以便每轮重读配置
            let interval_secs = self
                .read_i64_config(
                    "opsPredictionIntervalSec",
                    3600,
                    604800,
                    DEFAULT_PREDICTION_INTERVAL_SECS,
                )
                .await;
            tokio::time::sleep(std::time::Duration::from_secs(interval_secs as u64)).await;
            // 使用等级守卫：非高级跳过本轮（等级切换后下一轮生效，无需重启）
            if !self.usage_level_advanced().await {
                continue;
            }
            match self.predict_all().await {
                Ok(()) => tracing::info!("[ops] 周期预测完成"),
                Err(e) => tracing::warn!(error = %e, "[ops] 周期预测失败"),
            }
            match self.cleanup_retention().await {
                Ok(()) => tracing::info!("[ops] 预测结果保留清理完成"),
                Err(e) => tracing::warn!(error = %e, "[ops] 预测结果保留清理失败"),
            }
        }
    }

    /// 保留策略清理：读取 system_config 中的 opsPredictionRetentionDays，删除超过该天数的旧预测结果
    pub async fn cleanup_retention(&self) -> crab_storage::Result<()> {
        let retention_days = self.read_i64_config(
            "opsPredictionRetentionDays",
            1,
            3650,
            DEFAULT_PREDICTION_RETENTION_DAYS,
        ).await;
        // 时间基准用 UTC，与 create_time（CURRENT_TIMESTAMP = UTC）一致
        let cutoff = (chrono::Utc::now().naive_utc() - chrono::Duration::days(retention_days))
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        let deleted = self.ops_prediction_result_mapper.delete_before(&cutoff).await?;
        if deleted > 0 {
            tracing::info!(deleted, retention_days, "[ops] 预测结果保留清理：删除 {} 条过期记录", deleted);
        }
        Ok(())
    }

    async fn read_i64_config(&self, key: &str, min: i64, max: i64, default: i64) -> i64 {
        self.system_config_mapper
            .select_by_key(key)
            .await
            .ok()
            .flatten()
            .and_then(|po| po.config_value)
            .and_then(|v| v.trim().parse::<i64>().ok())
            .filter(|&v| (min..=max).contains(&v))
            .unwrap_or(default)
    }

    /// 当前使用等级是否为高级（预测链路仅高级运行）
    async fn usage_level_advanced(&self) -> bool {
        super::usage_level::read_usage_level(&self.system_config_mapper).await
            == crab_chatagent::UsageLevel::Advanced
    }

    /// 全量预测：遍历全部服务器，对趋势型/波动型指标分别预测
    pub async fn predict_all(&self) -> crab_storage::Result<()> {
        let servers = self.ops_server_mapper.select_all().await?;
        // 时间基准用本地日期，与 ops_metric_daily.day（本地分桶标签）一致
        let today = chrono::Local::now().date_naive();
        let from_day = (today - chrono::Duration::days(30)).format("%Y-%m-%d").to_string();
        let to_day = today.format("%Y-%m-%d").to_string();
        for srv in &servers {
            for metric in TREND_METRICS {
                if let Err(e) = self.predict_trend(srv, metric, &from_day, &to_day).await {
                    tracing::warn!(
                        error = %e,
                        server_id = %srv.id,
                        metric,
                        "[ops] 趋势预测失败"
                    );
                }
            }
            for metric in FLUCTUATION_METRICS {
                if let Err(e) = self.predict_fluctuation(srv, metric, &from_day, &to_day).await {
                    tracing::warn!(
                        error = %e,
                        server_id = %srv.id,
                        metric,
                        "[ops] 异常检测失败"
                    );
                }
            }
        }
        Ok(())
    }

    /// 趋势型指标预测（线性回归 → 预计达到阈值天数）
    async fn predict_trend(
        &self,
        srv: &OpsServerPo,
        metric: &str,
        from_day: &str,
        to_day: &str,
    ) -> crab_storage::Result<()> {
        let daily = self
            .ops_metric_daily_mapper
            .select_series(&srv.id, metric, from_day, to_day)
            .await?;
        let result = if daily.len() < MIN_HISTORY_DAYS {
            // 冷启动：数据积累中
            OpsPredictionResultPo {
                id: uuid::Uuid::new_v4().to_string(),
                server_id: srv.id.clone(),
                metric: metric.to_string(),
                predicted_at: None,
                trend: "stable".to_string(),
                forecast_days: None,
                confidence: 0.0,
                detail: Some(serde_json::json!({ "reason": "data_accumulating", "samples": daily.len() }).to_string()),
                create_time: None,
            }
        } else {
            let series: Vec<(f64, f64)> = daily
                .iter()
                .enumerate()
                .map(|(i, d)| (i as f64, d.avg))
                .collect();
            let (slope, intercept, r2) = linear_regression(&series);
            let current = series.last().map(|(_, v)| *v).unwrap_or(0.0);
            let trend = if slope.abs() < 1e-6 {
                "stable"
            } else if slope > 0.0 {
                "up"
            } else {
                "down"
            };
            // 预计达到满阈值天数：解 intercept + slope * x = threshold → x
            let forecast_days = if slope > 1e-6 {
                let x = (DISK_FULL_THRESHOLD - intercept) / slope;
                if x > (series.len() as f64) && x.is_finite() {
                    Some(x - (series.len() as f64 - 1.0))
                } else {
                    None
                }
            } else {
                None
            };
            OpsPredictionResultPo {
                id: uuid::Uuid::new_v4().to_string(),
                server_id: srv.id.clone(),
                metric: metric.to_string(),
                predicted_at: None,
                trend: trend.to_string(),
                forecast_days,
                confidence: r2.clamp(0.0, 1.0),
                detail: Some(
                    serde_json::json!({
                        "slope": slope,
                        "intercept": intercept,
                        "r2": r2,
                        "current": current,
                        "samples": daily.len(),
                    })
                    .to_string(),
                ),
                create_time: None,
            }
        };
        // 预测告警联动：磁盘将在阈值天数内耗尽
        if let Some(days) = result.forecast_days {
            if days <= DISK_EXHAUST_THRESHOLD_DAYS && days > 0.0 {
                self.maybe_alert_exhaustion(srv, metric, days).await?;
            }
        }
        self.ops_prediction_result_mapper.insert(&result).await?;
        Ok(())
    }

    /// 波动型指标 3σ 异常检测（基于近 30 天 daily.avg 的均值/标准差）
    async fn predict_fluctuation(
        &self,
        srv: &OpsServerPo,
        metric: &str,
        from_day: &str,
        to_day: &str,
    ) -> crab_storage::Result<()> {
        let daily = self
            .ops_metric_daily_mapper
            .select_series(&srv.id, metric, from_day, to_day)
            .await?;
        let result = if daily.len() < MIN_HISTORY_DAYS {
            OpsPredictionResultPo {
                id: uuid::Uuid::new_v4().to_string(),
                server_id: srv.id.clone(),
                metric: metric.to_string(),
                predicted_at: None,
                trend: "stable".to_string(),
                forecast_days: None,
                confidence: 0.0,
                detail: Some(
                    serde_json::json!({ "reason": "data_accumulating", "samples": daily.len() })
                        .to_string(),
                ),
                create_time: None,
            }
        } else {
            let values: Vec<f64> = daily.iter().map(|d| d.avg).collect();
            let (mean, std) = mean_std(&values);
            let latest = values.last().copied().unwrap_or(0.0);
            let z_score = if std > 1e-9 { (latest - mean) / std } else { 0.0 };
            let is_anomaly = z_score.abs() > 3.0;
            let trend = if z_score > 0.3 {
                "up"
            } else if z_score < -0.3 {
                "down"
            } else {
                "stable"
            };
            OpsPredictionResultPo {
                id: uuid::Uuid::new_v4().to_string(),
                server_id: srv.id.clone(),
                metric: metric.to_string(),
                predicted_at: None,
                trend: trend.to_string(),
                forecast_days: None,
                confidence: z_score.abs().clamp(0.0, 1.0),
                detail: Some(
                    serde_json::json!({
                        "mean": mean,
                        "std": std,
                        "latest": latest,
                        "zScore": z_score,
                        "anomaly": is_anomaly,
                        "samples": values.len(),
                    })
                    .to_string(),
                ),
                create_time: None,
            }
        };
        self.ops_prediction_result_mapper.insert(&result).await?;
        Ok(())
    }

    /// 预测告警去重：同一服务器同一指标结论未显著变化（预计耗尽天数变化 < 1 天）不重复告警
    async fn maybe_alert_exhaustion(
        &self,
        srv: &OpsServerPo,
        metric: &str,
        forecast_days: f64,
    ) -> crab_storage::Result<()> {
        let keyword = format!("预测告警:{}", metric);
        // 去重窗口内是否已有同类预测告警
        let recent = self
            .ops_alert_mapper
            .count_recent_by_message(&srv.id, &keyword, PREDICT_ALERT_DEDUP_MIN)
            .await?;
        if recent > 0 {
            // 已有告警，对比最近一次预测结论是否显著变化（需查最近预测结果）
            if let Some(prev) = self
                .ops_prediction_result_mapper
                .select_latest(&srv.id, metric)
                .await?
            {
                if let Some(prev_days) = prev.forecast_days {
                    if (prev_days - forecast_days).abs() < 1.0 {
                        return Ok(()); // 结论未显著变化，不重复告警
                    }
                }
            }
        }
        let message = format!(
            "预测告警:{} 预计 {} 天后达到满阈值（服务器 {}）",
            metric, forecast_days as i64, srv.name
        );
        let alert = OpsAlertPo {
            id: uuid::Uuid::new_v4().to_string(),
            server_id: srv.id.clone(),
            entity_type: "server".to_string(),
            entity_id: String::new(),
            rule_key: String::new(),
            level: "warning".to_string(),
            message,
            resolved: 0,
            analyze_status: "done".to_string(),
            analysis: Some(format!(
                "线性回归预测 {} 将在约 {:.1} 天后耗尽",
                metric, forecast_days
            )),
            analyze_quest_id: None,
            resolved_at: None,
            create_time: None,
            update_time: None,
        };
        self.ops_alert_mapper.insert(&alert).await?;
        Ok(())
    }
}

// ─── 统计工具函数 ─────────────────────────────────────────────

/// 最小二乘线性回归：返回 (slope, intercept, r²)
fn linear_regression(series: &[(f64, f64)]) -> (f64, f64, f64) {
    let n = series.len() as f64;
    if n < 2.0 {
        return (0.0, 0.0, 0.0);
    }
    let sum_x: f64 = series.iter().map(|(x, _)| *x).sum();
    let sum_y: f64 = series.iter().map(|(_, y)| *y).sum();
    let sum_xy: f64 = series.iter().map(|(x, y)| x * y).sum();
    let sum_x2: f64 = series.iter().map(|(x, _)| x * x).sum();
    let denom = n * sum_x2 - sum_x * sum_x;
    if denom.abs() < 1e-12 {
        return (0.0, sum_y / n, 0.0);
    }
    let slope = (n * sum_xy - sum_x * sum_y) / denom;
    let intercept = (sum_y - slope * sum_x) / n;
    // r²
    let mean_y = sum_y / n;
    let ss_tot: f64 = series.iter().map(|(_, y)| (y - mean_y).powi(2)).sum();
    let ss_res: f64 = series
        .iter()
        .map(|(x, y)| (y - (intercept + slope * x)).powi(2))
        .sum();
    let r2 = if ss_tot.abs() < 1e-12 {
        0.0
    } else {
        1.0 - ss_res / ss_tot
    };
    (slope, intercept, r2)
}

/// 均值与样本标准差
fn mean_std(values: &[f64]) -> (f64, f64) {
    let n = values.len() as f64;
    if n == 0.0 {
        return (0.0, 0.0);
    }
    let mean = values.iter().sum::<f64>() / n;
    let variance = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / n;
    (mean, variance.sqrt())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_linear_regression_increasing() {
        let series: Vec<(f64, f64)> = (0..10).map(|i| (i as f64, i as f64 * 2.0)).collect();
        let (slope, intercept, r2) = linear_regression(&series);
        assert!((slope - 2.0).abs() < 1e-6);
        assert!(intercept.abs() < 1e-6);
        assert!((r2 - 1.0).abs() < 1e-6);
    }

    #[test]
    fn test_linear_regression_flat() {
        let series: Vec<(f64, f64)> = (0..10).map(|i| (i as f64, 50.0)).collect();
        let (slope, _intercept, _r2) = linear_regression(&series);
        assert!(slope.abs() < 1e-6);
    }

    #[test]
    fn test_mean_std() {
        let values = vec![1.0, 2.0, 3.0, 4.0, 5.0];
        let (mean, std) = mean_std(&values);
        assert!((mean - 3.0).abs() < 1e-6);
        // 样本标准差恰为 √2：用具名常量而非字面量（字面量 1.41421356 会触发 clippy 的
        // approx_constant（deny-by-default），使 --all-targets 门禁恒红）
        assert!((std - core::f64::consts::SQRT_2).abs() < 1e-5);
    }

    #[test]
    fn test_forecast_days_calculation() {
        // 磁盘每天增长 2%，从 50% 起，30 天后到 100% 附近
        let series: Vec<(f64, f64)> = (0..10).map(|i| (i as f64, 50.0 + i as f64 * 2.0)).collect();
        let (slope, intercept, _r2) = linear_regression(&series);
        assert!(slope > 0.0);
        let x = (DISK_FULL_THRESHOLD - intercept) / slope;
        let forecast = x - (series.len() as f64 - 1.0);
        // 50 + 2*9 = 68，还需 (100-68)/2 = 16 天
        assert!((forecast - 16.0).abs() < 1e-3);
    }
}
