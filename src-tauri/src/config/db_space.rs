//! SQLite 空间回收策略（auto_vacuum 转换 + 运行期增量回收）
//!
//! 背景：SQLite 默认 `auto_vacuum=NONE`，`DELETE` 只把页挂到 freelist，
//! 库文件不会缩小。本项目指标明细 / 聚合 / 采集日志 / SQL 执行记录都按保留期
//! 周期删除，长期运行后文件体积会停在历史峰值。
//!
//! 策略（与产品侧 SQLite 空间治理一致）：
//!
//! 1. **新库**：[`DbPool::open`] 在建表前已设
//!    `auto_vacuum=INCREMENTAL`，从建库起就按需回收；
//! 2. **存量库**：迁移末尾调用 [`ensure_incremental_space`] 做一次性转换——
//!    同一条连接上 `PRAGMA auto_vacuum=INCREMENTAL` + `VACUUM`；
//!    转换前检查磁盘余量（约需 2 倍库文件），不足则跳过并留待下次启动重试，
//!    全程原子：失败/崩溃回滚，业务数据不变；
//! 3. **运行期**：[`DbSpaceMaintenance`] 每 5 分钟看一次 freelist，
//!    超过 1024 页（≈4 MiB）就回收最多 1024 页，避免长时间持锁。
//!
//! 注：转换必须在**同一条连接**上完成。SQLite 对非空库的 auto_vacuum 变更只是
//! 当前连接的挂起设置，连接一关就丢了（`PRAGMA auto_vacuum` 仍读回 0）。

use std::sync::Arc;
use std::time::Duration;

use crab_storage::{space, Connection, DbPool};

/// 每轮最多回收的页数（默认 4 KiB/页 ≈ 4 MiB），避免长时间持有数据库锁
const RECLAIM_PAGES_PER_ROUND: u64 = 1024;
/// freelist 达到该页数才触发回收（≈4 MiB），避免为空闲页很少的库做无谓整理
const FREELIST_TRIGGER_PAGES: u64 = 1024;
/// 巡检周期
const TICK: Duration = Duration::from_secs(300);
/// VACUUM 临时空间系数：重写文件 + 回滚日志约需 2 倍库文件空间
const HEADROOM_FACTOR: u64 = 2;
/// 额外安全余量（8 MiB）
const HEADROOM_MARGIN_BYTES: u64 = 8 * 1024 * 1024;

/// SQLite 空闲页巡检器
pub struct DbSpaceMaintenance {
    db: Arc<DbPool>,
}

impl DbSpaceMaintenance {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }

    /// 启动后台巡检（默认每 5 分钟一轮，单轮最多回收 1024 页）
    pub fn start(self: &Arc<Self>) {
        let this = self.clone();
        tauri::async_runtime::spawn(async move {
            this.run().await;
        });
    }

    async fn run(&self) {
        tracing::info!(
            pages_per_round = RECLAIM_PAGES_PER_ROUND,
            trigger_pages = FREELIST_TRIGGER_PAGES,
            "[db-space] SQLite 空闲页巡检已启动"
        );
        loop {
            tokio::time::sleep(TICK).await;
            match self.reclaim_once().await {
                Ok(0) => {}
                Ok(pages) => tracing::info!(pages, "[db-space] 已增量回收 SQLite 空闲页"),
                Err(error) => tracing::warn!(%error, "[db-space] 空闲页回收失败"),
            }
        }
    }

    /// 检查并回收一轮空闲页，返回实际回收的页数
    ///
    /// 0 表示无需回收（模式未开启或空闲页未达阈值）；阈值判断在锁内完成，
    /// 避免每轮都为一次 O(1) 的 PRAGMA 付出持锁代价之外的开销。
    pub async fn reclaim_once(&self) -> crab_storage::Result<u64> {
        self.db
            .query(|conn| {
                let stats = space::stats(conn)?;
                if stats.auto_vacuum != space::AUTO_VACUUM_INCREMENTAL
                    || stats.freelist_count < FREELIST_TRIGGER_PAGES
                {
                    return Ok(0);
                }
                space::reclaim_free_pages(conn, RECLAIM_PAGES_PER_ROUND)
            })
            .await
    }
}

