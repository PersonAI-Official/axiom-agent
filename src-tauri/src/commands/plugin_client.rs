//! 插件客户端（堡垒机 Linux / Windows 客户端）版本检查与下载 Tauri 命令
//!
//! 复用 crab-serverapi `version` 模块的版本文件接口：
//! `GET /api/v1/versions/latest?product_code=axiom-agent-client` 查最新版本及 Linux/Windows 安装包，
//! `GET /api/v1/versions/{versionId}/download?os_type=...` 按平台实时获取签名下载地址。
//! 签名下载地址为临时地址，点击时实时获取，不缓存带出。

use crab_serverapi::version::{os_type, VersionClient, VersionPackage};
use crab_serverapi::{AuthorizedClientContext, ServerApiError};
use serde::Serialize;
use tauri::State;

use crate::config::AppState;
use crate::error::{AppError, Res};

/// 插件客户端产品编码（版本查询按产品隔离）
pub const PLUGIN_CLIENT_PRODUCT_CODE: &str = "axiom-agent-client";

/// 可下载的 Linux/Windows 安装包（osName 展示名 + 原始文件名；下载地址点击时实时获取）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginClientPackage {
    /// 平台编码（110: Windows x86 / 120: Windows x86_64 / 130: Windows arm64 /
    /// 310: Linux x86 / 320: Linux x86_64 / 330: Linux arm64）
    pub os_type: i32,
    /// 平台展示名：Windows x86 / Windows x86_64 / Windows ARM64 / Linux x86 / Linux x86_64 / Linux ARM64
    pub os_name: String,
    /// 安装包原始文件名（可为空）
    pub file_name: String,
}

/// 插件客户端检查结果（available=false 时前端隐藏下载区）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginClientInfo {
    /// 服务端是否存在可下载版本（未登录 / 404 / 网络异常时为 false）
    pub available: bool,
    /// 版本号（已去 v 前缀）
    pub version: String,
    /// 版本 ID（下载时按此实时查询签名地址）
    pub version_id: String,
    /// 可下载的 Linux/Windows 安装包列表（仅 os_type ∈ {110, 120, 130, 310, 320, 330}）
    pub packages: Vec<PluginClientPackage>,
}

impl PluginClientInfo {
    fn unavailable() -> Self {
        Self {
            available: false,
            version: String::new(),
            version_id: String::new(),
            packages: Vec::new(),
        }
    }
}

/// 服务端安装包 → 前端可展示的 Linux/Windows 包（仅保留 110/120/130/310/320/330）。
/// download_url 为临时签名地址，点击下载时实时获取，不在此带出
fn of_package(p: VersionPackage) -> Option<PluginClientPackage> {
    let os_type = p.os_type?;
    let os_name = match os_type {
        os_type::WINDOWS_X86 => "Windows x86",
        os_type::WINDOWS_X64 => "Windows x86_64",
        os_type::WINDOWS_ARM64 => "Windows ARM64",
        os_type::LINUX_X86 => "Linux x86",
        os_type::LINUX_X64 => "Linux x86_64",
        os_type::LINUX_ARM64 => "Linux ARM64",
        _ => return None,
    };
    Some(PluginClientPackage {
        os_type,
        os_name: os_name.to_string(),
        file_name: p.file_name.unwrap_or_default(),
    })
}

/// 检查插件客户端最新版本
///
/// - 未登录（无 token）直接返回 available=false 而不是报错；
/// - 服务端无该产品版本（404）或网络异常：tracing::warn 后同样返回 available=false，
///   前端下载区隐藏，不打扰用户。
#[tauri::command(rename_all = "camelCase")]
pub async fn plugin_client_check(
    state: State<'_, AppState>,
) -> Result<Res<PluginClientInfo>, AppError> {
    let server_url = state
        .get_config_value("serverurl")
        .await
        .ok_or_else(|| AppError::Business("服务端基础地址未配置".into()))?;
    let token = state
        .get_config_value("serverAuthToken")
        .await
        .filter(|t| !t.is_empty());
    let Some(token) = token else {
        return Ok(Res::ok(PluginClientInfo::unavailable()));
    };

    let context = AuthorizedClientContext::new()
        .with_token(&token)
        .with_product_code(crate::updater::PRODUCT_CODE)
        .with_product_version(crate::updater::PRODUCT_VERSION);
    let client = match VersionClient::new(&server_url) {
        Ok(client) => client,
        Err(e) => {
            tracing::warn!(error = %e, "创建版本查询客户端失败，插件客户端下载区隐藏");
            return Ok(Res::ok(PluginClientInfo::unavailable()));
        }
    };
    let latest = match client
        .latest_with_product_code(&context, Some(PLUGIN_CLIENT_PRODUCT_CODE))
        .await
    {
        Ok(latest) => latest,
        // 服务端无该产品版本文件（404）→ 不可下载
        Err(ServerApiError::Business { code: 404, .. }) => {
            tracing::warn!("服务端无插件客户端版本（product_code={PLUGIN_CLIENT_PRODUCT_CODE}，404），下载区隐藏");
            return Ok(Res::ok(PluginClientInfo::unavailable()));
        }
        // 其余错误（TLS/DNS/超时等）同样隐藏下载区，不打扰用户
        Err(e) => {
            tracing::warn!(error = %e, "查询插件客户端版本失败，下载区隐藏");
            return Ok(Res::ok(PluginClientInfo::unavailable()));
        }
    };

    // 去 v 前缀（参照 updater 比较版本前的处理）
    let version = latest
        .version_number
        .unwrap_or_default()
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();
    if version.is_empty() {
        tracing::warn!("服务端插件客户端版本信息缺少版本号，下载区隐藏");
        return Ok(Res::ok(PluginClientInfo::unavailable()));
    }
    let version_id = latest
        .id
        .ok_or_else(|| AppError::Business("服务端版本信息缺少版本ID".into()))?;

    // 仅保留 Linux/Windows 包（110/120/130/310/320/330）；是否可下载由前端按「有版本 + 有包」判断
    let packages = latest
        .packages
        .unwrap_or_default()
        .into_iter()
        .filter_map(of_package)
        .collect::<Vec<_>>();

    Ok(Res::ok(PluginClientInfo {
        available: true,
        version,
        version_id,
        packages,
    }))
}

/// 按版本 + 平台实时获取插件客户端签名下载地址（临时地址，须立即使用）
#[tauri::command(rename_all = "camelCase")]
pub async fn plugin_client_download_url(
    state: State<'_, AppState>,
    version_id: String,
    os_type: i32,
) -> Result<Res<String>, AppError> {
    let server_url = state
        .get_config_value("serverurl")
        .await
        .ok_or_else(|| AppError::Business("服务端基础地址未配置".into()))?;
    let token = state
        .get_config_value("serverAuthToken")
        .await
        .filter(|t| !t.is_empty())
        .ok_or_else(|| AppError::Business("客户端授权token不存在，请先登录".into()))?;

    let context = AuthorizedClientContext::new()
        .with_token(&token)
        .with_product_code(crate::updater::PRODUCT_CODE)
        .with_product_version(crate::updater::PRODUCT_VERSION);
    let client = VersionClient::new(&server_url)?;
    let download_url = client
        .download(&context, &version_id, os_type)
        .await?
        .download_url
        .ok_or_else(|| AppError::Business("服务端未返回下载地址".into()))?;
    Ok(Res::ok(download_url))
}