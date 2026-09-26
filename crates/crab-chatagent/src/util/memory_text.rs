//! 长期记忆检索增强的纯函数集合
//!
//! - 摘要节点 `source_ref`（raw_memory id 列表）的构建与解析
//! - 命中节点的同父 ±1 兄弟扩展与去重合并
//! - 检索结果的字符预算截断

use crate::handler::memory::GraphNodeVo;

pub const RAW_SOURCE_REF_PREFIX: &str = "raw:";
pub const QUERY_RESULT_TRUNCATED_HINT: &str =
    "结果已截断，可用 parentNodeId 下钻或缩小 query 范围";
pub const RAW_MEMORY_TRUNCATED_HINT: &str = "原文已截断，可按需分次读取";
pub const SEARCH_CONTEXT_TRUNCATED_HINT: &str = "检索结果已截断，可缩小检索范围后重试";

/// 构建摘要节点的 source_ref：`raw:<id1>,<id2>,...`
pub fn build_raw_source_ref(ids: &[String]) -> String {
    format!("{}{}", RAW_SOURCE_REF_PREFIX, ids.join(","))
}

/// 解析 source_ref 中的 raw_memory id 列表；非 raw 前缀或空内容返回空
pub fn parse_raw_source_ref(source_ref: &str) -> Vec<String> {
    let body = match source_ref.strip_prefix(RAW_SOURCE_REF_PREFIX) {
        Some(b) => b,
        None => return Vec::new(),
    };
    body.split(',')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

/// 取命中节点在兄弟序列中的 ±1 相邻节点 ID（按传入顺序，通常为时间序）
pub fn adjacent_sibling_ids(sibling_ids: &[String], hit_id: &str) -> Vec<String> {
    let pos = match sibling_ids.iter().position(|id| id == hit_id) {
        Some(p) => p,
        None => return Vec::new(),
    };
    let mut result = Vec::new();
    if pos > 0 {
        result.push(sibling_ids[pos - 1].clone());
    }
    if pos + 1 < sibling_ids.len() {
        result.push(sibling_ids[pos + 1].clone());
    }
    result
}

/// 合并主命中与扩展邻居：保持主命中顺序在前，邻居按追加顺序去重
pub fn merge_with_neighbors(hit_ids: &[String], neighbor_ids: &[String]) -> Vec<String> {
    let mut merged: Vec<String> = hit_ids.to_vec();
    for id in neighbor_ids {
        if !merged.contains(id) {
            merged.push(id.clone());
        }
    }
    merged
}

/// 对检索结果节点施加总字符预算：逐条扣减，超预算时截断当前节点内容并丢弃后续节点，
/// 在最后一个保留节点的内容尾部注明截断原因；返回是否发生截断
pub fn apply_char_budget(nodes: &mut Vec<GraphNodeVo>, budget: usize) -> bool {
    let mut used = 0usize;
    for (i, node) in nodes.iter_mut().enumerate() {
        let fixed = node.name.chars().count() + node.r#type.chars().count() + node.id.chars().count();
        if used + fixed >= budget {
            append_truncated_hint(nodes, i);
            return true;
        }
        let remain = budget - used - fixed;
        let content_len = node.content.chars().count();
        used += fixed + content_len;
        if content_len > remain {
            node.content = node.content.chars().take(remain).collect();
            append_truncated_hint(nodes, i + 1);
            return true;
        }
    }
    false
}

fn append_truncated_hint(nodes: &mut Vec<GraphNodeVo>, keep: usize) {
    nodes.truncate(keep);
    if let Some(last) = nodes.last_mut() {
        if !last.content.is_empty() {
            last.content.push('\n');
        }
        last.content.push_str(QUERY_RESULT_TRUNCATED_HINT);
    }
}

/// 按字符数截断文本，超长时在尾部注明
pub fn truncate_with_hint(text: &str, max_chars: usize, hint: &str) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let truncated: String = text.chars().take(max_chars).collect();
    format!("{}\n{}", truncated, hint)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn node(id: &str, content_len: usize) -> GraphNodeVo {
        GraphNodeVo {
            id: id.to_string(),
            name: "n".to_string(),
            content: "字".repeat(content_len),
            parent_id: None,
            r#type: "t".to_string(),
            source_ref: None,
            server_ids: Vec::new(),
            quest_ids: Vec::new(),
            valid_from: None,
            valid_to: None,
        }
    }

    #[test]
    fn source_ref_round_trip() {
        let built = build_raw_source_ref(&ids(&["a", "b", "c"]));
        assert_eq!(built, "raw:a,b,c");
        assert_eq!(parse_raw_source_ref(&built), ids(&["a", "b", "c"]));
    }

    #[test]
    fn parse_source_ref_rejects_other_formats() {
        assert!(parse_raw_source_ref("").is_empty());
        assert!(parse_raw_source_ref("raw:").is_empty());
        assert!(parse_raw_source_ref("vec:1,2").is_empty());
        assert_eq!(parse_raw_source_ref("raw: a ,,b "), ids(&["a", "b"]));
    }

    #[test]
    fn adjacent_siblings_middle_and_edges() {
        let siblings = ids(&["s1", "s2", "s3"]);
        assert_eq!(adjacent_sibling_ids(&siblings, "s2"), ids(&["s1", "s3"]));
        assert_eq!(adjacent_sibling_ids(&siblings, "s1"), ids(&["s2"]));
        assert_eq!(adjacent_sibling_ids(&siblings, "s3"), ids(&["s2"]));
        assert!(adjacent_sibling_ids(&siblings, "unknown").is_empty());
    }

    #[test]
    fn merge_neighbors_dedupes_and_keeps_hit_order() {
        let merged = merge_with_neighbors(&ids(&["b", "c"]), &ids(&["a", "b", "d"]));
        assert_eq!(merged, ids(&["b", "c", "a", "d"]));
    }

    #[test]
    fn budget_not_exceeded_returns_false() {
        let mut nodes = vec![node("a", 10), node("b", 10)];
        assert!(!apply_char_budget(&mut nodes, 1000));
        assert_eq!(nodes.len(), 2);
    }

    #[test]
    fn budget_exceeded_truncates_and_hints() {
        let mut nodes = vec![node("a", 100), node("b", 100), node("c", 100)];
        let truncated = apply_char_budget(&mut nodes, 120);
        assert!(truncated);
        assert!(nodes.len() < 3);
        let last = nodes.last().unwrap();
        assert!(last.content.contains(QUERY_RESULT_TRUNCATED_HINT));
    }

    #[test]
    fn budget_drops_node_when_fixed_part_overruns() {
        let mut nodes = vec![node("a", 5), node("b", 500)];
        let truncated = apply_char_budget(&mut nodes, 20);
        assert!(truncated);
        assert_eq!(nodes.len(), 2);
        assert!(nodes[1].content.contains(QUERY_RESULT_TRUNCATED_HINT));
    }

    #[test]
    fn truncate_with_hint_only_when_over_limit() {
        assert_eq!(truncate_with_hint("短文本", 100, "H"), "短文本");
        let out = truncate_with_hint(&"长".repeat(100), 10, "H");
        assert!(out.starts_with(&"长".repeat(10)));
        assert!(out.ends_with('H'));
    }
}
