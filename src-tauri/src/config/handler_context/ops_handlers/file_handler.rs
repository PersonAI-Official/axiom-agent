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
use regex::Regex;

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

    /// 写/替换共用执行段：本地备份 → 风险判定 → 人工确认流 → SSH 写回 → 审计（§4.5/4.6）
    ///
    /// 备份失败中止操作；`tool_name` 决定确认卡片与审计中的工具标识与确认等级来源。
    #[allow(clippy::too_many_arguments)]
    fn commit_remote_write(
        &self,
        server_id: &str,
        path: &str,
        content: &str,
        intent: &str,
        exists: bool,
        old: &str,
        tool_name: &str,
    ) -> Result<(), String> {
        let po = self.deps.server_po(server_id)?;

        // 本地备份（备份失败中止写入）
        let change_type = if exists { CHANGE_MODIFIED } else { CHANGE_ADDED };
        backup_remote(
            &self.deps,
            path,
            server_id,
            if exists { Some(old.as_bytes()) } else { None },
            Some(content.as_bytes()),
            change_type,
        )?;

        // 风险判定 + 确认流（根据模型判定等级 + 系统配置阈值决定是否需要确认）
        let b64 = base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            content.as_bytes(),
        );
        let remote_cmd = format!("echo '{}' | base64 -d > \"{}\"", b64, path);
        let judged = self.deps.judge_risk(&[server_id.to_string()], &remote_cmd, intent);
        let verdict = OpsRiskVerdict {
            level: judged.level.clone(),
            explanation: if intent.is_empty() {
                judged.explanation.clone()
            } else {
                intent.to_string()
            },
            impact: judged.impact.clone(),
        };
        let tool_command = format!("{tool_name} {path}");

        // 确认 + SSH 写入 + 审计
        confirmed_remote_mutation(&self.deps, &po, &tool_command, intent, &verdict, &remote_cmd, tool_name)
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

    fn find_remote_files(
        &self,
        server_id: &str,
        path: &str,
        pattern: &str,
        max_depth: Option<u32>,
    ) -> Result<Vec<String>, String> {
        validate_remote_path(path)?;
        if pattern.trim().is_empty() {
            return Err("正则表达式不能为空".to_string());
        }
        // 正则仅本地过滤、不拼入远程命令，无注入风险
        let re = Regex::new(pattern).map_err(|e| format!("正则表达式无效: {e}"))?;
        self.deps.authorize_server_id(server_id)?;
        self.deps.server_po(server_id)?;

        let depth = max_depth.unwrap_or(5).clamp(1, 20);
        // path 已校验为绝对路径且无注入字符，find 参数安全
        let output = self.exec_readonly(
            server_id,
            &format!("find \"{}\" -maxdepth {} -type f", path, depth),
        )?;

        const MAX_RESULTS: usize = 500;
        let mut matches = Vec::new();
        for line in output.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let name = std::path::Path::new(line)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| line.to_string());
            if re.is_match(&name) || re.is_match(line) {
                matches.push(line.to_string());
            }
            if matches.len() >= MAX_RESULTS {
                matches.push(format!("...[已截断，仅显示前 {MAX_RESULTS} 个]"));
                break;
            }
        }
        Ok(matches)
    }

    fn grep_remote_file(
        &self,
        server_id: &str,
        path: &str,
        pattern: &str,
        include: Option<&str>,
        max_results: Option<u32>,
    ) -> Result<String, String> {
        validate_remote_path(path)?;
        if pattern.trim().is_empty() {
            return Err("正则表达式不能为空".to_string());
        }
        validate_no_injection(pattern)?;
        self.deps.authorize_server_id(server_id)?;
        self.deps.server_po(server_id)?;

        let include_arg = match include {
            Some(inc) if !inc.trim().is_empty() => {
                validate_no_injection(inc)?;
                format!(" --include=\"{}\"", inc.trim())
            }
            _ => String::new(),
        };
        let command = format!(
            "grep -rn -E -- \"{}\" \"{}\"{}",
            pattern.trim(),
            path,
            include_arg
        );

        let result = block_on_async(self.deps.ssh_pool.exec(server_id, &command, None))?;
        // grep 退出码：0 = 有匹配；1 = 无匹配；其余为执行失败
        if result.exit_code == 1 {
            return Ok("无匹配结果".to_string());
        }
        if result.exit_code != 0 {
            return Err(format!(
                "远程命令执行失败 (exit={}): {}",
                result.exit_code,
                truncate_chars(result.stderr.trim(), 300)
            ));
        }

        let max = max_results.unwrap_or(200).clamp(1, 1000) as usize;
        let mut lines: Vec<&str> = result.stdout.lines().collect();
        let truncated = lines.len() > max;
        lines.truncate(max);
        let mut out = lines.join("\n");
        if truncated {
            out.push_str(&format!("\n...[已截断，仅显示前 {} 条]", max));
        }
        Ok(truncate_output(&out))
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

        // 0. 绑定校验：目标服务器必须在当前 quest 绑定的白名单内
        self.deps.authorize_server_id(server_id)?;

        // 1. 拉取原文件（§4.6 写前快照；拉取失败中止）
        let (exists, old) = self.fetch_remote(server_id, path)?;
        if exists && old.len() > REMOTE_BACKUP_MAX_BYTES {
            return Err("原文件超过 1MB 备份上限，不允许走 writeRemoteFile，请改用 execCommand".to_string());
        }

        // 2. 备份 + 风险判定 + 确认流 + SSH 写回 + 审计
        self.commit_remote_write(server_id, path, content, intent, exists, &old, "writeRemoteFile")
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
        let judged = self.deps.judge_risk(&[server_id.to_string()], &remote_cmd, intent);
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

    fn regex_replace_remote_file(
        &self,
        server_id: &str,
        path: &str,
        pattern: &str,
        replacement: &str,
        intent: &str,
    ) -> Result<usize, String> {
        validate_remote_path(path)?;
        if pattern.trim().is_empty() {
            return Err("正则表达式不能为空".to_string());
        }
        let re = Regex::new(pattern).map_err(|e| format!("正则表达式无效: {e}"))?;
        self.deps.authorize_server_id(server_id)?;

        // 1. 拉取原文件（必须存在；§4.6 替换前快照）
        let (exists, old) = self.fetch_remote(server_id, path)?;
        if !exists {
            return Err(format!("远程文件不存在或不可读: {path}"));
        }
        if old.len() > REMOTE_BACKUP_MAX_BYTES {
            return Err("原文件超过 1MB 备份上限，不允许走 regexReplaceRemoteFile，请改用 execCommand".to_string());
        }

        // 2. 本地正则替换（replacement 支持 $1/${name} 捕获组）
        let count = re.find_iter(&old).count();
        if count == 0 {
            return Ok(0);
        }
        let new = re.replace_all(&old, replacement).into_owned();
        if new.len() > REMOTE_WRITE_MAX_BYTES {
            return Err(format!(
                "替换后内容超过 {}KB 上限，请改用 execCommand",
                REMOTE_WRITE_MAX_BYTES / 1024
            ));
        }

        // 3. 备份 + 风险判定 + 确认流 + SSH 写回 + 审计（与 writeRemoteFile 同一执行段）
        self.commit_remote_write(server_id, path, &new, intent, true, &old, "regexReplaceRemoteFile")?;
        Ok(count)
    }
}