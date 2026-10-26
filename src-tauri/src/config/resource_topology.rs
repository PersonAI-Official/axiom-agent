//! 资源依赖拓扑（Grafeo 嵌入式图库，本地单文件持久化）
//!
//! 定位（15-中间件与应用管理设计 §7 / 用户决策「关系用图数据库」）：
//! - **边（DEPENDS_ON）的唯一权威在图库**：SQLite 不再建 `ops_resource_relation` 表，
//!   避免同一事实两处存、两处改导致不一致；
//! - **节点属性不搬**：名称 / 类型 / 状态仍以 `ops_resource` 为准，图节点只保留
//!   `rid` 与冗余展示属性（图视图渲染用，允许短暂落后，下一次落库即刷新）；
//! - **一跳关系用字段**：承载主机 `server_id`、归属应用 `app_id` 是字段，不是边；
//! - 图文件位于 `<data_dir>/topology.grafeo`；每次启动备份为 `.bak`，边损坏时可回滚。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crab_storage::OpsResourcePo;
use grafeo::GrafeoDB;

/// 依赖方向语义：`A -[:DEPENDS_ON]-> B` 表示 A 依赖 B（B 故障 → A 受影响）
pub const EDGE_DEPENDS_ON: &str = "DEPENDS_ON";

/// 边来源：人工在详情页登记（历史边无属性时也按此处理）
pub const ORIGIN_MANUAL: &str = "manual";
/// 边来源：依赖自动发现（运行期连接观测）
pub const ORIGIN_AUTO: &str = "auto";

/// 资源拓扑图
pub struct ResourceTopology {
    db: GrafeoDB,
    path: PathBuf,
}

/// 图节点（图视图渲染用）
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopologyNode {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub type_code: String,
    pub status: String,
}

/// 一条依赖边
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopologyEdge {
    pub from: String,
    pub to: String,
    /// 边来源：`auto` = 运行期连接自动推断；`manual` = 人工登记（历史无边属性的按 manual 处理）
    #[serde(default)]
    pub origin: String,
}

