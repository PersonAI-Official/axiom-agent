//! 文件备份管理器（远程运维备份专用）
//!
//! 远程文件被修改/删除前，将变更前后内容写入 `{data_dir}/back/{questId}/`，
//! 并维护 `backup-index.json` 索引，供运维备份工具与命令查询与恢复使用。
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

/// 备份索引条目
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
    /// 来源服务器 ID（远程文件备份；旧索引无此字段可正常反序列化）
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

/// 单个 quest 的文件备份管理器
///
/// 由运维共享依赖按会话构建，供远程文件写/删/替换前备份原文件。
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

    /// 记录一次远程文件变更（服务器运维模式 §4.6）
    ///
    /// 索引条目携带 `serverId` 标识来源服务器。
    /// `original_path` 为远程绝对路径（POSIX 语义），仅用于索引展示与扩展名提取。
    ///
    /// - `old`：变更前内容，新增文件传 `None`
    /// - `new`：变更后内容，删除文件传 `None`
    /// - `change_type`：[`CHANGE_ADDED`] / [`CHANGE_MODIFIED`] / [`CHANGE_DELETED`]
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

/// 备份条目列表返回上限（按 `lastBackupTime` 倒序截断最近 N 条）
pub const MAX_LIST_ENTRIES: usize = 100;

/// 单个 quest 的备份索引访问器
///
/// 供远程运维备份 handler 使用，封装索引读取、条目定位与版本内容读取。
pub struct BackupIndexReader {
    quest_dir: PathBuf,
}

impl BackupIndexReader {
    pub fn new(data_dir: &str, quest_id: &str) -> Self {
        Self {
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

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn read_content_missing_version_returns_none() {
        let dir = temp_data_dir();
        let data_dir = dir.to_string_lossy().to_string();
        let mgr = FileBackupManager::new(&data_dir, "quest1", "conv1").unwrap();
        mgr.backup_change_remote("/etc/a.txt", "srv-1", None, Some(b"v1"), CHANGE_ADDED)
            .unwrap();

        let reader = BackupIndexReader::new(&data_dir, "quest1");
        let entry = reader.read_index().pop().unwrap();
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
        mgr.backup_change_remote("/etc/a.txt", "srv-1", Some(b""), Some(b"v1"), CHANGE_MODIFIED)
            .unwrap();

        let reader = BackupIndexReader::new(&data_dir, "quest1");
        let entry = reader.read_index().pop().unwrap();
        assert_eq!(
            reader.read_content("conv1", &entry.file_uuid, "old"),
            Some(Vec::new())
        );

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
