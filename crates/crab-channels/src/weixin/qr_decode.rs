//! QR 图片多格式解析
//!
//! 对应 Java: `WeixinClientLifecycleClient.resolveQrImage()` 的
//! PNG/JPEG/GIF/WebP/SVG/HTML 检测逻辑。
//!
//! SDK 的 `init` 回调返回 QR URL，本模块负责拉取并解析为
//! 前端可渲染的格式（data URI / SVG / Base64）。

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use serde::{Deserialize, Serialize};

use crate::{ChannelError, Result};

/// QR 图片解析结果
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "format", content = "data")]
pub enum QrImage {
    /// Data URI 格式（前端直接渲染）
    /// 格式: `data:image/png;base64,xxxx`
    DataUri(String),
    /// SVG 格式
    Svg(String),
    /// Base64 编码的图片
    Base64 {
        /// MIME 类型
        mime: String,
        /// Base64 编码内容
        data: String,
    },
    /// HTTP URL（前端自行拉取）
    Url(String),
}

/// QR 图片多格式解析
///
/// 支持的输入格式：
/// - `data:` URI
/// - HTTP/HTTPS URL（拉取并检测格式）
/// - SVG 字符串
/// - 纯 Base64（检测 PNG/JPEG/GIF/WebP）
pub async fn extract_qr_image(raw: &str) -> Result<QrImage> {
    if raw.starts_with("data:") {
        // data URI: data:image/png;base64,xxxx
        parse_data_uri(raw)
    } else if raw.starts_with("http://") || raw.starts_with("https://") {
        // HTTP URL，拉取图片并检测格式
        let bytes = fetch_remote_image(raw).await?;
        detect_image_format(bytes, Some(raw))
    } else if raw.starts_with("<svg") || raw.starts_with("<?xml") {
        // SVG 格式
        Ok(QrImage::Svg(raw.to_string()))
    } else {
        // 纯 Base64，尝试解码为 PNG/JPEG/GIF/WebP
        let bytes = BASE64
            .decode(raw.trim())
            .map_err(|e| ChannelError::Other(format!("Base64 解码失败: {e}")))?;
        detect_image_format(bytes, None)
    }
}

/// 解析 data URI
fn parse_data_uri(raw: &str) -> Result<QrImage> {
    // data:image/png;base64,xxxx
    if let Some(meta_end) = raw.find(',') {
        let meta = &raw[..meta_end]; // data:image/png;base64
        let data = &raw[meta_end + 1..];

        if meta.contains("base64") {
            // 提取 MIME 类型
            let _mime = meta
                .strip_prefix("data:")
                .and_then(|s| s.split(';').next())
                .unwrap_or("image/png")
                .to_string();

            // 验证 Base64 可解码
            BASE64
                .decode(data.trim())
                .map_err(|e| ChannelError::Other(format!("Data URI Base64 解码失败: {e}")))?;

            return Ok(QrImage::DataUri(raw.to_string()));
        } else {
            // 非 Base64 的 data URI（如 data:image/svg+xml,...）
            return Ok(QrImage::DataUri(raw.to_string()));
        }
    }
    Err(ChannelError::Other("无效的 data URI 格式".into()))
}

/// 拉取远程图片
async fn fetch_remote_image(url: &str) -> Result<Vec<u8>> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| ChannelError::Other(format!("创建 HTTP 客户端失败: {e}")))?;

    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| ChannelError::Other(format!("拉取 QR 图片失败: {e}")))?;

    if !resp.status().is_success() {
        return Err(ChannelError::Other(format!(
            "拉取 QR 图片失败: HTTP {}",
            resp.status()
        )));
    }

    let bytes = resp
        .bytes()
        .await
        .map_err(|e| ChannelError::Other(format!("读取 QR 图片失败: {e}")))?;

    Ok(bytes.to_vec())
}

