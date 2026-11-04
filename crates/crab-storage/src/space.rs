//! SQLite 空间回收（auto_vacuum / incremental_vacuum）
//!
//! SQLite 在 `auto_vacuum=NONE`（默认值）下，`DELETE` 只把页挂进 freelist，
//! **数据库文件不会缩小**。本项目的指标明细、小时/日聚合、采集日志、SQL 执行记录
//! 都按保留期周期删除，属于典型的「只增不减」负载，长期运行后文件体积会停在历史峰值。
//!
//! 本模块提供三件能力：
//!
//! 1. 建库时开启 `auto_vacuum=INCREMENTAL`（[`set_incremental_mode`]）——
//!    对**空库**（尚未建表）立即生效，新装用户从建库起就不再堆积死页；
//! 2. 存量库一次性转换：[`set_incremental_mode`] + [`vacuum_full`]，
//!    且必须在**同一条连接**上完成——SQLite 对非空库的 auto_vacuum 变更只是
//!    当前连接的挂起设置，关闭连接后丢失，只有紧接着的 `VACUUM` 会真正重写文件；
//! 3. 运行期按页回收：[`reclaim_free_pages`] 执行 `PRAGMA incremental_vacuum(N)`。
//!
//! 实现细节：`PRAGMA incremental_vacuum(N)` **每回收一页返回一行**，必须把语句
//! step 到底；`rusqlite::Connection::execute_batch` 对每条语句只 step 一次，
//! 用它只会回收 1 页，所以这里显式 `prepare` + 循环 `next()`。

use std::path::PathBuf;

use rusqlite::Connection;

use crate::error::{Result, StorageError};

/// `auto_vacuum=NONE`（SQLite 默认；DELETE 产生空闲页，文件不缩小）
pub const AUTO_VACUUM_NONE: u32 = 0;
/// `auto_vacuum=FULL`（每次提交都整理，写放大明显，本项目不用）
pub const AUTO_VACUUM_FULL: u32 = 1;
/// `auto_vacuum=INCREMENTAL`（配合 `PRAGMA incremental_vacuum(N)` 按需回收）
pub const AUTO_VACUUM_INCREMENTAL: u32 = 2;

/// 数据库空间占用快照
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpaceStats {
    /// `PRAGMA auto_vacuum`：0=NONE / 1=FULL / 2=INCREMENTAL
    pub auto_vacuum: u32,
    /// 页大小（SQLite 默认 4096）
    pub page_size: u64,
    /// 数据库总页数（含空闲页）
    pub page_count: u64,
    /// freelist 空闲页数
    pub freelist_count: u64,
    /// 主库文件字节数（内存库为 0）
    pub file_bytes: u64,
}

impl SpaceStats {
    /// 有效数据占用（总页数 - 空闲页）× 页大小，用于估算可回收比例
    pub fn live_bytes(&self) -> u64 {
        self.page_count
            .saturating_sub(self.freelist_count)
            .saturating_mul(self.page_size)
    }

    /// 空闲页占比（0.0 ~ 1.0），内存库或空库返回 0
    pub fn free_ratio(&self) -> f64 {
        if self.page_count == 0 {
            return 0.0;
        }
        self.freelist_count as f64 / self.page_count as f64
    }
}

/// 读取空间占用快照
pub fn stats(conn: &Connection) -> Result<SpaceStats> {
    let auto_vacuum: u32 = conn.query_row("PRAGMA auto_vacuum", [], |row| row.get(0))?;
    let page_size: u64 = conn.query_row("PRAGMA page_size", [], |row| row.get(0))?;
    let page_count: u64 = conn.query_row("PRAGMA page_count", [], |row| row.get(0))?;
    let freelist_count: u64 = conn.query_row("PRAGMA freelist_count", [], |row| row.get(0))?;
    let file_bytes = database_file(conn)
        .and_then(|path| std::fs::metadata(path).ok())
        .map(|meta| meta.len())
        .unwrap_or(0);
    Ok(SpaceStats {
        auto_vacuum,
        page_size,
        page_count,
        freelist_count,
        file_bytes,
    })
}

