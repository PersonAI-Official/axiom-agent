//! 共享出网 HTTP 工具（从 widget HTTP 数据源白名单/SSRF 校验逻辑中提取）
//!
//! 提供白名单校验、DNS 级 SSRF 拦截、响应体大小限制等安全出口的 HTTP GET 能力，
//! 供 Prometheus 外部指标源等需要出网的模块复用。

use std::net::IpAddr;

use futures_util::StreamExt;

use crate::error::AppError;

const HTTP_MAX_TIMEOUT_MS: u64 = 10_000;
const HTTP_MAX_REDIRECTS: usize = 5;
const HTTP_MAX_RESPONSE_BYTES: usize = 1024 * 1024;

/// 指标查询控制台放宽上限：用户配置的可信观测端点（白名单 + 高级等级门禁），
/// 聚合前的原始查询可能返回 MB 级大响应
pub const HTTP_MAX_QUERY_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

/// 解析白名单配置文本为条目列表（小写、去空行、去注释）
pub fn parse_allowlist(raw: &str) -> Vec<String> {
    raw.lines()
        .map(|l| l.trim().to_ascii_lowercase())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect()
}

/// 白名单匹配：条目为 `scheme://host[:port]` 时要求 scheme+host+port 全等；
/// 条目为裸 host 时仅匹配 host（不限 scheme/端口）
pub fn allowlist_allows(entries: &[String], url: &url::Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    entries.iter().any(|entry| {
        if let Some(rest) = entry
            .strip_prefix("http://")
            .or_else(|| entry.strip_prefix("https://"))
        {
            let entry_scheme = if entry.starts_with("http://") {
                "http"
            } else {
                "https"
            };
            if entry_scheme != url.scheme() {
                return false;
            }
            let (entry_host, entry_port) = split_host_port(rest);
            if !entry_host.eq_ignore_ascii_case(host) {
                return false;
            }
            match entry_port {
                Some(p) => url.port_or_known_default() == Some(p),
                None => true,
            }
        } else {
            !rest_has_path_or_scheme(entry) && split_host_port(entry).0.eq_ignore_ascii_case(host)
        }
    })
}

fn rest_has_path_or_scheme(entry: &str) -> bool {
    entry.contains('/') || entry.contains("://")
}

/// `host:port` 拆分（IPv6 形如 `[::1]:8080`）
fn split_host_port(s: &str) -> (&str, Option<u16>) {
    if s.starts_with('[') {
        if let Some(end) = s.find(']') {
            let host = &s[..end + 1];
            let port = s[end + 1..]
                .strip_prefix(':')
                .and_then(|p| p.parse::<u16>().ok());
            return (host, port);
        }
        return (s, None);
    }
    match s.rsplit_once(':') {
        Some((h, p)) => match p.parse::<u16>() {
            Ok(port) => (h, Some(port)),
            Err(_) => (s, None),
        },
        None => (s, None),
    }
}

/// SSRF：是否属于禁止访问的地址（回环/私网/链路本地/组播/未指定；v4-mapped v6 按其 v4 判断）
fn ip_is_blocked(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_multicast()
                || v4.is_unspecified()
                || v4.octets()[0] == 0
        }
        IpAddr::V6(v6) => {
            if v6.is_loopback() || v6.is_unspecified() || v6.is_multicast() {
                return true;
            }
            if v6.segments()[0] & 0xfe00 == 0xfc00 {
                return true;
            }
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return ip_is_blocked(IpAddr::V4(mapped));
            }
            false
        }
    }
}

/// 校验目标 URL：scheme + 白名单 + 可选逐 IP SSRF 检查
async fn validate_http_target(
    url: url::Url,
    display_host: &str,
    entries: &[String],
    allow_intranet: bool,
) -> Result<url::Url, AppError> {
    if url.scheme() != "http" && url.scheme() != "https" {
        return Err(AppError::Validation("仅允许 http/https 协议".into()));
    }
    if !allowlist_allows(entries, &url) {
        return Err(AppError::Validation(format!(
            "目标 {display_host} 不在 HTTP 出网白名单中，请先在设置中添加白名单"
        )));
    }
    if allow_intranet {
        return Ok(url);
    }
    let host = url
        .host_str()
        .ok_or_else(|| AppError::Validation("URL 缺少主机名".into()))?;
    let ips: Vec<IpAddr> = match host.trim_matches(['[', ']']).parse::<IpAddr>() {
        Ok(ip) => vec![ip],
        Err(_) => {
            let port = url
                .port_or_known_default()
                .ok_or_else(|| AppError::Validation("无法确定目标端口".into()))?;
            let addrs = tokio::net::lookup_host((host, port))
                .await
                .map_err(|e| AppError::Validation(format!("域名解析失败 {display_host}: {e}")))?;
            addrs.map(|a| a.ip()).collect()
        }
    };
    if ips.is_empty() {
        return Err(AppError::Validation(format!("域名无解析结果：{display_host}")));
    }
    if ips.iter().any(|ip| ip_is_blocked(*ip)) {
        return Err(AppError::Validation(format!(
            "禁止访问内网/保留地址（{display_host} 解析含受限 IP）。如需访问内网服务，请在设置中开启「允许访问内网地址」"
        )));
    }
    Ok(url)
}

