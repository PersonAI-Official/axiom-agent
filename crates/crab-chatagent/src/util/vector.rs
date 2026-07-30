//! 向量工具：解析 kg_entities.embedding 字符串（`{:?}` 格式的 f32 数组）并计算余弦距离

/// 解析 "[0.1, 0.2, ...]" 格式的向量字符串；解析失败返回 None
pub fn parse_embedding(raw: &str) -> Option<Vec<f32>> {
    let trimmed = raw.trim().strip_prefix('[')?.strip_suffix(']')?;
    if trimmed.trim().is_empty() {
        return None;
    }
    trimmed
        .split(',')
        .map(|part| part.trim().parse::<f32>().ok())
        .collect()
}

/// 余弦距离（1 - cosine similarity）；维度不一致或零向量返回 None
pub fn cosine_distance(a: &[f32], b: &[f32]) -> Option<f64> {
    if a.is_empty() || a.len() != b.len() {
        return None;
    }
    let mut dot = 0.0f64;
    let mut norm_a = 0.0f64;
    let mut norm_b = 0.0f64;
    for (x, y) in a.iter().zip(b.iter()) {
        let (x, y) = (*x as f64, *y as f64);
        dot += x * y;
        norm_a += x * x;
        norm_b += y * y;
    }
    if norm_a <= 0.0 || norm_b <= 0.0 {
        return None;
    }
    Some(1.0 - dot / (norm_a.sqrt() * norm_b.sqrt()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_embedding_roundtrip() {
        let v = vec![0.1f32, -0.25, 3.0];
        let parsed = parse_embedding(&format!("{:?}", v)).unwrap();
        assert_eq!(parsed, v);
    }

    #[test]
    fn parse_embedding_rejects_malformed() {
        assert!(parse_embedding("not a vector").is_none());
        assert!(parse_embedding("[]").is_none());
        assert!(parse_embedding("[0.1, abc]").is_none());
    }

    #[test]
    fn cosine_distance_identical_is_zero() {
        let a = vec![1.0f32, 2.0, 3.0];
        let d = cosine_distance(&a, &a).unwrap();
        assert!(d.abs() < 1e-9);
    }

    #[test]
    fn cosine_distance_orthogonal_is_one() {
        let a = vec![1.0f32, 0.0];
        let b = vec![0.0f32, 1.0];
        let d = cosine_distance(&a, &b).unwrap();
        assert!((d - 1.0).abs() < 1e-9);
    }

    #[test]
    fn cosine_distance_rejects_mismatched_dimensions() {
        let a = vec![1.0f32];
        let b = vec![1.0f32, 2.0];
        assert!(cosine_distance(&a, &b).is_none());
    }
}
