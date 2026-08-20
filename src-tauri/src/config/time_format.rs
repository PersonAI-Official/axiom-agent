//! 时间展示格式化：库内时间均为 UTC（SQLite CURRENT_TIMESTAMP / Utc::now()），
//! 展示给用户或拼进发给智能体/通知渠道的内容前统一转系统本地时区。

/// UTC「YYYY-MM-DD HH:MM:SS」转本地时区同格式；解析失败原样返回，避免内容丢失
pub fn local_time(utc_time: Option<&str>) -> String {
    let s = utc_time.unwrap_or("");
    chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S")
        .map(|naive| {
            chrono::DateTime::<chrono::Utc>::from_naive_utc_and_offset(naive, chrono::Utc)
                .with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|_| s.to_string())
}

/// UTC RFC3339（如 `2026-08-20T07:21:14+00:00`）转本地「YYYY-MM-DD HH:MM:SS」；
/// 解析失败原样返回
pub fn local_time_rfc3339(utc_time: Option<&str>) -> String {
    let s = utc_time.unwrap_or("");
    chrono::DateTime::parse_from_rfc3339(s)
        .map(|dt| {
            dt.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|_| s.to_string())
}

/// 本地墙钟时间 → UTC「YYYY-MM-DD HH:MM:SS」。
/// 用于按本地小时/日分桶后，回查库内 UTC 时间字段（create_time 等）时转换查询边界；
/// 本地时间不存在（夏令时跳变等极端情况）时退化为原样格式化
pub fn local_naive_to_utc(naive: chrono::NaiveDateTime) -> String {
    use chrono::TimeZone;
    chrono::Local
        .from_local_datetime(&naive)
        .earliest()
        .map(|dt| {
            dt.with_timezone(&chrono::Utc)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|| naive.format("%Y-%m-%d %H:%M:%S").to_string())
}

/// 先按「YYYY-MM-DD HH:MM:SS」、再按 RFC3339 解析为 UTC 并转本地；都失败原样返回。
/// 用于来源格式不统一的场景（如导出内容混用 CURRENT_TIMESTAMP 与 to_rfc3339()）
pub fn local_time_any(utc_time: Option<&str>) -> String {
    let s = utc_time.unwrap_or("");
    let out = local_time(Some(s));
    if out != s {
        return out;
    }
    local_time_rfc3339(Some(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_local_time_passthrough_on_invalid() {
        assert_eq!(local_time(None), "");
        assert_eq!(local_time(Some("not-a-time")), "not-a-time");
    }

    #[test]
    fn test_local_time_rfc3339_passthrough_on_invalid() {
        assert_eq!(local_time_rfc3339(None), "");
        assert_eq!(local_time_rfc3339(Some("not-a-time")), "not-a-time");
    }

    #[test]
    fn test_local_time_roundtrip_utc_offset() {
        // 转换结果与输入的差应为本地时区偏移的整分钟数
        let out = local_time(Some("2026-08-20 07:21:14"));
        let naive_in = chrono::NaiveDateTime::parse_from_str("2026-08-20 07:21:14", "%Y-%m-%d %H:%M:%S").unwrap();
        let naive_out = chrono::NaiveDateTime::parse_from_str(&out, "%Y-%m-%d %H:%M:%S").unwrap();
        let offset_mins = chrono::Local::now().offset().local_minus_utc() / 60;
        assert_eq!(
            (naive_out - naive_in).num_minutes(),
            i64::from(offset_mins)
        );
    }
}
