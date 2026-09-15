//! 应用配置（写死，随发布维护）

/// 当前系统版本号（编译期取自 src-tauri/Cargo.toml 的 package.version，发版只需改 Cargo.toml）
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
