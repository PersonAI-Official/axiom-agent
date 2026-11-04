//! 数据库连接池
//!
//! 封装 SQLite 连接，支持异步查询（通过 `tokio::task::spawn_blocking`）
//! 和 SQLite 扩展加载（sqlite-vec、libsimple）。
//!
//! 采用两段式初始化：`open` 只建立连接（毫秒级），扩展加载与迁移由
//! `initialize` 在 `spawn_blocking` 中异步完成，异步查询自动等待就绪信号。

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rusqlite::Connection;
use tokio::sync::Notify;

use crate::error::{Result, StorageError};
use crate::ffi;

/// `Box<dyn ToSql + Send>` 的包装类型，用于在 `execute` 方法中
/// 将 `Send` trait object 转换为 `&dyn ToSql` 引用。
struct SendToSql(Box<dyn rusqlite::ToSql + Send>);

impl rusqlite::ToSql for SendToSql {
    fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
        self.0.to_sql()
    }
}

/// 数据库初始化就绪状态
///
/// `done` 标记初始化是否完成，`notify` 用于唤醒等待中的异步查询。
struct DbReady {
    done: AtomicBool,
    notify: Notify,
}

impl DbReady {
    fn new(done: bool) -> Self {
        Self {
            done: AtomicBool::new(done),
            notify: Notify::new(),
        }
    }
}

/// SQLite 数据库连接池
///
/// 由于 `rusqlite::Connection` 不是 `Sync`，使用 `std::sync::Mutex` 包装。
/// 通过 `Arc<Mutex<Connection>>` 实现线程安全共享。
#[derive(Clone)]
pub struct DbPool {
    conn: Arc<Mutex<Connection>>,
    ready: Arc<DbReady>,
}

impl DbPool {
    /// 打开 SQLite 数据库文件
    ///
    /// 只建立连接，不加载扩展；扩展加载与迁移由 [`DbPool::initialize`]
    /// 异步完成，在此之前异步查询会阻塞等待就绪信号。
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let conn = Connection::open(path)?;
        apply_space_pragmas(&conn);
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            ready: Arc::new(DbReady::new(false)),
        })
    }

    /// 打开 SQLite 数据库文件，不加载扩展（直接就绪，用于迁移等场景）
    pub fn open_plain(path: impl AsRef<Path>) -> Result<Self> {
        let conn = Connection::open(path)?;
        apply_space_pragmas(&conn);
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            ready: Arc::new(DbReady::new(true)),
        })
    }

    /// 打开内存数据库（用于测试），不加载扩展，直接就绪
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            ready: Arc::new(DbReady::new(true)),
        })
    }

    /// 异步初始化数据库：依次加载 sqlite-vec、libsimple 扩展，然后执行迁移
    ///
    /// 在 `tokio::task::spawn_blocking` 中持锁执行，完成后唤醒所有等待中的
    /// 异步查询。即使初始化失败也会标记就绪并唤醒等待者（降级为无扩展/
    /// 未迁移状态放行查询），避免全应用死等。
    ///
    /// # 参数
    /// - `resource_root`: 调用方解析出的唯一资源目录；不执行任何路径回退
    /// - `migrations`: 迁移闭包，在扩展加载完成后持锁调用
    pub async fn initialize<F>(
        &self,
        resource_root: impl Into<std::path::PathBuf>,
        migrations: F,
    ) -> Result<()>
    where
        F: FnOnce(&Connection) -> Result<()> + Send + 'static,
    {
        let conn = self.conn.clone();
        let resource_root = resource_root.into();
        let result = tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .map_err(|e| StorageError::Lock(e.to_string()))?;
            ffi::sqlite_vec::load_sqlite_vec(&guard, &resource_root)?;
            ffi::libsimple::load_libsimple(&guard, &resource_root)?;
            tracing::info!("数据库扩展加载完成");
            migrations(&guard)?;
            tracing::info!("数据库迁移完成");
            Ok(())
        })
        .await
        .map_err(|e| StorageError::Other(e.to_string()))?;
        if let Err(e) = &result {
            tracing::error!("数据库初始化失败: {}，降级为无扩展状态放行查询", e);
        }
        self.mark_ready();
        result
    }

    /// 标记初始化完成并唤醒所有等待中的查询
    fn mark_ready(&self) {
        self.ready.done.store(true, Ordering::Release);
        self.ready.notify.notify_waiters();
    }

    /// 等待数据库初始化完成（先注册通知再查标志，防止丢通知）
    async fn wait_ready(&self) {
        let notified = self.ready.notify.notified();
        if !self.ready.done.load(Ordering::Acquire) {
            notified.await;
        }
    }

    /// 异步执行数据库查询
    ///
    /// 通过 `tokio::task::spawn_blocking` 在阻塞线程中执行，
    /// 因为 `rusqlite::Connection` 的操作是同步阻塞的。
    ///
    /// # 类型参数
    /// - `F`: 接收 `&Connection` 的闭包，返回 `Result<R>`
    /// - `R`: 返回值类型，必须 `Send + 'static`
    pub async fn query<F, R>(&self, f: F) -> Result<R>
    where
        F: FnOnce(&Connection) -> Result<R> + Send + 'static,
        R: Send + 'static,
    {
        self.wait_ready().await;
        let conn = self.conn.clone();
        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .map_err(|e| StorageError::Lock(e.to_string()))?;
            f(&guard)
        })
        .await
        .map_err(|e| StorageError::Other(e.to_string()))?
    }

    /// 同步执行数据库查询（用于非异步上下文，如 Tauri setup）
    pub fn query_sync<F, R>(&self, f: F) -> Result<R>
    where
        F: FnOnce(&Connection) -> Result<R>,
    {
        let guard = self
            .conn
            .lock()
            .map_err(|e| StorageError::Lock(e.to_string()))?;
        f(&guard)
    }

    /// 同步执行批量 SQL 语句（用于初始化表结构等）
    pub fn execute_batch(&self, sql: &str) -> Result<()> {
        let guard = self
            .conn
            .lock()
            .map_err(|e| StorageError::Lock(e.to_string()))?;
        guard.execute_batch(sql)?;
        Ok(())
    }

    /// 检查表是否存在
    pub fn table_exists(&self, table_name: &str) -> Result<bool> {
        let guard = self
            .conn
            .lock()
            .map_err(|e| StorageError::Lock(e.to_string()))?;
        let count: i64 = guard.query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name=?",
            [table_name],
            |row| row.get(0),
        )?;
        Ok(count > 0)
    }

    /// 异步执行 SQL 语句（便捷方法）
    ///
    /// # 参数
    /// - `sql`: SQL 语句
    /// - `params`: 参数列表
    ///
    /// # 返回
    /// 受影响的行数
    pub async fn execute(
        &self,
        sql: &str,
        params: Vec<Box<dyn rusqlite::ToSql + Send>>,
    ) -> Result<u64> {
        let sql = sql.to_string();
        let conn = self.conn.clone();
        tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .map_err(|e| StorageError::Lock(e.to_string()))?;
            let wrapped: Vec<SendToSql> = params.into_iter().map(SendToSql).collect();
            let param_refs: Vec<&dyn rusqlite::ToSql> = wrapped
                .iter()
                .map(|w| w as &dyn rusqlite::ToSql)
                .collect();
            let rows = guard.execute(&sql, param_refs.as_slice())?;
            Ok(rows as u64)
        })
        .await
        .map_err(|e| StorageError::Other(e.to_string()))?
    }
}

