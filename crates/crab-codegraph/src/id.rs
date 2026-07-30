use sha2::{Digest, Sha256};

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{:02x}", b));
    }
    out
}

fn sha256_hex32(input: &str) -> String {
    let digest = Sha256::digest(input.as_bytes());
    hex_lower(&digest[..16])
}

pub fn content_hash(content: &[u8]) -> String {
    hex_lower(&Sha256::digest(content))
}

pub fn symbol_id(workspace_id: &str, file_path: &str, qualified_name: &str, symbol_type: &str) -> String {
    sha256_hex32(&format!(
        "{}:{}:{}:{}",
        workspace_id, file_path, qualified_name, symbol_type
    ))
}

pub fn ref_id(
    workspace_id: &str,
    source_symbol_id: &str,
    ref_type: &str,
    target_name: &str,
    line: u32,
) -> String {
    sha256_hex32(&format!(
        "{}:{}:{}:{}:{}",
        workspace_id, source_symbol_id, ref_type, target_name, line
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbol_id_deterministic() {
        let a = symbol_id("ws1", "src/lib.rs", "foo::Bar::method", "method");
        let b = symbol_id("ws1", "src/lib.rs", "foo::Bar::method", "method");
        assert_eq!(a, b);
        assert_eq!(a.len(), 32);
    }

    #[test]
    fn symbol_id_varies_by_input() {
        let base = symbol_id("ws1", "src/lib.rs", "foo::Bar", "class");
        assert_ne!(base, symbol_id("ws2", "src/lib.rs", "foo::Bar", "class"));
        assert_ne!(base, symbol_id("ws1", "src/other.rs", "foo::Bar", "class"));
        assert_ne!(base, symbol_id("ws1", "src/lib.rs", "foo::Baz", "class"));
        assert_ne!(base, symbol_id("ws1", "src/lib.rs", "foo::Bar", "function"));
    }

    #[test]
    fn ref_id_deterministic() {
        let a = ref_id("ws1", "src1", "call", "foo", 10);
        let b = ref_id("ws1", "src1", "call", "foo", 10);
        assert_eq!(a, b);
        assert_eq!(a.len(), 32);
        assert_ne!(a, ref_id("ws1", "src1", "call", "foo", 11));
    }

    #[test]
    fn content_hash_full_hex() {
        let h = content_hash(b"hello");
        assert_eq!(h.len(), 64);
        assert_eq!(h, content_hash(b"hello"));
        assert_ne!(h, content_hash(b"world"));
    }
}
