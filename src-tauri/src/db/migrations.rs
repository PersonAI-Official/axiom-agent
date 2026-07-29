//! 数据库结构迁移：CREATE TABLE IF NOT EXISTS，幂等。
//!
//! TODO(安全)：servers.password 目前明文存储，v1 本地单机场景可接受；
//! 后续版本应接入系统密钥环（如 keyring crate）或主密码加密。

use rusqlite::Connection;

pub fn run(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS servers (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            host TEXT NOT NULL,
            port INTEGER NOT NULL DEFAULT 22,
            username TEXT NOT NULL,
            -- TODO(安全): 密码明文列，v1 本地单机可接受，后续需加密存储
            password TEXT,
            status TEXT NOT NULL DEFAULT 'offline',
            distro TEXT NOT NULL DEFAULT '',
            tags TEXT NOT NULL DEFAULT '[]',
            cpu REAL NOT NULL DEFAULT 0,
            memory REAL NOT NULL DEFAULT 0,
            disk REAL NOT NULL DEFAULT 0,
            uptime TEXT NOT NULL DEFAULT '',
            location TEXT NOT NULL DEFAULT '',
            ip TEXT NOT NULL DEFAULT '',
            -- 最近一次 metrics 采集的 ps 快照（JSON: [{name,status,uptime}]）
            services_snapshot TEXT
        );

        CREATE TABLE IF NOT EXISTS chat_sessions (
            id TEXT PRIMARY KEY,
            title TEXT NOT NULL,
            -- JSON 数组：服务器 id 列表
            server_ids TEXT NOT NULL DEFAULT '[]',
            updated_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS chat_messages (
            id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            role TEXT NOT NULL,
            content TEXT NOT NULL,
            -- JSON: ChatCommand，可空
            command TEXT,
            -- JSON: ChatResult，可空
            result TEXT,
            pending INTEGER,
            ts INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_chat_messages_session ON chat_messages(session_id, ts);

        CREATE TABLE IF NOT EXISTS audit_logs (
            id TEXT PRIMARY KEY,
            ts INTEGER NOT NULL,
            user TEXT NOT NULL,
            server TEXT NOT NULL,
            command TEXT NOT NULL,
            risk TEXT NOT NULL,
            status TEXT NOT NULL,
            duration INTEGER NOT NULL DEFAULT 0,
            exit_code INTEGER
        );
        CREATE INDEX IF NOT EXISTS idx_audit_logs_ts ON audit_logs(ts);

        CREATE TABLE IF NOT EXISTS settings (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS metric_samples (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            server_id TEXT NOT NULL,
            ts INTEGER NOT NULL,
            cpu REAL NOT NULL DEFAULT 0,
            mem REAL NOT NULL DEFAULT 0,
            disk REAL NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS idx_metric_samples_ts ON metric_samples(ts);
        ",
    )?;
    Ok(())
}
