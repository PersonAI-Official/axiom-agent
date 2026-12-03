//! 图片像素 Token 估算
//!
//! 从多模态消息中的图片 URL（`data:image/...;base64,...` 或裸 base64）解析
//! 二进制头部，提取像素尺寸（不解码像素、不做网络 IO），按模型家族公式估算
//! 单张图片占用的 token：
//!
//! - Claude 系（模型名含 claude / opus / sonnet / haiku）：
//!   `min(4784, ⌈w/28⌉ × ⌈h/28⌉)`
//! - 通用多模态系（其余模型）：
//!   `min(4096, ⌈⌈w/32⌉ × ⌈h/32⌉ × 1.2⌉)`
//! - 无法解析尺寸（含 `http(s)://` 外链、截断/损坏数据）：保底预留 1500
//!
//! 支持格式与解码策略：
//! - PNG / GIF / WebP / BMP：宽高位于固定偏移，仅解码前 48 个 base64 字符（36 字节）；
//! - JPEG：宽高位于 SOF 段，位置不固定（前置 EXIF/ICC 等段可达数百 KB），
//!   增量解码并持位跳扫段头直至命中 SOF，超过 512KB 解码上限放弃。

use base64::Engine;

/// 无法解析尺寸时的保底 token 预留
pub const UNRESOLVED_IMAGE_TOKENS: usize = 1500;

/// Claude 系单图 token 上限
const CLAUDE_MAX_IMAGE_TOKENS: u64 = 4784;
/// 通用多模态系单图 token 上限
const GENERIC_MAX_IMAGE_TOKENS: u64 = 4096;

/// PNG/GIF/WebP/BMP 所需的最长头部字节数（WebP VP8X 布局到偏移 30，取整到量子对齐）
const FIXED_HEADER_B64_CHARS: usize = 48;

/// JPEG 增量解码步长（base64 字符数，4 的倍数，对应 3072 解码字节）
const JPEG_SCAN_CHUNK_B64_CHARS: usize = 4096;
/// JPEG 扫描的解码字节上限（SOF 前置段异常大或文件损坏时放弃，返回保底）
const JPEG_MAX_DECODED_BYTES: usize = 512 * 1024;

/// 判断模型是否属于 Claude 系（仅按模型编码关键词判定）
///
/// 模型名包含 `claude` / `opus` / `sonnet` / `haiku`（不区分大小写）即视为 Claude 系；
/// 未知模型编码按通用多模态公式处理。
pub fn is_claude_family_model(model_code: Option<&str>) -> bool {
    let Some(model) = model_code else {
        return false;
    };
    let lower = model.to_ascii_lowercase();
    ["claude", "opus", "sonnet", "haiku"]
        .iter()
        .any(|kw| lower.contains(kw))
}

/// 从图片 URL 解析像素尺寸
///
/// - `http(s)://` 外链无内联二进制，返回 `None`（估算时按保底预留）；
/// - `data:image/...;base64,...` / 裸 base64：按文件头解析；
/// - 仅读取头部字节，不解码像素，任何失败路径均返回 `None`。
pub fn parse_image_dimensions(url: &str) -> Option<(u32, u32)> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return None;
    }

    // data URL 提取 base64 负载；裸 base64（无 data: 前缀，见 normalize_image_url
    // 的 PNG 包装约定到达本模块前已被包装，此处兜底兼容）整体视为负载
    let payload = if trimmed.starts_with("data:") {
        let pos = trimmed.find("base64,")?;
        &trimmed[pos + "base64,".len()..]
    } else {
        trimmed
    };
    let payload = payload.trim();
    if payload.is_empty() {
        return None;
    }

    // 非位图格式前 36 字节足够判定与解析；JPEG 交给增量扫描
    let head = decode_base64_prefix(payload, FIXED_HEADER_B64_CHARS)?;
    match head.first()? {
        0x89 => parse_png(&head),
        b'G' => parse_gif(&head),
        b'B' => parse_bmp(&head),
        b'R' => parse_webp(&head),
        0xFF => parse_jpeg_incremental(payload),
        _ => None,
    }
}

