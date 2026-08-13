//! trigram FTS 查询构造
//!
//! 各 FTS 表统一使用 trigram 分词器，仅支持字符数 ≥3 的查询词做子串匹配，
//! 更短的词（常见的中文双字词）物理上无法命中索引。
//! 这里将自然语言查询按空白拆词：
//! - ≥3 字的词生成 FTS5 MATCH 表达式（OR 连接，带引号短语即子串语义）；
//! - <3 字的词交由调用方用 LIKE 子串匹配兜底。

/// trigram FTS 可表达的 MATCH 表达式与需要 LIKE 兜底的短词
#[derive(Debug, Default, PartialEq)]
pub struct TrigramQuery {
    /// FTS5 MATCH 表达式（OR 连接），无可索引词时为 None
    pub match_expr: Option<String>,
    /// 字符数 <3 的短词，需用 LIKE 子串匹配
    pub like_terms: Vec<String>,
}

/// trigram 可索引的最小词长（字符数）
const TRIGRAM_MIN_TERM_CHARS: usize = 3;

/// 将自然语言查询构造为 trigram 兼容的检索条件
pub fn build_trigram_query(query: &str) -> TrigramQuery {
    let mut match_terms: Vec<String> = Vec::new();
    let mut like_terms: Vec<String> = Vec::new();
    for term in query.split_whitespace() {
        if term.is_empty() {
            continue;
        }
        if term.chars().count() >= TRIGRAM_MIN_TERM_CHARS {
            if !match_terms.iter().any(|t| t == term) {
                match_terms.push(term.to_string());
            }
        } else if !like_terms.iter().any(|t| t == term) {
            like_terms.push(term.to_string());
        }
    }
    let match_expr = if match_terms.is_empty() {
        None
    } else {
        Some(
            match_terms
                .iter()
                .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
                .collect::<Vec<_>>()
                .join(" OR "),
        )
    };
    TrigramQuery {
        match_expr,
        like_terms,
    }
}

/// 构造 LIKE 子串模式（配合 `ESCAPE '\'` 使用）
pub fn like_pattern(term: &str) -> String {
    let escaped = term
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    format!("%{}%", escaped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chinese_two_char_terms_fall_back_to_like() {
        let q = build_trigram_query("吃饭 美食 口味 餐饮");
        assert_eq!(q.match_expr, None);
        assert_eq!(q.like_terms, vec!["吃饭", "美食", "口味", "餐饮"]);
    }

    #[test]
    fn long_terms_build_or_match_expr() {
        let q = build_trigram_query("西红柿 饮食偏好");
        assert_eq!(q.match_expr.as_deref(), Some("\"西红柿\" OR \"饮食偏好\""));
        assert!(q.like_terms.is_empty());
    }

    #[test]
    fn mixed_terms_split_between_match_and_like() {
        let q = build_trigram_query("西红柿 吃饭 mutateElement");
        assert_eq!(q.match_expr.as_deref(), Some("\"西红柿\" OR \"mutateElement\""));
        assert_eq!(q.like_terms, vec!["吃饭"]);
    }

    #[test]
    fn blank_query_yields_empty() {
        let q = build_trigram_query("   ");
        assert_eq!(q, TrigramQuery::default());
    }

    #[test]
    fn duplicate_terms_deduped() {
        let q = build_trigram_query("西红柿 西红柿 吃饭 吃饭");
        assert_eq!(q.match_expr.as_deref(), Some("\"西红柿\""));
        assert_eq!(q.like_terms, vec!["吃饭"]);
    }

    #[test]
    fn quotes_in_term_escaped() {
        let q = build_trigram_query("say\"hello\"");
        assert_eq!(q.match_expr.as_deref(), Some("\"say\"\"hello\"\"\""));
    }

    #[test]
    fn like_pattern_escapes_wildcards() {
        assert_eq!(like_pattern("100%_\\"), "%100\\%\\_\\\\%");
        assert_eq!(like_pattern("吃饭"), "%吃饭%");
    }
}
