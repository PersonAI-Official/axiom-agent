//! 配置文件版本控制 Tauri 命令 — Sprint 3 任务 3.1
//!
//! - file_snapshot：为指定文件创建版本快照（前端传入当前内容）
//! - file_history：查询文件版本历史
//! - file_version_content：取某版本文件内容
//! - file_diff：对比两个版本，返回 unified diff
//! - file_rollback：回滚到指定版本（生成新版本记录）
//!
//! 设计说明：远程文件读写经现有 ops_file 工具链完成；版本控制层只负责
//! 快照/版本元数据存储与 diff 计算，由前端在编辑前后调用 snapshot 完成版本归档。

use serde::{Deserialize, Serialize};
use tauri::State;

use base64::Engine as _;

use crab_chatagent::handler::ops::OpsRemoteDirEntryVo;

use crate::config::AppState;
use crate::error::{AppError, Res};

/// 每文件默认保留版本数
const DEFAULT_KEEP_VERSIONS: i64 = 20;
/// 大文件自动快照阈值（1MB）
const AUTO_SNAPSHOT_MAX_BYTES: usize = 1024 * 1024;

// ─── 请求 DTO ────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileSnapshotRequest {
    pub server_id: String,
    pub file_path: String,
    /// 文件内容（Base64 编码，避免二进制传输问题）
    pub content_base64: String,
    /// 版本备注
    pub message: Option<String>,
    /// 操作人
    pub created_by: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDiffRequest {
    pub server_id: String,
    pub file_path: String,
    pub version_a: i64,
    pub version_b: i64,
}

// ─── 响应 DTO ────────────────────────────────────────────────

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileVersionVo {
    pub id: String,
    pub server_id: String,
    pub file_path: String,
    pub version: i64,
    pub snapshot_id: String,
    pub size: i64,
    pub checksum: String,
    pub message: String,
    pub created_by: String,
    pub created_at: Option<String>,
}

impl From<crab_storage::OpsFileVersionPo> for FileVersionVo {
    fn from(po: crab_storage::OpsFileVersionPo) -> Self {
        Self {
            id: po.id,
            server_id: po.server_id,
            file_path: po.file_path,
            version: po.version,
            snapshot_id: po.snapshot_id,
            size: po.size,
            checksum: po.checksum,
            message: po.message,
            created_by: po.created_by,
            created_at: po.created_at,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDiffResult {
    pub version_a: i64,
    pub version_b: i64,
    /// unified diff 文本
    pub diff: String,
    pub changed: bool,
}

// ─── 命令 ────────────────────────────────────────────────────

/// 创建文件版本快照（前端在编辑前后调用，归档当前内容）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_file_snapshot(
    state: State<'_, AppState>,
    req: FileSnapshotRequest,
) -> Result<Res<FileVersionVo>, AppError> {
    let content = base64_decode(&req.content_base64)?;
    if content.len() > AUTO_SNAPSHOT_MAX_BYTES {
        return Err(AppError::Business(format!(
            "文件超过 {}KB 自动快照上限，请手动触发",
            AUTO_SNAPSHOT_MAX_BYTES / 1024
        )));
    }
    let version_no = state
        .ops_file_version_mapper
        .max_version(&req.server_id, &req.file_path)
        .await?
        + 1;
    let snapshot_id = uuid::Uuid::new_v4().to_string();
    let checksum = sha256_hex(&content);
    let snapshot = crab_storage::OpsFileSnapshotPo {
        id: snapshot_id.clone(),
        server_id: req.server_id.clone(),
        file_path: req.file_path.clone(),
        content: content.clone(),
        size: content.len() as i64,
        checksum: checksum.clone(),
        created_at: None,
    };
    state.ops_file_snapshot_mapper.insert(&snapshot).await?;
    let version = crab_storage::OpsFileVersionPo {
        id: uuid::Uuid::new_v4().to_string(),
        server_id: req.server_id.clone(),
        file_path: req.file_path.clone(),
        version: version_no,
        snapshot_id,
        size: content.len() as i64,
        checksum,
        message: req.message.unwrap_or_default(),
        created_by: req.created_by.unwrap_or_else(|| "system".to_string()),
        created_at: None,
    };
    state.ops_file_version_mapper.insert(&version).await?;

    // 保留策略：超量清理最旧版本
    let _ = state
        .ops_file_version_mapper
        .delete_old_versions(&req.server_id, &req.file_path, DEFAULT_KEEP_VERSIONS)
        .await;

    Ok(Res::ok(version.into()))
}

/// 查询文件版本历史（按版本号倒序）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_file_history(
    state: State<'_, AppState>,
    server_id: String,
    file_path: String,
    limit: Option<i64>,
) -> Result<Res<Vec<FileVersionVo>>, AppError> {
    let rows = state
        .ops_file_version_mapper
        .select_history(&server_id, &file_path, limit.unwrap_or(50))
        .await?;
    Ok(Res::ok(rows.into_iter().map(Into::into).collect()))
}

/// 取某版本文件内容（Base64 返回）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_file_version_content(
    state: State<'_, AppState>,
    version_id: String,
) -> Result<Res<String>, AppError> {
    let version = state
        .ops_file_version_mapper
        .get_by_id(&version_id)
        .await?
        .ok_or_else(|| AppError::NotFound("版本不存在".into()))?;
    let snapshot = state
        .ops_file_snapshot_mapper
        .get_by_id(&version.snapshot_id)
        .await?
        .ok_or_else(|| AppError::NotFound("快照不存在".into()))?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&snapshot.content);
    Ok(Res::ok(b64))
}

