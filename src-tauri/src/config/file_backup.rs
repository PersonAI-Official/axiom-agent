//! 文件备份管理器
//!
//! 在文件被修改/删除前，将变更前后内容写入 `{data_dir}/back/{questId}/`，
//! 并维护 `backup-index.json` 索引，供 `commands/backup.rs` 查询与恢复使用。
//!
//! 备份文件命名：`{conversationId}-{fileUuid}-{old|new}{ext}`
//! - `old`：变更前内容（新增文件时无此文件）
//! - `new`：变更后内容（删除文件时无此文件）

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

pub const CHANGE_ADDED: &str = "added";
pub const CHANGE_MODIFIED: &str = "modified";
pub const CHANGE_DELETED: &str = "deleted";

/// 备份索引条目（字段与 `commands/backup.rs` 读取端保持一致）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupIndexEntry {
    pub conversation_id: String,
    pub file_uuid: String,
    pub original_file_path: String,
    pub file_extension: String,
    pub change_type: String,
    pub first_backup_time: String,
    #[serde(default)]
    pub last_backup_time: String,
    #[serde(default)]
    pub modify_count: u32,
    /// 来源服务器 ID（远程文件备份，本地备份为 None；旧索引无此字段可正常反序列化）
    #[serde(default)]
    pub server_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct BackupIndex {
    #[serde(default)]
    backups: Vec<BackupIndexEntry>,
}

fn index_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

/// 删除 quest 的备份目录
///
/// 删除 `{data_dir}/back/{quest_id}/` 整个目录，包括索引文件和所有版本文件。
/// 目录不存在时静默成功。
pub fn remove_quest_backup_dir(data_dir: &str, quest_id: &str) -> std::io::Result<()> {
    let quest_dir = Path::new(data_dir).join("back").join(quest_id);
    if quest_dir.exists() {
        std::fs::remove_dir_all(&quest_dir)?;
    }
    Ok(())
}

/// 单个 quest 的文件备份管理器
///
/// 由 `TauriHandlerContextBuilder` 按会话构建，注入本地工具执行处理器。
pub struct FileBackupManager {
    quest_dir: PathBuf,
    conversation_id: String,
}

impl FileBackupManager {
    /// 任一标识为空时不启用备份（返回 None）
    pub fn new(data_dir: &str, quest_id: &str, conversation_id: &str) -> Option<Self> {
        if data_dir.is_empty() || quest_id.is_empty() || conversation_id.is_empty() {
            return None;
        }
        Some(Self {
            quest_dir: Path::new(data_dir).join("back").join(quest_id),
            conversation_id: conversation_id.to_string(),
        })
    }

    /// 记录一次文件变更
    ///
    /// - `old`：变更前内容，新增文件传 `None`
    /// - `new`：变更后内容，删除文件传 `None`
    /// - `change_type`：[`CHANGE_ADDED`] / [`CHANGE_MODIFIED`] / [`CHANGE_DELETED`]
    pub fn backup_change(
        &self,
        original_path: &Path,
        old: Option<&[u8]>,
        new: Option<&[u8]>,
        change_type: &str,
    ) -> std::io::Result<()> {
        let ext = original_path
            .extension()
            .map(|e| e.to_string_lossy().to_string())
            .unwrap_or_default();
        self.backup_change_inner(
            &normalize_path_str(original_path),
            &ext,
            None,
            old,
            new,
            change_type,
        )
    }

    /// 记录一次远程文件变更（服务器运维模式 §4.6）
    ///
    /// 与 [`Self::backup_change`] 行为一致，索引条目额外携带 `serverId` 标识来源服务器。
    /// `original_path` 为远程绝对路径（POSIX 语义），仅用于索引展示与扩展名提取。
    pub fn backup_change_remote(
        &self,
        original_path: &str,
        server_id: &str,
        old: Option<&[u8]>,
        new: Option<&[u8]>,
        change_type: &str,
    ) -> std::io::Result<()> {
        let ext = Path::new(original_path)
            .extension()
            .map(|e| e.to_string_lossy().to_string())
            .unwrap_or_default();
        self.backup_change_inner(
            original_path,
            &ext,
            Some(server_id.to_string()),
            old,
            new,
            change_type,
        )
    }

