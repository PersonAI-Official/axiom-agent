//! 运维资产派生数据清理（服务器 / 中间件与应用资源）
//!
//! 删除服务器或资源时，需要连带清理散落在多处的派生数据：资源行、告警规则、采集日志、
//! 告警、指标明细/聚合、预测结果、巡检发现、状态日志、知识图谱记忆、依赖拓扑图节点与边。
//! 这些清理逻辑原先分散在命令层与智能体 handler 里各写一份，服务器删除漏掉了拓扑部分
//! （依赖拓扑页残留已删服务器）。
//!
//! 现在统一收口到这里：页面命令（`ops_server_delete` / `ops_resource_delete`）与智能体工具
//! （`removeServer` / `removeResource`）共用同一套清理语义，避免入口之间行为不一致。
//!
//! **原子性**：SQLite 侧的全部删除（服务器行、承载资源及其派生数据、指标/聚合/预测/发现/
//! 状态日志/服务基线/告警、知识图谱记忆）跑在**同一个事务**里——任一步失败整体回滚，不会
//! 出现「服务器没了、指标还在」的中间态。依赖拓扑是独立的嵌入式图库（Grafeo），不在
//! SQLite 事务内：事务提交后同步清理，失败由启动对齐（`reconcile`）与依赖自动发现每轮的
//! `prune_servers` 兜底（图数据是 SQLite 的派生物，可自愈）。

use std::sync::Arc;

use crab_storage::{Connection, DbPool, OpsResourceMapper, OpsResourcePo, Result as StorageResult};

use super::resource_discovery::ResourceAutoDiscover;
use super::resource_topology::ResourceTopology;

/// 运维资产派生数据清理器（app_state 构建一次，命令与 handler 共享）
pub struct OpsAssetPurge {
    db: Arc<DbPool>,
    resource_mapper: Arc<dyn OpsResourceMapper>,
    resource_discovery: Arc<ResourceAutoDiscover>,
    topology: Option<Arc<ResourceTopology>>,
}

impl OpsAssetPurge {
    pub fn new(
        db: Arc<DbPool>,
        resource_mapper: Arc<dyn OpsResourceMapper>,
        resource_discovery: Arc<ResourceAutoDiscover>,
        topology: Option<Arc<ResourceTopology>>,
    ) -> Self {
        Self {
            db,
            resource_mapper,
            resource_discovery,
            topology,
        }
    }

    /// 删除单条中间件 / 应用资源及其派生数据（指标、规则、采集日志、告警、图节点）。
    ///
    /// SQLite 侧删除在同一事务内完成；资源行删除失败会返回 Err 并整体回滚。
    pub async fn purge_resource(&self, resource: &OpsResourcePo) -> Result<(), String> {
        let resource_id = resource.id.clone();
        let tx_id = resource_id.clone();
        self.db
            .query(move |conn| {
                let tx = conn.unchecked_transaction()?;
                purge_resource_rows(&tx, &tx_id)?;
                tx.commit()?;
                Ok(())
            })
            .await
            .map_err(|e| format!("删除资源失败：{e}"))?;
        // 图库在 SQLite 事务外清（见模块注释）；失败不阻塞主删除，后续对账兜底
        if let Some(graph) = self.topology.as_ref() {
            if let Err(e) = graph.delete_node(&resource_id) {
                tracing::warn!(resource = %resource_id, error = %e, "[ops] 删除资源：清理依赖拓扑节点失败（后续对账兜底）");
            }
        }
        // 记入自动发现跳过清单：手工 / 级联删除过的实例不再被后台自动纳管回来
        // （也挡住删除瞬间仍在扫描的自动发现把资源写回来）
        self.resource_discovery.remember_deleted(resource).await;
        Ok(())
    }

