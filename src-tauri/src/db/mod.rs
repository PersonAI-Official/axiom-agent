//! SQLite 数据访问层：rusqlite 连接由 parking_lot::Mutex 包裹，集中存放 DAO 函数。

pub mod migrations;

use crate::types::{AuditLog, ChatMessage, Server, ServiceInfo};
use parking_lot::Mutex;
use rusqlite::{params, Connection};
use std::sync::Arc;

/// 线程安全的数据库句柄
#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
}

impl Db {
    pub fn open(path: &std::path::Path) -> Result<Self, String> {
        let conn = Connection::open(path).map_err(|e| format!("打开数据库失败: {}", e))?;
        migrations::run(&conn).map_err(|e| format!("数据库迁移失败: {}", e))?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    #[allow(dead_code)]
    pub fn open_in_memory() -> Result<Self, String> {
        let conn = Connection::open_in_memory().map_err(|e| format!("打开内存数据库失败: {}", e))?;
        migrations::run(&conn).map_err(|e| format!("数据库迁移失败: {}", e))?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// 在连接锁内执行闭包（rusqlite 为同步 API，调用方需在 spawn_blocking 中执行重活）
    pub fn with_conn<T>(&self, f: impl FnOnce(&Connection) -> Result<T, String>) -> Result<T, String> {
        let conn = self.conn.lock();
        f(&conn)
    }

    /// 异步版本：自动包裹 spawn_blocking
    pub async fn call<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let db = self.clone();
        tokio::task::spawn_blocking(move || db.with_conn(f))
            .await
            .map_err(|e| format!("数据库任务执行失败: {}", e))?
    }
}

// ==================== 内部行结构 ====================

/// servers 表的完整行（含密码，不直接暴露给前端）
pub struct ServerRow {
    pub server: Server,
    pub password: Option<String>,
    pub services_snapshot: Option<String>,
}

fn row_to_server(
    id: String,
    name: String,
    host: String,
    port: i64,
    username: String,
    status: String,
    distro: String,
    tags: String,
    cpu: f64,
    memory: f64,
    disk: f64,
    uptime: String,
    location: String,
    ip: String,
) -> Server {
    Server {
        id,
        name,
        host,
        port: port as u16,
        username,
        status,
        distro,
        tags: serde_json::from_str(&tags).unwrap_or_default(),
        cpu,
        memory,
        disk,
        uptime,
        location,
        ip,
    }
}

const SERVER_COLS: &str =
    "id, name, host, port, username, status, distro, tags, cpu, memory, disk, uptime, location, ip";

fn map_server_row(row: &rusqlite::Row) -> rusqlite::Result<Server> {
    Ok(row_to_server(
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
        row.get(8)?,
        row.get(9)?,
        row.get(10)?,
        row.get(11)?,
        row.get(12)?,
        row.get(13)?,
    ))
}

// ==================== servers DAO ====================

pub fn list_servers(conn: &Connection) -> Result<Vec<Server>, String> {
    let sql = format!("SELECT {} FROM servers ORDER BY rowid", SERVER_COLS);
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], map_server_row)
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(rows)
}

pub fn get_server_row(conn: &Connection, id: &str) -> Result<ServerRow, String> {
    let sql = format!(
        "SELECT {}, password, services_snapshot FROM servers WHERE id = ?1",
        SERVER_COLS
    );
    conn.query_row(&sql, params![id], |row| {
        Ok(ServerRow {
            server: map_server_row(row)?,
            password: row.get(14)?,
            services_snapshot: row.get(15)?,
        })
    })
    .map_err(|e| format!("服务器不存在 ({}): {}", id, e))
}

pub fn insert_server(conn: &Connection, server: &Server, password: Option<&str>) -> Result<(), String> {
    let tags = serde_json::to_string(&server.tags).map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO servers (id, name, host, port, username, password, status, distro, tags, cpu, memory, disk, uptime, location, ip, services_snapshot)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,NULL)",
        params![
            server.id, server.name, server.host, server.port as i64, server.username,
            password, server.status, server.distro, tags, server.cpu, server.memory,
            server.disk, server.uptime, server.location, server.ip
        ],
    )
    .map_err(|e| format!("新增服务器失败: {}", e))?;
    Ok(())
}

