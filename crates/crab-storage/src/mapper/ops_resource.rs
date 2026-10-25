//! 运维资源实例 Mapper（中间件 / 应用 / 工作负载）
//!
//! 一张表承载所有"非 SQL、非主机"资产；类型差异由 `type_code` + 类型 profile 解释，
//! 指标走通用键值表（`ops_resource_metric`），依赖关系存 Grafeo 图库。

use std::sync::Arc;

use async_trait::async_trait;
use rusqlite::types::Value as SqlValue;
use rusqlite::params_from_iter;

use crate::db::DbPool;
use crate::entity::OpsResourcePo;
use crate::error::{Result, StorageError};

/// 资源列表筛选条件（全部为可选，空 = 不限制）
#[derive(Debug, Clone, Default)]
pub struct OpsResourceFilter {
    pub kind: Option<String>,
    pub type_code: Option<String>,
    pub server_id: Option<String>,
    pub app_id: Option<String>,
    pub status: Option<String>,
    /// 名称 / 地址 / 标签模糊匹配
    pub keyword: Option<String>,
    pub enabled_only: bool,
}

/// 运维资源 Mapper trait
#[async_trait]
pub trait OpsResourceMapper: Send + Sync {
    async fn insert(&self, po: &OpsResourcePo) -> Result<()>;
    /// 全字段更新（按 id；credential 不做变更，另用 update_credential）
    async fn update(&self, po: &OpsResourcePo) -> Result<()>;
    async fn get_by_id(&self, id: &str) -> Result<Option<OpsResourcePo>>;
    async fn select_filtered(&self, filter: &OpsResourceFilter) -> Result<Vec<OpsResourcePo>>;
    /// 采集器用：全部启用实例
    async fn select_enabled(&self) -> Result<Vec<OpsResourcePo>>;
    async fn delete(&self, id: &str) -> Result<u64>;
    /// 刷新状态 + 最近探测/采集时间（`touch` 为 `probe` 时刷新 last_probe_at，否则 last_collect_at）
    async fn update_status(
        &self,
        id: &str,
        status: &str,
        status_text: &str,
        touch: &str,
    ) -> Result<()>;
    async fn update_credential(&self, id: &str, credential: Option<&str>) -> Result<()>;
    /// 同 kind + type_code + name + server_id 是否已存在（`exclude_id` 排除自身）
    async fn name_exists(
        &self,
        kind: &str,
        type_code: &str,
        name: &str,
        server_id: &str,
        exclude_id: Option<&str>,
    ) -> Result<bool>;
    /// 按状态分组计数（未指定 kind 时统计全部）
    async fn count_by_status(&self, kind: Option<&str>) -> Result<Vec<(String, i64)>>;
    async fn count_by_kind(&self, kind: &str) -> Result<i64>;
    /// 某主机上已纳管资源（服务器详情「承载资源」页签）
    async fn select_by_server(&self, server_id: &str) -> Result<Vec<OpsResourcePo>>;
    /// 归属某应用的实例
    async fn select_by_app(&self, app_id: &str) -> Result<Vec<OpsResourcePo>>;
    /// 启动时重建图库用：全部资源 id + kind + name + status
    async fn select_all_for_graph(&self) -> Result<Vec<OpsResourcePo>>;
}

/// 运维资源 Mapper 实现
pub struct OpsResourceMapperImpl {
    db: Arc<DbPool>,
}

impl OpsResourceMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

pub const SELECT_COLUMNS: &str = "id, kind, type_code, name, server_id, app_id, data_plane, address, \
     credential, install_type, service_record_id, probe_url, params_json, status, status_text, \
     enabled, tags, group_name, notify_channel_ids, last_probe_at, last_collect_at, \
     create_time, update_time";

pub fn map_row(row: &rusqlite::Row) -> rusqlite::Result<OpsResourcePo> {
    Ok(OpsResourcePo {
        id: row.get(0)?,
        kind: row.get(1)?,
        type_code: row.get(2)?,
        name: row.get(3)?,
        server_id: row.get(4)?,
        app_id: row.get(5)?,
        data_plane: row.get(6)?,
        address: row.get(7)?,
        credential: row.get(8)?,
        install_type: row.get(9)?,
        service_record_id: row.get(10)?,
        probe_url: row.get(11)?,
        params_json: row.get(12)?,
        status: row.get(13)?,
        status_text: row.get(14)?,
        enabled: row.get(15)?,
        tags: row.get(16)?,
        group_name: row.get(17)?,
        notify_channel_ids: row.get(18)?,
        last_probe_at: row.get(19)?,
        last_collect_at: row.get(20)?,
        create_time: row.get(21)?,
        update_time: row.get(22)?,
    })
}

