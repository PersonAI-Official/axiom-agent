//! 动态分组规则 Mapper（Sprint 2）

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::OpsDynamicGroupRulePo;
use crate::error::{Result, StorageError};

/// 动态分组规则 Mapper trait
#[async_trait]
pub trait OpsDynamicGroupRuleMapper: Send + Sync {
    async fn select_all(&self) -> Result<Vec<OpsDynamicGroupRulePo>>;
    async fn select_by_group(&self, group_id: &str) -> Result<Vec<OpsDynamicGroupRulePo>>;
    async fn get_by_id(&self, id: &str) -> Result<Option<OpsDynamicGroupRulePo>>;
    async fn insert(&self, po: &OpsDynamicGroupRulePo) -> Result<()>;
    async fn update(&self, po: &OpsDynamicGroupRulePo) -> Result<()>;
    async fn delete(&self, id: &str) -> Result<()>;
    /// 更新最近匹配结果
    async fn update_match_result(&self, id: &str, count: i64) -> Result<()>;
}

/// 动态分组规则 Mapper 实现
pub struct OpsDynamicGroupRuleMapperImpl {
    db: Arc<DbPool>,
}

impl OpsDynamicGroupRuleMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

const SELECT_COLUMNS: &str =
    "id, group_id, rule_json, last_match_count, last_match_at, create_time, update_time";

fn map_row(row: &rusqlite::Row) -> rusqlite::Result<OpsDynamicGroupRulePo> {
    Ok(OpsDynamicGroupRulePo {
        id: row.get(0)?,
        group_id: row.get(1)?,
        rule_json: row.get(2)?,
        last_match_count: row.get(3)?,
        last_match_at: row.get(4)?,
        create_time: row.get(5)?,
        update_time: row.get(6)?,
    })
}

#[async_trait]
impl OpsDynamicGroupRuleMapper for OpsDynamicGroupRuleMapperImpl {
    async fn select_all(&self) -> Result<Vec<OpsDynamicGroupRulePo>> {
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_dynamic_group_rule ORDER BY create_time ASC"
                ))?;
                let rows = stmt.query_map([], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_by_group(&self, group_id: &str) -> Result<Vec<OpsDynamicGroupRulePo>> {
        let group_id = group_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_dynamic_group_rule WHERE group_id = ?"
                ))?;
                let rows = stmt.query_map(rusqlite::params![group_id], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn get_by_id(&self, id: &str) -> Result<Option<OpsDynamicGroupRulePo>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_dynamic_group_rule WHERE id = ?"
                ))?;
                let mut rows = stmt.query_map(rusqlite::params![id], map_row)?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn insert(&self, po: &OpsDynamicGroupRulePo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO ops_dynamic_group_rule (id, group_id, rule_json, last_match_count, \
                     last_match_at, create_time, update_time) \
                     VALUES (?, ?, ?, ?, ?, \
                     COALESCE(?, CURRENT_TIMESTAMP), COALESCE(?, CURRENT_TIMESTAMP))",
                    rusqlite::params![
                        po.id,
                        po.group_id,
                        po.rule_json,
                        po.last_match_count,
                        po.last_match_at,
                        po.create_time,
                        po.update_time,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn update(&self, po: &OpsDynamicGroupRulePo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_dynamic_group_rule SET group_id = ?, rule_json = ?, \
                     update_time = CURRENT_TIMESTAMP WHERE id = ?",
                    rusqlite::params![po.group_id, po.rule_json, po.id],
                )?;
                Ok(())
            })
            .await
    }

    async fn delete(&self, id: &str) -> Result<()> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "DELETE FROM ops_dynamic_group_rule WHERE id = ?",
                    rusqlite::params![id],
                )?;
                Ok(())
            })
            .await
    }

    async fn update_match_result(&self, id: &str, count: i64) -> Result<()> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_dynamic_group_rule SET last_match_count = ?, \
                     last_match_at = CURRENT_TIMESTAMP, update_time = CURRENT_TIMESTAMP WHERE id = ?",
                    rusqlite::params![count, id],
                )?;
                Ok(())
            })
            .await
    }
}
