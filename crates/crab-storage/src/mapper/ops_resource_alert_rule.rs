//! 运维资源告警规则 Mapper
//!
//! 规则由类型 profile 的阈值建议在实例创建时"种下"，之后可在页面上编辑阈值 / 停用。
//! 判定由资源采集器完成，命中后写 `ops_alert`（entity_type='resource'）。

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::OpsResourceAlertRulePo;
use crate::error::{Result, StorageError};

/// 资源告警规则 Mapper trait
#[async_trait]
pub trait OpsResourceAlertRuleMapper: Send + Sync {
    /// 新增规则（唯一键冲突时忽略，保证"种规则"幂等且不覆盖用户已改的阈值）
    async fn insert_ignore(&self, po: &OpsResourceAlertRulePo) -> Result<bool>;
    /// 显式新增（冲突报错）
    async fn insert(&self, po: &OpsResourceAlertRulePo) -> Result<()>;
    async fn select_by_resource(&self, resource_id: &str) -> Result<Vec<OpsResourceAlertRulePo>>;
    /// 采集器用：全部启用规则
    async fn select_all_enabled(&self) -> Result<Vec<OpsResourceAlertRulePo>>;
    async fn get_by_id(&self, id: &str) -> Result<Option<OpsResourceAlertRulePo>>;
    /// 更新阈值 / 持续时长 / 启停 / 通知渠道
    async fn update_threshold(
        &self,
        id: &str,
        warning: Option<f64>,
        critical: Option<f64>,
        for_secs: i64,
        enabled: bool,
        notify_channel_ids: &str,
    ) -> Result<()>;
    async fn set_enabled(&self, id: &str, enabled: bool) -> Result<()>;
    async fn delete(&self, id: &str) -> Result<u64>;
    async fn delete_by_resource(&self, resource_id: &str) -> Result<u64>;
    async fn count_enabled_by_resource(&self, resource_id: &str) -> Result<i64>;
}

/// 资源告警规则 Mapper 实现
pub struct OpsResourceAlertRuleMapperImpl {
    db: Arc<DbPool>,
}

impl OpsResourceAlertRuleMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

const COLUMNS: &str = "id, resource_id, metric_key, op, warning, critical, for_secs, enabled, \
                       notify_channel_ids, create_time, update_time";

fn map_row(row: &rusqlite::Row) -> rusqlite::Result<OpsResourceAlertRulePo> {
    Ok(OpsResourceAlertRulePo {
        id: row.get(0)?,
        resource_id: row.get(1)?,
        metric_key: row.get(2)?,
        op: row.get(3)?,
        warning: row.get(4)?,
        critical: row.get(5)?,
        for_secs: row.get(6)?,
        enabled: row.get(7)?,
        notify_channel_ids: row.get(8)?,
        create_time: row.get(9)?,
        update_time: row.get(10)?,
    })
}