impl ResourceTopology {
    /// 打开（不存在则创建）图文件；已存在时先做一份 `.bak` 备份
    pub fn open(path: impl AsRef<Path>) -> Result<Self, String> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("创建图库目录失败（{}）：{e}", parent.display()))?;
        }
        if path.exists() {
            let backup = path.with_extension("grafeo.bak");
            // 备份失败不阻塞启动（只在日志里体现）
            if let Err(e) = std::fs::copy(&path, &backup) {
                tracing::warn!(path = %path.display(), error = %e, "[ops] 图库备份失败");
            }
        }
        let db = GrafeoDB::open(path.to_string_lossy().as_ref())
            .map_err(|e| format!("打开图库失败（{}）：{e}", path.display()))?;
        Ok(Self { db, path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn run(&self, query: &str) -> Result<(), String> {
        let session = self.db.session();
        session
            .execute_cypher(query)
            .map(|_| ())
            .map_err(|e| format!("图库执行失败: {e}"))
    }

    /// 写入/刷新节点属性（幂等）
    pub fn upsert_node(&self, node: &TopologyNode) -> Result<(), String> {
        let rid = escape(&node.id)?;
        let name = escape(&node.name)?;
        let kind = escape(&node.kind)?;
        let type_code = escape(&node.type_code)?;
        let status = escape(&node.status)?;
        let exists = self.node_exists(&node.id)?;
        if exists {
            self.run(&format!(
                "MATCH (n:Resource {{rid: '{rid}'}}) \
                 SET n.name = '{name}', n.kind = '{kind}', n.type_code = '{type_code}', n.status = '{status}'"
            ))
        } else {
            self.run(&format!(
                "CREATE (:Resource {{rid: '{rid}', name: '{name}', kind: '{kind}', \
                 type_code: '{type_code}', status: '{status}'}})"
            ))
        }
    }

    pub fn node_exists(&self, id: &str) -> Result<bool, String> {
        let rid = escape(id)?;
        let session = self.db.session();
        let result = session
            .execute_cypher(&format!(
                "MATCH (n:Resource {{rid: '{rid}'}}) RETURN n.rid AS rid"
            ))
            .map_err(|e| format!("图库查询失败: {e}"))?;
        Ok(!result.rows().is_empty())
    }

    /// 删除节点及其全部边（幂等）
    pub fn delete_node(&self, id: &str) -> Result<(), String> {
        let rid = escape(id)?;
        self.run(&format!(
            "MATCH (n:Resource {{rid: '{rid}'}}) DETACH DELETE n"
        ))
    }

    /// 新增人工依赖边（幂等：已存在则跳过）
    pub fn add_edge(&self, from: &str, to: &str) -> Result<bool, String> {
        self.add_edge_with_origin(from, to, ORIGIN_MANUAL)
    }

    /// 新增依赖边并记录来源（幂等：已存在则不改写来源，人工边优先）
    pub fn add_edge_with_origin(
        &self,
        from: &str,
        to: &str,
        origin: &str,
    ) -> Result<bool, String> {
        if from == to {
            return Err("不能依赖自身".to_string());
        }
        let from_id = escape(from)?;
        let to_id = escape(to)?;
        if self.edge_exists(from, to)? {
            return Ok(false);
        }
        // 两端节点可能尚未登记（例如只存了边），缺失时补建占位节点，避免边悬挂
        if !self.node_exists(from)? {
            self.upsert_node(&TopologyNode {
                id: from.to_string(),
                name: from.to_string(),
                kind: "unknown".to_string(),
                type_code: "unknown".to_string(),
                status: "unknown".to_string(),
            })?;
        }
        if !self.node_exists(to)? {
            self.upsert_node(&TopologyNode {
                id: to.to_string(),
                name: to.to_string(),
                kind: "unknown".to_string(),
                type_code: "unknown".to_string(),
                status: "unknown".to_string(),
            })?;
        }
        let origin = escape_origin(origin);
        self.run(&format!(
            "MATCH (a:Resource {{rid: '{from_id}'}}), (b:Resource {{rid: '{to_id}'}}) \
             CREATE (a)-[:DEPENDS_ON {{origin: '{origin}'}}]->(b)"
        ))?;
        Ok(true)
    }

    pub fn edge_exists(&self, from: &str, to: &str) -> Result<bool, String> {
        let from_id = escape(from)?;
        let to_id = escape(to)?;
        let session = self.db.session();
        let result = session
            .execute_cypher(&format!(
                "MATCH (a:Resource {{rid: '{from_id}'}})-[r:DEPENDS_ON]->(b:Resource {{rid: '{to_id}'}}) \
                 RETURN r"
            ))
            .map_err(|e| format!("图库查询失败: {e}"))?;
        Ok(!result.rows().is_empty())
    }

    /// 删除依赖边（幂等）
    pub fn remove_edge(&self, from: &str, to: &str) -> Result<(), String> {
        let from_id = escape(from)?;
        let to_id = escape(to)?;
        self.run(&format!(
            "MATCH (a:Resource {{rid: '{from_id}'}})-[r:DEPENDS_ON]->(b:Resource {{rid: '{to_id}'}}) DELETE r"
        ))
    }

    /// 全部依赖边（含来源；历史无 origin 属性的边按人工边处理）
    pub fn list_edges(&self) -> Result<Vec<TopologyEdge>, String> {
        let session = self.db.session();
        let result = session
            .execute_cypher(
                "MATCH (a:Resource)-[r:DEPENDS_ON]->(b:Resource) \
                 RETURN a.rid AS from, b.rid AS to, r.origin AS origin",
            )
            .map_err(|e| format!("图库查询失败: {e}"))?;
        let mut edges = Vec::with_capacity(result.rows().len());
        for row in result.rows() {
            let from = value_to_string(row.first());
            let to = value_to_string(row.get(1));
            let origin = {
                let value = value_to_string(row.get(2));
                if value == ORIGIN_AUTO {
                    ORIGIN_AUTO.to_string()
                } else {
                    ORIGIN_MANUAL.to_string()
                }
            };
            edges.push(TopologyEdge { from, to, origin });
        }
        Ok(edges)
    }

    /// 删除指定来源的边（自动推断边清理用；人工边不动）
    pub fn remove_edge_by_origin(
        &self,
        from: &str,
        to: &str,
        origin: &str,
    ) -> Result<(), String> {
        let from_id = escape(from)?;
        let to_id = escape(to)?;
        let origin = escape_origin(origin);
        self.run(&format!(
            "MATCH (a:Resource {{rid: '{from_id}'}})-[r:DEPENDS_ON]->(b:Resource {{rid: '{to_id}'}}) \
             WHERE r.origin = '{origin}' DELETE r"
        ))
    }

    /// 全部节点（图视图用；属性可能落后于 SQLite，页面以 SQLite 为准合并展示）
    pub fn list_nodes(&self) -> Result<Vec<TopologyNode>, String> {
        let session = self.db.session();
        let result = session
            .execute_cypher(
                "MATCH (n:Resource) RETURN n.rid AS rid, n.name AS name, n.kind AS kind, \
                 n.type_code AS type_code, n.status AS status",
            )
            .map_err(|e| format!("图库查询失败: {e}"))?;
        let mut nodes = Vec::with_capacity(result.rows().len());
        for row in result.rows() {
            nodes.push(TopologyNode {
                id: value_to_string(row.first()),
                name: value_to_string(row.get(1)),
                kind: value_to_string(row.get(2)),
                type_code: value_to_string(row.get(3)),
                status: value_to_string(row.get(4)),
            });
        }
        Ok(nodes)
    }

    /// 上游影响面：依赖 `id` 的资源（最多 3 跳，含间接）
    pub fn upstream_of(&self, id: &str) -> Result<Vec<String>, String> {
        let rid = escape(id)?;
        let session = self.db.session();
        let result = session
            .execute_cypher(&format!(
                "MATCH (a:Resource)-[:DEPENDS_ON*1..3]->(b:Resource {{rid: '{rid}'}}) \
                 RETURN DISTINCT a.rid AS rid"
            ))
            .map_err(|e| format!("图库查询失败: {e}"))?;
        Ok(result
            .rows()
            .iter()
            .map(|row| value_to_string(row.first()))
            .filter(|v| !v.is_empty())
            .collect())
    }

    /// 下游依赖：`id` 直接或间接依赖的资源（最多 3 跳）
    pub fn downstream_of(&self, id: &str) -> Result<Vec<String>, String> {
        let rid = escape(id)?;
        let session = self.db.session();
        let result = session
            .execute_cypher(&format!(
                "MATCH (a:Resource {{rid: '{rid}'}})-[:DEPENDS_ON*1..3]->(b:Resource) \
                 RETURN DISTINCT b.rid AS rid"
            ))
            .map_err(|e| format!("图库查询失败: {e}"))?;
        Ok(result
            .rows()
            .iter()
            .map(|row| value_to_string(row.first()))
            .filter(|v| !v.is_empty())
            .collect())
    }

    /// 以 `id` 为中心的两跳邻域（节点 + 边），供拓扑视图聚焦
    pub fn neighborhood(&self, id: &str) -> Result<(Vec<TopologyNode>, Vec<TopologyEdge>), String> {
        let center = escape(id)?;
        let session = self.db.session();
        let edge_result = session
            .execute_cypher(&format!(
                "MATCH (a:Resource)-[:DEPENDS_ON]->(b:Resource) \
                 WHERE a.rid = '{center}' OR b.rid = '{center}' \
                 RETURN a.rid AS from, b.rid AS to"
            ))
            .map_err(|e| format!("图库查询失败: {e}"))?;
        let mut edges = Vec::new();
        let mut ids: HashSet<String> = HashSet::new();
        ids.insert(id.to_string());
        for row in edge_result.rows() {
            let from = value_to_string(row.first());
            let to = value_to_string(row.get(1));
            ids.insert(from.clone());
            ids.insert(to.clone());
            edges.push(TopologyEdge {
                from,
                to,
                origin: ORIGIN_MANUAL.to_string(),
            });
        }
        let all_nodes = self.list_nodes()?;
        let nodes = all_nodes
            .into_iter()
            .filter(|node| ids.contains(&node.id))
            .collect();
        Ok((nodes, edges))
    }

    /// 与 SQLite 对齐：补登记缺失节点、刷新属性、清理指向不存在资源的悬挂边
    ///
    /// 边的权威在图库，所以这里是"按现有资源清单修剪"，不会凭空造边。
    pub fn reconcile(&self, resources: &[OpsResourcePo]) -> Result<(usize, usize), String> {
        let valid: HashSet<&str> = resources.iter().map(|r| r.id.as_str()).collect();
        for resource in resources {
            self.upsert_node(&TopologyNode {
                id: resource.id.clone(),
                name: resource.name.clone(),
                kind: resource.kind.clone(),
                type_code: resource.type_code.clone(),
                status: resource.status.clone(),
            })?;
        }
        let mut pruned = 0usize;
        let mut kept = 0usize;
        for edge in self.list_edges()? {
            if valid.contains(edge.from.as_str()) && valid.contains(edge.to.as_str()) {
                kept += 1;
                continue;
            }
            self.remove_edge(&edge.from, &edge.to)?;
            pruned += 1;
        }
        Ok((kept, pruned))
    }
}

/// 边来源只允许两个常量值，其余一律降级为人工边
fn escape_origin(origin: &str) -> String {
    if origin == ORIGIN_AUTO {
        ORIGIN_AUTO.to_string()
    } else {
        ORIGIN_MANUAL.to_string()
    }
}

/// 图查询里的字符串必须转义（资源 id 受控，但仍按白名单处理，防 Cypher 注入）
fn escape(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("资源 id 为空".to_string());
    }
    if trimmed.len() > 120 {
        return Err("资源 id 过长".to_string());
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
    {
        return Err(format!("资源 id 含非法字符：{raw}"));
    }
    Ok(trimmed.to_string())
}

fn value_to_string(value: Option<&grafeo::Value>) -> String {
    match value {
        Some(grafeo::Value::String(text)) => text.to_string(),
        Some(grafeo::Value::Int64(v)) => v.to_string(),
        Some(grafeo::Value::Float64(v)) => v.to_string(),
        Some(grafeo::Value::Bool(v)) => v.to_string(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("axiom-topology-{tag}-{}.grafeo", uuid::Uuid::new_v4()))
    }

    fn node(id: &str, status: &str) -> TopologyNode {
        TopologyNode {
            id: id.to_string(),
            name: format!("name-{id}"),
            kind: "middleware".to_string(),
            type_code: "redis".to_string(),
            status: status.to_string(),
        }
    }

    #[test]
    fn edges_roundtrip_and_persist() {
        let path = temp_path("persist");
        {
            let graph = ResourceTopology::open(&path).unwrap();
            graph.upsert_node(&node("r1", "online")).unwrap();
            graph.upsert_node(&node("r2", "online")).unwrap();
            graph.upsert_node(&node("r3", "online")).unwrap();
            assert!(graph.add_edge("r2", "r1").unwrap());
            assert!(graph.add_edge("r3", "r2").unwrap());
            // 幂等
            assert!(!graph.add_edge("r2", "r1").unwrap());
            assert_eq!(graph.list_edges().unwrap().len(), 2);
            assert_eq!(graph.upstream_of("r1").unwrap().len(), 2);
            assert_eq!(graph.downstream_of("r3").unwrap().len(), 2);
            assert_eq!(graph.neighborhood("r2").unwrap().1.len(), 2);
        }
        // 重开验证持久化
        let graph = ResourceTopology::open(&path).unwrap();
        assert_eq!(graph.list_edges().unwrap().len(), 2);
        assert!(graph.path().exists());
        assert!(graph.path().with_extension("grafeo.bak").exists());
        graph.remove_edge("r3", "r2").unwrap();
        assert_eq!(graph.list_edges().unwrap().len(), 1);
        graph.delete_node("r2").unwrap();
        assert_eq!(graph.list_edges().unwrap().len(), 0, "删除节点应带走其边");
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("grafeo.bak"));
    }

    #[test]
    fn reconcile_prunes_dangling_edges() {
        let path = temp_path("reconcile");
        let graph = ResourceTopology::open(&path).unwrap();
        graph.upsert_node(&node("a", "online")).unwrap();
        graph.upsert_node(&node("b", "online")).unwrap();
        graph.add_edge("a", "b").unwrap();
        let resource = |id: &str| OpsResourcePo {
            id: id.to_string(),
            kind: "middleware".into(),
            type_code: "redis".into(),
            name: format!("name-{id}"),
            server_id: String::new(),
            app_id: String::new(),
            data_plane: "collect".into(),
            address: String::new(),
            credential: None,
            install_type: "direct".into(),
            service_record_id: String::new(),
            probe_url: None,
            params_json: "{}".into(),
            status: "online".into(),
            status_text: String::new(),
            enabled: 1,
            tags: String::new(),
            group_name: String::new(),
            notify_channel_ids: String::new(),
            last_probe_at: None,
            last_collect_at: None,
            create_time: None,
            update_time: None,
        };
        // b 已不存在 → 悬挂边应被清理
        let (kept, pruned) = graph.reconcile(&[resource("a")]).unwrap();
        assert_eq!((kept, pruned), (0, 1));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn escape_rejects_injection() {
        assert!(escape("abc-123_x.y:z").is_ok());
        assert!(escape("a' OR 1=1 --").is_err());
        assert!(escape("").is_err());
    }
}