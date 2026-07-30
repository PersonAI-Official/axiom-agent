//! HTTP 请求处理器模块
//!
//! 对应 Java: `handler/http/` 包
//!
//! 提供 HTTP 请求执行和网页内容抓取能力。

use serde::{Deserialize, Serialize};

/// HTTP 请求处理器
///
/// 对应 Java: `HttpRequestHandler`
///
/// 提供通用的 HTTP 请求执行能力。
/// 由上层模块提供具体实现并注入。
pub trait HttpExecHandler: Send + Sync {
    /// 执行 HTTP 请求
    ///
    /// # 参数
    /// - `method` - 请求方法 (GET/POST/PUT/DELETE)
    /// - `url` - 请求 URL
    /// - `headers` - 请求头 (可选)
    /// - `params` - 查询参数 (可选)
    /// - `body` - 请求体 (可选)
    ///
    /// # 返回
    /// HTTP 响应结果
    fn execute(
        &self,
        method: &str,
        url: &str,
        headers: Option<&serde_json::Map<String, serde_json::Value>>,
        params: Option<&serde_json::Map<String, serde_json::Value>>,
        body: Option<&str>,
    ) -> HttpResponse;
}

/// HTTP 响应结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HttpResponse {
    /// 状态码
    pub status_code: u16,
    /// 响应头
    pub headers: std::collections::HashMap<String, String>,
    /// 响应体
    pub body: String,
}

/// 网页抓取处理器
///
/// 对应 Java: `WebSearchHandler` 的网页抓取部分
///
/// 提供网页内容抓取并转换为可读文本的能力。
/// 由上层模块提供具体实现并注入。
pub trait WebFetchHandler: Send + Sync {
    /// 抓取网页并转换为可读文本
    ///
    /// # 参数
    /// - `url` - 网页 URL
    ///
    /// # 返回
    /// 可读文本内容
    fn fetch(&self, url: &str) -> Result<String, String>;
}