#[async_trait]
impl OpsResourceAlertRuleMapper for OpsResourceAlertRuleMapperImpl {
    async fn insert_ignore(&self, po: &OpsResourceAlertRulePo) -> Result<bool> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                let affected = conn.execute(
                    "INSERT OR IGNORE INTO ops_resource_alert_rule \
                     (id, resource_id, metric_key, op, warning, critical, for_secs, enabled, \
                      notify_channel_ids, create_time, update_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, COALESCE(?, CURRENT_TIMESTAMP), \
                      COALESCE(?, CURRENT_TIMESTAMP))",
                    rusqlite::params![
                        po.id,
                        po.resource_id,
                        po.metric_key,
                        po.op,
                        po.warning,
                        po.critical,
                        po.for_secs,
                        po.enabled,
                        po.notify_channel_ids,
                        po.create_time,
                        po.update_time,
                    ],
                )?;
                Ok(affected > 0)
            })
            .await
    }

    async fn insert(&self, po: &OpsResourceAlertRulePo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO ops_resource_alert_rule \
                     (id, resource_id, metric_key, op, warning, critical, for_secs, enabled, \
                      notify_channel_ids, create_time, update_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, COALESCE(?, CURRENT_TIMESTAMP), \
                      COALESCE(?, CURRENT_TIMESTAMP))",
                    rusqlite::params![
                        po.id,
                        po.resource_id,
                        po.metric_key,
                        po.op,
                        po.warning,
                        po.critical,
                        po.for_secs,
                        po.enabled,
                        po.notify_channel_ids,
                        po.create_time,
                        po.update_time,
                    ],
                )
                .map_err(|e| StorageError::Other(format!("写入资源告警规则失败: {e}")))?;
                Ok(())
            })
            .await
    }

    async fn select_by_resource(&self, resource_id: &str) -> Result<Vec<OpsResourceAlertRulePo>> {
        let resource_id = resource_id.to_string();
        self.db
            .query(move |conn| {
                let sql = format!(
                    "SELECT {COLUMNS} FROM ops_resource_alert_rule WHERE resource_id = ?1 \
                     ORDER BY metric_key ASC, op ASC"
                );
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(rusqlite::params![resource_id], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
    }

    async fn select_all_enabled(&self) -> Result<Vec<OpsResourceAlertRulePo>> {
        self.db
            .query(move |conn| {
                let sql = format!(
                    "SELECT {COLUMNS} FROM ops_resource_alert_rule WHERE enabled = 1 \
                     ORDER BY resource_id ASC, metric_key ASC"
                );
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map([], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
    }

    async fn get_by_id(&self, id: &str) -> Result<Option<OpsResourceAlertRulePo>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let sql = format!("SELECT {COLUMNS} FROM ops_resource_alert_rule WHERE id = ?1");
                let mut stmt = conn.prepare(&sql)?;
                let mut rows = stmt.query_map(rusqlite::params![id], map_row)?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn update_threshold(
        &self,
        id: &str,
        warning: Option<f64>,
        critical: Option<f64>,
        for_secs: i64,
        enabled: bool,
        notify_channel_ids: &str,
    ) -> Result<()> {
        let id = id.to_string();
        let notify_channel_ids = notify_channel_ids.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_resource_alert_rule SET warning = ?, critical = ?, for_secs = ?, \
                     enabled = ?, notify_channel_ids = ?, update_time = CURRENT_TIMESTAMP \
                     WHERE id = ?",
                    rusqlite::params![
                        warning,
                        critical,
                        for_secs,
                        if enabled { 1 } else { 0 },
                        notify_channel_ids,
                        id
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn set_enabled(&self, id: &str, enabled: bool) -> Result<()> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_resource_alert_rule SET enabled = ?, update_time = CURRENT_TIMESTAMP \
                     WHERE id = ?",
                    rusqlite::params![if enabled { 1 } else { 0 }, id],
                )?;
                Ok(())
            })
            .await
    }

    async fn delete(&self, id: &str) -> Result<u64> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let affected = conn.execute(
                    "DELETE FROM ops_resource_alert_rule WHERE id = ?1",
                    rusqlite::params![id],
                )?;
                Ok(affected as u64)
            })
            .await
    }

    async fn delete_by_resource(&self, resource_id: &str) -> Result<u64> {
        let resource_id = resource_id.to_string();
        self.db
            .query(move |conn| {
                let affected = conn.execute(
                    "DELETE FROM ops_resource_alert_rule WHERE resource_id = ?1",
                    rusqlite::params![resource_id],
                )?;
                Ok(affected as u64)
            })
            .await
    }

    async fn count_enabled_by_resource(&self, resource_id: &str) -> Result<i64> {
        let resource_id = resource_id.to_string();
        self.db
            .query(move |conn| {
                let count: i64 = conn.query_row(
                    "SELECT count(*) FROM ops_resource_alert_rule \
                     WHERE resource_id = ?1 AND enabled = 1",
                    rusqlite::params![resource_id],
                    |row| row.get(0),
                )?;
                Ok(count)
            })
            .await
    }
}