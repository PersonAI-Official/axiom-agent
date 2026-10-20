//! 可观测数据源 Mapper（指标源 / 链路源清单）
//!
//! 一条记录 = 一个源（`kind` 区分 metric / trace），按唯一编码 `code` 供工具与看板指定查询来源。

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::ObsSourcePo;
use crate::error::{Result, StorageError};

const COLUMNS: &str = "id, code, kind, name, tags, api_type, base_url, series_path, tag_queries, \
                       auth_scheme, token, allowlist, allow_intranet, remark, \
                       create_time, update_time";

fn row_to_po(row: &rusqlite::Row<'_>) -> rusqlite::Result<ObsSourcePo> {
    Ok(ObsSourcePo {
        id: row.get(0)?,
        code: row.get(1)?,
        kind: row.get(2)?,
        name: row.get(3)?,
        tags: row.get(4)?,
        api_type: row.get(5)?,
        base_url: row.get(6)?,
        series_path: row.get(7)?,
        tag_queries: row.get(8)?,
        auth_scheme: row.get(9)?,
        token: row.get(10)?,
        allowlist: row.get(11)?,
        allow_intranet: row.get(12)?,
        remark: row.get(13)?,
        create_time: row.get(14)?,
        update_time: row.get(15)?,
    })
}

/// 可观测数据源 Mapper trait
#[async_trait]
pub trait ObsSourceMapper: Send + Sync {
    /// 按类型列出全部源（`kind` 为空 = 全部），按 id 升序（最早创建在前）
    async fn select_all(&self, kind: Option<&str>) -> Result<Vec<ObsSourcePo>>;
    /// 按类型 + 编码取源（编码大小写不敏感、去空格；编码在各自类型内唯一）
    async fn select_by_code(&self, kind: &str, code: &str) -> Result<Option<ObsSourcePo>>;
    /// 按 id 取源
    async fn get_by_id(&self, id: i64) -> Result<Option<ObsSourcePo>>;
    /// 新增，返回自增 id；`code` 唯一冲突返回可诊断错误
    async fn insert(&self, po: &ObsSourcePo) -> Result<i64>;
    /// 全字段更新（按 id）
    async fn update(&self, po: &ObsSourcePo) -> Result<()>;
    /// 删除（按 id），返回受影响行数
    async fn delete(&self, id: i64) -> Result<u64>;
    /// 该类型是否已有记录（迁移判定用）
    async fn count_by_kind(&self, kind: &str) -> Result<i64>;
    /// 该类型最早创建的一条（默认源解析兜底；不存在返回 None）
    async fn select_first_by_kind(&self, kind: &str) -> Result<Option<ObsSourcePo>>;
    /// 编码是否已被同类型源占用（大小写不敏感、去空格；`exclude_id` 排除自身，更新场景用）
    async fn code_exists(&self, kind: &str, code: &str, exclude_id: Option<i64>) -> Result<bool>;
}

/// 可观测数据源 Mapper 实现
pub struct ObsSourceMapperImpl {
    db: Arc<DbPool>,
}

impl ObsSourceMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl ObsSourceMapper for ObsSourceMapperImpl {
    async fn select_all(&self, kind: Option<&str>) -> Result<Vec<ObsSourcePo>> {
        let kind = kind.map(|k| k.trim().to_ascii_lowercase());
        self.db
            .query(move |conn| {
                let sql = match kind {
                    Some(_) => format!(
                        "SELECT {COLUMNS} FROM ops_obs_source WHERE kind = ?1 ORDER BY id ASC"
                    ),
                    None => format!("SELECT {COLUMNS} FROM ops_obs_source ORDER BY id ASC"),
                };
                let mut stmt = conn.prepare(&sql)?;
                let rows = match kind {
                    Some(kind) => {
                        let mapped = stmt.query_map(rusqlite::params![kind], row_to_po)?;
                        mapped.collect::<rusqlite::Result<Vec<_>>>()?
                    }
                    None => {
                        let mapped = stmt.query_map([], row_to_po)?;
                        mapped.collect::<rusqlite::Result<Vec<_>>>()?
                    }
                };
                Ok(rows)
            })
            .await
    }

