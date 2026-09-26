//! 候选集内 BM25 + 向量相似度混合重排（纯函数）
//!
//! 借鉴 MemPalace `_hybrid_rank`：score = 0.6 × vector_sim + 0.4 × bm25_minmax。
//! BM25 的 IDF 在候选集内部计算，分词采用 ASCII 词 + CJK 字符 bigram 的务实方案。

use std::collections::HashMap;

const K1: f64 = 1.5;
const B: f64 = 0.75;
const VECTOR_WEIGHT: f64 = 0.6;
const BM25_WEIGHT: f64 = 0.4;
const STRENGTH_WEIGHT: f64 = 0.02;

/// 混合重排候选
#[derive(Debug, Clone)]
pub struct RankCandidate {
    pub id: String,
    /// 参与 BM25 的文本（一般为 fts_content 口径）
    pub text: String,
    /// 向量距离（cosine distance），无向量命中时为 None
    pub vector_distance: Option<f64>,
    /// 节点时间戳（毫秒），同分时新近者优先
    pub timestamp: i64,
    /// 节点显著性强度（Hebbian 强化值），作为弱加分项
    pub strength: Option<f64>,
    /// 来源主机资源 ID 列表（空 = 通用记忆，不参与资源加权）
    pub server_ids: Vec<String>,
    /// 来源会话（quest）ID 列表（同会话命中给予弱加分）
    pub quest_ids: Vec<String>,
}

/// 检索范围加权参数：当前会话绑定的资源与当前会话 ID
#[derive(Debug, Clone, Copy)]
pub struct ScopeBoost<'a> {
    /// 当前会话绑定的主机资源 ID 列表
    pub server_ids: &'a [String],
    /// 当前会话（quest）ID
    pub quest_id: &'a str,
}

/// 同资源命中加分、跨资源降权（通用记忆不参与加权）
const SAME_SERVER_BOOST: f64 = 1.35;
const CROSS_SERVER_PENALTY: f64 = 0.6;
const SAME_QUEST_BOOST: f64 = 1.15;

/// 混合重排：返回按最终得分降序的候选 ID（截到 limit）
pub fn hybrid_rank(query: &str, candidates: Vec<RankCandidate>, limit: usize) -> Vec<String> {
    hybrid_rank_scoped(query, candidates, limit, None)
}

/// 混合重排（带检索范围加权）：与 `hybrid_rank` 一致，另按当前会话的
/// 资源/会话出处对候选做乘法加权——同资源优先召回，跨资源降权但不丢弃
/// （跨机记忆经标注后仍有环境参考价值），通用记忆（无出处）保持中性。
pub fn hybrid_rank_scoped(
    query: &str,
    candidates: Vec<RankCandidate>,
    limit: usize,
    scope: Option<&ScopeBoost<'_>>,
) -> Vec<String> {
    hybrid_rank_scored_scoped(query, candidates, limit, scope)
        .into_iter()
        .map(|(id, _)| id)
        .collect()
}

/// 混合重排：返回按最终得分降序的 (候选 ID, 得分)（截到 limit）
pub fn hybrid_rank_scored(
    query: &str,
    candidates: Vec<RankCandidate>,
    limit: usize,
) -> Vec<(String, f64)> {
    hybrid_rank_scored_scoped(query, candidates, limit, None)
}

/// 混合重排（带检索范围加权）：返回按最终得分降序的 (候选 ID, 得分)
pub fn hybrid_rank_scored_scoped(
    query: &str,
    candidates: Vec<RankCandidate>,
    limit: usize,
    scope: Option<&ScopeBoost<'_>>,
) -> Vec<(String, f64)> {
    if candidates.is_empty() || limit == 0 {
        return Vec::new();
    }
    let query_tokens = tokenize(query);
    let bm25_scores = bm25_scores(&query_tokens, &candidates);
    let bm25_norm = min_max_normalize(&bm25_scores);

    let mut scored: Vec<(f64, i64, String)> = candidates
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let vector_sim = c
                .vector_distance
                .map(|d| (1.0 - d).clamp(0.0, 1.0))
                .unwrap_or(0.0);
            let strength_bonus = STRENGTH_WEIGHT * (1.0 + c.strength.unwrap_or(0.0).max(0.0)).ln();
            let mut score = VECTOR_WEIGHT * vector_sim + BM25_WEIGHT * bm25_norm[i] + strength_bonus;
            score *= scope_multiplier(c, scope);
            (score, c.timestamp, c.id.clone())
        })
        .collect();
    scored.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    scored
        .into_iter()
        .take(limit)
        .map(|(score, _, id)| (id, score))
        .collect()
}

