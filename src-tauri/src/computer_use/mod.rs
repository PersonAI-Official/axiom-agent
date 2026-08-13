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

/// 截图 data URL 的 base64 部分最大长度（80KB）
const SCREENSHOT_MAX_BASE64_LEN: usize = 80 * 1024;

/// 将截图编码为不超过 80KB 的 JPEG data URL
///
/// 逐级降低分辨率和 JPEG 质量，直到 base64 编码后不超过 80KB，
/// 保证加载到模型上下文的图片体积可控。
/// `cursor` 为光标屏幕坐标（相对 origin），Some 时在图上绘制醒目圆环标记光标位置。
#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
pub(crate) fn screenshot_to_data_url(
    image_bytes: &[u8],
    cursor: Option<(i32, i32)>,
    origin: (i32, i32),
) -> Result<String, String> {
    use base64::Engine;
    let mut img = image::load_from_memory(image_bytes)
        .map_err(|e| format!("解析截图失败: {}", e))?;

    if let Some((cx, cy)) = cursor {
        let mut rgba = img.to_rgba8();
        draw_cursor_indicator(&mut rgba, cx - origin.0, cy - origin.1);
        img = image::DynamicImage::ImageRgba8(rgba);
    }

    // base64 编码后长度约为原始字节的 4/3，原始字节上限取 60KB
    const MAX_RAW_BYTES: usize = SCREENSHOT_MAX_BASE64_LEN / 4 * 3;
    for scale in [1.0f32, 0.75, 0.5, 0.35, 0.25, 0.15, 0.08] {
        let scaled = if scale < 1.0 {
            let w = ((img.width() as f32) * scale).round().max(1.0) as u32;
            let h = ((img.height() as f32) * scale).round().max(1.0) as u32;
            img.resize(w, h, image::imageops::FilterType::Triangle)
        } else {
            img.clone()
        };
        for quality in [80u8, 60, 40, 25, 10] {
            let mut buf = Vec::new();
            let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, quality);
            scaled
                .write_with_encoder(encoder)
                .map_err(|e| format!("JPEG 编码失败: {}", e))?;
            if buf.len() <= MAX_RAW_BYTES {
                return Ok(format!(
                    "data:image/jpeg;base64,{}",
                    base64::engine::general_purpose::STANDARD.encode(&buf)
                ));
            }
        }
    }
    Err(format!(
        "截图过大，压缩后仍超过 {}KB",
        SCREENSHOT_MAX_BASE64_LEN / 1024
    ))
}

/// 在截图上绘制光标位置标记：白边红环，中心即光标热点，便于模型定位鼠标
#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
fn draw_cursor_indicator(img: &mut image::RgbaImage, cx: i32, cy: i32) {
    let (w, h) = (img.width() as i32, img.height() as i32);
    let (red, white) = (image::Rgba([220, 30, 30, 255]), image::Rgba([255, 255, 255, 255]));
    for dy in -16..=16 {
        for dx in -16..=16 {
            let dist = ((dx * dx + dy * dy) as f64).sqrt();
            let color = if (11.0..=14.0).contains(&dist) {
                white
            } else if (8.0..11.0).contains(&dist) {
                red
            } else {
                continue;
            };
            let (px, py) = (cx + dx, cy + dy);
            if px >= 0 && py >= 0 && px < w && py < h {
                img.put_pixel(px as u32, py as u32, color);
            }
        }
    }
}

/// 简单随机数生成器（xorshift64*），避免引入 rand 依赖
#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
pub(crate) struct SimpleRng(u64);

#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
impl SimpleRng {
    pub(crate) fn new() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E3779B97F4A7C15);
        Self((nanos ^ 0x9E3779B97F4A7C15) | 1)
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// 生成 [min, max] 闭区间随机整数
    pub(crate) fn range(&mut self, min: i32, max: i32) -> i32 {
        if min >= max {
            return min;
        }
        min + (self.next_u64() % ((max - min + 1) as u64)) as i32
    }

    /// 随机间隔睡眠 [min_ms, max_ms] 毫秒
    pub(crate) fn sleep_ms(&mut self, min_ms: u64, max_ms: u64) {
        let ms = self.range(min_ms as i32, max_ms as i32) as u64;
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}

