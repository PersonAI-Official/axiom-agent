//! 快捷操作面板 Tauri 命令 — Sprint 1 任务 1.5
//!
//! 内置快捷操作 + 自定义快捷操作 CRUD + 一键诊断。
//! 自定义快捷操作存储于 `system_config` 的 `opsQuickActions` 键（JSON 数组）。
//! 命令执行复用 `SshConnectionPool.exec`，结果直接返回前端展示。

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::config::AppState;
use crate::error::{AppError, Res};

/// 快捷操作定义
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickAction {
    /// 唯一标识：内置操作为 `builtin:xxx`，自定义为 `custom:uuid`
    pub id: String,
    /// 展示名称
    pub name: String,
    /// 图标标识（前端映射到图标库）
    pub icon: Option<String>,
    /// 命令模板（支持 ${host} ${server_id} 等变量占位符）
    pub command: String,
    /// 是否内置（内置操作不可删除/编辑）
    pub builtin: bool,
    /// 排序权重（越小越靠前）
    pub sort_order: i32,
}

/// 快捷操作执行结果
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickActionResult {
    pub action_id: String,
    pub action_name: String,
    pub server_id: String,
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
    pub duration_ms: u64,
    pub ok: bool,
    pub error: Option<String>,
}

/// 新增/更新自定义快捷操作请求
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveQuickActionRequest {
    /// 更新时传入，新增时为 None
    pub id: Option<String>,
    pub name: String,
    pub icon: Option<String>,
    pub command: String,
    pub sort_order: Option<i32>,
}

/// 内置快捷操作定义
fn builtin_actions() -> Vec<QuickAction> {
    vec![
        QuickAction {
            id: "builtin:restart_docker".to_string(),
            name: "重启 Docker 服务".to_string(),
            icon: Some("docker".to_string()),
            command: "systemctl restart docker && systemctl status docker --no-pager".to_string(),
            builtin: true,
            sort_order: 1,
        },
        QuickAction {
            id: "builtin:recent_logs".to_string(),
            name: "查看最近系统日志".to_string(),
            icon: Some("logs".to_string()),
            command: "journalctl --no-pager -n 50 --since '30 min ago'".to_string(),
            builtin: true,
            sort_order: 2,
        },
        QuickAction {
            id: "builtin:disk_usage".to_string(),
            name: "检查磁盘占用".to_string(),
            icon: Some("disk".to_string()),
            command: "df -h && echo '---' && du -sh /var/log /tmp /home 2>/dev/null".to_string(),
            builtin: true,
            sort_order: 3,
        },
        QuickAction {
            id: "builtin:top_processes".to_string(),
            name: "查看 TOP 进程".to_string(),
            icon: Some("cpu".to_string()),
            command: "ps aux --sort=-%cpu | head -20".to_string(),
            builtin: true,
            sort_order: 4,
        },
        QuickAction {
            id: "builtin:ping_check".to_string(),
            name: "Ping 连通性检查".to_string(),
            icon: Some("ping".to_string()),
            command: "ping -c 4 8.8.8.8 && echo '---' && ping -c 4 114.114.114.114".to_string(),
            builtin: true,
            sort_order: 5,
        },
    ]
}

/// 诊断检查项
fn diagnose_commands() -> Vec<(&'static str, &'static str)> {
    vec![
        ("系统信息", "uname -a && uptime"),
        ("CPU 使用", "top -bn1 | grep 'Cpu(s)' && echo '---' && cat /proc/loadavg"),
        ("内存使用", "free -h"),
        ("磁盘使用", "df -h"),
        ("网络连接", "ss -tlnp 2>/dev/null | head -20"),
        ("关键进程", "systemctl list-units --type=service --state=running --no-pager | head -20"),
    ]
}

/// 从 system_config 读取自定义快捷操作
async fn load_custom_actions(state: &AppState) -> Result<Vec<QuickAction>, AppError> {
    let json = state
        .get_config_value("opsQuickActions")
        .await
        .unwrap_or_default();
    if json.trim().is_empty() {
        return Ok(Vec::new());
    }
    let actions: Vec<QuickAction> = serde_json::from_str(&json)
        .map_err(|e| AppError::Business(format!("解析自定义快捷操作失败: {e}")))?;
    Ok(actions)
}

/// 保存自定义快捷操作到 system_config
async fn save_custom_actions(state: &AppState, actions: &[QuickAction]) -> Result<(), AppError> {
    let json = serde_json::to_string(actions)
        .map_err(|e| AppError::Business(format!("序列化快捷操作失败: {e}")))?;
    crate::commands::agent_config::upsert_system_config(state, "opsQuickActions", &json).await
}

/// 查询全部快捷操作（内置 + 自定义，按 sort_order 排序）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_quick_action_list(
    state: State<'_, AppState>,
) -> Result<Res<Vec<QuickAction>>, AppError> {
    let mut actions = builtin_actions();
    let mut custom = load_custom_actions(&state).await?;
    actions.append(&mut custom);
    actions.sort_by_key(|a| a.sort_order);
    Ok(Res::ok(actions))
}

