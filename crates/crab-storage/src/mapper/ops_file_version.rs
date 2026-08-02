//! 文件版本与快照 Mapper（Sprint 3 配置文件版本控制）
//!
//! `ops_file_version` 记录版本元信息，`ops_file_snapshot` 独立存储快照内容。
//! 按 (server_id, file_path) 维度自增版本号，超量自动清理最旧版本。

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::{OpsFileSnapshotPo, OpsFileVersionPo};
use crate::error::{Result, StorageError};

/// 文件版本 Mapper trait
#[async_trait]
pub trait OpsFileVersionMapper: Send + Sync {
    /// 插入版本记录（version 由调用方计算）
    async fn insert(&self, po: &OpsFileVersionPo) -> Result<()>;
    /// 查询文件版本历史（按版本号倒序）
    async fn select_history(
        &self,
        server_id: &str,
        file_path: &str,
        limit: i64,
    ) -> Result<Vec<OpsFileVersionPo>>;
    /// 取得当前最大版本号（无记录返回 0）
    async fn max_version(&self, server_id: &str, file_path: &str) -> Result<i64>;
    /// 按 id 取版本
    async fn get_by_id(&self, id: &str) -> Result<Option<OpsFileVersionPo>>;
    /// 删除早于指定版本号的记录（保留最近 N 个版本）
    async fn delete_old_versions(
        &self,
        server_id: &str,
        file_path: &str,
        keep: i64,
    ) -> Result<u64>;
}

/// 文件快照 Mapper trait
#[async_trait]
pub trait OpsFileSnapshotMapper: Send + Sync {
    async fn insert(&self, po: &OpsFileSnapshotPo) -> Result<()>;
    async fn get_by_id(&self, id: &str) -> Result<Option<OpsFileSnapshotPo>>;
    /// 删除未被版本记录引用的孤立快照（清理用，简化实现：按时间清理早于指定时间的快照）
    async fn delete_before(&self, datetime: &str) -> Result<u64>;
}

// ─── 文件版本实现 ────────────────────────────────────────────

pub struct OpsFileVersionMapperImpl {
    db: Arc<DbPool>,
}

impl OpsFileVersionMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

const VERSION_COLUMNS: &str =
    "id, server_id, file_path, version, snapshot_id, size, checksum, message, created_by, created_at";

fn map_version(row: &rusqlite::Row) -> rusqlite::Result<OpsFileVersionPo> {
    Ok(OpsFileVersionPo {
        id: row.get(0)?,
        server_id: row.get(1)?,
        file_path: row.get(2)?,
        version: row.get(3)?,
        snapshot_id: row.get(4)?,
        size: row.get(5)?,
        checksum: row.get::<_, Option<String>>(6)?.unwrap_or_default(),
        message: row.get::<_, Option<String>>(7)?.unwrap_or_default(),
        created_by: row.get::<_, Option<String>>(8)?.unwrap_or_default(),
        created_at: row.get(9)?,
    })
}

#[async_trait]
impl OpsFileVersionMapper for OpsFileVersionMapperImpl {
    async fn insert(&self, po: &OpsFileVersionPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO ops_file_version \
                     (id, server_id, file_path, version, snapshot_id, size, checksum, message, created_by, created_at) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, COALESCE(?, CURRENT_TIMESTAMP))",
                    rusqlite::params![
                        po.id,
                        po.server_id,
                        po.file_path,
                        po.version,
                        po.snapshot_id,
                        po.size,
                        po.checksum,
                        po.message,
                        po.created_by,
                        po.created_at,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn select_history(
        &self,
        server_id: &str,
        file_path: &str,
        limit: i64,
    ) -> Result<Vec<OpsFileVersionPo>> {
        let server_id = server_id.to_string();
        let file_path = file_path.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {VERSION_COLUMNS} FROM ops_file_version \
                     WHERE server_id = ? AND file_path = ? ORDER BY version DESC LIMIT ?"
                ))?;
                let rows = stmt.query_map(rusqlite::params![server_id, file_path, limit], map_version)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn max_version(&self, server_id: &str, file_path: &str) -> Result<i64> {
        let server_id = server_id.to_string();
        let file_path = file_path.to_string();
        self.db
            .query(move |conn| {
                let max: Option<i64> = conn.query_row(
                    "SELECT MAX(version) FROM ops_file_version WHERE server_id = ? AND file_path = ?",
                    rusqlite::params![server_id, file_path],
                    |row| row.get(0),
                )?;
                Ok(max.unwrap_or(0))
            })
            .await
    }

    async fn get_by_id(&self, id: &str) -> Result<Option<OpsFileVersionPo>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {VERSION_COLUMNS} FROM ops_file_version WHERE id = ?"
                ))?;
                let mut rows = stmt.query_map(rusqlite::params![id], map_version)?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn delete_old_versions(
        &self,
        server_id: &str,
        file_path: &str,
        keep: i64,
    ) -> Result<u64> {
        let server_id = server_id.to_string();
        let file_path = file_path.to_string();
        self.db
            .query(move |conn| {
                // 删除 version 不在最近 keep 个之内的记录
                let rows = conn.execute(
                    "DELETE FROM ops_file_version \
                     WHERE server_id = ? AND file_path = ? \
                     AND version NOT IN (SELECT version FROM ops_file_version \
                         WHERE server_id = ? AND file_path = ? ORDER BY version DESC LIMIT ?)",
                    rusqlite::params![server_id, file_path, server_id, file_path, keep],
                )?;
                Ok(rows as u64)
            })
            .await
    }
}

// ─── 文件快照实现 ────────────────────────────────────────────

pub struct OpsFileSnapshotMapperImpl {
    db: Arc<DbPool>,
}

impl OpsFileSnapshotMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

const SNAPSHOT_COLUMNS: &str = "id, server_id, file_path, content, size, checksum, created_at";

fn map_snapshot(row: &rusqlite::Row) -> rusqlite::Result<OpsFileSnapshotPo> {
    Ok(OpsFileSnapshotPo {
        id: row.get(0)?,
        server_id: row.get(1)?,
        file_path: row.get(2)?,
        content: row.get(3)?,
        size: row.get(4)?,
        checksum: row.get::<_, Option<String>>(5)?.unwrap_or_default(),
        created_at: row.get(6)?,
    })
}

#[async_trait]
impl OpsFileSnapshotMapper for OpsFileSnapshotMapperImpl {
    async fn insert(&self, po: &OpsFileSnapshotPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO ops_file_snapshot (id, server_id, file_path, content, size, checksum, created_at) \
                     VALUES (?, ?, ?, ?, ?, ?, COALESCE(?, CURRENT_TIMESTAMP))",
                    rusqlite::params![
                        po.id,
                        po.server_id,
                        po.file_path,
                        po.content,
                        po.size,
                        po.checksum,
                        po.created_at,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn get_by_id(&self, id: &str) -> Result<Option<OpsFileSnapshotPo>> {
        let id = id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {SNAPSHOT_COLUMNS} FROM ops_file_snapshot WHERE id = ?"
                ))?;
                let mut rows = stmt.query_map(rusqlite::params![id], map_snapshot)?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn delete_before(&self, datetime: &str) -> Result<u64> {
        let datetime = datetime.to_string();
        self.db
            .query(move |conn| {
                let rows = conn.execute(
                    "DELETE FROM ops_file_snapshot WHERE created_at < ? AND id NOT IN \
                     (SELECT snapshot_id FROM ops_file_version)",
                    rusqlite::params![datetime],
                )?;
                Ok(rows as u64)
            })
            .await
    }
}