/// 主库文件路径（`PRAGMA database_list` 中 name=main 的非空 file），内存库返回 `None`
pub fn database_file(conn: &Connection) -> Option<PathBuf> {
    let mut stmt = conn.prepare("PRAGMA database_list").ok()?;
    let mut rows = stmt.query([]).ok()?;
    while let Ok(Some(row)) = rows.next() {
        let name: String = row.get(1).unwrap_or_default();
        let file: String = row.get(2).unwrap_or_default();
        if name == "main" && !file.is_empty() {
            return Some(PathBuf::from(file));
        }
    }
    None
}

/// 设置 `auto_vacuum=INCREMENTAL`
///
/// 空库（未建表）立即写入文件头生效；非空库只是当前连接的挂起设置，
/// 必须紧接着在**同一连接**上执行 [`vacuum_full`] 才会真正转换格式。
pub fn set_incremental_mode(conn: &Connection) -> Result<()> {
    conn.execute_batch("PRAGMA auto_vacuum = INCREMENTAL")?;
    Ok(())
}

/// 全量整理并重写数据库文件（`VACUUM`）
///
/// - 不能在事务中执行（`VACUUM` 自身就是一次整体重写）；
/// - 执行期间会临时占用约与库文件等量的磁盘空间；
/// - 是 SQLite 原子操作：中途失败/崩溃会回滚，库文件保持原状。
pub fn vacuum_full(conn: &Connection) -> Result<()> {
    if !conn.is_autocommit() {
        return Err(StorageError::other("VACUUM 不能在事务中执行"));
    }
    conn.execute_batch("VACUUM")?;
    Ok(())
}