/// 对比两个版本，返回 unified diff
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_file_diff(
    state: State<'_, AppState>,
    req: FileDiffRequest,
) -> Result<Res<FileDiffResult>, AppError> {
    let history = state
        .ops_file_version_mapper
        .select_history(&req.server_id, &req.file_path, 1000)
        .await?;
    let snap_a = find_snapshot_content(&state, &history, req.version_a).await?;
    let snap_b = find_snapshot_content(&state, &history, req.version_b).await?;
    let diff = unified_diff(&snap_a, &snap_b, &req.file_path);
    let changed = diff.lines().any(|l| l.starts_with('+') || l.starts_with('-'));
    Ok(Res::ok(FileDiffResult {
        version_a: req.version_a,
        version_b: req.version_b,
        diff,
        changed,
    }))
}

/// 回滚到指定版本：取旧版本内容作为新版本归档（前端拿到内容后写回远程）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_file_rollback(
    state: State<'_, AppState>,
    version_id: String,
    message: Option<String>,
) -> Result<Res<FileVersionVo>, AppError> {
    let target = state
        .ops_file_version_mapper
        .get_by_id(&version_id)
        .await?
        .ok_or_else(|| AppError::NotFound("目标版本不存在".into()))?;
    let snapshot = state
        .ops_file_snapshot_mapper
        .get_by_id(&target.snapshot_id)
        .await?
        .ok_or_else(|| AppError::NotFound("快照不存在".into()))?;
    // 以目标版本内容创建新版本（非覆盖，便于追溯回滚动作）
    let version_no = state
        .ops_file_version_mapper
        .max_version(&target.server_id, &target.file_path)
        .await?
        + 1;
    let new_snapshot_id = uuid::Uuid::new_v4().to_string();
    let new_snapshot = crab_storage::OpsFileSnapshotPo {
        id: new_snapshot_id.clone(),
        server_id: target.server_id.clone(),
        file_path: target.file_path.clone(),
        content: snapshot.content.clone(),
        size: snapshot.size,
        checksum: snapshot.checksum.clone(),
        created_at: None,
    };
    state.ops_file_snapshot_mapper.insert(&new_snapshot).await?;
    let msg = message.unwrap_or_else(|| format!("回滚至版本 {}", target.version));
    let version = crab_storage::OpsFileVersionPo {
        id: uuid::Uuid::new_v4().to_string(),
        server_id: target.server_id.clone(),
        file_path: target.file_path.clone(),
        version: version_no,
        snapshot_id: new_snapshot_id,
        size: snapshot.size,
        checksum: snapshot.checksum,
        message: msg,
        created_by: "system".to_string(),
        created_at: None,
    };
    state.ops_file_version_mapper.insert(&version).await?;
    Ok(Res::ok(version.into()))
}

/// 列出远程服务器目录内容（供前端文件路径下拉选择懒加载）
#[tauri::command(rename_all = "camelCase")]
pub async fn ops_list_remote_dir(
    state: State<'_, AppState>,
    server_id: String,
    path: String,
) -> Result<Res<Vec<OpsRemoteDirEntryVo>>, AppError> {
    let handler = state.ops_handlers.file_handler();
    let entries = handler
        .list_remote_dir(&server_id, &path)
        .map_err(AppError::Business)?;
    Ok(Res::ok(entries))
}

// ─── 辅助函数 ────────────────────────────────────────────────

async fn find_snapshot_content(
    state: &State<'_, AppState>,
    history: &[crab_storage::OpsFileVersionPo],
    version: i64,
) -> Result<Vec<u8>, AppError> {
    let v = history
        .iter()
        .find(|v| v.version == version)
        .ok_or_else(|| AppError::NotFound(format!("版本 {} 不存在", version)))?;
    let snap = state
        .ops_file_snapshot_mapper
        .get_by_id(&v.snapshot_id)
        .await?
        .ok_or_else(|| AppError::NotFound("快照不存在".into()))?;
    Ok(snap.content)
}

fn base64_decode(s: &str) -> Result<Vec<u8>, AppError> {
    base64::engine::general_purpose::STANDARD
        .decode(s.as_bytes())
        .map_err(|e| AppError::Business(format!("Base64 解码失败: {e}")))
}

fn sha256_hex(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(data);
    let hash = hasher.finalize();
    hash.iter().map(|b| format!("{:02x}", b)).collect::<String>()
}

/// 简易 unified diff：基于 LCS 行级对比
fn unified_diff(a: &[u8], b: &[u8], path: &str) -> String {
    let a_text = String::from_utf8_lossy(a);
    let b_text = String::from_utf8_lossy(b);
    let a_lines: Vec<&str> = a_text.lines().collect();
    let b_lines: Vec<&str> = b_text.lines().collect();
    let mut out = String::new();
    out.push_str(&format!("--- a/{}\n", path));
    out.push_str(&format!("+++ b/{}\n", path));
    let lcs = lcs_table(&a_lines, &b_lines);
    let (mut i, mut j) = (0usize, 0usize);
    while i < a_lines.len() || j < b_lines.len() {
        if i < a_lines.len() && j < b_lines.len() && a_lines[i] == b_lines[j] {
            i += 1;
            j += 1;
        } else if j < b_lines.len() && (i >= a_lines.len() || lcs[i + 1][j] < lcs[i][j + 1]) {
            out.push_str(&format!("+{}\n", b_lines[j]));
            j += 1;
        } else if i < a_lines.len() {
            out.push_str(&format!("-{}\n", a_lines[i]));
            i += 1;
        }
    }
    out
}

fn lcs_table(a: &[&str], b: &[&str]) -> Vec<Vec<usize>> {
    let (m, n) = (a.len(), b.len());
    let mut dp = vec![vec![0usize; n + 1]; m + 1];
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            dp[i][j] = if a[i] == b[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }
    dp
}
