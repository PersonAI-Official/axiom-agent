//! 服务器资产管理 + SSH 连通性测试 + 指标采集。

use crate::commands::now_ms;
use crate::db;
use crate::ssh;
use crate::state::AppState;
use crate::types::{AddServerInput, Server, ServerDetail, ServiceInfo, TestConnResult};
use regex::Regex;
use tauri::State;

#[tauri::command]
pub fn list_servers(state: State<'_, AppState>) -> Vec<Server> {
    // 同步命令：SQLite 查询极快，直接使用连接锁
    state.db.with_conn(|c| db::list_servers(c)).unwrap_or_else(|e| {
        tracing::error!("list_servers 失败: {}", e);
        Vec::new()
    })
}

#[tauri::command]
pub async fn get_server_detail(state: State<'_, AppState>, id: String) -> Result<ServerDetail, String> {
    state
        .db
        .call(move |c| {
            let row = db::get_server_row(c, &id)?;
            // services 来自最近 metrics 采集的 ps 快照
            let services: Vec<ServiceInfo> = row
                .services_snapshot
                .as_deref()
                .and_then(|j| serde_json::from_str(j).ok())
                .unwrap_or_default();
            // recentOps 来自该服务器的 audit_logs 近 10 条
            let recent_ops = db::recent_ops_for_server(c, &row.server.name, 10)?;
            Ok(ServerDetail {
                server: row.server,
                services,
                recent_ops,
            })
        })
        .await
}

#[tauri::command]
pub async fn add_server(state: State<'_, AppState>, input: AddServerInput) -> Result<Server, String> {
    let server = Server {
        id: uuid::Uuid::new_v4().to_string(),
        name: input.name,
        host: input.host.clone(),
        port: input.port,
        username: input.username,
        status: "offline".to_string(),
        distro: String::new(),
        tags: input.tags,
        cpu: 0.0,
        memory: 0.0,
        disk: 0.0,
        uptime: String::new(),
        location: input.location.unwrap_or_default(),
        // ip 默认 = host
        ip: input.host,
    };
    let password = input.password;
    let srv = server.clone();
    state
        .db
        .call(move |c| db::insert_server(c, &srv, password.as_deref()))
        .await?;
    Ok(server)
}

#[tauri::command]
pub async fn update_server(
    state: State<'_, AppState>,
    server: Server,
    password: Option<String>,
) -> Result<Server, String> {
    let srv = server.clone();
    state
        .db
        .call(move |c| db::update_server(c, &srv, password.as_deref()))
        .await?;
    Ok(server)
}

#[tauri::command]
pub async fn delete_server(state: State<'_, AppState>, id: String) -> Result<(), String> {
    state.db.call(move |c| db::delete_server(c, &id)).await
}

#[tauri::command]
pub async fn test_ssh_connection(
    host: String,
    port: u16,
    username: String,
    password: Option<String>,
) -> Result<TestConnResult, String> {
    let result = tokio::task::spawn_blocking(move || {
        ssh::exec_blocking(
            &host,
            port,
            &username,
            password.as_deref(),
            "cat /etc/os-release | head -1; uname -sr",
            15,
        )
    })
    .await
    .map_err(|e| format!("SSH 任务失败: {}", e))?;

    match result {
        Ok(out) => Ok(TestConnResult {
            ok: true,
            message: "连接成功".to_string(),
            distro: Some(parse_distro(&out.output)),
        }),
        Err(e) => Ok(TestConnResult {
            ok: false,
            message: e,
            distro: None,
        }),
    }
}

/// 从 `cat /etc/os-release | head -1; uname -sr` 输出解析发行版
fn parse_distro(output: &str) -> String {
    let mut lines = output.lines().filter(|l| !l.trim().is_empty());
    let first = lines.next().unwrap_or("");
    let uname = lines.next().unwrap_or("").trim();
    if let Some(start) = first.find('"') {
        if let Some(end) = first.rfind('"') {
            if end > start {
                return first[start + 1..end].to_string();
            }
        }
    }
    if !uname.is_empty() {
        return uname.to_string();
    }
    first.trim().to_string()
}

// ==================== 指标采集 ====================

/// 采集命令：一次性取回 uptime/disk/mem/Top 进程/loadavg/Cpu 统计
const METRICS_CMD: &str = "uptime; echo '===DF==='; df -h /; echo '===FREE==='; free -m; echo '===PS==='; ps aux --sort=-%cpu | head -6; echo '===LOAD==='; cat /proc/loadavg; echo '===TOP==='; top -bn1 | grep 'Cpu(s)'";

struct Metrics {
    cpu: f64,
    mem: f64,
    disk: f64,
    uptime: String,
    services: Vec<ServiceInfo>,
}

