//! 截图压缩：PNG 截图转 JPEG，保证 base64 长度不超过上限，
//! 避免整屏截图的 base64 撑爆下一次 LLM 请求导致 ReAct 循环中断

use base64::Engine;
use image::{DynamicImage, ExtendedColorType, ImageEncoder, imageops::FilterType};

const MAX_BASE64_LEN: usize = 60 * 1024;
const MAX_DIMENSION: u32 = 1568;
const JPEG_QUALITIES: [u8; 4] = [75, 55, 40, 25];
const SCALE_FACTOR: f32 = 0.6;
const MAX_SCALE_ROUNDS: usize = 5;

pub fn compress_screenshot(png_bytes: &[u8]) -> Result<String, String> {
    let decoded = image::load_from_memory(png_bytes)
        .map_err(|e| format!("[takeScreenshot] 截图解码失败: {}", e))?;
    let mut img = if decoded.width().max(decoded.height()) > MAX_DIMENSION {
        decoded.resize(MAX_DIMENSION, u32::MAX, FilterType::Triangle)
    } else {
        decoded
    };

    for _ in 0..MAX_SCALE_ROUNDS {
        for quality in JPEG_QUALITIES {
            let b64 = encode_jpeg_base64(&img, quality)?;
            if b64.len() <= MAX_BASE64_LEN {
                return Ok(format!("data:image/jpeg;base64,{}", b64));
            }
        }
        let new_width = ((img.width() as f32) * SCALE_FACTOR).max(1.0) as u32;
        if new_width >= img.width() {
            break;
        }
        img = img.resize(new_width, u32::MAX, FilterType::Triangle);
    }

    let b64 = encode_jpeg_base64(&img, JPEG_QUALITIES[JPEG_QUALITIES.len() - 1])?;
    Ok(format!("data:image/jpeg;base64,{}", b64))
}

fn encode_jpeg_base64(img: &DynamicImage, quality: u8) -> Result<String, String> {
    let rgb = img.to_rgb8();
    let mut buf: Vec<u8> = Vec::new();
    {
        let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, quality);
        encoder
            .write_image(rgb.as_raw(), rgb.width(), rgb.height(), ExtendedColorType::Rgb8)
            .map_err(|e| format!("[takeScreenshot] JPEG 编码失败: {}", e))?;
    }
    Ok(base64::engine::general_purpose::STANDARD.encode(&buf))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_test_png(width: u32, height: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_fn(width, height, |x, y| {
            image::Rgba([
                (x % 256) as u8,
                (y % 256) as u8,
                ((x * y) % 256) as u8,
                255,
            ])
        });
        let mut buf: Vec<u8> = Vec::new();
        let encoder = image::codecs::png::PngEncoder::new(&mut buf);
        image::ImageEncoder::write_image(
            encoder,
            img.as_raw(),
            width,
            height,
            ExtendedColorType::Rgba8,
        )
        .unwrap();
        buf
    }

    #[test]
    fn compress_large_png_within_base64_limit() {
        let png = make_test_png(2000, 1200);
        let result = compress_screenshot(&png).unwrap();
        let prefix = "data:image/jpeg;base64,";
        assert!(result.starts_with(prefix));
        assert!(result.len() - prefix.len() <= MAX_BASE64_LEN);
    }

    #[test]
    fn invalid_png_returns_err() {
        assert!(compress_screenshot(b"not a png").is_err());
    }
}