/// 新增/更新自定义快捷操作
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_quick_action_save(
    state: State<'_, AppState>,
    req: SaveQuickActionRequest,
) -> Result<Res<QuickAction>, AppError> {
    let mut actions = load_custom_actions(&state).await?;
    let now_sort = req.sort_order.unwrap_or_else(|| {
        let max_sort = actions.iter().map(|a| a.sort_order).max().unwrap_or(100);
        max_sort + 1
    });

    let action = if let Some(id) = &req.id {
        // 更新已有
        let found = actions
            .iter_mut()
            .find(|a| a.id == *id)
            .ok_or_else(|| AppError::NotFound("快捷操作不存在".into()))?;
        found.name = req.name.trim().to_string();
        found.icon = req.icon;
        found.command = req.command;
        found.sort_order = now_sort;
        found.clone()
    } else {
        // 新增
        let action = QuickAction {
            id: format!("custom:{}", uuid::Uuid::new_v4()),
            name: req.name.trim().to_string(),
            icon: req.icon,
            command: req.command,
            builtin: false,
            sort_order: now_sort,
        };
        actions.push(action.clone());
        action
    };

    save_custom_actions(&state, &actions).await?;
    Ok(Res::ok(action))
}

/// 删除自定义快捷操作
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_quick_action_delete(
    state: State<'_, AppState>,
    id: String,
) -> Result<Res<bool>, AppError> {
    let mut actions = load_custom_actions(&state).await?;
    let before = actions.len();
    actions.retain(|a| a.id != id);
    if actions.len() == before {
        return Err(AppError::NotFound("快捷操作不存在".into()));
    }
    save_custom_actions(&state, &actions).await?;
    Ok(Res::ok(true))
}

/// 执行快捷操作（通过 SSH 在指定服务器上运行命令）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_quick_action_run(
    state: State<'_, AppState>,
    action_id: String,
    server_id: String,
) -> Result<Res<QuickActionResult>, AppError> {
    // 查找操作定义
    let mut actions = builtin_actions();
    let mut custom = load_custom_actions(&state).await?;
    actions.append(&mut custom);
    let action = actions
        .into_iter()
        .find(|a| a.id == action_id)
        .ok_or_else(|| AppError::NotFound("快捷操作不存在".into()))?;

    // 校验服务器存在
    let server = state
        .ops_server_mapper
        .get_by_id(&server_id)
        .await?
        .ok_or_else(|| AppError::NotFound("服务器不存在".into()))?;

    // 变量替换
    let command = action
        .command
        .replace("${host}", &server.host)
        .replace("${server_id}", &server.id)
        .replace("${server_name}", &server.name);

    // 执行
    let result = state
        .ssh_connection_pool
        .exec(&server_id, &command)
        .await
        .map_err(AppError::Business)?;

    let ok = result.exit_code == 0;
    Ok(Res::ok(QuickActionResult {
        action_id: action.id,
        action_name: action.name,
        server_id,
        stdout: result.stdout,
        stderr: result.stderr,
        exit_code: result.exit_code,
        duration_ms: result.duration_ms,
        ok,
        error: if ok {
            None
        } else {
            Some(format!("命令退出码: {}", result.exit_code))
        },
    }))
}

/// 一键诊断：自动执行一组预定义检查命令，返回全部结果
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_quick_diagnose(
    state: State<'_, AppState>,
    server_id: String,
) -> Result<Res<Vec<QuickActionResult>>, AppError> {
    // 校验服务器存在
    let _server = state
        .ops_server_mapper
        .get_by_id(&server_id)
        .await?
        .ok_or_else(|| AppError::NotFound("服务器不存在".into()))?;

    let checks = diagnose_commands();
    let mut results = Vec::with_capacity(checks.len());

    for (name, command) in checks {
        let result = state.ssh_connection_pool.exec(&server_id, command).await;
        match result {
            Ok(r) => {
                let ok = r.exit_code == 0;
                results.push(QuickActionResult {
                    action_id: format!("diagnose:{}", name),
                    action_name: name.to_string(),
                    server_id: server_id.clone(),
                    stdout: r.stdout,
                    stderr: r.stderr,
                    exit_code: r.exit_code,
                    duration_ms: r.duration_ms,
                    ok,
                    error: if ok {
                        None
                    } else {
                        Some(format!("命令退出码: {}", r.exit_code))
                    },
                });
            }
            Err(e) => {
                results.push(QuickActionResult {
                    action_id: format!("diagnose:{}", name),
                    action_name: name.to_string(),
                    server_id: server_id.clone(),
                    stdout: String::new(),
                    stderr: String::new(),
                    exit_code: -1,
                    duration_ms: 0,
                    ok: false,
                    error: Some(e),
                });
            }
        }
    }

    Ok(Res::ok(results))
}