#[async_trait]
impl OpsResourceMapper for OpsResourceMapperImpl {
    async fn insert(&self, po: &OpsResourcePo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO ops_resource \
                     (id, kind, type_code, name, server_id, app_id, data_plane, address, credential, \
                      install_type, service_record_id, probe_url, params_json, status, status_text, \
                      enabled, tags, group_name, notify_channel_ids, last_probe_at, last_collect_at, \
                      create_time, update_time) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, \
                      COALESCE(?, CURRENT_TIMESTAMP), COALESCE(?, CURRENT_TIMESTAMP))",
                    rusqlite::params![
                        po.id,
                        po.kind,
                        po.type_code,
                        po.name,
                        po.server_id,
                        po.app_id,
                        po.data_plane,
                        po.address,
                        po.credential,
                        po.install_type,
                        po.service_record_id,
                        po.probe_url,
                        po.params_json,
                        po.status,
                        po.status_text,
                        po.enabled,
                        po.tags,
                        po.group_name,
                        po.notify_channel_ids,
                        po.last_probe_at,
                        po.last_collect_at,
                        po.create_time,
                        po.update_time,
                    ],
                )
                .map_err(|e| StorageError::Other(format!("写入资源实例失败: {e}")))?;
                Ok(())
            })
            .await
    }

    async fn update(&self, po: &OpsResourcePo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_resource SET kind = ?, type_code = ?, name = ?, server_id = ?, \
                     app_id = ?, data_plane = ?, address = ?, install_type = ?, probe_url = ?, \
                     params_json = ?, enabled = ?, tags = ?, group_name = ?, notify_channel_ids = ?, \
                     update_time = CURRENT_TIMESTAMP \
                     WHERE id = ?",
                    rusqlite::params![
                        po.kind,
                        po.type_code,
                        po.name,
                        po.server_id,
                        po.app_id,
                        po.data_plane,
                        po.address,
                        po.install_type,
                        po.probe_url,
                        po.params_json,
                        po.enabled,
                        po.tags,
                        po.group_name,
                        po.notify_channel_ids,
                        po.id,
                    ],
                )
                .map_err(|e| StorageError::Other(format!("更新资源实例失败: {e}")))?;
                Ok(())
            })
            .await
    }

    async fn get_by_id(&self, id: &str) -> Result<Option<OpsResourcePo>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let sql = format!("SELECT {SELECT_COLUMNS} FROM ops_resource WHERE id = ?1 LIMIT 1");
                let mut stmt = conn.prepare(&sql)?;
                let mut rows = stmt.query_map(rusqlite::params![id], map_row)?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn select_filtered(&self, filter: &OpsResourceFilter) -> Result<Vec<OpsResourcePo>> {
        let mut where_sql = String::from(" WHERE 1 = 1");
        let mut args: Vec<SqlValue> = Vec::new();
        if let Some(kind) = filter.kind.as_ref().filter(|v| !v.trim().is_empty()) {
            where_sql.push_str(" AND kind = ?");
            args.push(SqlValue::Text(kind.trim().to_string()));
        }
        if let Some(type_code) = filter.type_code.as_ref().filter(|v| !v.trim().is_empty()) {
            where_sql.push_str(" AND type_code = ?");
            args.push(SqlValue::Text(type_code.trim().to_string()));
        }
        if let Some(server_id) = filter.server_id.as_ref().filter(|v| !v.trim().is_empty()) {
            where_sql.push_str(" AND server_id = ?");
            args.push(SqlValue::Text(server_id.trim().to_string()));
        }
        if let Some(app_id) = filter.app_id.as_ref().filter(|v| !v.trim().is_empty()) {
            where_sql.push_str(" AND app_id = ?");
            args.push(SqlValue::Text(app_id.trim().to_string()));
        }
        if let Some(status) = filter.status.as_ref().filter(|v| !v.trim().is_empty()) {
            where_sql.push_str(" AND status = ?");
            args.push(SqlValue::Text(status.trim().to_string()));
        }
        if let Some(keyword) = filter.keyword.as_ref().filter(|v| !v.trim().is_empty()) {
            where_sql.push_str(" AND (name LIKE ? OR address LIKE ? OR tags LIKE ?)");
            let like = format!("%{}%", keyword.trim());
            args.push(SqlValue::Text(like.clone()));
            args.push(SqlValue::Text(like.clone()));
            args.push(SqlValue::Text(like));
        }
        if filter.enabled_only {
            where_sql.push_str(" AND enabled = 1");
        }
        self.db
            .query(move |conn| {
                let sql = format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_resource{where_sql} \
                     ORDER BY kind ASC, type_code ASC, name ASC"
                );
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(params_from_iter(args.iter()), map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
    }

    async fn select_enabled(&self) -> Result<Vec<OpsResourcePo>> {
        self.db
            .query(move |conn| {
                let sql = format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_resource WHERE enabled = 1 \
                     ORDER BY type_code ASC, name ASC"
                );
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map([], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
    }

    async fn delete(&self, id: &str) -> Result<u64> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let affected = conn.execute(
                    "DELETE FROM ops_resource WHERE id = ?1",
                    rusqlite::params![id],
                )?;
                Ok(affected as u64)
            })
            .await
    }

    async fn update_status(
        &self,
        id: &str,
        status: &str,
        status_text: &str,
        touch: &str,
    ) -> Result<()> {
        let id = id.to_string();
        let status = status.to_string();
        let status_text = status_text.to_string();
        let time_col = match touch {
            "none" => "",
            "probe" => "last_probe_at",
            _ => "last_collect_at",
        };
        self.db
            .query(move |conn| {
                let touched = if time_col.is_empty() {
                    String::new()
                } else {
                    format!(", {time_col} = CURRENT_TIMESTAMP")
                };
                let sql = format!(
                    "UPDATE ops_resource SET status = ?, status_text = ?{touched}, \
                     update_time = CURRENT_TIMESTAMP WHERE id = ?"
                );
                conn.execute(&sql, rusqlite::params![status, status_text, id])?;
                Ok(())
            })
            .await
    }

    async fn update_credential(&self, id: &str, credential: Option<&str>) -> Result<()> {
        let id = id.to_string();
        let credential = credential.map(str::to_string);
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_resource SET credential = ?, update_time = CURRENT_TIMESTAMP \
                     WHERE id = ?",
                    rusqlite::params![credential, id],
                )?;
                Ok(())
            })
            .await
    }

    async fn name_exists(
        &self,
        kind: &str,
        type_code: &str,
        name: &str,
        server_id: &str,
        exclude_id: Option<&str>,
    ) -> Result<bool> {
        let kind = kind.to_string();
        let type_code = type_code.to_string();
        let name = name.to_string();
        let server_id = server_id.to_string();
        let exclude_id = exclude_id.map(str::to_string);
        self.db
            .query(move |conn| {
                let count: i64 = match exclude_id {
                    Some(id) => conn.query_row(
                        "SELECT count(*) FROM ops_resource \
                         WHERE kind = ?1 AND type_code = ?2 AND name = ?3 AND server_id = ?4 AND id <> ?5",
                        rusqlite::params![kind, type_code, name, server_id, id],
                        |row| row.get(0),
                    )?,
                    None => conn.query_row(
                        "SELECT count(*) FROM ops_resource \
                         WHERE kind = ?1 AND type_code = ?2 AND name = ?3 AND server_id = ?4",
                        rusqlite::params![kind, type_code, name, server_id],
                        |row| row.get(0),
                    )?,
                };
                Ok(count > 0)
            })
            .await
    }

    async fn count_by_status(&self, kind: Option<&str>) -> Result<Vec<(String, i64)>> {
        let kind = kind.map(str::to_string);
        self.db
            .query(move |conn| {
                let mut out = Vec::new();
                match kind {
                    Some(kind) => {
                        let mut stmt = conn.prepare(
                            "SELECT status, count(*) FROM ops_resource WHERE kind = ?1 GROUP BY status",
                        )?;
                        let rows = stmt.query_map(rusqlite::params![kind], |row| {
                            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
                        })?;
                        for row in rows {
                            out.push(row?);
                        }
                    }
                    None => {
                        let mut stmt =
                            conn.prepare("SELECT status, count(*) FROM ops_resource GROUP BY status")?;
                        let rows = stmt.query_map([], |row| {
                            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
                        })?;
                        for row in rows {
                            out.push(row?);
                        }
                    }
                }
                Ok(out)
            })
            .await
    }

    async fn count_by_kind(&self, kind: &str) -> Result<i64> {
        let kind = kind.to_string();
        self.db
            .query(move |conn| {
                let count: i64 = conn.query_row(
                    "SELECT count(*) FROM ops_resource WHERE kind = ?1",
                    rusqlite::params![kind],
                    |row| row.get(0),
                )?;
                Ok(count)
            })
            .await
    }

    async fn select_by_server(&self, server_id: &str) -> Result<Vec<OpsResourcePo>> {
        let server_id = server_id.to_string();
        self.db
            .query(move |conn| {
                let sql = format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_resource WHERE server_id = ?1 \
                     ORDER BY kind ASC, type_code ASC, name ASC"
                );
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(rusqlite::params![server_id], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
    }

    async fn select_by_app(&self, app_id: &str) -> Result<Vec<OpsResourcePo>> {
        let app_id = app_id.to_string();
        self.db
            .query(move |conn| {
                let sql = format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_resource WHERE app_id = ?1 \
                     ORDER BY type_code ASC, name ASC"
                );
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(rusqlite::params![app_id], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
    }

    async fn select_all_for_graph(&self) -> Result<Vec<OpsResourcePo>> {
        self.db
            .query(move |conn| {
                let sql = format!(
                    "SELECT {SELECT_COLUMNS} FROM ops_resource ORDER BY kind ASC, type_code ASC, name ASC"
                );
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map([], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(StorageError::from)
            })
            .await
    }
}