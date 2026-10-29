//! 文件内容 hash 与写入大小上限（本地/远程共用）
//!
//! hash 采用 Rust 自研 FNV-1a 64-bit，采样式全文 hash：
//! 输入 = `文件字节数（8 字节小端） || 采样字节`，输出 16 位十六进制字符串。
//!
//! 采样规则：
//! - 文件 ≤ [`MAX_WRITE_BYTES`]（64KB）：覆盖全部字节（可编辑文件的 hash 一定是全量 hash）；
//! - 文件 > 64KB：覆盖头部 8KB + 中部 8KB（`size/2` 处起）+ 尾部 8KB，共 24KB 采样，
//!   hash 成本与文件大小脱钩。
//!
//! 定位：**hash 是防呆机制**——防止模型基于过期/截断的读到内容编辑文件，
//! 不是安全机制，不承诺抗恶意碰撞，也不解决并发竞态（校验到写盘之间不原子）。
//! >64KB 文件为采样 hash，未采样区段的变化无法被检测，
//! 但此类文件超出可编辑上限、hash 仅供信息展示，风险可接受。

use std::io::{Read, Seek, SeekFrom};

/// 文件写入大小上限（64KB）
///
/// 本地（`localCreateFile`/`localSetFileContent`/`localEditFileByReplace`）与远程
/// （`remoteCreateFile`/`remoteWriteFile`/`remoteEditFileByReplace`）全部共用，
/// 后端写死，不可配置；超限直接拒绝并返回说明性报错。
pub const MAX_WRITE_BYTES: usize = 64 * 1024;

/// 大文件采样段大小（头/中/尾各 8KB，合计 24KB）
const SAMPLE_SEGMENT_BYTES: u64 = 8 * 1024;

const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

fn fnv1a_update(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

/// 计算内容 hash
///
/// - `size`：文件总字节数（参与 hash，挡住同内容不同长度/同 hash 不同长度的误判）；
/// - `bytes`：≤64KB 时为全部字节，>64KB 时为头/中/尾三段采样拼接。
///
/// 返回 16 位十六进制字符串，即工具参数 `expectedHash` 的格式。
pub fn hash_content(size: u64, bytes: &[u8]) -> String {
    let mut h = FNV_OFFSET_BASIS;
    h = fnv1a_update(h, &size.to_le_bytes());
    h = fnv1a_update(h, bytes);
    format!("{:016x}", h)
}

/// 计算字节内容的 hash（`size` 取 `bytes.len()`，适用于已持有全文的场景）
pub fn hash_bytes(bytes: &[u8]) -> String {
    hash_content(bytes.len() as u64, bytes)
}

/// 计算本地文件 hash
///
/// ≤64KB 一次顺序读全量计算；>64KB 用 seek 读取头/中/尾三个采样段，
/// 不做全文扫描，hash 时间恒定（O(24KB)）。
pub fn hash_file(path: &std::path::Path) -> Result<String, String> {
    let mut f = std::fs::File::open(path)
        .map_err(|e| format!("读取文件失败: {}: {}", path.display(), e))?;
    let size = f
        .metadata()
        .map_err(|e| format!("读取文件信息失败: {}: {}", path.display(), e))?
        .len();
    if size <= MAX_WRITE_BYTES as u64 {
        let mut buf = Vec::with_capacity(size as usize);
        f.read_to_end(&mut buf)
            .map_err(|e| format!("读取文件失败: {}: {}", path.display(), e))?;
        return Ok(hash_content(size, &buf));
    }
    let sample = sample_segments(&mut f, size)
        .map_err(|e| format!("读取文件失败: {}: {}", path.display(), e))?;
    Ok(hash_content(size, &sample))
}

/// 读取大文件的头/中/尾三个采样段并拼接
///
/// 供本地 `hash_file` 与远程采样 hash（远端只负责取回这三段字节与文件大小）共用。
pub fn sample_segments(f: &mut std::fs::File, size: u64) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity((3 * SAMPLE_SEGMENT_BYTES) as usize);
    // 头部 8KB
    f.seek(SeekFrom::Start(0))?;
    read_segment(f, &mut out, size)?;
    // 中部 8KB（size/2 处起）
    f.seek(SeekFrom::Start(size / 2))?;
    read_segment(f, &mut out, size - size / 2)?;
    // 尾部 8KB
    f.seek(SeekFrom::Start(size - SAMPLE_SEGMENT_BYTES))?;
    read_segment(f, &mut out, SAMPLE_SEGMENT_BYTES)?;
    Ok(out)
}