/// 生成模拟人手的鼠标移动轨迹
///
/// 贝塞尔弧线（随机控制点偏移）+ smoothstep 缓动（先慢后快再慢）+ 逐点随机抖动，
/// 避免匀速直线/瞬移被脚本检测工具识别为自动化操作。
#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
pub(crate) fn human_path(from: (i32, i32), to: (i32, i32), rng: &mut SimpleRng) -> Vec<(i32, i32)> {
    let dx = (to.0 - from.0) as f64;
    let dy = (to.1 - from.1) as f64;
    let dist = (dx * dx + dy * dy).sqrt();
    if dist < 3.0 {
        return vec![to];
    }
    let steps = ((dist / 15.0) as i32).clamp(8, 60);
    // 垂直于移动方向的随机控制点，形成自然弧线
    let nx = -dy / dist;
    let ny = dx / dist;
    let quarter = (dist as i32 / 4).max(1);
    let offset = rng.range(-quarter, quarter) as f64;
    let ctrl = (from.0 as f64 + dx / 2.0 + nx * offset, from.1 as f64 + dy / 2.0 + ny * offset);

    let mut points = Vec::with_capacity(steps as usize);
    for i in 1..=steps {
        let t = i as f64 / steps as f64;
        let t = t * t * (3.0 - 2.0 * t);
        let mt = 1.0 - t;
        let mut px = mt * mt * from.0 as f64 + 2.0 * mt * t * ctrl.0 + t * t * to.0 as f64;
        let mut py = mt * mt * from.1 as f64 + 2.0 * mt * t * ctrl.1 + t * t * to.1 as f64;
        // 终点不抖动，保证落点精确
        if i < steps {
            px += rng.range(-2, 2) as f64;
            py += rng.range(-2, 2) as f64;
        }
        points.push((px.round() as i32, py.round() as i32));
    }
    points
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_test_png(width: u32, height: u32) -> Vec<u8> {
        let mut img = image::RgbaImage::new(width, height);
        for (x, y, px) in img.enumerate_pixels_mut() {
            // 渐变 + 伪噪声，接近真实截图的复杂度
            let n = (x.wrapping_mul(31) ^ y.wrapping_mul(17)) as u8;
            *px = image::Rgba([(x % 256) as u8, (y % 256) as u8, n, 255]);
        }
        let mut buf = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
            .unwrap();
        buf
    }

    #[test]
    fn test_screenshot_compressed_under_80k() {
        let png = make_test_png(2560, 1440);
        let data_url = screenshot_to_data_url(&png, None, (0, 0)).unwrap();
        assert!(data_url.starts_with("data:image/jpeg;base64,"));
        let base64_len = data_url.len() - "data:image/jpeg;base64,".len();
        assert!(
            base64_len <= SCREENSHOT_MAX_BASE64_LEN,
            "base64 长度 {} 超过上限 {}",
            base64_len,
            SCREENSHOT_MAX_BASE64_LEN
        );
    }

    #[test]
    fn test_cursor_indicator_drawn() {
        let mut img = image::RgbaImage::new(100, 100);
        for px in img.pixels_mut() {
            *px = image::Rgba([10, 10, 10, 255]);
        }
        draw_cursor_indicator(&mut img, 50, 50);
        // 圆环上的点应为红色
        assert_eq!(*img.get_pixel(50 + 9, 50), image::Rgba([220, 30, 30, 255]));
        // 白边上的点
        assert_eq!(*img.get_pixel(50 + 12, 50), image::Rgba([255, 255, 255, 255]));
        // 中心不被遮挡
        assert_eq!(*img.get_pixel(50, 50), image::Rgba([10, 10, 10, 255]));
    }

    #[test]
    fn test_cursor_indicator_out_of_bounds_no_panic() {
        let mut img = image::RgbaImage::new(20, 20);
        draw_cursor_indicator(&mut img, -100, -100);
        draw_cursor_indicator(&mut img, 500, 500);
    }

    #[test]
    fn test_human_path_endpoints() {
        let mut rng = SimpleRng::new();
        let path = human_path((10, 10), (800, 600), &mut rng);
        assert!(path.len() >= 8, "轨迹点数过少: {}", path.len());
        // 终点必须精确，不允许抖动偏移
        assert_eq!(*path.last().unwrap(), (800, 600));
    }

    #[test]
    fn test_human_path_short_distance() {
        let mut rng = SimpleRng::new();
        let path = human_path((100, 100), (101, 101), &mut rng);
        assert_eq!(path, vec![(101, 101)]);
    }

    #[test]
    fn test_human_path_not_straight_line() {
        // 多次采样，至少一次轨迹偏离两点直线（弧线 + 抖动生效）
        let mut rng = SimpleRng::new();
        let mut has_deviation = false;
        for _ in 0..10 {
            let path = human_path((0, 0), (600, 0), &mut rng);
            if path.iter().any(|&(_, y)| y != 0) {
                has_deviation = true;
                break;
            }
        }
        assert!(has_deviation, "轨迹始终是直线，缺少拟人弧度");
    }
}