    fn backup_change_inner(
        &self,
        path_str: &str,
        ext: &str,
        server_id: Option<String>,
        old: Option<&[u8]>,
        new: Option<&[u8]>,
        change_type: &str,
    ) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.quest_dir)?;

        let file_uuid = uuid::Uuid::new_v4().to_string().replace('-', "");
        let suffix = if ext.is_empty() {
            String::new()
        } else {
            format!(".{}", ext)
        };

        if let Some(content) = old {
            std::fs::write(
                self.quest_dir.join(format!(
                    "{}-{}-old{}",
                    self.conversation_id, file_uuid, suffix
                )),
                content,
            )?;
        }
        if let Some(content) = new {
            std::fs::write(
                self.quest_dir.join(format!(
                    "{}-{}-new{}",
                    self.conversation_id, file_uuid, suffix
                )),
                content,
            )?;
        }

        let now = chrono::Local::now().to_rfc3339();

        let _guard = index_lock().lock().unwrap();
        let index_path = self.quest_dir.join("backup-index.json");
        let mut index = std::fs::read_to_string(&index_path)
            .ok()
            .and_then(|c| serde_json::from_str::<BackupIndex>(&c).ok())
            .unwrap_or_default();

        // 累计修改次数与首次备份时间按「路径 + 来源服务器」分组统计
        let first_backup_time = index
            .backups
            .iter()
            .filter(|e| {
                e.original_file_path == path_str
                    && e.server_id == server_id
                    && !e.first_backup_time.is_empty()
            })
            .map(|e| e.first_backup_time.clone())
            .min()
            .unwrap_or_else(|| now.clone());
        let modify_count = index
            .backups
            .iter()
            .filter(|e| e.original_file_path == path_str && e.server_id == server_id)
            .count() as u32
            + 1;

        index.backups.push(BackupIndexEntry {
            conversation_id: self.conversation_id.clone(),
            file_uuid,
            original_file_path: path_str.to_string(),
            file_extension: ext.to_string(),
            change_type: change_type.to_string(),
            first_backup_time,
            last_backup_time: now,
            modify_count,
            server_id,
        });

        let json = serde_json::to_string_pretty(&index)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        std::fs::write(&index_path, json)
    }
}

/// `list_entries` 返回的条目数上限（按 `lastBackupTime` 倒序截断最近 N 条）
pub const MAX_LIST_ENTRIES: usize = 100;

/// 单个 quest 的备份索引访问器
///
/// 供 `commands/backup.rs` 的 Tauri 命令与智能体 `FileBackupHandler` 共用，
/// 封装索引读取、条目定位、版本内容读取与恢复写回。
pub struct BackupIndexReader {
    data_dir: String,
    quest_id: String,
    quest_dir: PathBuf,
}

impl BackupIndexReader {
    pub fn new(data_dir: &str, quest_id: &str) -> Self {
        Self {
            data_dir: data_dir.to_string(),
            quest_id: quest_id.to_string(),
            quest_dir: Path::new(data_dir).join("back").join(quest_id),
        }
    }

    /// 读取索引全部条目；索引不存在或损坏时返回空
    pub fn read_index(&self) -> Vec<BackupIndexEntry> {
        std::fs::read_to_string(self.quest_dir.join("backup-index.json"))
            .ok()
            .and_then(|c| serde_json::from_str::<BackupIndex>(&c).ok())
            .map(|i| i.backups)
            .unwrap_or_default()
    }

    /// 列出备份条目
    ///
    /// - `conversation_id` 为 None 时聚合 quest 下所有会话
    /// - `file_path` 非空时按 `originalFilePath` 子串过滤
    /// - 结果按 `lastBackupTime` 倒序，最多返回最近 [`MAX_LIST_ENTRIES`] 条
    pub fn list_entries(
        &self,
        conversation_id: Option<&str>,
        file_path: Option<&str>,
    ) -> Vec<BackupIndexEntry> {
        let file_path = file_path.filter(|p| !p.is_empty());
        let mut entries: Vec<BackupIndexEntry> = self
            .read_index()
            .into_iter()
            .filter(|e| conversation_id.map_or(true, |c| e.conversation_id == c))
            .filter(|e| file_path.map_or(true, |p| e.original_file_path.contains(p)))
            .collect();
        entries.sort_by(|a, b| b.last_backup_time.cmp(&a.last_backup_time));
        entries.truncate(MAX_LIST_ENTRIES);
        entries
    }

    /// 按 (conversationId, fileUuid) 定位单条
    pub fn find_entry(&self, conversation_id: &str, file_uuid: &str) -> Option<BackupIndexEntry> {
        self.read_index()
            .into_iter()
            .find(|e| e.conversation_id == conversation_id && e.file_uuid == file_uuid)
    }