/// 存量库一次性转换：把 `auto_vacuum` 从 NONE 切到 INCREMENTAL
///
/// 在 `run_migrations` 末尾调用（此时扩展已加载、表结构已就绪、无事务），
/// 返回 *本次是否真的做了转换*；已是 INCREMENTAL 的库直接返回 false。
///
/// 安全性：
/// - 磁盘余量不足（< 2 倍库文件 + 8 MiB）时跳过，不设置 PRAGMA、下次启动重试；
/// - `VACUUM` 是 SQLite 原子操作，失败即回滚，库文件与数据保持原状；
/// - 转换完成后校验 `PRAGMA auto_vacuum` 确为 INCREMENTAL，未生效则告警。
pub fn ensure_incremental_space(conn: &Connection) -> crab_storage::Result<bool> {
    // 内存库（单测 / 临时库）没有可回收的文件，不参与转换
    let Some(path) = space::database_file(conn) else {
        return Ok(false);
    };
    let available = path
        .parent()
        .and_then(|dir| fs2::available_space(dir).ok());
    convert_legacy(conn, available)
}

/// [`ensure_incremental_space`] 的可测试实现：`available_bytes` 为空表示无法探测磁盘余量
fn convert_legacy(conn: &Connection, available_bytes: Option<u64>) -> crab_storage::Result<bool> {
    let before = space::stats(conn)?;
    if before.auto_vacuum == space::AUTO_VACUUM_INCREMENTAL {
        return Ok(false);
    }

    if let Some(available) = available_bytes {
        let needed = before
            .file_bytes
            .saturating_mul(HEADROOM_FACTOR)
            .saturating_add(HEADROOM_MARGIN_BYTES);
        if before.file_bytes > 0 && available < needed {
            tracing::warn!(
                available_mb = available / 1024 / 1024,
                needed_mb = needed / 1024 / 1024,
                db_mb = before.file_bytes / 1024 / 1024,
                "[db-space] 磁盘余量不足，暂不转换 auto_vacuum=INCREMENTAL（下次启动重试）"
            );
            return Ok(false);
        }
    }

    // 设置与 VACUUM 必须紧挨着在同一条连接上执行
    space::set_incremental_mode(conn)?;
    space::vacuum_full(conn)?;

    let after = space::stats(conn)?;
    if after.auto_vacuum != space::AUTO_VACUUM_INCREMENTAL {
        tracing::warn!(
            auto_vacuum = after.auto_vacuum,
            "[db-space] auto_vacuum 转换未生效（下次启动重试）"
        );
        return Ok(false);
    }

    tracing::info!(
        before_mb = before.file_bytes / 1024 / 1024,
        after_mb = after.file_bytes / 1024 / 1024,
        before_pages = before.page_count,
        after_pages = after.page_count,
        "[db-space] 存量库已转换为 auto_vacuum=INCREMENTAL"
    );
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_db_path(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "axiom-db-space-{}-{}.db",
            tag,
            uuid::Uuid::new_v4()
        ))
    }

    /// 造一个「存量库」：默认 auto_vacuum=NONE，写入后删掉大部分行，留下空闲页
    fn seed_legacy_db(path: &PathBuf, rows: usize) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch("CREATE TABLE t (id INTEGER PRIMARY KEY, v TEXT NOT NULL)")
            .unwrap();
        let tx = conn.unchecked_transaction().unwrap();
        {
            let mut stmt = conn.prepare("INSERT INTO t (v) VALUES (?1)").unwrap();
            for i in 0..rows {
                stmt.execute([format!("row-{i}-{}", "y".repeat(200))])
                    .unwrap();
            }
        }
        tx.commit().unwrap();
        conn.execute("DELETE FROM t WHERE id > 2000", []).unwrap();
        assert_eq!(
            space::stats(&conn).unwrap().auto_vacuum,
            space::AUTO_VACUUM_NONE
        );
    }

    fn row_count(conn: &Connection) -> i64 {
        conn.query_row("SELECT count(*) FROM t", [], |row| row.get(0))
            .unwrap()
    }

    #[test]
    fn converts_legacy_database_and_keeps_data() {
        let path = temp_db_path("convert");
        seed_legacy_db(&path, 12_000);

        let conn = Connection::open(&path).unwrap();
        let before = space::stats(&conn).unwrap();
        assert!(before.freelist_count > 100);

        assert!(convert_legacy(&conn, Some(u64::MAX)).unwrap());
        let after = space::stats(&conn).unwrap();
        assert_eq!(after.auto_vacuum, space::AUTO_VACUUM_INCREMENTAL);
        assert!(after.file_bytes < before.file_bytes, "VACUUM 后文件应变小");
        assert_eq!(row_count(&conn), 2000, "转换不得丢数据");

        // 幂等：已是 INCREMENTAL 时不再重复 VACUUM
        assert!(!convert_legacy(&conn, Some(u64::MAX)).unwrap());

        // 转换后增量回收生效：再删一轮会产生可回收空闲页
        conn.execute("DELETE FROM t WHERE id > 1000", []).unwrap();
        let reclaimed = space::reclaim_free_pages(&conn, 4096).unwrap();
        assert!(reclaimed > 0, "转换后 incremental_vacuum 应能回收空闲页");
        assert_eq!(row_count(&conn), 1000);

        drop(conn);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn skips_conversion_when_disk_headroom_is_insufficient() {
        let path = temp_db_path("lowdisk");
        seed_legacy_db(&path, 12_000);

        let conn = Connection::open(&path).unwrap();
        let before = space::stats(&conn).unwrap();
        // 模拟磁盘只剩 0 字节：宁可下次再试，也不能把数据搞坏
        assert!(!convert_legacy(&conn, Some(0)).unwrap());

        let after = space::stats(&conn).unwrap();
        assert_eq!(after.auto_vacuum, space::AUTO_VACUUM_NONE, "未转换");
        assert_eq!(after.file_bytes, before.file_bytes, "文件不应被改动");
        assert_eq!(row_count(&conn), 2000, "数据完整");

        drop(conn);
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn reclaim_once_shrinks_converted_database() {
        let path = temp_db_path("reclaim-once");
        let pool = Arc::new(crab_storage::DbPool::open_plain(&path).unwrap());
        pool.query_sync(|conn| {
            conn.execute_batch("CREATE TABLE t (id INTEGER PRIMARY KEY, v TEXT NOT NULL)")?;
            let tx = conn.unchecked_transaction()?;
            {
                let mut stmt = conn.prepare("INSERT INTO t (v) VALUES (?1)")?;
                for i in 0..30_000 {
                    stmt.execute([format!("row-{i}-{}", "z".repeat(200))])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
        .unwrap();
        pool.query_sync(|conn| {
            conn.execute("DELETE FROM t WHERE id > 100", [])?;
            Ok(())
        })
        .unwrap();

        let before = pool.query_sync(space::stats).unwrap();
        assert!(
            before.freelist_count >= FREELIST_TRIGGER_PAGES,
            "删除 99% 后空闲页应达到回收阈值，实际 {}",
            before.freelist_count
        );

        let maintenance = DbSpaceMaintenance::new(pool.clone());
        let reclaimed = maintenance.reclaim_once().await.unwrap();
        assert_eq!(
            reclaimed, RECLAIM_PAGES_PER_ROUND,
            "单轮应恰好回收上限页数，避免长时间持锁"
        );

        let after = pool.query_sync(space::stats).unwrap();
        assert_eq!(after.auto_vacuum, space::AUTO_VACUUM_INCREMENTAL);
        assert!(
            after.freelist_count + RECLAIM_PAGES_PER_ROUND <= before.freelist_count,
            "空闲页应减少约一轮的回收量"
        );
        assert!(
            pool.query_sync(|conn| {
                conn.query_row("SELECT count(*) FROM t", [], |row| row.get::<_, i64>(0))
                    .map_err(Into::into)
            })
            .unwrap()
                == 100,
            "回收不得改动业务数据"
        );

        drop(pool);
        let _ = std::fs::remove_file(&path);
    }
}