#[tauri::command]
pub async fn refresh_metrics(state: State<'_, AppState>, id: Option<String>) -> Result<Vec<Server>, String> {
    // 目标服务器列表（含凭证）
    let rows = state
        .db
        .call(move |c| {
            match &id {
                Some(sid) => Ok(vec![db::get_server_row(c, sid)?]),
                None => {
                    let servers = db::list_servers(c)?;
                    servers
                        .into_iter()
                        .map(|s| db::get_server_row(c, &s.id))
                        .collect()
                }
            }
        })
        .await?;

    let timeout_secs = crate::commands::settings::load_settings_with(&state.db)
        .await
        .exec_timeout_secs;

    for row in rows {
        let host = row.server.host.clone();
        let port = row.server.port;
        let username = row.server.username.clone();
        let password = row.password.clone();
        let server_id = row.server.id.clone();

        let exec = tokio::task::spawn_blocking(move || {
            ssh::exec_blocking(&host, port, &username, password.as_deref(), METRICS_CMD, timeout_secs)
        })
        .await;

        match exec {
            Ok(Ok(out)) => {
                let m = parse_metrics(&out.output);
                let ts = now_ms();
                let sid = server_id.clone();
                state
                    .db
                    .call(move |c| {
                        db::update_server_metrics(c, &sid, "online", m.cpu, m.mem, m.disk, &m.uptime, None, &m.services)?;
                        db::insert_metric_sample(c, &sid, ts, m.cpu, m.mem, m.disk)
                    })
                    .await?;
            }
            _ => {
                // 采集失败 → offline（list_alerts 会基于非 online 状态生成告警）
                let sid = server_id.clone();
                state
                    .db
                    .call(move |c| db::update_server_status(c, &sid, "offline"))
                    .await?;
            }
        }
    }

    state.db.call(|c| db::list_servers(c)).await
}

/// 解析采集输出。CPU 用 top 的 100 - idle；缺失时以 loadavg1 近似（x25 封顶 100）。net 恒为 0。
fn parse_metrics(output: &str) -> Metrics {
    let section = |marker: &str| -> &str {
        output
            .split(marker)
            .nth(1)
            .map(|s| s.split("===").next().unwrap_or(s))
            .unwrap_or("")
    };

    // uptime：第一个 ===DF=== 之前的首个非空行
    let uptime = output
        .split("===DF===")
        .next()
        .unwrap_or("")
        .lines()
        .map(|l| l.trim())
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .to_string();

    // disk：df -h / 数据行中的 Use% 列
    let disk = section("===DF===")
        .lines()
        .filter_map(|l| {
            l.split_whitespace()
                .find(|tok| tok.ends_with('%'))
                .and_then(|tok| tok.trim_end_matches('%').parse::<f64>().ok())
        })
        .next()
        .unwrap_or(0.0);

    // mem：free -m 的 Mem: 行，used/total
    let mem = section("===FREE===")
        .lines()
        .find(|l| l.starts_with("Mem:"))
        .and_then(|l| {
            let fields: Vec<f64> = l
                .split_whitespace()
                .skip(1)
                .filter_map(|f| f.parse::<f64>().ok())
                .collect();
            if fields.len() >= 2 && fields[0] > 0.0 {
                Some(fields[1] / fields[0] * 100.0)
            } else {
                None
            }
        })
        .unwrap_or(0.0);

    // services：ps aux 快照（跳过表头），name=COMMAND，uptime=TIME
    let services: Vec<ServiceInfo> = section("===PS===")
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with("USER"))
        .take(5)
        .filter_map(|l| {
            let fields: Vec<&str> = l.split_whitespace().collect();
            if fields.len() >= 11 {
                Some(ServiceInfo {
                    name: fields[10..].join(" "),
                    status: "running".to_string(),
                    uptime: fields[9].to_string(),
                })
            } else {
                None
            }
        })
        .collect();

    // cpu：优先 top 的 idle；fallback loadavg1 * 25 封顶 100
    let cpu_idle = Regex::new(r"([\d.]+)\s*id")
        .ok()
        .and_then(|re| re.captures(section("===TOP===")))
        .and_then(|cap| cap.get(1)?.as_str().parse::<f64>().ok());
    let cpu = match cpu_idle {
        Some(idle) => (100.0 - idle).clamp(0.0, 100.0),
        None => {
            let load1 = section("===LOAD===")
                .split_whitespace()
                .next()
                .and_then(|v| v.parse::<f64>().ok())
                .unwrap_or(0.0);
            (load1 * 25.0).clamp(0.0, 100.0)
        }
    };

    Metrics {
        cpu: round1(cpu),
        mem: round1(mem),
        disk: round1(disk),
        uptime,
        services,
    }
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}
