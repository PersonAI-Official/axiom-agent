use std::collections::HashMap;
use std::sync::Arc;

use crab_chatagent::handler::{
    OpsBackupHandler, OpsRemoteBackupEntryVo, OpsRiskAssessVo,
};

use super::block_on_async;
use super::shared::OpsSharedDeps;
use super::utils::{
    backup_remote, confirmed_remote_content_write, target_is_windows, validate_remote_path_os,
    write_remote_content, OpsRiskVerdict,
};
use crate::config::file_backup::{
    BackupIndexEntry, BackupIndexReader, CHANGE_MODIFIED, MAX_LIST_ENTRIES,
};
use crate::config::os_commands::read_file;

// ─── backup（备份管理） ──────────────────────────────────────

pub struct TauriOpsBackupHandler {
    deps: Arc<OpsSharedDeps>,
}

impl TauriOpsBackupHandler {
    pub fn new(deps: Arc<OpsSharedDeps>) -> Self {
        Self { deps }
    }

    /// 扫描 {data_dir}/back/*/backup-index.json，收集全部远程备份条目
    fn scan_remote_entries(&self) -> Vec<(String, BackupIndexEntry)> {
        let back_root = self.deps.data_dir.join("back");
        let mut out = Vec::new();
        let dirs = match std::fs::read_dir(&back_root) {
            Ok(d) => d,
            Err(_) => return out,
        };
        for dir in dirs.flatten() {
            let path = dir.path();
            if !path.is_dir() {
                continue;
            }
            let quest_id = dir.file_name().to_string_lossy().to_string();
            let reader = BackupIndexReader::new(&self.deps.data_dir.to_string_lossy(), &quest_id);
            for entry in reader.read_index() {
                if entry.server_id.is_some() {
                    out.push((quest_id.clone(), entry));
                }
            }
        }
        out
    }

    fn find_remote_entry(&self, file_uuid: &str) -> Result<(String, BackupIndexEntry), String> {
        self.scan_remote_entries()
            .into_iter()
            .find(|(_, e)| e.file_uuid == file_uuid)
            .ok_or_else(|| format!("备份条目不存在: {file_uuid}"))
    }

    /// 恢复前置：版本校验 + 读取备份内容 + 恢复前再备份远程当前内容（保证可逆）。
    /// 返回 (服务器, 目标路径, 待写回内容, 工具命令名)
    fn prepare_restore(
        &self,
        file_uuid: &str,
        version: &str,
    ) -> Result<(crab_storage::OpsServerPo, String, Vec<u8>, String), String> {
        if version != "old" && version != "new" {
            return Err(format!("version 只能为 old / new: {version}"));
        }
        let (quest_id, entry) = self.find_remote_entry(file_uuid)?;
        let server_id = entry
            .server_id
            .clone()
            .ok_or_else(|| "该备份条目为本地备份，请走本地恢复流程".to_string())?;
        let po = self.deps.server_po(&server_id)?;
        let is_windows = target_is_windows(&self.deps, &server_id, &po.distro);

        let reader = BackupIndexReader::new(&self.deps.data_dir.to_string_lossy(), &quest_id);
        let content = reader
            .read_content(&entry.conversation_id, file_uuid, version)
            .ok_or_else(|| format!("备份版本内容不存在（变更类型 {} 无 {} 版本）", entry.change_type, version))?;
        if content.len() > 1024 * 1024 {
            return Err("备份内容超过 1MB，不允许自动恢复".to_string());
        }
        let path = entry.original_file_path.clone();
        validate_remote_path_os(&path, is_windows)?;

        // 恢复前先把远程当前内容再备份一次（拉取失败中止）
        let fetch = block_on_async(self.deps.ssh_pool.exec(
            &server_id,
            &read_file(&path, is_windows),
            None,
        ))?;
        let exists = fetch.exit_code == 0;
        if exists && fetch.stdout.len() > 1024 * 1024 {
            return Err("远程当前文件超过 1MB 备份上限，已中止恢复".to_string());
        }
        backup_remote(
            &self.deps,
            &path,
            &server_id,
            if exists {
                Some(fetch.stdout.as_bytes())
            } else {
                None
            },
            Some(&content),
            CHANGE_MODIFIED,
        )?;

        let tool_command = format!("remoteRestoreBackup {} ({})", path, version);
        Ok((po, path, content, tool_command))
    }

    /// 恢复操作的风险裁定（explanation 优先取 intent）；
    /// 判定串为语义化工具命令（与 enrich_start_args 预评估同串，命中判定缓存），
    /// base64 写回命令仅用于执行
    fn restore_verdict(&self, server_id: &str, tool_command: &str, intent: &str) -> OpsRiskVerdict {
        let judged = self.deps.judge_risk(&[server_id.to_string()], tool_command, intent);
        OpsRiskVerdict {
            level: judged.level.clone(),
            explanation: if intent.is_empty() {
                judged.explanation.clone()
            } else {
                intent.to_string()
            },
            impact: judged.impact.clone(),
        }
    }