/// 检测图片格式并构建 QrImage
///
/// 基于 Magic Number（文件头）检测 PNG/JPEG/GIF/WebP
fn detect_image_format(bytes: Vec<u8>, url: Option<&str>) -> Result<QrImage> {
    if bytes.is_empty() {
        return Err(ChannelError::Other("QR 图片数据为空".into()));
    }

    let mime = detect_mime_type(&bytes);

    // SVG 检测（如果内容以 <svg 或 <?xml 开头）
    if mime == "image/svg+xml" {
        let svg_str = String::from_utf8_lossy(&bytes).to_string();
        return Ok(QrImage::Svg(svg_str));
    }

    // 如果有 URL，返回 URL 供前端直接加载
    if let Some(url) = url {
        return Ok(QrImage::Url(url.to_string()));
    }

    // 否则返回 Base64 编码
    let b64 = BASE64.encode(&bytes);
    Ok(QrImage::Base64 {
        mime,
        data: b64,
    })
}

/// 基于 Magic Number 检测 MIME 类型
fn detect_mime_type(bytes: &[u8]) -> String {
    if bytes.len() >= 8 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
        "image/png".to_string()
    } else if bytes.len() >= 3 && &bytes[0..3] == b"\xff\xd8\xff" {
        "image/jpeg".to_string()
    } else if bytes.len() >= 6 && (&bytes[0..6] == b"GIF87a" || &bytes[0..6] == b"GIF89a") {
        "image/gif".to_string()
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "image/webp".to_string()
    } else if bytes.len() >= 5
        && (&bytes[0..5] == b"<svg " || &bytes[0..5] == b"<?xml")
    {
        "image/svg+xml".to_string()
    } else {
        "application/octet-stream".to_string()
    }
}

/// 将 QrImage 转换为前端可渲染的 data URI
///
/// 用于 Tauri 前端直接在 `<img src="...">` 中使用
pub fn to_data_uri(image: &QrImage) -> String {
    match image {
        QrImage::DataUri(uri) => uri.clone(),
        QrImage::Svg(svg) => {
            let encoded = urlencoding::encode(svg);
            format!("data:image/svg+xml,{}", encoded)
        }
        QrImage::Base64 { mime, data } => {
            format!("data:{};base64,{}", mime, data)
        }
        QrImage::Url(url) => url.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_detect_png_When_magic_number_matches() {
        let png_header = b"\x89PNG\r\n\x1a\n\x00\x00";
        let mime = detect_mime_type(png_header);
        assert_eq!(mime, "image/png");
    }

    #[test]
    fn should_detect_jpeg_When_magic_number_matches() {
        let jpeg_header = b"\xff\xd8\xff\xe0\x00\x10";
        let mime = detect_mime_type(jpeg_header);
        assert_eq!(mime, "image/jpeg");
    }

    #[test]
    fn should_detect_gif_When_magic_number_matches() {
        let gif_header = b"GIF89a\x00\x00";
        let mime = detect_mime_type(gif_header);
        assert_eq!(mime, "image/gif");
    }

    #[test]
    fn should_detect_webp_When_magic_number_matches() {
        let webp_header = b"RIFF\x00\x00\x00\x00WEBP";
        let mime = detect_mime_type(webp_header);
        assert_eq!(mime, "image/webp");
    }

    #[test]
    fn should_return_data_uri_When_input_is_data_uri() {
        let raw = "data:image/png;base64,iVBORw0KGgo=";
        let result = parse_data_uri(raw).unwrap();
        match result {
            QrImage::DataUri(uri) => assert_eq!(uri, raw),
            _ => panic!("期望 DataUri 变体"),
        }
    }

    #[test]
    fn should_return_svg_When_input_is_svg() {
        let raw = "<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>";
        let result = extract_qr_image_sync(raw);
        match result {
            QrImage::Svg(s) => assert!(s.contains("<svg")),
            _ => panic!("期望 Svg 变体"),
        }
    }

    /// 同步版本（用于测试）
    fn extract_qr_image_sync(raw: &str) -> QrImage {
        if raw.starts_with("data:") {
            parse_data_uri(raw).unwrap()
        } else if raw.starts_with("<svg") || raw.starts_with("<?xml") {
            QrImage::Svg(raw.to_string())
        } else {
            let bytes = BASE64.decode(raw.trim()).unwrap();
            let mime = detect_mime_type(&bytes);
            QrImage::Base64 {
                mime,
                data: raw.trim().to_string(),
            }
        }
    }
}