fn read_segment(f: &mut std::fs::File, out: &mut Vec<u8>, remaining: u64) -> std::io::Result<()> {
    let want = remaining.min(SAMPLE_SEGMENT_BYTES);
    f.by_ref().take(want).read_to_end(out)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // 固定测试向量（预计算期望值对拍，防算法被误改）
    #[test]
    fn fixed_vectors() {
        assert_eq!(hash_content(0, b""), "a8c7f832281a39c5");
        assert_eq!(hash_content(5, b"hello"), "ff7a61ff11320f78");
        assert_eq!(hash_content(6, b"hello\n"), "e14830a901eb5991");
        assert_eq!(hash_bytes(b"hello"), "ff7a61ff11320f78");
    }

    // 长度参与 hash：同内容不同长度（截断误判）hash 不同
    #[test]
    fn size_participates() {
        assert_ne!(hash_content(5, b"hello"), hash_content(4, b"hell"));
        // 相同字节、声明不同长度也必须不同
        assert_ne!(hash_content(5, b"hello"), hash_content(6, b"hello"));
    }

    #[test]
    fn small_file_full_hash() {
        let dir = std::env::temp_dir().join(format!("fh_small_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.txt");
        let content = b"line1\nline2\n";
        std::fs::write(&p, content).unwrap();
        assert_eq!(
            hash_file(&p).unwrap(),
            hash_content(content.len() as u64, content)
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    // 采样边界：恰好 64KB 走全量；64KB+1 走采样
    #[test]
    fn boundary_64k() {
        let dir = std::env::temp_dir().join(format!("fh_boundary_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let exact = vec![b'x'; MAX_WRITE_BYTES];
        let p1 = dir.join("exact.bin");
        std::fs::write(&p1, &exact).unwrap();
        assert_eq!(
            hash_file(&p1).unwrap(),
            hash_content(MAX_WRITE_BYTES as u64, &exact)
        );

        let mut over = exact.clone();
        over.push(b'y');
        let p2 = dir.join("over.bin");
        std::fs::write(&p2, &over).unwrap();
        // 采样 hash 不等于全量 hash（路径不同即规则不同）
        assert_ne!(
            hash_file(&p2).unwrap(),
            hash_content(over.len() as u64, &over)
        );
        // 采样 hash 可复现：同文件两次计算一致
        assert_eq!(hash_file(&p2).unwrap(), hash_file(&p2).unwrap());
        std::fs::remove_dir_all(&dir).ok();
    }

    // 采样规则：未采样区段的变化不影响 hash（采样段之外改一字节，hash 不变）
    #[test]
    fn unsampled_change_undetected() {
        let dir = std::env::temp_dir().join(format!("fh_sample_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("big.bin");
        let mut content = vec![b'a'; MAX_WRITE_BYTES + 1000];
        std::fs::write(&p, &content).unwrap();
        let h1 = hash_file(&p).unwrap();
        // 改动头部 8KB 之后、中部之前的未采样区段
        content[SAMPLE_SEGMENT_BYTES as usize + 1] = b'b';
        std::fs::write(&p, &content).unwrap();
        assert_eq!(hash_file(&p).unwrap(), h1);
        // 改动头部采样段则 hash 必变
        content[0] = b'b';
        std::fs::write(&p, &content).unwrap();
        assert_ne!(hash_file(&p).unwrap(), h1);
        std::fs::remove_dir_all(&dir).ok();
    }
}
