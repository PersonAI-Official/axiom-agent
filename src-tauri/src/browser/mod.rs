//! 浏览器处理器实现模块
//!
//! 提供三种浏览器处理器实现：
//! - `EmbeddedBrowserHandler`：Windows 内嵌 WebView 模式
//! - `ExternalBrowserHandler`：Mac / Linux CDP 外部浏览器模式
//! - `HeadlessBrowserHandler`：CLI 无头浏览器模式

#[cfg(target_os = "windows")]
pub mod embedded_handler;
#[cfg(not(target_os = "windows"))]
pub mod external_handler;
pub mod headless_handler;
pub mod screenshot_compress;

#[cfg(target_os = "windows")]
pub use embedded_handler::EmbeddedBrowserHandler;
#[cfg(not(target_os = "windows"))]
pub use external_handler::ExternalBrowserHandler;
pub use headless_handler::HeadlessBrowserHandler;
