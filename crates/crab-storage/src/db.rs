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
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            ready: Arc::new(DbReady::new(false)),
        })
    }

    /// 打开 SQLite 数据库文件，不加载扩展（直接就绪，用于迁移等场景）
    pub fn open_plain(path: impl AsRef<Path>) -> Result<Self> {
        let conn = Connection::open(path)?;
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
    /// 在 `tokio::task::spawn_blocking` 中持锁执行，成功后标记就绪并唤醒
    /// 等待中的异步查询。初始化失败时返回 `Err`，**不**标记就绪，避免在
    /// 未建表/未加载扩展的状态下继续执行查询导致静默全功能失效。
    ///
    /// # 参数
    /// - `migrations`: 迁移闭包，在扩展加载完成后持锁调用
    pub async fn initialize<F>(&self, migrations: F) -> Result<()>
    where
        F: FnOnce(&Connection) -> Result<()> + Send + 'static,
    {
        let conn = self.conn.clone();
        let result = tokio::task::spawn_blocking(move || {
            let guard = conn
                .lock()
                .map_err(|e| StorageError::Lock(e.to_string()))?;
            ffi::sqlite_vec::load_sqlite_vec(&guard)?;
            ffi::libsimple::load_libsimple(&guard)?;
            tracing::info!("数据库扩展加载完成");
            migrations(&guard)?;
            tracing::info!("数据库迁移完成");
            Ok(())
        })
        .await
        .map_err(|e| StorageError::Other(e.to_string()))?;
        match result {
            Ok(()) => {
                self.mark_ready();
                Ok(())
            }
            Err(e) => {
                tracing::error!("数据库初始化失败: {}，查询将继续阻塞等待", e);
                Err(e)
            }
        }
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
    async fn initialize_failure_keeps_waiters_blocked() {
        let path = temp_db_path("fail");
        let pool = DbPool::open(&path).unwrap();
        let result = pool
            .initialize(|_| Err(StorageError::other("迁移失败")))
            .await;
        assert!(result.is_err());
        // 初始化失败时不应放行查询，避免应用在未建表状态下继续运行
        let timeout_result = tokio::time::timeout(Duration::from_millis(200), pool.query(|_| Ok(1)))
            .await;
        assert!(
            timeout_result.is_err(),
            "initialize 失败后 query 应继续阻塞"
        );
        drop(pool);
        let _ = std::fs::remove_file(&path);
    }
}