    /// 读取版本内容（old=变更前，new=变更后）；条目或版本文件不存在返回 None
    pub fn read_content(&self, conversation_id: &str, file_uuid: &str, version: &str) -> Option<Vec<u8>> {
        let entry = self.find_entry(conversation_id, file_uuid)?;
        let suffix = ext_suffix(&entry.file_extension);
        std::fs::read(self.quest_dir.join(format!(
            "{}-{}-{}{}",
            conversation_id, file_uuid, version, suffix
        )))
        .ok()
    }

    /// 将指定版本写回 `originalFilePath`
    ///
    /// 恢复前通过 [`FileBackupManager`] 对当前磁盘内容做一次备份（保证恢复可逆），
    /// 并在写回前做 workspace 前缀校验兜底（索引可能被篡改/损坏）。
    /// `workspace` 为空时跳过校验。
    pub fn restore(
        &self,
        conversation_id: &str,
        file_uuid: &str,
        version: &str,
        workspace: &str,
    ) -> std::io::Result<()> {
        let entry = self.find_entry(conversation_id, file_uuid).ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "备份条目不存在")
        })?;
        let content = self.read_content(conversation_id, file_uuid, version).ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "备份版本文件不存在")
        })?;
        let content = String::from_utf8(content).map_err(|_| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, "备份内容不是有效 UTF-8，无法恢复")
        })?;

        let original_path = Path::new(&entry.original_file_path);
        if !workspace.is_empty() {
            ensure_in_workspace(original_path, workspace)?;
        }

        if let Ok(current) = std::fs::read(original_path) {
            if let Some(mgr) = FileBackupManager::new(&self.data_dir, &self.quest_id, conversation_id) {
                if let Err(e) = mgr.backup_change(
                    original_path,
                    Some(&current),
                    Some(content.as_bytes()),
                    CHANGE_MODIFIED,
                ) {
                    tracing::warn!("[backup] 恢复前备份失败 {}: {}", entry.original_file_path, e);
                }
            }
        }

        if let Some(parent) = original_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        std::fs::write(original_path, &content)
    }
}

/// 规范化路径字符串：去掉 Windows `canonicalize` 产生的 `\\?\` 前缀，
/// 保证索引中同一文件路径写法一致（写入走原始路径，删除走 canonicalize 后的路径）
pub fn normalize_path_str(path: &Path) -> String {
    let s = path.to_string_lossy().to_string();
    #[cfg(windows)]
    {
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{}", rest);
        }
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            return rest.to_string();
        }
    }
    s
}

/// 由文件扩展名推出备份文件名后缀（含点）
fn ext_suffix(file_extension: &str) -> String {
    if file_extension.is_empty() {
        String::new()
    } else if file_extension.starts_with('.') {
        file_extension.to_string()
    } else {
        format!(".{}", file_extension)
    }
}