/// 打开连接后统一开启增量空间回收（`auto_vacuum=INCREMENTAL`）
///
/// - **新库**：此时还没有任何表，PRAGMA 立即写入文件头生效，从建库起
///   DELETE 产生的空闲页就能被 `incremental_vacuum` 回收；
/// - **存量库**：非空库的 PRAGMA 只是当前连接的挂起设置（关闭连接即丢失），
///   真正的格式转换由上层 `db_space::ensure_incremental_space` 在迁移末尾
///   用**同一条连接**执行 `VACUUM` 完成；
/// - 失败只告警不阻断启动：库仍按 SQLite 默认 NONE 运行，行为与改动前一致。
fn apply_space_pragmas(conn: &Connection) {
    if let Err(error) = crate::space::set_incremental_mode(conn) {
        tracing::warn!(%error, "设置 auto_vacuum=INCREMENTAL 失败，继续使用 SQLite 默认值");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn temp_db_path(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("crab-storage-{}-{}.db", tag, uuid::Uuid::new_v4()))
    }

    #[tokio::test]
    async fn open_in_memory_is_ready_immediately() {
        let pool = DbPool::open_in_memory().unwrap();
        let value = pool.query(|_| Ok(42)).await.unwrap();
        assert_eq!(value, 42);
    }

    #[tokio::test]
    async fn query_waits_until_ready() {
        let path = temp_db_path("wait");
        let pool = DbPool::open(&path).unwrap();
        let waiting = pool.clone();
        let handle = tokio::spawn(async move { waiting.query(|_| Ok(42)).await.unwrap() });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!handle.is_finished());
        pool.mark_ready();
        let value = handle.await.unwrap();
        assert_eq!(value, 42);
        drop(pool);
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn initialize_failure_still_releases_waiters() {
        let path = temp_db_path("fail");
        let pool = DbPool::open(&path).unwrap();
        let result = pool
            .initialize(std::env::temp_dir(), |_| Err(StorageError::other("迁移失败")))
            .await;
        assert!(result.is_err());
        let value = tokio::time::timeout(Duration::from_secs(10), pool.query(|_| Ok(1)))
            .await
            .expect("initialize 失败后 query 应放行")
            .unwrap();
        assert_eq!(value, 1);
        drop(pool);
        let _ = std::fs::remove_file(&path);
    }
}