    /// 页面直连恢复（阶段 7 `ops_backup_restore` 命令）：跳过对话确认流
    /// （页面按钮发起的恢复无人确认会 5 分钟超时失败），仍保留恢复前再备份与审计，
    /// 审计 confirmed_by 记 'user'
    pub fn restore_remote_backup_direct(
        &self,
        file_uuid: &str,
        version: &str,
        intent: &str,
    ) -> Result<(), String> {
        let (po, path, content, tool_command) = self.prepare_restore(file_uuid, version)?;
        let verdict = self.restore_verdict(&po.id, &tool_command, intent);
        let is_windows = target_is_windows(&self.deps, &po.id, &po.distro);
        write_remote_content(
            &self.deps,
            &po,
            is_windows,
            &tool_command,
            intent,
            &verdict,
            &path,
            &content,
            Some("user"),
        )
    }
}

impl OpsBackupHandler for TauriOpsBackupHandler {
    fn list_remote_backups(
        &self,
        server_id: Option<&str>,
        file_path: Option<&str>,
    ) -> Result<Vec<OpsRemoteBackupEntryVo>, String> {
        let servers = block_on_async(self.deps.ops_server_mapper.select_all()).unwrap_or_default();
        let name_map: HashMap<&str, &str> =
            servers.iter().map(|s| (s.id.as_str(), s.name.as_str())).collect();

        let file_path = file_path.map(|p| p.to_string()).filter(|p| !p.is_empty());
        let mut entries: Vec<OpsRemoteBackupEntryVo> = self
            .scan_remote_entries()
            .into_iter()
            .filter(|(_, e)| server_id.map_or(true, |s| e.server_id.as_deref() == Some(s)))
            .filter(|(_, e)| {
                file_path
                    .as_ref()
                    .map_or(true, |p| e.original_file_path.contains(p))
            })
            .map(|(_, e)| {
                let sid = e.server_id.clone().unwrap_or_default();
                OpsRemoteBackupEntryVo {
                    file_uuid: e.file_uuid,
                    server_id: sid.clone(),
                    server_name: name_map.get(sid.as_str()).map(|s| s.to_string()),
                    file_path: e.original_file_path,
                    change_type: e.change_type,
                    modify_count: e.modify_count,
                    first_backup_time: e.first_backup_time,
                    last_backup_time: e.last_backup_time,
                }
            })
            .collect();
        entries.sort_by(|a, b| b.last_backup_time.cmp(&a.last_backup_time));
        entries.truncate(MAX_LIST_ENTRIES);
        Ok(entries)
    }

    fn get_remote_backup_content(&self, file_uuid: &str, version: &str) -> Result<String, String> {
        if version != "old" && version != "new" {
            return Err(format!("version 只能为 old / new: {version}"));
        }
        let (quest_id, entry) = self.find_remote_entry(file_uuid)?;
        let reader = BackupIndexReader::new(&self.deps.data_dir.to_string_lossy(), &quest_id);
        let content = reader
            .read_content(&entry.conversation_id, file_uuid, version)
            .ok_or_else(|| format!("备份版本内容不存在（变更类型 {} 无 {} 版本）", entry.change_type, version))?;
        let text = String::from_utf8_lossy(&content);
        // 超过 200 行截断
        let lines: Vec<&str> = text.lines().collect();
        if lines.len() > 200 {
            Ok(format!("{}\n...[truncated]", lines[..200].join("\n")))
        } else {
            Ok(text.to_string())
        }
    }

    fn restore_remote_backup(
        &self,
        file_uuid: &str,
        version: &str,
        intent: &str,
    ) -> Result<(), String> {
        let (po, path, content, tool_command) = self.prepare_restore(file_uuid, version)?;
        // 绑定校验：恢复目标服务器必须在当前 quest 绑定的白名单内
        self.deps.authorize_server_id(&po.id)?;
        let verdict = self.restore_verdict(&po.id, &tool_command, intent);
        // 确认门（非交互流程命中阈值即拒）-> 写回 + 审计；
        // 交互式 agent 的确认由引擎权限卡承担
        let is_windows = target_is_windows(&self.deps, &po.id, &po.distro);
        confirmed_remote_content_write(
            &self.deps,
            &po,
            is_windows,
            &tool_command,
            intent,
            &verdict,
            &path,
            &content,
            "remoteRestoreBackup",
        )
    }

    fn assess_restore_risk(&self, file_uuid: &str, version: &str, intent: &str) -> OpsRiskAssessVo {
        // 与执行路径同一判定串：能解析到备份条目时按路径判定（remoteRestoreBackup <path> (<version>)），
        // 解析失败回退 uuid 语义串；判定失败本身不回退错误，judge_risk 内部已保守处理
        let (server_id, tool_command) = match self.find_remote_entry(file_uuid) {
            Ok((_, entry)) => {
                let sid = entry.server_id.clone().unwrap_or_default();
                (sid, format!("remoteRestoreBackup {} ({})", entry.original_file_path, version))
            }
            Err(_) => (String::new(), format!("remoteRestoreBackup {} {}", file_uuid, version)),
        };
        let server_ids = if server_id.is_empty() { Vec::new() } else { vec![server_id] };
        let v = self.deps.judge_risk(&server_ids, &tool_command, intent);
        OpsRiskAssessVo {
            level: v.level,
            explanation: v.explanation,
            impact: v.impact,
        }
    }
}