/// 校验目标路径位于 workspace 内（目标文件允许尚不存在），不在则拒绝写回
fn ensure_in_workspace(path: &Path, workspace: &str) -> std::io::Result<()> {
    let ws = std::fs::canonicalize(workspace).map_err(|e| {
        std::io::Error::new(std::io::ErrorKind::NotFound, format!("工作空间不可访问: {}", e))
    })?;
    let mut ancestor = Some(path);
    while let Some(p) = ancestor {
        if p.exists() {
            let canon = std::fs::canonicalize(p)?;
            if !canon.starts_with(&ws) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!("目标路径不在工作空间内，禁止恢复: {}", path.display()),
                ));
            }
            return Ok(());
        }
        ancestor = p.parent();
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        format!("无法确定目标路径位置: {}", path.display()),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_change_writes_files_and_index() {
        let dir = std::env::temp_dir().join(format!("backup-test-{}", uuid::Uuid::new_v4()));
        let data_dir = dir.to_string_lossy().to_string();
        let mgr = FileBackupManager::new(&data_dir, "quest1", "conv1").unwrap();

        let target = Path::new("C:/workspace/src/main.rs");
        mgr.backup_change(target, Some(b"old-content"), Some(b"new-content"), CHANGE_MODIFIED)
            .unwrap();

        let quest_dir = dir.join("back").join("quest1");
        let entries: Vec<_> = std::fs::read_dir(&quest_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert!(entries.iter().any(|n| n.ends_with("-old.rs")));
        assert!(entries.iter().any(|n| n.ends_with("-new.rs")));
        assert!(entries.iter().any(|n| n == "backup-index.json"));

        let old_file = entries.iter().find(|n| n.ends_with("-old.rs")).unwrap();
        assert_eq!(
            std::fs::read(quest_dir.join(old_file)).unwrap(),
            b"old-content"
        );

        let index: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(quest_dir.join("backup-index.json")).unwrap(),
        )
        .unwrap();
        let entry = &index["backups"][0];
        assert_eq!(entry["conversationId"], "conv1");
        assert_eq!(entry["originalFilePath"], "C:/workspace/src/main.rs");
        assert_eq!(entry["fileExtension"], "rs");
        assert_eq!(entry["changeType"], "modified");
        assert_eq!(entry["modifyCount"], 1);

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn backup_change_tracks_modify_count() {
        let dir = std::env::temp_dir().join(format!("backup-test-{}", uuid::Uuid::new_v4()));
        let data_dir = dir.to_string_lossy().to_string();
        let mgr = FileBackupManager::new(&data_dir, "quest1", "conv1").unwrap();

        let target = Path::new("/tmp/a.txt");
        mgr.backup_change(target, None, Some(b"v1"), CHANGE_ADDED).unwrap();
        mgr.backup_change(target, Some(b"v1"), Some(b"v2"), CHANGE_MODIFIED)
            .unwrap();

        let index: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(dir.join("back/quest1/backup-index.json")).unwrap(),
        )
        .unwrap();
        let backups = index["backups"].as_array().unwrap();
        assert_eq!(backups.len(), 2);
        assert_eq!(backups[0]["modifyCount"], 1);
        assert_eq!(backups[1]["modifyCount"], 2);
        assert_eq!(
            backups[0]["firstBackupTime"],
            backups[1]["firstBackupTime"]
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn disabled_when_any_id_empty() {
        assert!(FileBackupManager::new("", "q", "c").is_none());
        assert!(FileBackupManager::new("d", "", "c").is_none());
        assert!(FileBackupManager::new("d", "q", "").is_none());
    }

    // ─── BackupIndexReader ────────────────────────────────────

    fn temp_data_dir() -> PathBuf {
        std::env::temp_dir().join(format!("backup-reader-test-{}", uuid::Uuid::new_v4()))
    }

    fn make_entry(conversation_id: &str, file_uuid: &str, path: &str, last_backup_time: &str) -> BackupIndexEntry {
        BackupIndexEntry {
            conversation_id: conversation_id.to_string(),
            file_uuid: file_uuid.to_string(),
            original_file_path: path.to_string(),
            file_extension: "txt".to_string(),
            change_type: CHANGE_MODIFIED.to_string(),
            first_backup_time: last_backup_time.to_string(),
            last_backup_time: last_backup_time.to_string(),
            modify_count: 1,
            server_id: None,
        }
    }

    fn write_index(quest_dir: &Path, entries: Vec<BackupIndexEntry>) {
        std::fs::create_dir_all(quest_dir).unwrap();
        let index = BackupIndex { backups: entries };
        std::fs::write(
            quest_dir.join("backup-index.json"),
            serde_json::to_string_pretty(&index).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn list_entries_empty_index_returns_empty() {
        let dir = temp_data_dir();
        let reader = BackupIndexReader::new(&dir.to_string_lossy(), "quest1");
        assert!(reader.list_entries(None, None).is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn list_entries_filters_by_conversation_and_path() {
        let dir = temp_data_dir();
        let data_dir = dir.to_string_lossy().to_string();
        let quest_dir = dir.join("back").join("quest1");
        write_index(
            &quest_dir,
            vec![
                make_entry("conv1", "u1", "C:/ws/src/a.rs", "2026-07-20T10:00:00+08:00"),
                make_entry("conv2", "u2", "C:/ws/src/b.rs", "2026-07-20T11:00:00+08:00"),
                make_entry("conv1", "u3", "C:/ws/docs/readme.md", "2026-07-20T12:00:00+08:00"),
            ],
        );

        let reader = BackupIndexReader::new(&data_dir, "quest1");
        assert_eq!(reader.list_entries(None, None).len(), 3);
        assert_eq!(reader.list_entries(Some("conv1"), None).len(), 2);
        assert_eq!(reader.list_entries(Some("conv2"), None).len(), 1);

        let filtered = reader.list_entries(None, Some("src/"));
        assert_eq!(filtered.len(), 2);
        assert!(filtered.iter().all(|e| e.original_file_path.contains("src/")));

        let both = reader.list_entries(Some("conv1"), Some("readme"));
        assert_eq!(both.len(), 1);
        assert_eq!(both[0].file_uuid, "u3");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn list_entries_sorted_desc_and_truncated_to_100() {
        let dir = temp_data_dir();
        let data_dir = dir.to_string_lossy().to_string();
        let quest_dir = dir.join("back").join("quest1");
        let entries: Vec<BackupIndexEntry> = (0..105)
            .map(|i| {
                make_entry(
                    "conv1",
                    &format!("u{:03}", i),
                    &format!("C:/ws/f{:03}.txt", i),
                    &format!("2026-07-20T10:{:02}:{:02}+08:00", i / 60, i % 60),
                )
            })
            .collect();
        write_index(&quest_dir, entries);

        let reader = BackupIndexReader::new(&data_dir, "quest1");
        let listed = reader.list_entries(None, None);
        assert_eq!(listed.len(), MAX_LIST_ENTRIES);
        assert_eq!(listed[0].file_uuid, "u104");
        assert_eq!(listed[99].file_uuid, "u005");
        assert!(listed
            .windows(2)
            .all(|w| w[0].last_backup_time >= w[1].last_backup_time));

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn read_content_missing_version_returns_none() {
        let dir = temp_data_dir();
        let data_dir = dir.to_string_lossy().to_string();
        let mgr = FileBackupManager::new(&data_dir, "quest1", "conv1").unwrap();
        mgr.backup_change(Path::new("C:/ws/a.txt"), None, Some(b"v1"), CHANGE_ADDED)
            .unwrap();

        let reader = BackupIndexReader::new(&data_dir, "quest1");
        let entry = reader.list_entries(None, None).pop().unwrap();
        assert!(reader.read_content("conv1", &entry.file_uuid, "old").is_none());
        assert_eq!(
            reader.read_content("conv1", &entry.file_uuid, "new").unwrap(),
            b"v1"
        );
        assert!(reader.read_content("conv1", "no-such-uuid", "new").is_none());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn read_content_empty_content_returns_some() {
        let dir = temp_data_dir();
        let data_dir = dir.to_string_lossy().to_string();
        let mgr = FileBackupManager::new(&data_dir, "quest1", "conv1").unwrap();
        mgr.backup_change(Path::new("C:/ws/a.txt"), Some(b""), Some(b"v1"), CHANGE_MODIFIED)
            .unwrap();

        let reader = BackupIndexReader::new(&data_dir, "quest1");
        let entry = reader.list_entries(None, None).pop().unwrap();
        assert_eq!(
            reader.read_content("conv1", &entry.file_uuid, "old"),
            Some(Vec::new())
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn restore_writes_back_and_backs_up_current() {
        let dir = temp_data_dir();
        let data_dir = dir.to_string_lossy().to_string();
        let ws = dir.join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        let target = ws.join("a.txt");
        std::fs::write(&target, "current").unwrap();

        let mgr = FileBackupManager::new(&data_dir, "quest1", "conv1").unwrap();
        mgr.backup_change(&target, Some(b"old-content"), Some(b"new-content"), CHANGE_MODIFIED)
            .unwrap();

        let reader = BackupIndexReader::new(&data_dir, "quest1");
        let entry = reader.list_entries(None, None).pop().unwrap();
        reader
            .restore("conv1", &entry.file_uuid, "old", &ws.to_string_lossy())
            .unwrap();

        assert_eq!(std::fs::read_to_string(&target).unwrap(), "old-content");

        let index = reader.read_index();
        assert_eq!(index.len(), 2);
        let last = &index[1];
        assert_eq!(last.change_type, CHANGE_MODIFIED);
        assert_eq!(last.modify_count, 2);
        assert_eq!(
            reader.read_content("conv1", &last.file_uuid, "old").unwrap(),
            b"current"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn restore_rejects_path_outside_workspace() {
        let dir = temp_data_dir();
        let data_dir = dir.to_string_lossy().to_string();
        let ws = dir.join("ws");
        std::fs::create_dir_all(&ws).unwrap();
        let outside = dir.join("outside.txt");
        std::fs::write(&outside, "keep-me").unwrap();

        let mgr = FileBackupManager::new(&data_dir, "quest1", "conv1").unwrap();
        mgr.backup_change(&outside, Some(b"old"), Some(b"new"), CHANGE_MODIFIED)
            .unwrap();

        let reader = BackupIndexReader::new(&data_dir, "quest1");
        let entry = reader.list_entries(None, None).pop().unwrap();
        let err = reader
            .restore("conv1", &entry.file_uuid, "old", &ws.to_string_lossy())
            .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "keep-me");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn remove_quest_backup_dir_deletes_directory() {
        let dir = std::env::temp_dir().join(format!("backup-test-{}", uuid::Uuid::new_v4()));
        let data_dir = dir.to_string_lossy().to_string();
        
        // 创建备份
        let mgr = FileBackupManager::new(&data_dir, "quest1", "conv1").unwrap();
        let target = Path::new("C:/workspace/a.txt");
        mgr.backup_change(target, None, Some(b"v1"), CHANGE_ADDED).unwrap();
        
        let quest_dir = dir.join("back").join("quest1");
        assert!(quest_dir.exists());
        
        // 删除备份目录
        remove_quest_backup_dir(&data_dir, "quest1").unwrap();
        assert!(!quest_dir.exists());
        
        // 删除不存在的目录应静默成功
        remove_quest_backup_dir(&data_dir, "nonexistent").unwrap();
        
        std::fs::remove_dir_all(&dir).ok();
    }

    // ─── 远程备份（serverId 扩展） ────────────────────────────

    #[test]
    fn backup_change_remote_writes_server_id() {
        let dir = std::env::temp_dir().join(format!("backup-test-{}", uuid::Uuid::new_v4()));
        let data_dir = dir.to_string_lossy().to_string();
        let mgr = FileBackupManager::new(&data_dir, "ops", "ops-remote").unwrap();

        mgr.backup_change_remote(
            "/etc/nginx/nginx.conf",
            "srv-1",
            Some(b"old-conf"),
            Some(b"new-conf"),
            CHANGE_MODIFIED,
        )
        .unwrap();

        let quest_dir = dir.join("back").join("ops");
        let index: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(quest_dir.join("backup-index.json")).unwrap(),
        )
        .unwrap();
        let entry = &index["backups"][0];
        assert_eq!(entry["serverId"], "srv-1");
        assert_eq!(entry["originalFilePath"], "/etc/nginx/nginx.conf");
        assert_eq!(entry["fileExtension"], "conf");
        assert_eq!(entry["changeType"], "modified");

        let reader = BackupIndexReader::new(&data_dir, "ops");
        let listed = reader.read_index();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].server_id.as_deref(), Some("srv-1"));
        assert_eq!(
            reader.read_content("ops-remote", &listed[0].file_uuid, "old").unwrap(),
            b"old-conf"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn backup_change_remote_modify_count_groups_by_server() {
        let dir = std::env::temp_dir().join(format!("backup-test-{}", uuid::Uuid::new_v4()));
        let data_dir = dir.to_string_lossy().to_string();
        let mgr = FileBackupManager::new(&data_dir, "ops", "ops-remote").unwrap();

        // 同一路径在两台服务器上分别备份，modifyCount 互不影响
        mgr.backup_change_remote("/etc/app.conf", "srv-1", Some(b"a"), Some(b"b"), CHANGE_MODIFIED)
            .unwrap();
        mgr.backup_change_remote("/etc/app.conf", "srv-2", Some(b"c"), Some(b"d"), CHANGE_MODIFIED)
            .unwrap();
        mgr.backup_change_remote("/etc/app.conf", "srv-1", Some(b"b"), Some(b"e"), CHANGE_MODIFIED)
            .unwrap();

        let reader = BackupIndexReader::new(&data_dir, "ops");
        let entries = reader.read_index();
        let count_of = |srv: &str| {
            entries
                .iter()
                .filter(|e| e.server_id.as_deref() == Some(srv))
                .map(|e| e.modify_count)
                .max()
                .unwrap()
        };
        assert_eq!(count_of("srv-1"), 2);
        assert_eq!(count_of("srv-2"), 1);

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn legacy_index_without_server_id_deserializes() {
        // 旧版本索引文件无 serverId 字段，必须能正常反序列化且 server_id 为 None
        let legacy = r#"{
            "backups": [
                {
                    "conversationId": "conv1",
                    "fileUuid": "u1",
                    "originalFilePath": "C:/ws/a.txt",
                    "fileExtension": "txt",
                    "changeType": "modified",
                    "firstBackupTime": "2026-07-20T10:00:00+08:00",
                    "lastBackupTime": "2026-07-20T10:00:00+08:00",
                    "modifyCount": 1
                }
            ]
        }"#;
        let index: BackupIndex = serde_json::from_str(legacy).unwrap();
        assert_eq!(index.backups.len(), 1);
        assert!(index.backups[0].server_id.is_none());
    }
}
