//! 积分中心 Tauri 命令 — 基于 crab-serverapi `UsageClient`（配额概览 / 消耗记录）
//! 与 `CheckinClient`（每日签到）
//!
//! 对应服务端：`modules/usage`（用量统计）、`modules/checkin`（每日签到）。
//! 均为用户级接口，仅需 serverurl + serverAuthToken（同反馈模块）。

use serde::Serialize;
use tauri::State;

use crab_serverapi::checkin::CheckinClient;
use crab_serverapi::usage::UsageClient;
use crab_serverapi::AuthorizedClientContext;

use crate::config::AppState;
use crate::error::{AppError, Res};
use crate::updater::{PRODUCT_CODE, PRODUCT_VERSION};

/// 构建用量与签到客户端（仅需 serverurl + serverAuthToken，与反馈模块一致）
async fn build_usage_client(
    state: &State<'_, AppState>,
) -> Result<(UsageClient, CheckinClient, AuthorizedClientContext), AppError> {
    let server_url = state.get_config_value("serverurl").await.unwrap_or_default();
    let token = state.get_config_value("serverAuthToken").await.unwrap_or_default();
    if server_url.trim().is_empty() {
        return Err(AppError::Business("未配置服务端地址，无法查询积分".into()));
    }
    if token.trim().is_empty() {
        return Err(AppError::Business("未登录服务端账号，无法查询积分".into()));
    }
    let client = UsageClient::new(server_url.clone())?;
    let checkin_client = CheckinClient::new(server_url)?;
    let context = AuthorizedClientContext::new()
        .with_token(&token)
        .with_product_code(PRODUCT_CODE)
        .with_product_version(PRODUCT_VERSION);
    Ok((client, checkin_client, context))
}

// ─── VO（与前端约定 camelCase） ────────────────────────────

/// 会员信息 VO
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CreditsMembershipVo {
    pub level: Option<String>,
    pub level_name: Option<String>,
    /// 本周期总积分额度（剩余 + 周期内已用）
    pub token_quota: f64,
    pub started_at: Option<String>,
    pub expired_at: Option<String>,
    pub is_active: bool,
}

/// 时间段汇总 VO
#[derive(Debug, Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct CreditsPeriodSummaryVo {
    pub total_requests: i64,
    pub total_tokens: i64,
    pub total_points: f64,
    pub estimated_cost: f64,
}

/// 配额概览 VO（积分使用情况）
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CreditsQuotaVo {
    pub membership: Option<CreditsMembershipVo>,
    pub today: CreditsPeriodSummaryVo,
    pub period: CreditsPeriodSummaryVo,
    pub used_tokens: i64,
    pub used_points: f64,
    pub remaining_tokens: f64,
    pub usage_percent: i32,
    pub remaining_days: i32,
}

impl From<crab_serverapi::usage::QuotaOverview> for CreditsQuotaVo {
    fn from(o: crab_serverapi::usage::QuotaOverview) -> Self {
        Self {
            membership: o.membership.map(|m| CreditsMembershipVo {
                level: m.level,
                level_name: m.level_name,
                token_quota: m.token_quota,
                started_at: m.started_at,
                expired_at: m.expired_at,
                is_active: m.is_active,
            }),
            today: o.today.map(Into::into).unwrap_or_default(),
            period: o.period.map(Into::into).unwrap_or_default(),
            used_tokens: o.used_tokens,
            used_points: o.used_points,
            remaining_tokens: o.remaining_tokens,
            usage_percent: o.usage_percent,
            remaining_days: o.remaining_days,
        }
    }
}

impl From<crab_serverapi::usage::PeriodSummary> for CreditsPeriodSummaryVo {
    fn from(s: crab_serverapi::usage::PeriodSummary) -> Self {
        Self {
            total_requests: s.total_requests,
            total_tokens: s.total_tokens,
            total_points: s.total_points,
            estimated_cost: s.estimated_cost,
        }
    }
}

/// 消耗记录条目 VO（与 SDK CallHistory 字段对齐）
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CreditsHistoryItemVo {
    pub id: Option<String>,
    pub model_id: Option<String>,
    pub model_name: Option<String>,
    /// 请求类型（chat/embedding/stt 等）
    pub request_type: Option<String>,
    pub product_code: Option<String>,
    pub product_version: Option<String>,
    pub prompt_tokens: Option<i64>,
    pub completion_tokens: Option<i64>,
    pub cached_tokens: Option<i64>,
    pub total_tokens: Option<i64>,
    pub points: f64,
    pub estimated_cost: f64,
    pub latency_ms: Option<i64>,
    pub created_at: Option<String>,
}

impl From<crab_serverapi::usage::CallHistory> for CreditsHistoryItemVo {
    fn from(h: crab_serverapi::usage::CallHistory) -> Self {
        Self {
            id: h.id,
            model_id: h.model_id,
            model_name: h.model_name,
            request_type: h.request_type,
            product_code: h.product_code,
            product_version: h.product_version,
            prompt_tokens: h.prompt_tokens,
            completion_tokens: h.completion_tokens,
            cached_tokens: h.cached_tokens,
            total_tokens: h.total_tokens,
            points: h.points,
            estimated_cost: h.estimated_cost,
            latency_ms: h.latency_ms,
            created_at: h.created_at,
        }
    }
}

