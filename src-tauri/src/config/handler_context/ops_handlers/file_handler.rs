use std::sync::Arc;

use crab_chatagent::handler::{
    OpsFileHandler, OpsRemoteDirEntryVo,
};

use super::block_on_async;
use super::shared::{
    OpsSharedDeps, REMOTE_BACKUP_MAX_BYTES, REMOTE_WRITE_MAX_BYTES,
};
use super::utils::{
    backup_remote, confirmed_remote_mutation, truncate_chars, truncate_output,
    validate_no_injection, validate_remote_path, OpsRiskVerdict,
};
use crate::config::file_backup::{CHANGE_ADDED, CHANGE_MODIFIED, CHANGE_DELETED};

// ─── file（远程文件） ────────────────────────────────────────

pub struct TauriOpsFileHandler {
    deps: Arc<OpsSharedDeps>,
}

impl TauriOpsFileHandler {
    pub fn new(deps: Arc<OpsSharedDeps>) -> Self {
        Self { deps }
    }

    /// 只读命令执行 + 输出截断
    fn exec_readonly(&self, server_id: &str, command: &str) -> Result<String, String> {
        let result = block_on_async(self.deps.ssh_pool.exec(server_id, command, None))?;
        if result.exit_code != 0 {
            return Err(format!(
                "远程命令执行失败 (exit={}): {}",
                result.exit_code,
                truncate_chars(result.stderr.trim(), 300)
            ));
        }
        Ok(truncate_output(&result.stdout))
    }

    /// 拉取远程文件原文（备份用）；SSH 层失败返回 Err
    fn fetch_remote(&self, server_id: &str, path: &str) -> Result<(bool, String), String> {
        let result = block_on_async(
            self.deps
                .ssh_pool
                .exec(server_id, &format!("cat -- \"{}\"", path), None),
        )?;
        // exit != 0 视为文件不存在（远程新建）；exit == 0 为覆盖写
        Ok((result.exit_code == 0, result.stdout))
    }
}

impl OpsFileHandler for TauriOpsFileHandler {
    fn read_remote_file(&self, server_id: &str, path: &str) -> Result<String, String> {
        validate_remote_path(path)?;
        self.deps.authorize_server_id(server_id)?;
        self.deps.server_po(server_id)?;
        self.exec_readonly(server_id, &format!("cat -- \"{}\"", path))
    }

    fn query_logs(
        &self,
        server_id: &str,
        path: &str,
        lines: Option<u32>,
        grep: Option<&str>,
    ) -> Result<String, String> {
        validate_remote_path(path)?;
        self.deps.authorize_server_id(server_id)?;
        self.deps.server_po(server_id)?;
        let lines = lines.unwrap_or(100).clamp(1, 1000);
        let command = match grep {
            Some(kw) if !kw.trim().is_empty() => {
                validate_no_injection(kw)?;
                format!("grep -- \"{}\" \"{}\" | tail -n {}", kw.trim(), path, lines)
            }
            _ => format!("tail -n {} -- \"{}\"", lines, path),
        };
        self.exec_readonly(server_id, &command)
    }

    fn list_remote_dir(
        &self,
        server_id: &str,
        path: &str,
    ) -> Result<Vec<OpsRemoteDirEntryVo>, String> {
        validate_remote_path(path)?;
        self.deps.authorize_server_id(server_id)?;
        self.deps.server_po(server_id)?;
        let output = self.exec_readonly(
            server_id,
            &format!("ls -la --time-style=long-iso -- \"{}\"", path),
        )?;

        let mut entries = Vec::new();
        for line in output.lines() {
            if line.is_empty() || line.starts_with("total") {
                continue;
            }
            let fields: Vec<&str> = line.split_whitespace().collect();
            // perms links owner group size date time name...
            if fields.len() < 8 {
                continue;
            }
            let name = fields[7..].join(" ");
            if name == "." || name == ".." {
                continue;
            }
            let perms = fields[0];
            let entry_type = match perms.chars().next() {
                Some('d') => "dir",
                Some('l') => "link",
                _ => "file",
            };
            entries.push(OpsRemoteDirEntryVo {
                // 符号链接展示为 link -> target 中的 link 名
                name: name.split(" -> ").next().unwrap_or(&name).to_string(),
                entry_type: entry_type.to_string(),
                size: if entry_type == "dir" {
                    None
                } else {
                    fields[4].parse::<u64>().ok()
                },
                modify_time: Some(format!("{} {}", fields[5], fields[6])),
            });
        }
        Ok(entries)
    }

