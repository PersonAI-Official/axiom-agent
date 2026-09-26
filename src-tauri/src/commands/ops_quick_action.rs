//! 快捷操作面板 Tauri 命令 — Sprint 1 任务 1.5
//!
//! 内置快捷操作 + 自定义快捷操作 CRUD + 一键诊断。
//! 自定义快捷操作存储于 `system_config` 的 `opsQuickActions` 键（JSON 数组）。
//! 命令执行复用 `SshConnectionPool.exec`，结果直接返回前端展示。

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::config::os_probe::powershell;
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

/// 内置操作的元信息（id / 名称 / 图标 / 排序），命令按目标系统另取
const BUILTIN_META: [(&str, &str, &str, i32); 5] = [
    ("builtin:memory_usage", "查看内存使用", "memory", 1),
    ("builtin:recent_logs", "查看最近系统日志", "logs", 2),
    ("builtin:disk_usage", "检查磁盘占用", "disk", 3),
    ("builtin:top_processes", "查看 TOP 进程", "cpu", 4),
    ("builtin:ping_check", "Ping 连通性检查", "ping", 5),
];

/// 按目标系统返回内置操作命令
///
/// Windows 目标由插件以 `cmd.exe /C` 执行，Linux 命令一律失败；
/// Windows 侧走 PowerShell（强制 UTF-8 输出，避免中文控制台代码页乱码），
/// 其中 `CPU` 列为进程累计处理器时间（秒），非瞬时占比。
fn builtin_commands(is_windows: bool) -> [String; 5] {
    if is_windows {
        [
            powershell("$os=Get-CimInstance Win32_OperatingSystem; $t=$os.TotalVisibleMemorySize/1MB; $f=$os.FreePhysicalMemory/1MB; Write-Output ('Total: {0:N1} GB' -f $t); Write-Output ('Free:  {0:N1} GB' -f $f); Write-Output ('Used:  {0:P1}' -f (($t-$f)/$t))"),
            powershell("Get-WinEvent -LogName System -MaxEvents 50 | Select-Object TimeCreated,Id,LevelDisplayName,ProviderName | Format-Table -AutoSize"),
            powershell("Get-CimInstance Win32_LogicalDisk -Filter 'DriveType=3' | ForEach-Object { Write-Output ($_.DeviceID + ' Total: ' + [math]::Round($_.Size/1GB,1) + ' GB, Free: ' + [math]::Round($_.FreeSpace/1GB,1) + ' GB') }"),
            powershell("Get-Process | Sort-Object CPU -Descending | Select-Object -First 20 Name,Id,CPU,@{n='Mem(MB)';e={[math]::Round($_.WorkingSet64/1MB,1)}} | Format-Table -AutoSize"),
            "ping -n 3 8.8.8.8".to_string(),
        ]
    } else {
        [
            "free -h && echo '---' && cat /proc/meminfo | head -10".to_string(),
            "journalctl --no-pager -n 50 --since '30 min ago'".to_string(),
            "df -h && echo '---' && du -sh /var/log /tmp /home 2>/dev/null".to_string(),
            "ps aux --sort=-%cpu | head -20".to_string(),
            "ping -c 4 8.8.8.8 && echo '---' && ping -c 4 114.114.114.114".to_string(),
        ]
    }
}

/// 内置快捷操作定义（命令按目标系统选择）
fn builtin_actions(is_windows: bool) -> Vec<QuickAction> {
    let commands = builtin_commands(is_windows);
    BUILTIN_META
        .iter()
        .zip(commands)
        .map(|((id, name, icon, sort_order), command)| QuickAction {
            id: (*id).to_string(),
            name: (*name).to_string(),
            icon: Some((*icon).to_string()),
            command,
            builtin: true,
            sort_order: *sort_order,
        })
        .collect()
}

/// 诊断检查项（Linux 目标）
fn diagnose_commands() -> Vec<(&'static str, String)> {
    vec![
        ("系统信息", "uname -a && uptime".to_string()),
        (
            "CPU 使用",
            "top -bn1 | grep 'Cpu(s)' && echo '---' && cat /proc/loadavg".to_string(),
        ),
        ("内存使用", "free -h".to_string()),
        ("磁盘使用", "df -h".to_string()),
        ("网络连接", "ss -tlnp 2>/dev/null | head -20".to_string()),
        (
            "关键进程",
            "systemctl list-units --type=service --state=running --no-pager | head -20".to_string(),
        ),
    ]
}