/// 一组图片的 token 合计：解析失败（`None`）按保底 [`UNRESOLVED_IMAGE_TOKENS`] 计
pub fn image_tokens_for(dimensions: &[Option<(u32, u32)>], claude_family: bool) -> usize {
    dimensions
        .iter()
        .map(|dim| match dim {
            Some(dim) => image_tokens_for_dimension(*dim, claude_family),
            None => UNRESOLVED_IMAGE_TOKENS,
        })
        .sum()
}

/// 单张图片的像素 token（按模型家族公式）
pub fn image_tokens_for_dimension(dim: (u32, u32), claude_family: bool) -> usize {
    let (w, h) = (dim.0 as u64, dim.1 as u64);
    if claude_family {
        let tiles = w.div_ceil(28) * h.div_ceil(28);
        tiles.min(CLAUDE_MAX_IMAGE_TOKENS) as usize
    } else {
        let tiles = w.div_ceil(32) * h.div_ceil(32);
        // ⌈tiles × 1.2⌉ = ⌈tiles × 6 / 5⌉（整数运算避免浮点误差）
        let scaled = (tiles * 6).div_ceil(5);
        scaled.min(GENERIC_MAX_IMAGE_TOKENS) as usize
    }
}

/// 解码 base64 负载的前 `max_chars` 个有效字符（截取到 4 字符量子对齐）
///
/// 先过滤空白等非法字符；有效字符不足一个量子或解码失败时返回 `None`。
fn decode_base64_prefix(payload: &str, max_chars: usize) -> Option<Vec<u8>> {
    let filtered: Vec<u8> = payload
        .as_bytes()
        .iter()
        .copied()
        .filter(|b| b.is_ascii_alphanumeric() || *b == b'+' || *b == b'/' || *b == b'=')
        .take(max_chars)
        .collect();
    let usable = filtered.len() - filtered.len() % 4;
    if usable == 0 {
        return None;
    }
    base64::engine::general_purpose::STANDARD.decode(&filtered[..usable]).ok()
}

/// JPEG 增量解码 + SOF 跳扫
///
/// 每次追加解码一批量子后从头持位扫描段头；段头/段体被截断时等待下一批数据，
/// 超过解码上限或负载耗尽仍未命中 SOF 则放弃。
fn parse_jpeg_incremental(payload: &str) -> Option<(u32, u32)> {
    let chars: Vec<u8> = payload
        .as_bytes()
        .iter()
        .copied()
        .filter(|b| b.is_ascii_alphanumeric() || *b == b'+' || *b == b'/' || *b == b'=')
        .collect();
    let mut decoded: Vec<u8> = Vec::with_capacity(16 * 1024);
    let mut consumed = 0usize;
    loop {
        let end = (consumed + JPEG_SCAN_CHUNK_B64_CHARS).min(chars.len());
        let slice = &chars[consumed..end];
        let usable = slice.len() - slice.len() % 4;
        if usable == 0 {
            // 剩余不足一个量子（不可能再产出字节），放弃
            return None;
        }
        let chunk = base64::engine::general_purpose::STANDARD
            .decode(&slice[..usable])
            .ok()?;
        decoded.extend_from_slice(&chunk);
        consumed += usable;

        if let Some(dim) = scan_jpeg_sof(&decoded) {
            return Some(dim);
        }
        if decoded.len() > JPEG_MAX_DECODED_BYTES || consumed >= chars.len() {
            return None;
        }
    }
}

/// 在已解码缓冲中跳扫 JPEG 段头，命中 SOF（C0-CF，排除 C4/C8/CC）时读出宽高
///
/// 返回 `None` 表示「尚未命中（可能数据不全）」或「数据损坏」，由调用方决定继续等待或放弃。
fn scan_jpeg_sof(data: &[u8]) -> Option<(u32, u32)> {
    if data.len() < 2 || data[0] != 0xFF || data[1] != 0xD8 {
        return None;
    }
    let mut i = 2usize;
    while i + 1 < data.len() {
        if data[i] != 0xFF {
            // 容错：异常字节逐字节推进
            i += 1;
            continue;
        }
        let marker = data[i + 1];
        if marker == 0xFF || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            // 填充字节 / TEM / RST：无长度字段
            i += 2;
            continue;
        }
        // 段长度字段未完整进入缓冲
        if i + 4 > data.len() {
            return None;
        }
        if (0xC0..=0xCF).contains(&marker) && marker != 0xC4 && marker != 0xC8 && marker != 0xCC {
            // SOF 布局：FF xx | len(2) | precision(1) | height(2) | width(2)
            if i + 9 > data.len() {
                return None; // 宽高字段未完整，等待更多数据
            }
            let h = u16::from_be_bytes([data[i + 5], data[i + 6]]) as u32;
            let w = u16::from_be_bytes([data[i + 7], data[i + 8]]) as u32;
            return (w > 0 && h > 0).then_some((w, h));
        }
        let seg_len = u16::from_be_bytes([data[i + 2], data[i + 3]]) as usize;
        if seg_len < 2 {
            return None; // 非法段长，视为损坏
        }
        let next = i + 2 + seg_len;
        if next > data.len() {
            return None; // 段体未完整，等待更多数据
        }
        i = next;
    }
    None
}