    fn write_remote_file(
        &self,
        server_id: &str,
        path: &str,
        content: &str,
        intent: &str,
    ) -> Result<(), String> {
        validate_remote_path(path)?;
        if content.len() > REMOTE_WRITE_MAX_BYTES {
            return Err(format!(
                "写入内容超过 {}KB 上限，请改用 execCommand",
                REMOTE_WRITE_MAX_BYTES / 1024
            ));
        }
        let po = self.deps.server_po(server_id)?;

        // 0. 绑定校验：目标服务器必须在当前 quest 绑定的白名单内
        self.deps.authorize_server_id(server_id)?;

        // 1. 拉取原文件（§4.6 写前快照；拉取失败中止）
        let (exists, old) = self.fetch_remote(server_id, path)?;
        if exists && old.len() > REMOTE_BACKUP_MAX_BYTES {
            return Err("原文件超过 1MB 备份上限，不允许走 writeRemoteFile，请改用 execCommand".to_string());
        }

        // 2. 本地备份（备份失败中止写入）
        let change_type = if exists { CHANGE_MODIFIED } else { CHANGE_ADDED };
        backup_remote(
            &self.deps,
            path,
            server_id,
            if exists { Some(old.as_bytes()) } else { None },
            Some(content.as_bytes()),
            change_type,
        )?;

        // 3. 风险判定 + 确认流（根据模型判定等级 + 系统配置阈值决定是否需要确认）
        let b64 = base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            content.as_bytes(),
        );
        let remote_cmd = format!("echo '{}' | base64 -d > \"{}\"", b64, path);
        let judged = self.deps.judge_risk(&remote_cmd, intent);
        let verdict = OpsRiskVerdict {
            level: judged.level.clone(),
            explanation: if intent.is_empty() {
                judged.explanation.clone()
            } else {
                intent.to_string()
            },
            impact: judged.impact.clone(),
        };
        let tool_command = format!("writeRemoteFile {}", path);

        // 4. 确认 + SSH 写入 + 审计
        confirmed_remote_mutation(&self.deps, &po, &tool_command, intent, &verdict, &remote_cmd, "writeRemoteFile")
    }

    fn delete_remote_file(&self, server_id: &str, path: &str, intent: &str) -> Result<(), String> {
        validate_remote_path(path)?;
        self.deps.authorize_server_id(server_id)?;
        let po = self.deps.server_po(server_id)?;

        // 1. 拉取原文件（必须存在；§4.6 删除前快照）
        let (exists, old) = self.fetch_remote(server_id, path)?;
        if !exists {
            return Err(format!("远程文件不存在或不可读: {path}"));
        }
        if old.len() > REMOTE_BACKUP_MAX_BYTES {
            return Err("原文件超过 1MB 备份上限，不允许走 deleteRemoteFile，请改用 execCommand".to_string());
        }

        // 2. 本地备份（备份失败中止删除）
        backup_remote(
            &self.deps,
            path,
            server_id,
            Some(old.as_bytes()),
            None,
            CHANGE_DELETED,
        )?;

        // 3. 风险判定 + 确认流（根据模型判定等级 + 系统配置阈值决定是否需要确认）
        let remote_cmd = format!("rm -f -- \"{}\"", path);
        let judged = self.deps.judge_risk(&remote_cmd, intent);
        let verdict = OpsRiskVerdict {
            level: judged.level.clone(),
            explanation: if intent.is_empty() {
                judged.explanation.clone()
            } else {
                intent.to_string()
            },
            impact: judged.impact.clone(),
        };
        let tool_command = format!("deleteRemoteFile {}", path);

        // 4. 确认 + SSH 删除 + 审计
        confirmed_remote_mutation(&self.deps, &po, &tool_command, intent, &verdict, &remote_cmd, "deleteRemoteFile")
    }
}