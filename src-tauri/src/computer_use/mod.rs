//! 桌面控制处理器实现模块
//!
//! 提供通过操作系统无障碍 API（Accessibility Tree）控制桌面的能力。
//! 不同操作系统有不同的实现：
//! - Windows: 使用 UI Automation (UIA) COM 接口
//! - macOS: 使用 AXUIElement API + CoreGraphics Event
//! - Linux: 使用 AT-SPI2 D-Bus 接口 + xdotool

#[cfg(target_os = "windows")]
pub mod windows_handler;

#[cfg(target_os = "macos")]
pub mod mac_handler;

#[cfg(target_os = "linux")]
pub mod linux_handler;

#[cfg(target_os = "windows")]
pub use windows_handler::WindowsComputerUseHandler;

#[cfg(target_os = "macos")]
pub use mac_handler::MacComputerUseHandler;

#[cfg(target_os = "linux")]
pub use linux_handler::LinuxComputerUseHandler;