/// PNG：8 字节签名 + IHDR，宽高为 BE u32 @16/@20
fn parse_png(b: &[u8]) -> Option<(u32, u32)> {
    const SIGNATURE: [u8; 8] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
    if b.len() >= 24 && b[0..8] == SIGNATURE && &b[12..16] == b"IHDR" {
        let w = u32::from_be_bytes([b[16], b[17], b[18], b[19]]);
        let h = u32::from_be_bytes([b[20], b[21], b[22], b[23]]);
        non_zero(w, h)
    } else {
        None
    }
}

/// GIF："GIF87a"/"GIF89a" 签名，宽高为 LE u16 @6/@8
fn parse_gif(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() >= 10 && (&b[0..6] == b"GIF87a" || &b[0..6] == b"GIF89a") {
        let w = u16::from_le_bytes([b[6], b[7]]) as u32;
        let h = u16::from_le_bytes([b[8], b[9]]) as u32;
        non_zero(w, h)
    } else {
        None
    }
}

/// BMP："BM" 签名，宽高为 LE i32 @18/@22（高度可能为负，取绝对值）
fn parse_bmp(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() >= 26 && &b[0..2] == b"BM" {
        let w = i32::from_le_bytes([b[18], b[19], b[20], b[21]]).unsigned_abs();
        let h = i32::from_le_bytes([b[22], b[23], b[24], b[25]]).unsigned_abs();
        non_zero(w, h)
    } else {
        None
    }
}

/// WebP：RIFF + WEBP 容器，按子块类型分派（VP8 有损 / VP8L 无损 / VP8X 扩展）
fn parse_webp(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() < 16 || &b[0..4] != b"RIFF" || &b[8..12] != b"WEBP" {
        return None;
    }
    match &b[12..16] {
        // VP8 有损：帧头 3 字节 + 同步码 9D 01 2A，宽高 LE u16 @26/@28（低 14 位有效）
        b"VP8 " => {
            if b.len() < 30 {
                return None;
            }
            if b[23] == 0x9D && b[24] == 0x01 && b[25] == 0x2A {
                let w = (u16::from_le_bytes([b[26], b[27]]) & 0x3FFF) as u32;
                let h = (u16::from_le_bytes([b[28], b[29]]) & 0x3FFF) as u32;
                non_zero(w, h)
            } else {
                None
            }
        }
        // VP8L 无损：0x2F 签名 + 14-14-3-1 位打包，宽高各 14 位（实际值 = 字段 + 1）
        b"VP8L" => {
            if b.len() < 25 {
                return None;
            }
            if b[20] == 0x2F {
                let bits = u32::from_le_bytes([b[21], b[22], b[23], b[24]]);
                let w = (bits & 0x3FFF) + 1;
                let h = ((bits >> 14) & 0x3FFF) + 1;
                non_zero(w, h)
            } else {
                None
            }
        }
        // VP8X 扩展：画布宽高为 LE u24 @24/@27（实际值 = 字段 + 1）
        b"VP8X" => {
            if b.len() < 30 {
                return None;
            }
            let w = u32::from_le_bytes([b[24], b[25], b[26], 0]) + 1;
            let h = u32::from_le_bytes([b[27], b[28], b[29], 0]) + 1;
            non_zero(w, h)
        }
        _ => None,
    }
}