    /// 删除服务器资产及其全部派生数据（单个数据库事务）：
    /// 服务器行、指标明细/聚合、告警、状态日志、服务基线、预测结果、巡检发现、
    /// 承载的中间件 / 应用资源（含其规则、采集日志、指标、告警）、该主机的知识图谱记忆。
    /// 审计日志保留（合规要求）。
    ///
    /// 事务提交后再清理依赖拓扑（服务器节点、主机应用节点、部署边）；
    /// 图库清理失败只记日志，由启动对齐 / 自动发现兜底。
    pub async fn purge_server(&self, server_id: &str) -> Result<(), String> {
        // 承载资源先查出来（服务器行删掉后就查不到了），用于图节点与自动发现跳过清单
        let resources = match self.resource_mapper.select_by_server(server_id).await {
            Ok(list) => list,
            Err(e) => {
                tracing::warn!(
                    server_id,
                    error = %e,
                    "[ops] 删除服务器：查询承载资源失败，资源由事务内按 server_id 删除兜底"
                );
                Vec::new()
            }
        };
        let sid = server_id.to_string();
        let removed_resources = self
            .db
            .query(move |conn| {
                let tx = conn.unchecked_transaction()?;
                let removed = purge_server_rows(&tx, &sid)?;
                tx.commit()?;
                Ok(removed)
            })
            .await
            .map_err(|e| format!("删除服务器失败：{e}"))?;

        // 图库：承载资源节点 + 服务器节点（DETACH 带走部署边）+ 该机主机应用节点。
        // （SQLite 已提交，这里是派生清理，失败不影响删除结果）
        if let Some(graph) = self.topology.as_ref() {
            for resource in &resources {
                if let Err(e) = graph.delete_node(&resource.id) {
                    tracing::warn!(server_id, resource = %resource.id, error = %e,
                        "[ops] 删除服务器：清理承载资源的拓扑节点失败（后续对账兜底）");
                }
            }
            match graph.purge_server(server_id) {
                Ok(apps) if apps > 0 => tracing::info!(
                    server_id,
                    apps,
                    resources = removed_resources.len(),
                    "[ops] 删除服务器：已清理依赖拓扑中的服务器与主机应用节点"
                ),
                Ok(_) => {}
                Err(e) => tracing::warn!(
                    server_id,
                    error = %e,
                    "[ops] 删除服务器：清理依赖拓扑数据失败（下次启动对齐会兜底）"
                ),
            }
        }
        // 自动发现跳过清单：防止在途扫描把刚删掉的承载资源写回来
        for resource in &resources {
            self.resource_discovery.remember_deleted(resource).await;
        }
        Ok(())
    }
}

/// 表是否存在（兼容旧库 / 测试库缺少可选表：缺表时跳过对应清理，不中断事务）
fn table_exists(conn: &Connection, table: &str) -> bool {
    conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type IN ('table','view') AND name = ?1",
        rusqlite::params![table],
        |row| row.get::<_, i64>(0),
    )
    .map(|n| n > 0)
    .unwrap_or(false)
}

/// 按条件删除（表不存在时静默跳过）。用于派生表清理，避免旧库缺表导致整个事务失败。
fn delete_where<P: rusqlite::Params>(
    conn: &Connection,
    table: &str,
    where_sql: &str,
    params: P,
) -> rusqlite::Result<usize> {
    if !table_exists(conn, table) {
        return Ok(0);
    }
    let sql = format!("DELETE FROM {table} WHERE {where_sql}");
    conn.execute(&sql, params)
}

/// 删除单条资源及其全部派生行（事务内执行，不含图库与自动发现跳过清单）。
fn purge_resource_rows(conn: &Connection, resource_id: &str) -> StorageResult<()> {
    // 指标明细 / 聚合
    delete_where(conn, "ops_resource_metric", "resource_id = ?1", rusqlite::params![resource_id])?;
    delete_where(conn, "ops_resource_metric_hourly", "resource_id = ?1", rusqlite::params![resource_id])?;
    delete_where(conn, "ops_resource_metric_daily", "resource_id = ?1", rusqlite::params![resource_id])?;
    // 告警规则 / 采集日志
    delete_where(conn, "ops_resource_alert_rule", "resource_id = ?1", rusqlite::params![resource_id])?;
    delete_where(conn, "ops_resource_collect_log", "resource_id = ?1", rusqlite::params![resource_id])?;
    // 资源告警（entity_type='resource'，entity_id = 资源 id）
    delete_where(
        conn,
        "ops_alert",
        "entity_type = 'resource' AND entity_id = ?1",
        rusqlite::params![resource_id],
    )?;
    // 资源行本身（必须删掉；失败则整个事务回滚）
    conn.execute(
        "DELETE FROM ops_resource WHERE id = ?1",
        rusqlite::params![resource_id],
    )?;
    Ok(())
}

