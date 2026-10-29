//! 模型请求自动重试机制
//!
//! 针对可重试失败（HTTP 429 限流 / 408 超时 / 5xx 服务端错误 / 网络错误）自动重试：
//! 最多 [`MAX_RETRIES`] 次，等待时间按质数递增
//! `31 + 37 + 41 + 43 + 47 + 53 + 59 + 61 = 372` 秒（合计至少 5 分钟），
//! 保证限流恢复窗口内任务仍能继续执行。
//!
//! 不可重试失败（401/403 鉴权、400 参数错误等业务性错误）立即终止，不做无意义重试。
//! 等待期间调用方（如 ReAct 引擎的停止令牌 `tokio::select!`）放弃未来即可取消等待。

use std::future::Future;
use std::time::Duration;

/// 最大重试次数（不含首次请求；总尝试次数 = 1 + MAX_RETRIES = 9 次）
pub const MAX_RETRIES: u32 = 8;

/// 每次重试前等待的秒数：递增质数序列，合计 372 秒（≥ 5 分钟）
pub const RETRY_DELAY_SECS: [u64; MAX_RETRIES as usize] = [31, 37, 41, 43, 47, 53, 59, 61];

/// 判断 HTTP 状态码是否值得重试：请求超时(408)、过早数据(425)、限流(429) 与全部 5xx
pub fn is_retryable_status(status: u16) -> bool {
    matches!(status, 408 | 425 | 429) || (500..=599).contains(&status)
}

/// 单次请求尝试的结果错误
#[derive(Debug, Clone)]
pub enum AttemptError {
    /// 可重试失败（429/5xx/网络错误），携带错误码与人类可读原因
    Retryable { code: i32, message: String },
    /// 不可重试失败（401/403/400 等），立即终止重试
    Fatal { code: i32, message: String },
}

impl AttemptError {
    pub fn message(&self) -> &str {
        match self {
            Self::Retryable { message, .. } | Self::Fatal { message, .. } => message,
        }
    }

    pub fn code(&self) -> i32 {
        match self {
            Self::Retryable { code, .. } | Self::Fatal { code, .. } => *code,
        }
    }
}

/// 带自动重试的请求执行。
///
/// `send` 每次调用都重新发起一次完整请求；`on_retry` 在每次决定重试时回调
/// （`attempt` 从 1 开始，`delay_secs` 为本次等待秒数，`reason` 为上次失败原因），
/// 调用方借此向 UI 派发重试事件。
///
/// 返回 `Err((code, message))`：重试耗尽（message 末尾追加重试次数说明）或遇到不可重试失败。
pub async fn send_with_retry<T, Fut, FutFactory>(
    mut send: FutFactory,
    on_retry: impl Fn(u32, u64, &str),
) -> Result<T, (i32, String)>
where
    FutFactory: FnMut() -> Fut,
    Fut: Future<Output = Result<T, AttemptError>>,
{
    let mut last_code = 0;
    let mut last_reason = String::new();
    for attempt in 0..=MAX_RETRIES {
        if attempt > 0 {
            let delay_secs = RETRY_DELAY_SECS[(attempt - 1) as usize];
            tracing::warn!(
                "[model-retry] 第 {}/{} 次重试，等待 {} 秒，原因: {}",
                attempt,
                MAX_RETRIES,
                delay_secs,
                last_reason
            );
            on_retry(attempt, delay_secs, &last_reason);
            tokio::time::sleep(Duration::from_secs(delay_secs)).await;
        }
        match send().await {
            Ok(value) => return Ok(value),
            Err(AttemptError::Fatal { code, message }) => return Err((code, message)),
            Err(AttemptError::Retryable { code, message }) => {
                last_code = code;
                last_reason = message;
            }
        }
    }
    Err((
        last_code,
        format!("{}；已自动重试 {} 次仍失败", last_reason, MAX_RETRIES),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    #[tokio::test]
    async fn retries_then_succeeds() {
        let calls = Arc::new(AtomicU32::new(0));
        let waits: Arc<std::sync::Mutex<Vec<(u32, u64, String)>>> =
            Arc::new(std::sync::Mutex::new(Vec::new()));
        let calls2 = calls.clone();
        let waits2 = waits.clone();
        let result: Result<u32, (i32, String)> = send_with_retry(
            move || {
                let n = calls2.fetch_add(1, Ordering::SeqCst);
                async move {
                    if n < 3 {
                        Err(AttemptError::Retryable {
                            code: 429,
                            message: format!("HTTP 429 Too Many Requests (call {})", n),
                        })
                    } else {
                        Ok(n)
                    }
                }
            },
            move |attempt, delay, reason| {
                waits2.lock().unwrap().push((attempt, delay, reason.to_string()));
            },
        )
        .await;
        assert_eq!(result.unwrap(), 3);
        let w = waits.lock().unwrap();
        assert_eq!(w.len(), 3);
        assert_eq!(w[0].0, 1);
        assert_eq!(w[0].1, RETRY_DELAY_SECS[0]);
        assert!(w[2].2.contains("call 2"));
    }

    #[tokio::test]
    async fn fatal_error_stops_immediately() {
        let calls = Arc::new(AtomicU32::new(0));
        let calls2 = calls.clone();
        let result: Result<(), (i32, String)> = send_with_retry(
            move || {
                let _ = calls2.fetch_add(1, Ordering::SeqCst);
                async {
                    Err(AttemptError::Fatal {
                        code: 401,
                        message: "HTTP 401 Unauthorized: invalid api key".to_string(),
                    })
                }
            },
            |_, _, _| panic!("fatal 不应触发重试回调"),
        )
        .await;
        let (code, msg) = result.unwrap_err();
        assert_eq!(code, 401);
        assert!(msg.contains("401"));
        assert_eq!(calls.load(Ordering::SeqCst), 1, "fatal 只应尝试一次");
    }

    #[test]
    fn retry_schedule_is_prime_and_total_at_least_five_minutes() {
        assert_eq!(RETRY_DELAY_SECS.len(), MAX_RETRIES as usize);
        let total: u64 = RETRY_DELAY_SECS.iter().sum();
        assert!(total >= 300, "合计等待 {} 秒应至少 5 分钟", total);
        // 递增且为质数
        let mut prev = 0;
        for &d in RETRY_DELAY_SECS.iter() {
            assert!(d > prev, "等待时间应递增");
            prev = d;
            assert!((2..d).all(|k| d % k != 0), "{} 应为质数", d);
        }
    }

    #[test]
    fn retryable_status_classification() {
        assert!(is_retryable_status(429));
        assert!(is_retryable_status(408));
        assert!(is_retryable_status(500));
        assert!(is_retryable_status(502));
        assert!(is_retryable_status(503));
        assert!(!is_retryable_status(400));
        assert!(!is_retryable_status(401));
        assert!(!is_retryable_status(403));
        assert!(!is_retryable_status(404));
        assert!(!is_retryable_status(200));
    }
}