/// 诊断检查项（Windows 目标）
///
/// 插件端以 `cmd.exe /C` 执行命令，上述 Linux 命令在 Windows 上必然失败，
/// 这里改用等价的 PowerShell 命令（`powershell()` 已强制 UTF-8 输出，
/// 避免中文控制台代码页经解码后出现乱码）。
fn diagnose_commands_windows() -> Vec<(&'static str, String)> {
    vec![
        (
            "系统信息",
            powershell("$os=Get-CimInstance Win32_OperatingSystem; Write-Output ('Host: ' + $env:COMPUTERNAME); Write-Output ('OS: ' + $os.Caption + ' ' + $os.Version); $u=(Get-Date) - $os.LastBootUpTime; Write-Output ('Uptime: {0}d {1}h {2}m' -f $u.Days,$u.Hours,$u.Minutes)"),
        ),
        (
            "CPU 使用",
            powershell("$c=Get-CimInstance Win32_Processor | Select-Object -First 1; Write-Output ('CPU: ' + $c.Name); Write-Output ('Load: ' + $c.LoadPercentage + '%')"),
        ),
        (
            "内存使用",
            powershell("$os=Get-CimInstance Win32_OperatingSystem; $t=$os.TotalVisibleMemorySize/1MB; $f=$os.FreePhysicalMemory/1MB; Write-Output ('Total: {0:N1} GB' -f $t); Write-Output ('Free:  {0:N1} GB' -f $f); Write-Output ('Used:  {0:P1}' -f (($t-$f)/$t))"),
        ),
        (
            "磁盘使用",
            powershell("Get-CimInstance Win32_LogicalDisk -Filter 'DriveType=3' | ForEach-Object { Write-Output ($_.DeviceID + ' Total: ' + [math]::Round($_.Size/1GB,1) + ' GB, Free: ' + [math]::Round($_.FreeSpace/1GB,1) + ' GB') }"),
        ),
        (
            "网络连接",
            powershell("Get-NetTCPConnection -State Listen | Sort-Object LocalPort | Select-Object -First 20 LocalAddress,LocalPort,OwningProcess | Format-Table -AutoSize"),
        ),
        (
            "关键进程",
            powershell("Get-Process | Sort-Object WorkingSet64 -Descending | Select-Object -First 20 Name,Id,@{n='Mem(MB)';e={[math]::Round($_.WorkingSet64/1MB,1)}} | Format-Table -AutoSize"),
        ),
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
    crate::commands::agent_config::upsert_agent_config(state, "opsQuickActions", &json).await
}

/// 查询全部快捷操作（内置 + 自定义，按 sort_order 排序）
///
/// 列表接口没有服务器上下文，内置操作返回通用（Linux）命令文案；
/// 实际执行由 `ops_quick_action_run` 按目标系统选择命令集。
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_quick_action_list(
    state: State<'_, AppState>,
) -> Result<Res<Vec<QuickAction>>, AppError> {
    let mut actions = builtin_actions(false);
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
    // 校验服务器存在
    let server = state
        .ops_server_mapper
        .get_by_id(&server_id)
        .await?
        .ok_or_else(|| AppError::NotFound("服务器不存在".into()))?;

    // 查找操作定义：内置操作按目标系统取对应命令集
    let is_windows = state
        .ssh_connection_pool
        .server_is_windows(&server_id, &server.distro)
        .await;
    let mut actions = builtin_actions(is_windows);
    let mut custom = load_custom_actions(&state).await?;
    actions.append(&mut custom);
    let action = actions
        .into_iter()
        .find(|a| a.id == action_id)
        .ok_or_else(|| AppError::NotFound("快捷操作不存在".into()))?;

    // 变量替换
    let command = action
        .command
        .replace("${host}", &server.host)
        .replace("${server_id}", &server.id)
        .replace("${server_name}", &server.name);

    // 执行
    let result = state
        .ssh_connection_pool
        .exec(&server_id, &command, None)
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
    let server = state
        .ops_server_mapper
        .get_by_id(&server_id)
        .await?
        .ok_or_else(|| AppError::NotFound("服务器不存在".into()))?;

    // 按目标系统选择命令集：Linux 命令在 Windows 目标上必然整体失败
    let is_windows = state
        .ssh_connection_pool
        .server_is_windows(&server_id, &server.distro)
        .await;
    let checks = if is_windows {
        diagnose_commands_windows()
    } else {
        diagnose_commands()
    };
    let mut results = Vec::with_capacity(checks.len());

    for (name, command) in checks {
        let result = state
            .ssh_connection_pool
            .exec(&server_id, &command, None)
            .await;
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
