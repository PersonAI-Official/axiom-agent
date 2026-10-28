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

use crab_storage::{OpsResourcePo, OpsServerPo};
use grafeo::GrafeoDB;

/// 依赖方向语义：`A -[:DEPENDS_ON]-> B` 表示 A 依赖 B（B 故障 → A 受影响）
pub const EDGE_DEPENDS_ON: &str = "DEPENDS_ON";

/// 边来源：人工在详情页登记（历史边无属性时也按此处理）
pub const ORIGIN_MANUAL: &str = "manual";
/// 边来源：依赖自动发现（运行期连接观测）
pub const ORIGIN_AUTO: &str = "auto";
/// 边来源：K8s 对象（工作负载 env / ConfigMap 里的地址引用）
pub const ORIGIN_K8S: &str = "k8s";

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

/// K8s 工作负载节点（图内节点，非 SQLite 资源）
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopologyWorkload {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub namespace: String,
    pub cluster: String,
}

/// 服务器节点（图内节点，与 ops_server 对齐）
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopologyServer {
    pub id: String,
    pub name: String,
    pub host: String,
    pub status: String,
}

/// 主机上的应用节点（由连接观测自动发现，非 SQLite 资源）
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopologyApp {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub server_id: String,
}

/// `RUNS_ON` 边（资源 / 工作负载 / 应用 → 服务器）
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopologyRunsOn {
    pub from: String,
    pub to: String,
    pub from_kind: String,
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
                match value.as_str() {
                    ORIGIN_AUTO => ORIGIN_AUTO.to_string(),
                    ORIGIN_K8S => ORIGIN_K8S.to_string(),
                    _ => ORIGIN_MANUAL.to_string(),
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

    /// 写入/刷新 K8s 工作负载节点（幂等）
    ///
    /// 工作负载不是 SQLite 资源：`ops_resource` 只登记中间件/应用，K8s 的 Deployment 等
    /// 只存在于图里，用 `:Workload` 与资源节点区分，属性仅用于详情抽屉展示。
    pub fn upsert_workload_node(
        &self,
        rid: &str,
        name: &str,
        kind: &str,
        namespace: &str,
        cluster: &str,
    ) -> Result<(), String> {
        let rid = escape(rid)?;
        let name = escape_text(name)?;
        let kind = escape_text(kind)?;
        let namespace = escape_text(namespace)?;
        let cluster = escape_text(cluster)?;
        if self.workload_exists(&rid)? {
            self.run(&format!(
                "MATCH (n:Workload {{rid: '{rid}'}}) \
                 SET n.name = '{name}', n.kind = '{kind}', n.namespace = '{namespace}', n.cluster = '{cluster}'"
            ))
        } else {
            self.run(&format!(
                "CREATE (:Workload {{rid: '{rid}', name: '{name}', kind: '{kind}', \
                 namespace: '{namespace}', cluster: '{cluster}'}})"
            ))
        }
    }

    /// 删除工作负载节点及其全部边（幂等；清理已消失的 K8s 工作负载）
    pub fn delete_workload_node(&self, rid: &str) -> Result<(), String> {
        let rid = escape(rid)?;
        self.run(&format!(
            "MATCH (n:Workload {{rid: '{rid}'}}) DETACH DELETE n"
        ))
    }

    /// 写入/刷新服务器节点（幂等）
    pub fn upsert_server_node(
        &self,
        rid: &str,
        name: &str,
        host: &str,
        status: &str,
    ) -> Result<(), String> {
        let rid = escape(rid)?;
        let name = escape_text(name)?;
        let host = escape_text(host)?;
        let status = escape_text(status)?;
        if self.server_exists(&rid)? {
            self.run(&format!(
                "MATCH (n:Server {{rid: '{rid}'}})                  SET n.name = '{name}', n.host = '{host}', n.status = '{status}'"
            ))
        } else {
            self.run(&format!(
                "CREATE (:Server {{rid: '{rid}', name: '{name}', host: '{host}', status: '{status}'}})"
            ))
        }
    }

    fn server_exists(&self, rid: &str) -> Result<bool, String> {
        let rid = escape(rid)?;
        let session = self.db.session();
        let result = session
            .execute_cypher(&format!(
                "MATCH (n:Server {{rid: '{rid}'}}) RETURN n.rid AS rid"
            ))
            .map_err(|e| format!("图库查询失败: {e}"))?;
        Ok(!result.rows().is_empty())
    }

    /// 全部服务器节点
    pub fn list_servers(&self) -> Result<Vec<TopologyServer>, String> {
        let session = self.db.session();
        let result = session
            .execute_cypher(
                "MATCH (n:Server) RETURN n.rid AS rid, n.name AS name, n.host AS host, n.status AS status",
            )
            .map_err(|e| format!("图库查询失败: {e}"))?;
        Ok(result
            .rows()
            .iter()
            .map(|row| TopologyServer {
                id: value_to_string(row.first()),
                name: value_to_string(row.get(1)),
                host: value_to_string(row.get(2)),
                status: value_to_string(row.get(3)),
            })
            .collect())
    }

    /// 删除服务器节点及其全部边（幂等；服务器删除后必须调用，否则拓扑会残留已删主机）
    pub fn delete_server_node(&self, rid: &str) -> Result<(), String> {
        let rid = escape(rid)?;
        self.run(&format!(
            "MATCH (n:Server {{rid: '{rid}'}}) DETACH DELETE n"
        ))
    }

    /// 清理某台服务器在图库里的全部派生数据：主机应用节点 + 服务器节点（部署边随 DETACH 清除）。
    ///
    /// 返回删除的主机应用节点数（服务器节点本身另计 1）。服务器已删除时也幂等。
    pub fn purge_server(&self, server_rid: &str) -> Result<usize, String> {
        let mut removed = 0usize;
        for app in self.list_apps()? {
            if app.server_id == server_rid {
                self.delete_app_node(&app.id)?;
                removed += 1;
            }
        }
        self.delete_server_node(server_rid)?;
        Ok(removed)
    }

    /// 与当前服务器清单对齐：清理已删除服务器的节点 / 主机应用（含悬挂部署边）。
    ///
    /// 返回清理的图元素数。启动对齐与依赖自动发现每轮调用，兜底页面删除之外的历史残留
    /// （例如早期版本删除服务器时未清理图库）。**调用方必须传入完整的服务器清单**，
    /// 传空清单会把图里的服务器节点全部清掉。
    pub fn prune_servers(&self, server_ids: &HashSet<String>) -> Result<usize, String> {
        let mut removed = 0usize;
        for server in self.list_servers()? {
            if server_ids.contains(&server.id) {
                continue;
            }
            removed += self.purge_server(&server.id)? + 1;
        }
        // 服务器节点可能已不存在（历史上被单独删过），但主机应用还在：一并清理
        for app in self.list_apps()? {
            if !server_ids.contains(&app.server_id) {
                self.delete_app_node(&app.id)?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// 写入/刷新主机应用节点（幂等）
    pub fn upsert_app_node(
        &self,
        rid: &str,
        name: &str,
        kind: &str,
        server_id: &str,
    ) -> Result<(), String> {
        let rid = escape(rid)?;
        let name = escape_text(name)?;
        let kind = escape_text(kind)?;
        let server_id = escape_text(server_id)?;
        if self.app_exists(&rid)? {
            self.run(&format!(
                "MATCH (n:App {{rid: '{rid}'}})                  SET n.name = '{name}', n.kind = '{kind}', n.server_id = '{server_id}'"
            ))
        } else {
            self.run(&format!(
                "CREATE (:App {{rid: '{rid}', name: '{name}', kind: '{kind}', server_id: '{server_id}'}})"
            ))
        }
    }

    fn app_exists(&self, rid: &str) -> Result<bool, String> {
        let rid = escape(rid)?;
        let session = self.db.session();
        let result = session
            .execute_cypher(&format!(
                "MATCH (n:App {{rid: '{rid}'}}) RETURN n.rid AS rid"
            ))
            .map_err(|e| format!("图库查询失败: {e}"))?;
        Ok(!result.rows().is_empty())
    }

    pub fn list_apps(&self) -> Result<Vec<TopologyApp>, String> {
        let session = self.db.session();
        let result = session
            .execute_cypher(
                "MATCH (n:App) RETURN n.rid AS rid, n.name AS name, n.kind AS kind, n.server_id AS server_id",
            )
            .map_err(|e| format!("图库查询失败: {e}"))?;
        Ok(result
            .rows()
            .iter()
            .map(|row| TopologyApp {
                id: value_to_string(row.first()),
                name: value_to_string(row.get(1)),
                kind: value_to_string(row.get(2)),
                server_id: value_to_string(row.get(3)),
            })
            .collect())
    }

    /// 删除主机应用节点及其边（消失清理）
    pub fn delete_app_node(&self, rid: &str) -> Result<(), String> {
        let rid = escape(rid)?;
        self.run(&format!("MATCH (n:App {{rid: '{rid}'}}) DETACH DELETE n"))
    }

    /// 写入 RUNS_ON 边（from 节点可以是 Resource / Workload / App）
    pub fn add_runs_on(
        &self,
        from_rid: &str,
        server_rid: &str,
        from_kind: &str,
    ) -> Result<bool, String> {
        let from_id = escape(from_rid)?;
        let server_id = escape(server_rid)?;
        let kind = escape_text(from_kind)?;
        if self.runs_on_exists(from_rid, server_rid)? {
            return Ok(false);
        }
        if !self.server_exists(server_rid)? {
            return Ok(false);
        }
        if !(self.node_exists(from_rid)? || self.workload_exists(from_rid)? || self.app_exists(from_rid)?) {
            return Ok(false);
        }
        self.run(&format!(
            "MATCH (a {{rid: '{from_id}'}}), (b:Server {{rid: '{server_id}'}})              CREATE (a)-[:RUNS_ON {{kind: '{kind}'}}]->(b)"
        ))?;
        Ok(true)
    }

    fn runs_on_exists(&self, from_rid: &str, server_rid: &str) -> Result<bool, String> {
        let from_id = escape(from_rid)?;
        let server_id = escape(server_rid)?;
        let session = self.db.session();
        let result = session
            .execute_cypher(&format!(
                "MATCH (a {{rid: '{from_id}'}})-[r:RUNS_ON]->(b:Server {{rid: '{server_id}'}}) RETURN r"
            ))
            .map_err(|e| format!("图库查询失败: {e}"))?;
        Ok(!result.rows().is_empty())
    }

    pub fn remove_runs_on(&self, from_rid: &str, server_rid: &str) -> Result<(), String> {
        let from_id = escape(from_rid)?;
        let server_id = escape(server_rid)?;
        self.run(&format!(
            "MATCH (a {{rid: '{from_id}'}})-[r:RUNS_ON]->(b:Server {{rid: '{server_id}'}}) DELETE r"
        ))
    }

    /// 全部 RUNS_ON 边
    pub fn list_runs_on(&self) -> Result<Vec<TopologyRunsOn>, String> {
        let session = self.db.session();
        let result = session
            .execute_cypher("MATCH (a)-[r:RUNS_ON]->(b:Server) RETURN a.rid AS from, b.rid AS to, r.kind AS kind")
            .map_err(|e| format!("图库查询失败: {e}"))?;
        Ok(result
            .rows()
            .iter()
            .map(|row| TopologyRunsOn {
                from: value_to_string(row.first()),
                to: value_to_string(row.get(1)),
                from_kind: value_to_string(row.get(2)),
            })
            .collect())
    }

    /// 工作负载 → 资源 的依赖边（幂等；两端必须已存在，避免造出假的资源节点）
    pub fn add_workload_edge(
        &self,
        workload_rid: &str,
        resource_rid: &str,
        origin: &str,
    ) -> Result<bool, String> {
        if workload_rid == resource_rid {
            return Ok(false);
        }
        let from_id = escape(workload_rid)?;
        let to_id = escape(resource_rid)?;
        let origin = escape_origin(origin);
        if !self.workload_exists(workload_rid)? || !self.node_exists(resource_rid)? {
            return Ok(false);
        }
        if self.workload_edge_exists(workload_rid, resource_rid)? {
            return Ok(false);
        }
        self.run(&format!(
            "MATCH (a:Workload {{rid: '{from_id}'}}), (b:Resource {{rid: '{to_id}'}}) \
             CREATE (a)-[:DEPENDS_ON {{origin: '{origin}'}}]->(b)"
        ))?;
        Ok(true)
    }

    fn workload_edge_exists(&self, workload_rid: &str, resource_rid: &str) -> Result<bool, String> {
        let from_id = escape(workload_rid)?;
        let to_id = escape(resource_rid)?;
        let session = self.db.session();
        let result = session
            .execute_cypher(&format!(
                "MATCH (a:Workload {{rid: '{from_id}'}})-[r:DEPENDS_ON]->(b:Resource {{rid: '{to_id}'}}) \
                 RETURN r"
            ))
            .map_err(|e| format!("图库查询失败: {e}"))?;
        Ok(!result.rows().is_empty())
    }

    /// 删除指定来源的工作负载依赖边（清理用）
    pub fn remove_workload_edge(
        &self,
        workload_rid: &str,
        resource_rid: &str,
        origin: &str,
    ) -> Result<(), String> {
        let from_id = escape(workload_rid)?;
        let to_id = escape(resource_rid)?;
        let origin = escape_origin(origin);
        self.run(&format!(
            "MATCH (a:Workload {{rid: '{from_id}'}})-[r:DEPENDS_ON]->(b:Resource {{rid: '{to_id}'}}) \
             WHERE r.origin = '{origin}' DELETE r"
        ))
    }

    /// 主机应用 → 资源 的依赖边（幂等；App 节点与资源节点都必须存在）
    pub fn add_app_edge(
        &self,
        app_rid: &str,
        resource_rid: &str,
        origin: &str,
    ) -> Result<bool, String> {
        let from_id = escape(app_rid)?;
        let to_id = escape(resource_rid)?;
        let origin = escape_origin(origin);
        if !self.app_exists(app_rid)? || !self.node_exists(resource_rid)? {
            return Ok(false);
        }
        if self.app_edge_exists(app_rid, resource_rid)? {
            return Ok(false);
        }
        self.run(&format!(
            "MATCH (a:App {{rid: '{from_id}'}}), (b:Resource {{rid: '{to_id}'}}) \
             CREATE (a)-[:DEPENDS_ON {{origin: '{origin}'}}]->(b)"
        ))?;
        Ok(true)
    }

    fn app_edge_exists(&self, app_rid: &str, resource_rid: &str) -> Result<bool, String> {
        let from_id = escape(app_rid)?;
        let to_id = escape(resource_rid)?;
        let session = self.db.session();
        let result = session
            .execute_cypher(&format!(
                "MATCH (a:App {{rid: '{from_id}'}})-[r:DEPENDS_ON]->(b:Resource {{rid: '{to_id}'}}) RETURN r"
            ))
            .map_err(|e| format!("图库查询失败: {e}"))?;
        Ok(!result.rows().is_empty())
    }

    pub fn remove_app_edge(
        &self,
        app_rid: &str,
        resource_rid: &str,
        origin: &str,
    ) -> Result<(), String> {
        let from_id = escape(app_rid)?;
        let to_id = escape(resource_rid)?;
        let origin = escape_origin(origin);
        self.run(&format!(
            "MATCH (a:App {{rid: '{from_id}'}})-[r:DEPENDS_ON]->(b:Resource {{rid: '{to_id}'}}) \
             WHERE r.origin = '{origin}' DELETE r"
        ))
    }

    /// 全部应用依赖边
    pub fn list_app_edges(&self) -> Result<Vec<TopologyEdge>, String> {
        let session = self.db.session();
        let result = session
            .execute_cypher(
                "MATCH (a:App)-[r:DEPENDS_ON]->(b:Resource) RETURN a.rid AS from, b.rid AS to, r.origin AS origin",
            )
            .map_err(|e| format!("图库查询失败: {e}"))?;
        Ok(result
            .rows()
            .iter()
            .map(|row| TopologyEdge {
                from: value_to_string(row.first()),
                to: value_to_string(row.get(1)),
                origin: match value_to_string(row.get(2)).as_str() {
                    ORIGIN_AUTO => ORIGIN_AUTO.to_string(),
                    ORIGIN_K8S => ORIGIN_K8S.to_string(),
                    _ => ORIGIN_MANUAL.to_string(),
                },
            })
            .collect())
    }

    /// 全部工作负载依赖边（from → to + 来源），详情抽屉标来源用
    pub fn list_workload_edges(&self) -> Result<Vec<TopologyEdge>, String> {
        let session = self.db.session();
        let result = session
            .execute_cypher(
                "MATCH (a:Workload)-[r:DEPENDS_ON]->(b:Resource) \
                 RETURN a.rid AS from, b.rid AS to, r.origin AS origin",
            )
            .map_err(|e| format!("图库查询失败: {e}"))?;
        Ok(result
            .rows()
            .iter()
            .map(|row| TopologyEdge {
                from: value_to_string(row.first()),
                to: value_to_string(row.get(1)),
                origin: match value_to_string(row.get(2)).as_str() {
                    ORIGIN_AUTO => ORIGIN_AUTO.to_string(),
                    ORIGIN_K8S => ORIGIN_K8S.to_string(),
                    _ => ORIGIN_MANUAL.to_string(),
                },
            })
            .collect())
    }

    pub fn workload_exists(&self, rid: &str) -> Result<bool, String> {
        let rid = escape(rid)?;
        let session = self.db.session();
        let result = session
            .execute_cypher(&format!(
                "MATCH (n:Workload {{rid: '{rid}'}}) RETURN n.rid AS rid"
            ))
            .map_err(|e| format!("图库查询失败: {e}"))?;
        Ok(!result.rows().is_empty())
    }

    /// 全部 K8s 工作负载节点（节点属性：rid / name / kind / namespace / cluster）
    pub fn list_workloads(&self) -> Result<Vec<TopologyWorkload>, String> {
        let session = self.db.session();
        let result = session
            .execute_cypher(
                "MATCH (n:Workload) RETURN n.rid AS rid, n.name AS name, n.kind AS kind, \
                 n.namespace AS namespace, n.cluster AS cluster",
            )
            .map_err(|e| format!("图库查询失败: {e}"))?;
        Ok(result
            .rows()
            .iter()
            .map(|row| TopologyWorkload {
                id: value_to_string(row.first()),
                name: value_to_string(row.get(1)),
                kind: value_to_string(row.get(2)),
                namespace: value_to_string(row.get(3)),
                cluster: value_to_string(row.get(4)),
            })
            .collect())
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
                "MATCH (a)-[:DEPENDS_ON*1..3]->(b:Resource {{rid: '{rid}'}}) \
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

    /// 与 SQLite 对齐：补登记缺失的资源 / 服务器节点、刷新属性、清理已删除服务器与资源的悬挂图数据
    ///
    /// 边的权威在图库，所以这里是"按现有清单修剪"，不会凭空造边。
    /// `servers` 必须是**完整的**服务器清单（含离线主机）；传空清单会清掉图里全部服务器节点。
    pub fn reconcile(
        &self,
        resources: &[OpsResourcePo],
        servers: &[OpsServerPo],
    ) -> Result<(usize, usize), String> {
        let server_ids: HashSet<String> = servers.iter().map(|server| server.id.clone()).collect();
        for server in servers {
            self.upsert_server_node(&server.id, &server.name, &server.host, &server.status)?;
        }
        // 已删除服务器的节点 / 主机应用 / 部署边：历史版本删除服务器时没清理，靠启动对齐自愈
        let mut pruned = self.prune_servers(&server_ids)?;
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
        // 工作负载节点只存在于图里：它们的边同样有效，不能按「资源清单」修剪掉
        let workloads: HashSet<String> = self
            .list_workloads()?
            .into_iter()
            .map(|node| node.id)
            .collect();
        let known = |rid: &str| valid.contains(rid) || workloads.contains(rid);
        let mut kept = 0usize;
        let apps: HashSet<String> = self
            .list_apps()?
            .into_iter()
            .map(|app| app.id)
            .collect();
        // 服务器已删除的 RUNS_ON 边、以及来源节点已消失的 RUNS_ON 边都要清理
        for edge in self.list_runs_on()? {
            let from_known = valid.contains(edge.from.as_str())
                || workloads.contains(edge.from.as_str())
                || apps.contains(edge.from.as_str());
            if from_known && server_ids.contains(edge.to.as_str()) {
                continue;
            }
            self.remove_runs_on(&edge.from, &edge.to)?;
            pruned += 1;
        }
        for edge in self.list_edges()? {
            if known(edge.from.as_str()) && known(edge.to.as_str()) {
                kept += 1;
                continue;
            }
            self.remove_edge(&edge.from, &edge.to)?;
            pruned += 1;
        }
        // 应用边清理：目标资源已删除时不能留下悬挂边
        for edge in self.list_app_edges()? {
            if valid.contains(edge.to.as_str()) && apps.contains(edge.from.as_str()) {
                continue;
            }
            self.remove_app_edge(&edge.from, &edge.to, &edge.origin)?;
            pruned += 1;
        }
        // 工作负载边单独清理：目标资源已删除时不能留下悬挂边
        for edge in self.list_workload_edges()? {
            if valid.contains(edge.to.as_str()) && workloads.contains(edge.from.as_str()) {
                kept += 1;
                continue;
            }
            self.remove_workload_edge(&edge.from, &edge.to, &edge.origin)?;
            pruned += 1;
        }
        Ok((kept, pruned))
    }
}

/// 边来源只允许两个常量值，其余一律降级为人工边
/// 展示用字符串转义（工作负载名含 `/`，不能用 id 白名单校验）
fn escape_text(raw: &str) -> Result<String, String> {
    let text = raw.trim();
    if text.is_empty() {
        return Err("展示文本为空".to_string());
    }
    if text.len() > 200 {
        return Err("展示文本过长".to_string());
    }
    if text.chars().any(char::is_control) {
        return Err("展示文本含控制字符".to_string());
    }
    Ok(text.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn escape_origin(origin: &str) -> String {
    match origin {
        ORIGIN_AUTO => ORIGIN_AUTO.to_string(),
        ORIGIN_K8S => ORIGIN_K8S.to_string(),
        _ => ORIGIN_MANUAL.to_string(),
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

    fn server_po(id: &str, name: &str, host: &str) -> OpsServerPo {
        OpsServerPo {
            id: id.to_string(),
            name: name.to_string(),
            host: host.to_string(),
            port: 22,
            username: "root".to_string(),
            auth_type: "password".to_string(),
            credential: None,
            distro: String::new(),
            tags: String::new(),
            location: String::new(),
            status: "online".to_string(),
            last_connected_at: None,
            create_time: None,
            update_time: None,
            notify_channel_ids: String::new(),
            group_id: String::new(),
            metric_source: "ssh".to_string(),
            metric_instance: String::new(),
        }
    }

    #[test]
    fn purge_server_removes_node_apps_and_edges() {
        let path = temp_path("purge-server");
        let graph = ResourceTopology::open(&path).unwrap();
        graph.upsert_node(&node("r1", "online")).unwrap();
        graph
            .upsert_server_node("s1", "web-01", "10.0.0.1", "online")
            .unwrap();
        graph
            .upsert_server_node("s2", "web-02", "10.0.0.2", "online")
            .unwrap();
        graph.add_runs_on("r1", "s1", "resource").unwrap();
        graph
            .upsert_app_node("app1", "nginx :80", "host-app", "s1")
            .unwrap();
        graph
            .upsert_app_node("app2", "redis :6379", "host-app", "s2")
            .unwrap();
        graph.add_app_edge("app1", "r1", ORIGIN_AUTO).unwrap();
        graph.add_runs_on("app1", "s1", "app").unwrap();

        assert_eq!(graph.purge_server("s1").unwrap(), 1);
        assert!(
            graph.list_servers().unwrap().iter().all(|s| s.id != "s1"),
            "服务器节点应被删除"
        );
        assert!(
            graph.list_apps().unwrap().iter().all(|a| a.id != "app1"),
            "该机的主机应用节点应被删除"
        );
        assert_eq!(graph.list_apps().unwrap().len(), 1, "其他服务器的应用不受影响");
        assert!(
            graph.list_runs_on().unwrap().is_empty(),
            "指向已删服务器的部署边应随服务器节点一并清除"
        );
        assert!(
            graph.list_app_edges().unwrap().is_empty(),
            "已删主机应用的依赖边应随节点一并清除"
        );
        assert_eq!(
            graph.list_nodes().unwrap().len(),
            1,
            "资源节点属于资源模块，不随服务器删除（由资源删除入口清理）"
        );
        // 幂等：重复删除不报错
        assert_eq!(graph.purge_server("s1").unwrap(), 0);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("grafeo.bak"));
    }

    #[test]
    fn reconcile_prunes_deleted_server_data() {
        let path = temp_path("reconcile-server");
        let graph = ResourceTopology::open(&path).unwrap();
        graph.upsert_node(&node("r1", "online")).unwrap();
        graph.upsert_node(&node("r2", "online")).unwrap();
        graph
            .upsert_server_node("s1", "web-01", "10.0.0.1", "online")
            .unwrap();
        graph
            .upsert_server_node("s2", "web-02", "10.0.0.2", "online")
            .unwrap();
        graph.add_runs_on("r1", "s1", "resource").unwrap();
        graph.add_runs_on("r2", "s2", "resource").unwrap();
        graph
            .upsert_app_node("app1", "nginx :80", "host-app", "s1")
            .unwrap();
        graph
            .upsert_app_node("app2", "java :8080", "host-app", "s2")
            .unwrap();
        graph.add_runs_on("app1", "s1", "app").unwrap();
        graph.add_runs_on("app2", "s2", "app").unwrap();

        // 服务器清单只剩 s2：s1 的节点 / 应用 / 部署边应由启动对齐清掉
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
        let (kept, pruned) = graph
            .reconcile(
                &[resource("r1")],
                &[server_po("s2", "web-02-renamed", "10.0.0.2")],
            )
            .unwrap();
        assert_eq!(kept, 0, "r2 不在资源清单里，r2→s2 部署边应被清理");
        assert!(pruned >= 3, "s1 节点 + app1 + 指向已删节点的边都应计为清理");
        let server_ids: HashSet<String> = graph
            .list_servers()
            .unwrap()
            .into_iter()
            .map(|s| s.id)
            .collect();
        assert_eq!(server_ids, HashSet::from(["s2".to_string()]));
        assert_eq!(
            graph.list_servers().unwrap()[0].name,
            "web-02-renamed",
            "启动对齐应刷新服务器节点展示属性"
        );
        let app_ids: HashSet<String> = graph
            .list_apps()
            .unwrap()
            .into_iter()
            .map(|a| a.id)
            .collect();
        assert_eq!(app_ids, HashSet::from(["app2".to_string()]));
        let runs_on = graph.list_runs_on().unwrap();
        assert_eq!(
            runs_on.len(),
            1,
            "r1→s1、app1→s1、r2→s2 的部署边都应清理，只剩 app2→s2"
        );
        assert_eq!(runs_on[0].from, "app2");
        assert_eq!(runs_on[0].to, "s2");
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
        let (kept, pruned) = graph.reconcile(&[resource("a")], &[]).unwrap();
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
#[cfg(test)]
mod graph_dump {
    use super::*;

    #[test]
    #[ignore]
    fn dump_k8s_graph() {
        let path = std::env::var("AXIOM_GRAPH")
            .unwrap_or_else(|_| "/tmp/topology.grafeo".to_string());
        let graph = ResourceTopology::open(path).unwrap();
        let workloads = graph.list_workloads().unwrap();
        println!("workloads={}", workloads.len());
        for node in workloads.iter().take(5) {
            println!("  {} [{}] {}", node.name, node.kind, node.id);
        }
        let servers = graph.list_servers().unwrap();
        println!("servers={}", servers.len());
        let apps = graph.list_apps().unwrap();
        println!("apps={}", apps.len());
        for app in apps.iter().take(8) {
            println!("  app {} [{}]", app.name, app.kind);
        }
        let runs_on = graph.list_runs_on().unwrap();
        println!(
            "runs_on={} (resource={} workload={} app={})",
            runs_on.len(),
            runs_on.iter().filter(|e| e.from_kind == "resource").count(),
            runs_on.iter().filter(|e| e.from_kind == "workload").count(),
            runs_on.iter().filter(|e| e.from_kind == "app").count()
        );
        let app_edges = graph.list_app_edges().unwrap();
        println!("app_edges={}", app_edges.len());
        let names: std::collections::HashMap<String, String> = apps
            .iter()
            .map(|app| (app.id.clone(), app.name.clone()))
            .collect();
        for edge in app_edges.iter().take(8) {
            println!(
                "  {} -[{:?}]-> {}",
                names.get(&edge.from).cloned().unwrap_or(edge.from.clone()),
                edge.origin,
                edge.to
            );
        }
        let edges = graph.list_workload_edges().unwrap();
        println!("workload_edges={}", edges.len());
        let names: std::collections::HashMap<String, String> = workloads
            .iter()
            .map(|node| (node.id.clone(), node.name.clone()))
            .collect();
        for edge in &edges {
            println!(
                "  {} -[{:?}]-> {}",
                names.get(&edge.from).cloned().unwrap_or(edge.from.clone()),
                edge.origin,
                edge.to
            );
        }
    }
}