/// 删除服务器及其全部派生行（事务内执行），返回被级联删除的资源 id
/// （供事务提交后清图节点、写自动发现跳过清单）。
fn purge_server_rows(conn: &Connection, server_id: &str) -> StorageResult<Vec<String>> {
    // 承载资源 id：先查后删（资源行删掉后就查不到了）
    let mut resource_ids: Vec<String> = Vec::new();
    if table_exists(conn, "ops_resource") {
        let mut stmt = conn.prepare("SELECT id FROM ops_resource WHERE server_id = ?1")?;
        let rows = stmt.query_map(rusqlite::params![server_id], |row| row.get::<_, String>(0))?;
        for row in rows {
            resource_ids.push(row?);
        }
    }
    for resource_id in &resource_ids {
        purge_resource_rows(conn, resource_id)?;
    }

    // 服务器级派生数据
    delete_where(conn, "ops_server_metric", "server_id = ?1", rusqlite::params![server_id])?;
    delete_where(conn, "ops_metric_hourly", "server_id = ?1", rusqlite::params![server_id])?;
    delete_where(conn, "ops_metric_daily", "server_id = ?1", rusqlite::params![server_id])?;
    delete_where(conn, "ops_alert", "server_id = ?1", rusqlite::params![server_id])?;
    delete_where(conn, "ops_server_status_log", "server_id = ?1", rusqlite::params![server_id])?;
    delete_where(conn, "ops_server_service", "server_id = ?1", rusqlite::params![server_id])?;
    delete_where(conn, "ops_prediction_result", "server_id = ?1", rusqlite::params![server_id])?;
    delete_where(conn, "ops_finding", "server_id = ?1", rusqlite::params![server_id])?;

    // 该主机的知识图谱记忆
    purge_server_memories(conn, server_id)?;

    // 服务器行本身（必须删掉；失败则整个事务回滚）
    conn.execute(
        "DELETE FROM ops_server WHERE id = ?1",
        rusqlite::params![server_id],
    )?;
    Ok(resource_ids)
}

