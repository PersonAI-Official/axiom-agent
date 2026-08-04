//! 长期记忆维护与子智能体后置维护链

use std::sync::Arc;

use crate::handler::HandlerContext;

/// 近重复判定的向量余弦距离阈值（对齐 MemPalace dedup 的 0.15）
const NEAR_DUPLICATE_MAX_DISTANCE: f64 = 0.15;

/// 对当次新增的摘要节点做同父节点向量近重复检测，结果作为上下文注入维护子智能体
pub(super) fn build_near_duplicate_hint(
    handler_context: &Arc<dyn HandlerContext>,
    new_node_ids: &[String],
) -> String {
    let graph = handler_context.memory_graph_handler();
    let mut pairs = Vec::new();
    for node_id in new_node_ids {
        let base_name = graph
            .get_node_by_id(node_id)
            .map(|n| n.name)
            .unwrap_or_else(|| node_id.clone());
        for dup in graph.near_duplicates(node_id, NEAR_DUPLICATE_MAX_DISTANCE) {
            pairs.push(format!(
                "- 新节点「{}」(id={}) 与既有节点「{}」(id={})，余弦距离 {:.3}",
                base_name, node_id, dup.name, dup.id, dup.distance
            ));
        }
    }
    if pairs.is_empty() {
        return String::new();
    }
    format!(
        "【近重复节点对】（向量余弦距离 < {}，请逐对合并：保留信息更丰富的节点，另一节点用 graphSupersedeNode 替代或 graphLogicDeleteNode 收口，不要物理删除）：\n{}",
        NEAR_DUPLICATE_MAX_DISTANCE,
        pairs.join("\n")
    )
}