pub fn update_server(
    conn: &Connection,
    server: &Server,
    password: Option<&str>,
) -> Result<(), String> {
    let tags = serde_json::to_string(&server.tags).map_err(|e| e.to_string())?;
    let affected = if let Some(pwd) = password {
        conn.execute(
            "UPDATE servers SET name=?2, host=?3, port=?4, username=?5, password=?6, status=?7,
             distro=?8, tags=?9, cpu=?10, memory=?11, disk=?12, uptime=?13, location=?14, ip=?15 WHERE id=?1",
            params![
                server.id, server.name, server.host, server.port as i64, server.username, pwd,
                server.status, server.distro, tags, server.cpu, server.memory, server.disk,
                server.uptime, server.location, server.ip
            ],
        )
    } else {
        conn.execute(
            "UPDATE servers SET name=?2, host=?3, port=?4, username=?5, status=?7,
             distro=?8, tags=?9, cpu=?10, memory=?11, disk=?12, uptime=?13, location=?14, ip=?15 WHERE id=?1",
            params![
                server.id, server.name, server.host, server.port as i64, server.username,
                server.status, server.distro, tags, server.cpu, server.memory, server.disk,
                server.uptime, server.location, server.ip
            ],
        )
    }
    .map_err(|e| format!("更新服务器失败: {}", e))?;
    if affected == 0 {
        return Err(format!("服务器不存在: {}", server.id));
    }
    Ok(())
}

pub fn delete_server(conn: &Connection, id: &str) -> Result<(), String> {
    let affected = conn
        .execute("DELETE FROM servers WHERE id = ?1", params![id])
        .map_err(|e| format!("删除服务器失败: {}", e))?;
    if affected == 0 {
        return Err(format!("服务器不存在: {}", id));
    }
    Ok(())
}

/// 采集指标成功后回写：状态、指标、发行版、services 快照
pub fn update_server_metrics(
    conn: &Connection,
    id: &str,
    status: &str,
    cpu: f64,
    memory: f64,
    disk: f64,
    uptime: &str,
    distro: Option<&str>,
    services: &[ServiceInfo],
) -> Result<(), String> {
    let services_json = serde_json::to_string(services).map_err(|e| e.to_string())?;
    if let Some(d) = distro {
        conn.execute(
            "UPDATE servers SET status=?2, cpu=?3, memory=?4, disk=?5, uptime=?6, distro=?7, services_snapshot=?8 WHERE id=?1",
            params![id, status, cpu, memory, disk, uptime, d, services_json],
        )
    } else {
        conn.execute(
            "UPDATE servers SET status=?2, cpu=?3, memory=?4, disk=?5, uptime=?6, services_snapshot=?8 WHERE id=?1",
            params![id, status, cpu, memory, disk, uptime, services_json],
        )
    }
    .map_err(|e| format!("回写服务器指标失败: {}", e))?;
    Ok(())
}

/// 仅更新服务器状态（采集失败时置 offline）
pub fn update_server_status(conn: &Connection, id: &str, status: &str) -> Result<(), String> {
    conn.execute(
        "UPDATE servers SET status=?2 WHERE id=?1",
        params![id, status],
    )
    .map_err(|e| format!("更新服务器状态失败: {}", e))?;
    Ok(())
}

pub fn insert_metric_sample(
    conn: &Connection,
    server_id: &str,
    ts: i64,
    cpu: f64,
    mem: f64,
    disk: f64,
) -> Result<(), String> {
    conn.execute(
        "INSERT INTO metric_samples (server_id, ts, cpu, mem, disk) VALUES (?1,?2,?3,?4,?5)",
        params![server_id, ts, cpu, mem, disk],
    )
    .map_err(|e| format!("写入指标样本失败: {}", e))?;
    Ok(())
}