/// 增量回收空闲页，单次最多 `max_pages` 页
///
/// 返回**从 freelist 实际回收（截断）的页数**——以 freelist 的减少量计，
/// 而不是 `page_count` 差（后者还包含随之释放的 pointer-map 页，会多 1 页左右）。
///
/// 仅在 `auto_vacuum=INCREMENTAL` 且 freelist 非空时生效（其它模式返回 0，
/// SQLite 自身也会忽略该 PRAGMA）。单次上限用于避免长时间持有数据库锁。
pub fn reclaim_free_pages(conn: &Connection, max_pages: u64) -> Result<u64> {
    if max_pages == 0 {
        return Ok(0);
    }
    let before = stats(conn)?;
    if before.auto_vacuum != AUTO_VACUUM_INCREMENTAL || before.freelist_count == 0 {
        return Ok(0);
    }
    let limit = max_pages.min(before.freelist_count);
    // PRAGMA 不支持绑定参数；limit 已由本机页数上限收口，拼接安全
    let mut stmt = conn.prepare(&format!("PRAGMA incremental_vacuum({limit})"))?;
    let mut rows = stmt.query([])?;
    // 每回收一页返回一行：必须 step 到底，否则只回收第一页
    while rows.next()?.is_some() {}
    drop(rows);
    drop(stmt);
    // WAL 模式下文件截断要等检查点落地（否则主库文件大小不变，只减少逻辑页）：
    // 尽力做一次 PASSIVE checkpoint，不阻塞其它读事务；ROLLBACK 日志模式无此 PRAGMA 影响
    let journal_mode: String = conn
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .unwrap_or_default();
    if journal_mode.eq_ignore_ascii_case("wal") {
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE)");
    }
    let after = stats(conn)?;
    Ok(before.freelist_count.saturating_sub(after.freelist_count))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::DbPool;

    fn temp_db_path(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "crab-storage-space-{}-{}.db",
            tag,
            uuid::Uuid::new_v4()
        ))
    }

    fn seed_rows(conn: &Connection, rows: usize) -> Result<()> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS t (id INTEGER PRIMARY KEY, v TEXT NOT NULL)",
        )?;
        let tx = conn.unchecked_transaction()?;
        {
            let mut stmt = conn.prepare("INSERT INTO t (v) VALUES (?1)")?;
            for i in 0..rows {
                stmt.execute([format!("row-{i}-{}", "x".repeat(200))])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    #[test]
    fn open_enables_incremental_auto_vacuum_on_new_database() {
        let path = temp_db_path("new");
        // open_plain 与 open 共用同一套建连 PRAGMA（且已就绪，不依赖初始化信号），
        // 各项目（含带连接池/就绪门控的实现）行为一致
        let pool = DbPool::open_plain(&path).unwrap();
        let stats = pool.query_sync(stats).unwrap();
        assert_eq!(stats.auto_vacuum, AUTO_VACUUM_INCREMENTAL);
        assert!(stats.page_count <= 1, "新库不应已有数据页");
        drop(pool);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn reclaim_free_pages_shrinks_file_after_bulk_delete() {
        let path = temp_db_path("reclaim");
        let pool = DbPool::open_plain(&path).unwrap();
        pool.query_sync(|conn| seed_rows(conn, 12_000)).unwrap();
        // 连续区间删除，与保留期清理（DELETE ... WHERE time < cutoff）同形态
        pool.query_sync(|conn| {
            conn.execute("DELETE FROM t WHERE id > 2000", [])?;
            Ok(())
        })
        .unwrap();

        let before = pool.query_sync(stats).unwrap();
        assert!(before.freelist_count > 100, "删除后应产生空闲页");
        assert_eq!(before.auto_vacuum, AUTO_VACUUM_INCREMENTAL);

        let reclaimed = pool
            .query_sync(|conn| reclaim_free_pages(conn, 4096))
            .unwrap();
        assert_eq!(reclaimed, before.freelist_count, "页数足够时应回收全部空闲页");

        let after = pool.query_sync(stats).unwrap();
        assert!(after.freelist_count < before.freelist_count);
        assert!(after.file_bytes < before.file_bytes, "文件应实际变小");
        assert_eq!(
            pool.query_sync(|conn| {
                conn.query_row("SELECT count(*) FROM t", [], |row| row.get::<_, i64>(0))
                    .map_err(Into::into)
            })
            .unwrap(),
            2000,
            "回收不得改动业务数据"
        );
        drop(pool);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn reclaim_is_noop_on_legacy_database_until_converted() {
        let path = temp_db_path("legacy");
        {
            // 用裸 rusqlite 建库，模拟存量用户（auto_vacuum 默认 NONE）
            let conn = Connection::open(&path).unwrap();
            seed_rows(&conn, 12_000).unwrap();
            conn.execute("DELETE FROM t WHERE id > 2000", []).unwrap();

            let legacy = stats(&conn).unwrap();
            assert_eq!(legacy.auto_vacuum, AUTO_VACUUM_NONE);
            assert!(legacy.freelist_count > 0);
            assert_eq!(
                reclaim_free_pages(&conn, 4096).unwrap(),
                0,
                "NONE 模式下 incremental_vacuum 不生效"
            );

            // 同一条连接上「设置 + VACUUM」才算真正转换
            set_incremental_mode(&conn).unwrap();
            vacuum_full(&conn).unwrap();
            let converted = stats(&conn).unwrap();
            assert_eq!(converted.auto_vacuum, AUTO_VACUUM_INCREMENTAL);
            assert!(converted.file_bytes < legacy.file_bytes);
            assert_eq!(
                conn.query_row("SELECT count(*) FROM t", [], |row| row.get::<_, i64>(0))
                    .unwrap(),
                2000,
                "转换后数据完整"
            );
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn vacuum_refuses_to_run_inside_transaction() {
        let path = temp_db_path("tx");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("BEGIN").unwrap();
        assert!(vacuum_full(&conn).is_err());
        conn.execute_batch("ROLLBACK").unwrap();
        drop(conn);
        let _ = std::fs::remove_file(&path);
    }
}