/// 宽高均大于 0 才视为有效尺寸
fn non_zero(w: u32, h: u32) -> Option<(u32, u32)> {
    (w > 0 && h > 0).then_some((w, h))
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::STANDARD;

    // ─── fixture 构造（最小合法头部，CRC 等校验字段本模块不读取） ───

    fn png_bytes(w: u32, h: u32) -> Vec<u8> {
        let mut b = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
        b.extend_from_slice(&13u32.to_be_bytes());
        b.extend_from_slice(b"IHDR");
        b.extend_from_slice(&w.to_be_bytes());
        b.extend_from_slice(&h.to_be_bytes());
        b.extend_from_slice(&[8, 6, 0, 0, 0]);
        b.extend_from_slice(&0u32.to_be_bytes());
        b
    }

    fn gif_bytes(w: u16, h: u16) -> Vec<u8> {
        let mut b = b"GIF89a".to_vec();
        b.extend_from_slice(&w.to_le_bytes());
        b.extend_from_slice(&h.to_le_bytes());
        b.push(0x00);
        b
    }

    fn bmp_bytes(w: i32, h: i32) -> Vec<u8> {
        let mut b = b"BM".to_vec();
        b.extend_from_slice(&[0u8; 16]);
        b.extend_from_slice(&w.to_le_bytes());
        b.extend_from_slice(&h.to_le_bytes());
        b
    }

    fn webp_lossy_bytes(w: u16, h: u16) -> Vec<u8> {
        let mut b = b"RIFF".to_vec();
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(b"WEBP");
        b.extend_from_slice(b"VP8 ");
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&[0x30, 0x01, 0x00]);
        b.extend_from_slice(&[0x9D, 0x01, 0x2A]);
        b.extend_from_slice(&w.to_le_bytes());
        b.extend_from_slice(&h.to_le_bytes());
        b
    }

    fn webp_lossless_bytes(w: u16, h: u16) -> Vec<u8> {
        let mut b = b"RIFF".to_vec();
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(b"WEBP");
        b.extend_from_slice(b"VP8L");
        b.extend_from_slice(&0u32.to_le_bytes());
        b.push(0x2F);
        let bits = (((h - 1) as u32) << 14) | (w - 1) as u32;
        b.extend_from_slice(&bits.to_le_bytes());
        // 补齐到 36 字节，确保 48 字符量子解码能覆盖完整头部
        b.extend_from_slice(&[0u8; 11]);
        b
    }

    fn webp_extended_bytes(w: u32, h: u32) -> Vec<u8> {
        let mut b = b"RIFF".to_vec();
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(b"WEBP");
        b.extend_from_slice(b"VP8X");
        b.extend_from_slice(&0u32.to_le_bytes());
        b.push(0x10);
        b.extend_from_slice(&[0, 0, 0]);
        b.extend_from_slice(&(w - 1).to_le_bytes()[..3]);
        b.extend_from_slice(&(h - 1).to_le_bytes()[..3]);
        b
    }

    fn jpeg_bytes(w: u16, h: u16, exif_pad: usize) -> Vec<u8> {
        let mut b = vec![0xFF, 0xD8];
        if exif_pad > 0 {
            b.extend_from_slice(&[0xFF, 0xE1]);
            b.extend_from_slice(&((exif_pad + 2) as u16).to_be_bytes());
            b.extend(std::iter::repeat(0u8).take(exif_pad));
        }
        b.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08]);
        b.extend_from_slice(&h.to_be_bytes());
        b.extend_from_slice(&w.to_be_bytes());
        b.extend_from_slice(&[0x03, 0x01, 0x22, 0x00, 0x02, 0x11, 0x01, 0x03, 0x11, 0x01]);
        b.extend_from_slice(&[0xFF, 0xD9]);
        b
    }

    fn data_url(bytes: &[u8]) -> String {
        format!("data:image/png;base64,{}", STANDARD.encode(bytes))
    }

    // ─── 各格式解析 ──────────────────────────────────

    #[test]
    fn png_dimensions_parsed() {
        assert_eq!(parse_image_dimensions(&data_url(&png_bytes(1920, 1080))), Some((1920, 1080)));
    }

    #[test]
    fn gif_dimensions_parsed() {
        assert_eq!(parse_image_dimensions(&data_url(&gif_bytes(640, 480))), Some((640, 480)));
    }

    #[test]
    fn bmp_dimensions_parsed_with_negative_height() {
        assert_eq!(parse_image_dimensions(&data_url(&bmp_bytes(800, -600))), Some((800, 600)));
    }

    #[test]
    fn webp_variants_parsed() {
        assert_eq!(parse_image_dimensions(&data_url(&webp_lossy_bytes(100, 80))), Some((100, 80)));
        assert_eq!(parse_image_dimensions(&data_url(&webp_lossless_bytes(300, 200))), Some((300, 200)));
        assert_eq!(parse_image_dimensions(&data_url(&webp_extended_bytes(5000, 3000))), Some((5000, 3000)));
    }

    #[test]
    fn jpeg_small_fits_single_chunk() {
        assert_eq!(parse_image_dimensions(&data_url(&jpeg_bytes(640, 480, 0))), Some((640, 480)));
    }

    #[test]
    fn jpeg_large_prefix_forces_incremental_scan() {
        // EXIF 前置段 8KB，超过单批解码量（3072 字节），走多批增量路径
        assert_eq!(parse_image_dimensions(&data_url(&jpeg_bytes(1234, 567, 8192))), Some((1234, 567)));
    }

    #[test]
    fn jpeg_truncated_returns_none() {
        let bytes = jpeg_bytes(640, 480, 0);
        // 截断到 SOF 段之前（仅保留 SOI 与段标记前 2 字节），宽高字段不完整
        let truncated = &bytes[..4];
        assert_eq!(parse_image_dimensions(&data_url(truncated)), None);
    }

    #[test]
    fn canonical_one_pixel_png() {
        let url = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
        assert_eq!(parse_image_dimensions(url), Some((1, 1)));
    }

    // ─── 边界与兜底 ──────────────────────────────────

    #[test]
    fn http_url_returns_none() {
        assert_eq!(parse_image_dimensions("http://127.0.0.1:8080/uploads/a.png"), None);
        assert_eq!(parse_image_dimensions("https://example.com/a.png"), None);
    }

    #[test]
    fn empty_and_garbage_return_none() {
        assert_eq!(parse_image_dimensions(""), None);
        assert_eq!(parse_image_dimensions("data:image/png;base64,"), None);
        assert_eq!(parse_image_dimensions("data:image/png;base64,****"), None);
    }

    #[test]
    fn bare_base64_treated_as_payload() {
        assert_eq!(parse_image_dimensions(&STANDARD.encode(png_bytes(10, 20))), Some((10, 20)));
    }

    // ─── 公式与家族判定 ──────────────────────────────

    #[test]
    fn claude_formula() {
        assert!(is_claude_family_model(Some("claude-sonnet-4-5")));
        assert!(is_claude_family_model(Some("Claude-3-Haiku")));
        assert!(is_claude_family_model(Some("anthropic/opus-4")));
        assert!(!is_claude_family_model(Some("gpt-4o")));
        assert!(!is_claude_family_model(Some("qwen-vl-max")));
        assert!(!is_claude_family_model(None));

        assert_eq!(image_tokens_for_dimension((100, 100), true), 16);
        // ⌈4000/28⌉=143 → 143²=20449 → 封顶 4784
        assert_eq!(image_tokens_for_dimension((4000, 4000), true), 4784);
    }

    #[test]
    fn generic_formula() {
        // ⌈100/32⌉=4 → 16 × 1.2 = 19.2 → 20
        assert_eq!(image_tokens_for_dimension((100, 100), false), 20);
        // ⌈33/32⌉=2 → 4 × 1.2 = 4.8 → 5
        assert_eq!(image_tokens_for_dimension((33, 33), false), 5);
        // 125² × 1.2 = 18750 → 封顶 4096
        assert_eq!(image_tokens_for_dimension((4000, 4000), false), 4096);
    }

    #[test]
    fn unresolved_falls_back_to_1500() {
        assert_eq!(image_tokens_for(&[None], false), 1500);
        assert_eq!(image_tokens_for(&[None, None], true), 3000);
        assert_eq!(image_tokens_for(&[Some((4000, 4000)), None], true), 4784 + 1500);
    }
}