/// 最近 limit 个时间点的聚合均值，按 ts 升序返回 (ts, cpu, mem, disk)
pub fn recent_metric_points(conn: &Connection, limit: usize) -> Result<Vec<(i64, f64, f64, f64)>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT ts, AVG(cpu), AVG(mem), AVG(disk) FROM metric_samples
             GROUP BY ts ORDER BY ts DESC LIMIT ?1",
        )
        .map_err(|e| e.to_string())?;
    let mut rows: Vec<(i64, f64, f64, f64)> = stmt
        .query_map(params![limit as i64], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    rows.reverse();
    Ok(rows)
}

// ==================== chat DAO ====================

pub struct SessionRow {
    pub id: String,
    pub title: String,
    pub server_ids: Vec<String>,
    pub updated_at: i64,
}

pub fn list_sessions(conn: &Connection) -> Result<Vec<SessionRow>, String> {
    let mut stmt = conn
        .prepare("SELECT id, title, server_ids, updated_at FROM chat_sessions ORDER BY updated_at DESC")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            let server_ids_json: String = row.get(2)?;
            Ok(SessionRow {
                id: row.get(0)?,
                title: row.get(1)?,
                server_ids: serde_json::from_str(&server_ids_json).unwrap_or_default(),
                updated_at: row.get(3)?,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(rows)
}

pub fn get_session(conn: &Connection, id: &str) -> Result<SessionRow, String> {
    conn.query_row(
        "SELECT id, title, server_ids, updated_at FROM chat_sessions WHERE id = ?1",
        params![id],
        |row| {
            let server_ids_json: String = row.get(2)?;
            Ok(SessionRow {
                id: row.get(0)?,
                title: row.get(1)?,
                server_ids: serde_json::from_str(&server_ids_json).unwrap_or_default(),
                updated_at: row.get(3)?,
            })
        },
    )
    .map_err(|e| format!("会话不存在 ({}): {}", id, e))
}

pub fn insert_session(
    conn: &Connection,
    id: &str,
    title: &str,
    server_ids: &[String],
    updated_at: i64,
) -> Result<(), String> {
    let ids = serde_json::to_string(server_ids).map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO chat_sessions (id, title, server_ids, updated_at) VALUES (?1,?2,?3,?4)",
        params![id, title, ids, updated_at],
    )
    .map_err(|e| format!("创建会话失败: {}", e))?;
    Ok(())
}

pub fn delete_session(conn: &Connection, id: &str) -> Result<(), String> {
    let affected = conn
        .execute("DELETE FROM chat_sessions WHERE id = ?1", params![id])
        .map_err(|e| format!("删除会话失败: {}", e))?;
    if affected == 0 {
        return Err(format!("会话不存在: {}", id));
    }
    conn.execute("DELETE FROM chat_messages WHERE session_id = ?1", params![id])
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn list_messages(conn: &Connection, session_id: &str) -> Result<Vec<ChatMessage>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT id, role, content, command, result, pending, ts FROM chat_messages
             WHERE session_id = ?1 ORDER BY ts ASC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![session_id], |row| {
            let command_json: Option<String> = row.get(3)?;
            let result_json: Option<String> = row.get(4)?;
            let pending: Option<i64> = row.get(5)?;
            Ok(ChatMessage {
                id: row.get(0)?,
                role: row.get(1)?,
                content: row.get(2)?,
                command: command_json.and_then(|j| serde_json::from_str(&j).ok()),
                result: result_json.and_then(|j| serde_json::from_str(&j).ok()),
                pending: pending.map(|p| p != 0),
                ts: row.get(6)?,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(rows)
}

/// 消息 upsert（INSERT OR REPLACE），并刷新会话 updated_at
pub fn upsert_message(conn: &Connection, session_id: &str, msg: &ChatMessage) -> Result<(), String> {
    let command_json = msg
        .command
        .as_ref()
        .map(|c| serde_json::to_string(c).map_err(|e| e.to_string()))
        .transpose()?;
    let result_json = msg
        .result
        .as_ref()
        .map(|r| serde_json::to_string(r).map_err(|e| e.to_string()))
        .transpose()?;
    let pending: Option<i64> = msg.pending.map(|p| if p { 1 } else { 0 });
    conn.execute(
        "INSERT OR REPLACE INTO chat_messages (id, session_id, role, content, command, result, pending, ts)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
        params![msg.id, session_id, msg.role, msg.content, command_json, result_json, pending, msg.ts],
    )
    .map_err(|e| format!("写入消息失败: {}", e))?;
    conn.execute(
        "UPDATE chat_sessions SET updated_at = ?2 WHERE id = ?1",
        params![session_id, msg.ts],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// ==================== audit DAO ====================

#[allow(clippy::too_many_arguments)]
pub fn insert_audit(
    conn: &Connection,
    id: &str,
    ts: i64,
    user: &str,
    server: &str,
    command: &str,
    risk: &str,
    status: &str,
    duration: i64,
    exit_code: Option<i32>,
) -> Result<(), String> {
    conn.execute(
        "INSERT INTO audit_logs (id, ts, user, server, command, risk, status, duration, exit_code)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![id, ts, user, server, command, risk, status, duration, exit_code],
    )
    .map_err(|e| format!("写入审计日志失败: {}", e))?;
    Ok(())
}

fn map_audit_row(row: &rusqlite::Row) -> rusqlite::Result<AuditLog> {
    Ok(AuditLog {
        id: row.get(0)?,
        ts: row.get(1)?,
        user: row.get(2)?,
        server: row.get(3)?,
        command: row.get(4)?,
        risk: row.get(5)?,
        status: row.get(6)?,
        duration: row.get(7)?,
        exit_code: row.get(8)?,
    })
}

pub fn list_audit_logs(
    conn: &Connection,
    keyword: Option<&str>,
    server: Option<&str>,
    risk: Option<&str>,
    status: Option<&str>,
    limit: usize,
) -> Result<Vec<AuditLog>, String> {
    let mut sql = String::from(
        "SELECT id, ts, user, server, command, risk, status, duration, exit_code FROM audit_logs WHERE 1=1",
    );
    let mut values: Vec<Box<dyn rusqlite::types::ToSql>> = Vec::new();
    if let Some(kw) = keyword.filter(|k| !k.is_empty()) {
        sql.push_str(" AND (command LIKE ? OR server LIKE ? OR user LIKE ?)");
        let pat = format!("%{}%", kw);
        values.push(Box::new(pat.clone()));
        values.push(Box::new(pat.clone()));
        values.push(Box::new(pat));
    }
    if let Some(s) = server.filter(|s| !s.is_empty()) {
        sql.push_str(" AND server = ?");
        values.push(Box::new(s.to_string()));
    }
    if let Some(r) = risk.filter(|r| !r.is_empty()) {
        sql.push_str(" AND risk = ?");
        values.push(Box::new(r.to_string()));
    }
    if let Some(st) = status.filter(|s| !s.is_empty()) {
        sql.push_str(" AND status = ?");
        values.push(Box::new(st.to_string()));
    }
    sql.push_str(" ORDER BY ts DESC LIMIT ?");
    values.push(Box::new(limit as i64));

    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let refs: Vec<&dyn rusqlite::types::ToSql> = values.iter().map(|b| b.as_ref()).collect();
    let rows = stmt
        .query_map(refs.as_slice(), map_audit_row)
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(rows)
}

/// 指定服务器的最近操作（用于 ServerDetail.recentOps）
pub fn recent_ops_for_server(conn: &Connection, server_name: &str, limit: usize) -> Result<Vec<crate::types::RecentOp>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT ts, command, user FROM audit_logs WHERE server = ?1 ORDER BY ts DESC LIMIT ?2",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![server_name, limit as i64], |row| {
            Ok(crate::types::RecentOp {
                ts: row.get(0)?,
                action: row.get(1)?,
                user: row.get(2)?,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(rows)
}

// ==================== settings DAO ====================

pub fn get_setting(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row(
        "SELECT value FROM settings WHERE key = ?1",
        params![key],
        |row| row.get(0),
    )
    .ok()
}

pub fn set_setting(conn: &Connection, key: &str, value: &str) -> Result<(), String> {
    conn.execute(
        "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
        params![key, value],
    )
    .map_err(|e| format!("写入设置失败: {}", e))?;
    Ok(())
}