/// 发起安全出网 GET 请求，返回 (status, body)
///
/// `authorization` 为 (鉴权 scheme, 凭据)，如 `("Bearer", token)` / `("Token", token)`；
/// 拼接为 `Authorization: {scheme} {token}` 请求头。
/// `max_bytes` 响应体上限（None = 默认 1MB；指标查询控制台传 HTTP_MAX_QUERY_RESPONSE_BYTES）
pub async fn fetch_text(
    url: &str,
    allowlist: &[String],
    allow_intranet: bool,
    authorization: Option<(&str, &str)>,
    max_bytes: Option<usize>,
) -> Result<(u16, String), AppError> {
    let parsed = url::Url::parse(url).map_err(|e| AppError::Validation(format!("URL 非法: {e}")))?;
    let display_host = parsed.host_str().unwrap_or("?").to_string();
    let mut current = validate_http_target(parsed, &display_host, allowlist, allow_intranet).await?;

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_millis(HTTP_MAX_TIMEOUT_MS))
        .build()
        .map_err(|e| AppError::Internal(e.to_string()))?;

    for _hop in 0..=HTTP_MAX_REDIRECTS {
        let mut builder = client.get(current.as_str());
        if let Some((scheme, token)) = authorization {
            builder = builder.header(reqwest::header::AUTHORIZATION, format!("{scheme} {token}"));
        }
        let resp = builder.send().await.map_err(|e| {
            AppError::Business(format!("HTTP 请求失败: {e}"))
        })?;
        let status = resp.status();
        if status.is_redirection() {
            let location = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| AppError::Business("重定向响应缺少 Location".into()))?;
            let next = current
                .join(location)
                .map_err(|e| AppError::Business(format!("重定向地址非法: {e}")))?;
            let next_display = next.host_str().unwrap_or("?").to_string();
            current = validate_http_target(next, &next_display, allowlist, allow_intranet).await?;
            continue;
        }
        let bytes = read_capped(resp, max_bytes.unwrap_or(HTTP_MAX_RESPONSE_BYTES)).await.map_err(|e| {
            AppError::Business(format!("读取响应失败: {e}"))
        })?;
        return Ok((status.as_u16(), String::from_utf8_lossy(&bytes).into_owned()));
    }
    Err(AppError::Business("重定向次数超过上限".into()))
}

/// 发起安全出网请求（GET 或 POST JSON），支持额外自定义头，返回 (status, body)
///
/// `extra_headers` 为模板自定义头（如 x-poseidon-env）；`json_body` 非空时用
/// POST（application/json），否则 GET。`authorization` 为 (鉴权 scheme, 凭据)。
pub async fn fetch_json_request(
    url: &str,
    extra_headers: &[(&str, &str)],
    json_body: Option<&str>,
    allowlist: &[String],
    allow_intranet: bool,
    authorization: Option<(&str, &str)>,
    max_bytes: Option<usize>,
) -> Result<(u16, String), AppError> {
    let parsed = url::Url::parse(url).map_err(|e| AppError::Validation(format!("URL 非法: {e}")))?;
    let display_host = parsed.host_str().unwrap_or("?").to_string();
    let mut current = validate_http_target(parsed, &display_host, allowlist, allow_intranet).await?;

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_millis(HTTP_MAX_TIMEOUT_MS))
        .build()
        .map_err(|e| AppError::Internal(e.to_string()))?;

    for _hop in 0..=HTTP_MAX_REDIRECTS {
        let mut builder = if json_body.is_some() {
            client
                .post(current.as_str())
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(json_body.unwrap().to_string())
        } else {
            client.get(current.as_str())
        };
        if let Some((scheme, token)) = authorization {
            builder = builder.header(reqwest::header::AUTHORIZATION, format!("{scheme} {token}"));
        }
        for (k, v) in extra_headers {
            builder = builder.header(*k, *v);
        }
        let resp = builder.send().await.map_err(|e| {
            AppError::Business(format!("HTTP 请求失败: {e}"))
        })?;
        let status = resp.status();
        if status.is_redirection() {
            let location = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| AppError::Business("重定向响应缺少 Location".into()))?;
            let next = current
                .join(location)
                .map_err(|e| AppError::Business(format!("重定向地址非法: {e}")))?;
            let next_display = next.host_str().unwrap_or("?").to_string();
            current = validate_http_target(next, &next_display, allowlist, allow_intranet).await?;
            continue;
        }
        let bytes = read_capped(resp, max_bytes.unwrap_or(HTTP_MAX_RESPONSE_BYTES)).await.map_err(|e| {
            AppError::Business(format!("读取响应失败: {e}"))
        })?;
        return Ok((status.as_u16(), String::from_utf8_lossy(&bytes).into_owned()));
    }
    Err(AppError::Business("重定向次数超过上限".into()))
}

async fn read_capped(resp: reqwest::Response, max_bytes: usize) -> Result<Vec<u8>, String> {
    let limit_mb = max_bytes / 1024 / 1024;
    if let Some(len) = resp.content_length() {
        if len > max_bytes as u64 {
            return Err(format!("响应超过 {limit_mb}MB 上限"));
        }
    }
    let mut buf = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| e.to_string())?;
        if buf.len() + chunk.len() > max_bytes {
            return Err(format!("响应超过 {limit_mb}MB 上限"));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}