/// 消耗记录分页 VO
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CreditsHistoryPageVo {
    pub items: Vec<CreditsHistoryItemVo>,
    pub total: i64,
}

/// 签到奖励规则档位 VO
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CheckinRuleVo {
    pub min_continuous_days: i32,
    pub reward_points: f64,
}

/// 签到记录 VO
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CheckinRecordVo {
    pub id: Option<String>,
    /// 签到日期（东八区自然日 yyyy-MM-dd）
    pub checkin_date: Option<String>,
    pub continuous_days: Option<i32>,
    pub points: f64,
    pub created_at: Option<String>,
}

/// 签到状态 VO
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CheckinStatusVo {
    pub today_checked_in: bool,
    pub continuous_days: i32,
    pub total_points: f64,
    pub total_days: i64,
    /// 今天签到可获得的奖励积分（已签到时为今天实际获得的积分）
    pub today_reward_points: f64,
    /// 下一更高档位的起始连续天数（已是最高档时为 null）
    pub next_rule_min_days: Option<i32>,
    pub next_rule_points: Option<f64>,
    pub rules: Vec<CheckinRuleVo>,
    pub recent_records: Vec<CheckinRecordVo>,
}

impl From<crab_serverapi::checkin::CheckinStatus> for CheckinStatusVo {
    fn from(s: crab_serverapi::checkin::CheckinStatus) -> Self {
        Self {
            today_checked_in: s.today_checked_in,
            continuous_days: s.continuous_days.unwrap_or(0),
            total_points: s.total_points.unwrap_or(0.0),
            total_days: s.total_days.unwrap_or(0),
            today_reward_points: s.today_reward_points.unwrap_or(0.0),
            next_rule_min_days: s.next_rule_min_days,
            next_rule_points: s.next_rule_points,
            rules: s
                .rules
                .into_iter()
                .map(|r| CheckinRuleVo {
                    min_continuous_days: r.min_continuous_days.unwrap_or(0),
                    reward_points: r.reward_points.unwrap_or(0.0),
                })
                .collect(),
            recent_records: s
                .recent_records
                .into_iter()
                .map(|r| CheckinRecordVo {
                    id: r.id,
                    checkin_date: r.checkin_date,
                    continuous_days: r.continuous_days,
                    points: r.points.unwrap_or(0.0),
                    created_at: r.created_at,
                })
                .collect(),
        }
    }
}

// ─── 命令 ──────────────────────────────────────────────────

/// 查询积分使用情况（配额概览：会员信息、今日/周期汇总、剩余积分与使用率）
#[tauri::command(rename_all = "camelCase")]
pub async fn get_credits_quota(
    state: State<'_, AppState>,
) -> Result<Res<CreditsQuotaVo>, AppError> {
    let (client, _, context) = build_usage_client(&state).await?;
    let overview = client.quota_overview(&context).await?;
    Ok(Res::ok(overview.into()))
}

/// 分页查询消耗记录（调用历史，按时间倒序）
#[tauri::command(rename_all = "camelCase")]
pub async fn get_credits_history(
    state: State<'_, AppState>,
    page: Option<u32>,
    page_size: Option<u32>,
) -> Result<Res<CreditsHistoryPageVo>, AppError> {
    let (client, _, context) = build_usage_client(&state).await?;
    let page = page.unwrap_or(1).max(1) as i64;
    let page_size = page_size.unwrap_or(20).clamp(1, 50) as i64;
    let result = client.call_history(&context, page, page_size).await?;
    Ok(Res::ok(CreditsHistoryPageVo {
        total: result.total.unwrap_or(0),
        items: result.items.unwrap_or_default().into_iter().map(Into::into).collect(),
    }))
}

/// 查询签到状态（今日是否已签、连续天数、奖励规则档位与最近记录）
#[tauri::command(rename_all = "camelCase")]
pub async fn get_checkin_status(
    state: State<'_, AppState>,
) -> Result<Res<CheckinStatusVo>, AppError> {
    let (_, checkin_client, context) = build_usage_client(&state).await?;
    let status = checkin_client.status(&context).await?;
    Ok(Res::ok(status.into()))
}

/// 每日签到（每人每个自然日仅一次，重复签到由服务端拒绝；成功返回本次签到记录）
#[tauri::command(rename_all = "camelCase")]
pub async fn daily_checkin(state: State<'_, AppState>) -> Result<Res<CheckinRecordVo>, AppError> {
    let (_, checkin_client, context) = build_usage_client(&state).await?;
    let record = checkin_client.checkin(&context).await?;
    tracing::info!("[credits] daily_checkin date={:?} points={}", record.checkin_date, record.points.unwrap_or(0.0));
    Ok(Res::ok(CheckinRecordVo {
        id: record.id,
        checkin_date: record.checkin_date,
        continuous_days: record.continuous_days,
        points: record.points.unwrap_or(0.0),
        created_at: record.created_at,
    }))
}