/// 清理该主机在知识图谱里的结构化记忆。
///
/// `kg_entities.server_ids` 为逗号分隔的来源主机列表（空 = 通用记忆，不能动）：
/// - 仅关联这台服务器的记忆 → 整体删除（关系边、正文、FTS 索引、向量索引一并清）；
/// - 同时关联多台服务器的记忆 → 只把本服务器 id 从 `server_ids` 里摘掉，保留记忆本体。
fn purge_server_memories(conn: &Connection, server_id: &str) -> StorageResult<()> {
    if !table_exists(conn, "kg_entities") {
        return Ok(());
    }
    // 先找出引用了该服务器的记忆（逗号边界精确匹配，避免 id 子串误伤）
    let mut memories: Vec<(String, String)> = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT id, COALESCE(server_ids, '') FROM kg_entities \
             WHERE COALESCE(server_ids, '') <> '' \
               AND instr(',' || REPLACE(server_ids, ' ', '') || ',', ',' || ?1 || ',') > 0",
        )?;
        let rows = stmt.query_map(rusqlite::params![server_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            memories.push(row?);
        }
    }
    for (id, server_ids) in memories {
        let remaining: Vec<&str> = server_ids
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != server_id)
            .collect();
        if !remaining.is_empty() {
            // 共享记忆：只摘掉本服务器引用
            conn.execute(
                "UPDATE kg_entities SET server_ids = ?1 WHERE id = ?2",
                rusqlite::params![remaining.join(","), id],
            )?;
            continue;
        }
        // 专属记忆：整体删除（关系边 / 正文 / FTS / 向量索引 + 实体行）
        delete_where(
            conn,
            "kg_relations",
            "source_id = ?1 OR target_id = ?1",
            rusqlite::params![id],
        )?;
        delete_where(conn, "kg_entity_content", "id = ?1", rusqlite::params![id])?;
        // FTS 虚表 / sqlite-vec 虚表：个别库可能未加载扩展，清理失败不影响主表
        let _ = delete_where(conn, "kg_entities_fts", "id = ?1", rusqlite::params![id]);
        let _ = delete_where(conn, "entities_vec", "id = ?1", rusqlite::params![id]);
        conn.execute(
            "DELETE FROM kg_entities WHERE id = ?1",
            rusqlite::params![id],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DDL: &str = r#"
        CREATE TABLE ops_server (id TEXT PRIMARY KEY, name TEXT NOT NULL);
        CREATE TABLE ops_resource (id TEXT PRIMARY KEY, server_id TEXT NOT NULL DEFAULT '');
        CREATE TABLE ops_resource_metric (resource_id TEXT NOT NULL);
        CREATE TABLE ops_resource_metric_hourly (resource_id TEXT NOT NULL);
        CREATE TABLE ops_resource_metric_daily (resource_id TEXT NOT NULL);
        CREATE TABLE ops_resource_alert_rule (resource_id TEXT NOT NULL);
        CREATE TABLE ops_resource_collect_log (resource_id TEXT NOT NULL);
        CREATE TABLE ops_alert (id TEXT PRIMARY KEY, server_id TEXT NOT NULL, entity_type TEXT NOT NULL DEFAULT 'server', entity_id TEXT);
        CREATE TABLE ops_server_metric (server_id TEXT NOT NULL);
        CREATE TABLE ops_metric_hourly (server_id TEXT NOT NULL);
        CREATE TABLE ops_metric_daily (server_id TEXT NOT NULL);
        CREATE TABLE ops_server_status_log (server_id TEXT NOT NULL);
        CREATE TABLE ops_server_service (server_id TEXT NOT NULL);
        CREATE TABLE ops_prediction_result (server_id TEXT NOT NULL);
        CREATE TABLE ops_finding (server_id TEXT NOT NULL);
        CREATE TABLE kg_entities (id TEXT PRIMARY KEY, server_ids TEXT);
        CREATE TABLE kg_entity_content (id TEXT PRIMARY KEY);
        CREATE TABLE kg_relations (source_id TEXT NOT NULL, target_id TEXT NOT NULL);
    "#;

    fn count(conn: &Connection, table: &str, where_sql: &str, param: &str) -> i64 {
        let sql = format!("SELECT count(*) FROM {table} WHERE {where_sql}");
        // 条件里带 ?1 才绑定参数；纯字面量条件（如 id = 's2'）不能传参，否则参数个数校验失败
        if where_sql.contains("?1") {
            conn.query_row(&sql, rusqlite::params![param], |row| row.get(0))
                .unwrap()
        } else {
            conn.query_row(&sql, [], |row| row.get(0)).unwrap()
        }
    }

    /// 服务器删除在一个事务里清掉全部派生数据：服务器行 / 指标聚合 / 告警 / 状态 /
    /// 基线 / 预测 / 发现 / 承载资源及其派生数据，并处理服务器作用域记忆。
    #[test]
    fn purge_server_rows_removes_all_derived_data_in_one_transaction() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(DDL).unwrap();
        conn.execute_batch(
            r#"
            INSERT INTO ops_server (id, name) VALUES ('s1', 'web-01'), ('s2', 'web-02');
            INSERT INTO ops_resource (id, server_id) VALUES ('r1', 's1'), ('r2', 's2');
            INSERT INTO ops_resource_metric (resource_id) VALUES ('r1'), ('r2');
            INSERT INTO ops_resource_metric_hourly (resource_id) VALUES ('r1');
            INSERT INTO ops_resource_metric_daily (resource_id) VALUES ('r1');
            INSERT INTO ops_resource_alert_rule (resource_id) VALUES ('r1');
            INSERT INTO ops_resource_collect_log (resource_id) VALUES ('r1');
            INSERT INTO ops_alert (id, server_id, entity_type, entity_id)
                VALUES ('a1', 's1', 'server', 's1'), ('a2', 's1', 'resource', 'r1'), ('a3', 's2', 'server', 's2');
            INSERT INTO ops_server_metric (server_id) VALUES ('s1'), ('s2');
            INSERT INTO ops_metric_hourly (server_id) VALUES ('s1');
            INSERT INTO ops_metric_daily (server_id) VALUES ('s1');
            INSERT INTO ops_server_status_log (server_id) VALUES ('s1');
            INSERT INTO ops_server_service (server_id) VALUES ('s1');
            INSERT INTO ops_prediction_result (server_id) VALUES ('s1');
            INSERT INTO ops_finding (server_id) VALUES ('s1');
            -- 记忆：m1 仅属于 s1（整体删）、m2 共享 s1+s2（只摘引用）、m3 通用记忆（不动）
            INSERT INTO kg_entities (id, server_ids) VALUES ('m1', 's1'), ('m2', 's1,s2'), ('m3', '');
            INSERT INTO kg_entity_content (id) VALUES ('m1'), ('m2'), ('m3');
            INSERT INTO kg_relations (source_id, target_id) VALUES ('m1', 'm2');
            "#,
        )
        .unwrap();

        let removed = purge_server_rows(&conn, "s1").unwrap();
        assert_eq!(removed, vec!["r1".to_string()]);

        // 服务器级派生数据全部清空
        for table in [
            "ops_server_metric",
            "ops_metric_hourly",
            "ops_metric_daily",
            "ops_server_status_log",
            "ops_server_service",
            "ops_prediction_result",
            "ops_finding",
        ] {
            assert_eq!(count(&conn, table, "server_id = 's1'", "s1"), 0, "{table} 应清理");
        }
        // 承载资源及其派生数据清空，但另一台服务器的资源保留
        assert_eq!(count(&conn, "ops_resource", "server_id = 's1'", "s1"), 0);
        assert_eq!(count(&conn, "ops_resource_metric", "resource_id = 'r1'", "r1"), 0);
        assert_eq!(count(&conn, "ops_resource_metric_hourly", "resource_id = 'r1'", "r1"), 0);
        assert_eq!(count(&conn, "ops_resource_metric_daily", "resource_id = 'r1'", "r1"), 0);
        assert_eq!(count(&conn, "ops_resource_alert_rule", "resource_id = 'r1'", "r1"), 0);
        assert_eq!(count(&conn, "ops_resource_collect_log", "resource_id = 'r1'", "r1"), 0);
        assert_eq!(count(&conn, "ops_alert", "server_id = 's1'", "s1"), 0);
        assert_eq!(count(&conn, "ops_resource_metric", "resource_id = 'r2'", "r2"), 1);
        assert_eq!(count(&conn, "ops_server_metric", "server_id = 's2'", "s2"), 1);
        // 服务器行删除
        assert_eq!(count(&conn, "ops_server", "id = 's1'", "s1"), 0);
        assert_eq!(count(&conn, "ops_server", "id = 's2'", "s2"), 1);
        // 记忆：专属记忆整体删除；共享记忆保留且摘掉 s1；通用记忆不动
        assert_eq!(count(&conn, "kg_entities", "id = 'm1'", "m1"), 0);
        assert_eq!(count(&conn, "kg_relations", "source_id = 'm1'", "m1"), 0);
        let m2: String = conn
            .query_row("SELECT server_ids FROM kg_entities WHERE id = 'm2'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(m2, "s2");
        assert_eq!(count(&conn, "kg_entities", "id = 'm3'", "m3"), 1);
    }

    /// 事务性：任一删除失败时整体回滚（服务器行与派生数据都不会丢一半）。
    #[test]
    fn purge_server_rows_rolls_back_when_a_delete_fails() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(DDL).unwrap();
        conn.execute_batch(
            r#"
            INSERT INTO ops_server (id, name) VALUES ('s1', 'web-01');
            INSERT INTO ops_server_metric (server_id) VALUES ('s1');
            INSERT INTO ops_resource (id, server_id) VALUES ('r1', 's1');
            -- 触发器让资源行删除失败，模拟清理中途出错
            CREATE TRIGGER block_resource_delete BEFORE DELETE ON ops_resource
            BEGIN SELECT RAISE(ABORT, 'blocked'); END;
            "#,
        )
        .unwrap();

        let tx = conn.unchecked_transaction().unwrap();
        let result = purge_server_rows(&tx, "s1");
        assert!(result.is_err());
        drop(tx); // 未提交 → 回滚

        assert_eq!(count(&conn, "ops_server_metric", "server_id = 's1'", "s1"), 1);
        assert_eq!(count(&conn, "ops_server", "id = 's1'", "s1"), 1);
        assert_eq!(count(&conn, "ops_resource", "id = 'r1'", "r1"), 1);
    }
}