/// 按候选出处与当前检索范围计算乘法加权系数
fn scope_multiplier(candidate: &RankCandidate, scope: Option<&ScopeBoost<'_>>) -> f64 {
    let Some(scope) = scope else {
        return 1.0;
    };
    let mut multiplier = 1.0;
    if !scope.server_ids.is_empty() {
        if candidate.server_ids.is_empty() {
            // 通用记忆：保持中性
        } else if candidate
            .server_ids
            .iter()
            .any(|s| scope.server_ids.contains(s))
        {
            multiplier *= SAME_SERVER_BOOST;
        } else {
            multiplier *= CROSS_SERVER_PENALTY;
        }
    }
    if !scope.quest_id.is_empty() && candidate.quest_ids.iter().any(|q| q == scope.quest_id) {
        multiplier *= SAME_QUEST_BOOST;
    }
    multiplier
}

/// 分词：ASCII 字母数字按词切分（小写化），CJK 等非 ASCII 字符按 bigram 切分（单字保底）
pub fn tokenize(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut ascii_buf = String::new();
    let mut cjk_buf: Vec<char> = Vec::new();

    let flush_ascii = |buf: &mut String, tokens: &mut Vec<String>| {
        if !buf.is_empty() {
            tokens.push(std::mem::take(buf));
        }
    };
    let flush_cjk = |buf: &mut Vec<char>, tokens: &mut Vec<String>| {
        if buf.len() == 1 {
            tokens.push(buf[0].to_string());
        } else {
            for w in buf.windows(2) {
                tokens.push(w.iter().collect());
            }
        }
        buf.clear();
    };

    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            flush_cjk(&mut cjk_buf, &mut tokens);
            ascii_buf.push(ch.to_ascii_lowercase());
        } else if ch.is_whitespace() || ch.is_ascii_punctuation() {
            flush_ascii(&mut ascii_buf, &mut tokens);
            flush_cjk(&mut cjk_buf, &mut tokens);
        } else {
            flush_ascii(&mut ascii_buf, &mut tokens);
            cjk_buf.push(ch);
        }
    }
    flush_ascii(&mut ascii_buf, &mut tokens);
    flush_cjk(&mut cjk_buf, &mut tokens);
    tokens
}

fn bm25_scores(query_tokens: &[String], candidates: &[RankCandidate]) -> Vec<f64> {
    let n = candidates.len() as f64;
    let doc_tokens: Vec<Vec<String>> = candidates.iter().map(|c| tokenize(&c.text)).collect();
    let avg_dl = if candidates.is_empty() {
        0.0
    } else {
        doc_tokens.iter().map(|t| t.len() as f64).sum::<f64>() / n
    };

    let mut df: HashMap<&str, usize> = HashMap::new();
    for tokens in &doc_tokens {
        let mut seen: HashMap<&str, ()> = HashMap::new();
        for t in tokens {
            seen.entry(t.as_str()).or_insert(());
        }
        for t in seen.keys() {
            *df.entry(t).or_insert(0) += 1;
        }
    }

    doc_tokens
        .iter()
        .map(|tokens| {
            let dl = tokens.len() as f64;
            let mut tf: HashMap<&str, f64> = HashMap::new();
            for t in tokens {
                *tf.entry(t.as_str()).or_insert(0.0) += 1.0;
            }
            let mut score = 0.0;
            for qt in query_tokens {
                let term = qt.as_str();
                let f = tf.get(term).copied().unwrap_or(0.0);
                if f <= 0.0 {
                    continue;
                }
                let df_t = df.get(term).copied().unwrap_or(0) as f64;
                let idf = (1.0 + (n - df_t + 0.5) / (df_t + 0.5)).ln();
                let denom = f + K1 * (1.0 - B + B * dl / avg_dl.max(1.0));
                score += idf * (f * (K1 + 1.0)) / denom;
            }
            score
        })
        .collect()
}