    async fn select_by_code(&self, kind: &str, code: &str) -> Result<Option<ObsSourcePo>> {
        let code = code.trim().to_ascii_lowercase();
        let kind = kind.trim().to_ascii_lowercase();
        self.db
            .query(move |conn| {
                let sql = format!(
                    "SELECT {COLUMNS} FROM ops_obs_source \
                     WHERE kind = ?1 AND lower(trim(code)) = ?2 ORDER BY id ASC LIMIT 1"
                );
                let mut stmt = conn.prepare(&sql)?;
                let mut rows = stmt.query_map(rusqlite::params![kind, code], row_to_po)?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn get_by_id(&self, id: i64) -> Result<Option<ObsSourcePo>> {
        self.db
            .query(move |conn| {
                let sql = format!("SELECT {COLUMNS} FROM ops_obs_source WHERE id = ?1 LIMIT 1");
                let mut stmt = conn.prepare(&sql)?;
                let mut rows = stmt.query_map(rusqlite::params![id], row_to_po)?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn insert(&self, po: &ObsSourcePo) -> Result<i64> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO ops_obs_source \
                     (code, kind, name, tags, api_type, base_url, series_path, tag_queries, \
                      auth_scheme, token, allowlist, allow_intranet, remark, create_time, update_time) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, \
                      COALESCE(?14, CURRENT_TIMESTAMP), COALESCE(?15, CURRENT_TIMESTAMP))",
                    rusqlite::params![
                        po.code,
                        po.kind,
                        po.name,
                        po.tags,
                        po.api_type,
                        po.base_url,
                        po.series_path,
                        po.tag_queries,
                        po.auth_scheme,
                        po.token,
                        po.allowlist,
                        po.allow_intranet,
                        po.remark,
                        po.create_time,
                        po.update_time,
                    ],
                )
                .map_err(|e| {
                    StorageError::Other(format!("写入可观测数据源失败: {e}"))
                })?;
                Ok(conn.last_insert_rowid())
            })
            .await
    }

    async fn update(&self, po: &ObsSourcePo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE ops_obs_source SET code = ?2, kind = ?3, name = ?4, tags = ?5, \
                     api_type = ?6, base_url = ?7, series_path = ?8, tag_queries = ?9, \
                     auth_scheme = ?10, token = ?11, allowlist = ?12, allow_intranet = ?13, \
                     remark = ?14, update_time = COALESCE(?15, CURRENT_TIMESTAMP) \
                     WHERE id = ?1",
                    rusqlite::params![
                        po.id,
                        po.code,
                        po.kind,
                        po.name,
                        po.tags,
                        po.api_type,
                        po.base_url,
                        po.series_path,
                        po.tag_queries,
                        po.auth_scheme,
                        po.token,
                        po.allowlist,
                        po.allow_intranet,
                        po.remark,
                        po.update_time,
                    ],
                )
                .map_err(|e| {
                    StorageError::Other(format!("更新可观测数据源失败: {e}"))
                })?;
                Ok(())
            })
            .await
    }

    async fn delete(&self, id: i64) -> Result<u64> {
        self.db
            .query(move |conn| {
                let affected = conn
                    .execute("DELETE FROM ops_obs_source WHERE id = ?1", rusqlite::params![id])
                    .map_err(|e| {
                        StorageError::Other(format!("删除可观测数据源失败: {e}"))
                    })?;
                Ok(affected as u64)
            })
            .await
    }

    async fn count_by_kind(&self, kind: &str) -> Result<i64> {
        let kind = kind.trim().to_ascii_lowercase();
        self.db
            .query(move |conn| {
                let count: i64 = conn.query_row(
                    "SELECT count(*) FROM ops_obs_source WHERE kind = ?1",
                    rusqlite::params![kind],
                    |row| row.get(0),
                )?;
                Ok(count)
            })
            .await
    }

    async fn select_first_by_kind(&self, kind: &str) -> Result<Option<ObsSourcePo>> {
        let kind = kind.trim().to_ascii_lowercase();
        self.db
            .query(move |conn| {
                let sql = format!(
                    "SELECT {COLUMNS} FROM ops_obs_source WHERE kind = ?1 ORDER BY id ASC LIMIT 1"
                );
                let mut stmt = conn.prepare(&sql)?;
                let mut rows = stmt.query_map(rusqlite::params![kind], row_to_po)?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn code_exists(&self, kind: &str, code: &str, exclude_id: Option<i64>) -> Result<bool> {
        let code = code.trim().to_ascii_lowercase();
        let kind = kind.trim().to_ascii_lowercase();
        self.db
            .query(move |conn| {
                let count: i64 = match exclude_id {
                    Some(id) => conn.query_row(
                        "SELECT count(*) FROM ops_obs_source \
                         WHERE kind = ?1 AND lower(trim(code)) = ?2 AND id <> ?3",
                        rusqlite::params![kind, code, id],
                        |row| row.get(0),
                    )?,
                    None => conn.query_row(
                        "SELECT count(*) FROM ops_obs_source \
                         WHERE kind = ?1 AND lower(trim(code)) = ?2",
                        rusqlite::params![kind, code],
                        |row| row.get(0),
                    )?,
                };
                Ok(count > 0)
            })
            .await
    }
}