fn min_max_normalize(scores: &[f64]) -> Vec<f64> {
    let min = scores.iter().cloned().fold(f64::INFINITY, f64::min);
    let max = scores.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    if !min.is_finite() || !max.is_finite() || (max - min).abs() < f64::EPSILON {
        return scores.iter().map(|_| if max > 0.0 { 1.0 } else { 0.0 }).collect();
    }
    scores.iter().map(|s| (s - min) / (max - min)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(id: &str, text: &str, distance: Option<f64>, ts: i64) -> RankCandidate {
        RankCandidate {
            id: id.to_string(),
            text: text.to_string(),
            vector_distance: distance,
            timestamp: ts,
            strength: None,
            server_ids: Vec::new(),
            quest_ids: Vec::new(),
        }
    }

    fn scoped_cand(
        id: &str,
        text: &str,
        distance: Option<f64>,
        server_ids: Vec<String>,
    ) -> RankCandidate {
        RankCandidate {
            id: id.to_string(),
            text: text.to_string(),
            vector_distance: distance,
            timestamp: 100,
            strength: None,
            server_ids,
            quest_ids: Vec::new(),
        }
    }

    #[test]
    fn tokenize_mixed_text() {
        let tokens = tokenize("用户喜欢 Rust语言");
        assert!(tokens.contains(&"rust".to_string()));
        assert!(tokens.contains(&"用户".to_string()));
        assert!(tokens.contains(&"户喜".to_string()));
        assert!(tokens.contains(&"语言".to_string()));
    }

    #[test]
    fn pure_fts_candidates_ranked_by_bm25() {
        let candidates = vec![
            cand("a", "完全无关的内容", None, 100),
            cand("b", "用户喜欢喝咖啡，每天早上一杯", None, 200),
            cand("c", "用户喜欢喝茶", None, 300),
        ];
        let ranked = hybrid_rank("用户 咖啡", candidates, 10);
        assert_eq!(ranked.first().map(String::as_str), Some("b"));
    }

    #[test]
    fn pure_vector_candidates_ranked_by_similarity() {
        let candidates = vec![
            cand("a", "节点甲", Some(0.9), 100),
            cand("b", "节点乙", Some(0.1), 200),
            cand("c", "节点丙", Some(0.5), 300),
        ];
        let ranked = hybrid_rank("无文本命中的查询词zz", candidates, 10);
        assert_eq!(ranked, vec!["b", "c", "a"]);
    }

    #[test]
    fn mixed_candidates_blend_vector_and_bm25() {
        let candidates = vec![
            cand("fts_only", "用户喜欢喝咖啡", None, 100),
            cand("vec_only", "完全无关", Some(0.0), 200),
        ];
        let ranked = hybrid_rank("咖啡", candidates, 10);
        assert_eq!(ranked.len(), 2);
        assert_eq!(ranked.first().map(String::as_str), Some("vec_only"));
    }

    #[test]
    fn tie_break_prefers_newer_timestamp() {
        let candidates = vec![
            cand("old", "相同的文本", Some(0.3), 100),
            cand("new", "相同的文本", Some(0.3), 200),
        ];
        let ranked = hybrid_rank("相同", candidates, 10);
        assert_eq!(ranked, vec!["new", "old"]);
    }

    #[test]
    fn result_truncated_to_limit() {
        let candidates = vec![
            cand("a", "咖啡", Some(0.1), 100),
            cand("b", "咖啡", Some(0.2), 200),
            cand("c", "咖啡", Some(0.3), 300),
        ];
        let ranked = hybrid_rank("咖啡", candidates, 2);
        assert_eq!(ranked.len(), 2);
    }

    #[test]
    fn distance_clamped_into_similarity_range() {
        let candidates = vec![
            cand("neg", "文本", Some(1.8), 100),
            cand("zero", "文本", Some(0.0), 200),
        ];
        let ranked = hybrid_rank("zz无命中", candidates, 10);
        assert_eq!(ranked.first().map(String::as_str), Some("zero"));
    }

    #[test]
    fn strength_bonus_breaks_near_ties() {
        let mut weak = cand("weak", "相同的文本", Some(0.3), 100);
        weak.strength = Some(1.0);
        let mut strong = cand("strong", "相同的文本", Some(0.3), 100);
        strong.strength = Some(5.0);
        let ranked = hybrid_rank("相同", vec![weak, strong], 10);
        assert_eq!(ranked, vec!["strong", "weak"]);
    }

    #[test]
    fn strength_bonus_does_not_override_relevance() {
        let mut strong_irrelevant = cand("strong", "完全无关的内容", None, 100);
        strong_irrelevant.strength = Some(5.0);
        let relevant = cand("relevant", "用户喜欢喝咖啡", None, 200);
        let ranked = hybrid_rank("用户 咖啡", vec![strong_irrelevant, relevant], 10);
        assert_eq!(ranked.first().map(String::as_str), Some("relevant"));
    }

    #[test]
    fn scope_boost_prefers_same_server_over_cross_server() {
        let current = vec!["srv-a".to_string()];
        let same = scoped_cand("same", "相同的文本", Some(0.3), vec!["srv-a".to_string()]);
        let cross = scoped_cand("cross", "相同的文本", Some(0.3), vec!["srv-b".to_string()]);
        let global = scoped_cand("global", "相同的文本", Some(0.3), Vec::new());
        let scope = ScopeBoost {
            server_ids: &current,
            quest_id: "",
        };
        let ranked = hybrid_rank_scoped("相同", vec![global, cross, same], 10, Some(&scope));
        assert_eq!(ranked, vec!["same", "global", "cross"]);
    }

    #[test]
    fn scope_penalty_does_not_drop_cross_server_hits() {
        let current = vec!["srv-a".to_string()];
        let cross = scoped_cand("cross", "完全无关的内容", None, vec!["srv-b".to_string()]);
        let relevant = scoped_cand("relevant", "用户喜欢喝咖啡", None, vec!["srv-b".to_string()]);
        let scope = ScopeBoost {
            server_ids: &current,
            quest_id: "",
        };
        let ranked = hybrid_rank_scoped("用户 咖啡", vec![cross, relevant], 10, Some(&scope));
        assert_eq!(ranked, vec!["relevant", "cross"], "跨资源命中降权但不丢弃");
    }

    #[test]
    fn scope_none_keeps_plain_ranking() {
        let same = scoped_cand("same", "相同的文本", Some(0.3), vec!["srv-a".to_string()]);
        let cross = scoped_cand("cross", "相同的文本", Some(0.3), vec!["srv-b".to_string()]);
        let ranked = hybrid_rank_scoped("相同", vec![cross, same], 10, None);
        assert_eq!(ranked, vec!["cross", "same"], "未传范围时不做资源加权，按时间戳稳定排序");
    }

    #[test]
    fn same_quest_gets_small_boost() {
        let current = vec!["srv-a".to_string()];
        let mut same_quest = scoped_cand("same_quest", "相同的文本", Some(0.3), vec!["srv-a".to_string()]);
        same_quest.quest_ids = vec!["q-1".to_string()];
        let other_quest = scoped_cand("other_quest", "相同的文本", Some(0.3), vec!["srv-a".to_string()]);
        let scope = ScopeBoost {
            server_ids: &current,
            quest_id: "q-1",
        };
        let ranked = hybrid_rank_scoped("相同", vec![other_quest, same_quest], 10, Some(&scope));
        assert_eq!(ranked.first().map(String::as_str), Some("same_quest"));
    }
}
