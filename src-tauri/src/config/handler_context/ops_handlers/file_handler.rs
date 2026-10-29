use std::sync::Arc;

use crab_chatagent::handler::{
    EditOutcome, OpsFileHandler, OpsRemoteDirEntryVo, OpsRiskAssessVo, RemoteDownloadOutcome,
    RemoteReadOutcome, RemoteUploadOutcome, WriteOutcome,
};
use crab_chatagent::util::edit_engine::{apply_edits, FileEdit};
use crab_chatagent::util::file_hash::{hash_bytes, hash_content, MAX_WRITE_BYTES};
use crab_storage::OpsServerPo;

use super::block_on_async;
use super::shared::{
    OpsAuditEntry, OpsSharedDeps, AUDIT_BLOCKED, AUDIT_FAILED, AUDIT_SUCCESS, DOWNLOAD_MAX_BYTES,
    REMOTE_BACKUP_MAX_BYTES, REMOTE_WRITE_MAX_BYTES, LEVEL_LOW, UPLOAD_MAX_BYTES,
};
use super::utils::{
    backup_remote, confirmed_remote_content_write, confirmed_remote_mutation, target_is_windows,
    truncate_chars, truncate_output, validate_no_injection, validate_remote_path_any,
    validate_remote_path_os, OpsRiskVerdict,
};
use crate::config::file_backup::{CHANGE_ADDED, CHANGE_MODIFIED, CHANGE_DELETED};
use crate::config::os_commands::{
    file_size, find_files, grep_recursive, grep_tail, list_dir, path_exists, path_kind,
    path_kind_or_new, read_file, remove, sample_large_file, tail, SEG_HEAD_MARK, SEG_MID_MARK,
    SEG_TAIL_MARK,
};
use regex::Regex;

// ─── file（远程文件） ────────────────────────────────────────

pub struct TauriOpsFileHandler {
    deps: Arc<OpsSharedDeps>,
}

impl TauriOpsFileHandler {
    pub fn new(deps: Arc<OpsSharedDeps>) -> Self {
        Self { deps }
    }

    /// 目标服务器是否 Windows（优先连接测试回写的 distro，缺失时经 ssh 池探测）
    fn is_windows(&self, server_id: &str, distro: &str) -> bool {
        target_is_windows(&self.deps, server_id, distro)
    }

    /// 目标服务器解析 + 按 OS 的严格路径校验
    ///
    /// 保持历史的错误优先级：路径形态/注入（调用方先做 [`validate_remote_path_any`]）
    /// → 绑定校验 → 服务器存在 → 目标系统严格校验。
    fn resolve_target(&self, server_id: &str, path: &str) -> Result<(OpsServerPo, bool), String> {
        self.deps.authorize_server_id(server_id)?;
        let po = self.deps.server_po(server_id)?;
        let is_windows = self.is_windows(server_id, &po.distro);
        validate_remote_path_os(path, is_windows)?;
        Ok((po, is_windows))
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
    fn fetch_remote(
        &self,
        server_id: &str,
        path: &str,
        is_windows: bool,
    ) -> Result<(bool, String), String> {
        let result = block_on_async(self.deps.ssh_pool.exec(
            server_id,
            &read_file(path, is_windows),
            None,
        ))?;
        // exit != 0 视为文件不存在（远程新建）；exit == 0 为覆盖写
        Ok((result.exit_code == 0, result.stdout))
    }

    /// 拉取大文件的大小/总行数/头中尾三个 8KB 采样段（供 >64KB 文件的采样 hash）
    ///
    /// 远端只负责提供字节（stat/wc/head/tail + base64 保证段边界正确还原），
    /// **不执行任何 hash 命令**；hash 由本地 `hash_content` 计算。
    /// 返回 (文件字节数, 总行数(wc -l 失败为 None), 三段采样拼接字节)。
    fn fetch_remote_sample(
        &self,
        server_id: &str,
        path: &str,
        is_windows: bool,
    ) -> Result<(u64, Option<usize>, Vec<u8>), String> {
        // 段边界用独占行标记 + base64 单行（tr -d '\n' 兜底无 -w 的环境）保证还原
        let command = sample_large_file(path, is_windows);
        let result = block_on_async(self.deps.ssh_pool.exec(server_id, &command, None))?;

        let mut size: Option<u64> = None;
        let mut lines: Option<usize> = None;
        let mut segs: [String; 3] = [String::new(), String::new(), String::new()];
        let mut current: Option<usize> = None;
        for line in result.stdout.lines() {
            if let Some(v) = line.strip_prefix("SIZE:") {
                size = v.trim().parse::<u64>().ok();
                current = None;
                continue;
            }
            if let Some(v) = line.strip_prefix("LINES:") {
                lines = v.trim().parse::<usize>().ok();
                current = None;
                continue;
            }
            match line {
                SEG_HEAD_MARK => current = Some(0),
                SEG_MID_MARK => current = Some(1),
                SEG_TAIL_MARK => current = Some(2),
                _ => {
                    if let Some(i) = current {
                        segs[i].push_str(line.trim());
                    }
                }
            }
        }
        let size = size.ok_or_else(|| format!("无法获取远程文件大小: {path}"))?;

        let mut sample = Vec::with_capacity(3 * 8192);
        for (i, b64) in segs.iter().enumerate() {
            let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b64)
                .map_err(|e| format!("远程采样段 {i} base64 解码失败: {e}"))?;
            sample.extend_from_slice(&bytes);
        }
        Ok((size, lines, sample))
    }

    /// 下载落盘路径：dir 下保留原文件名，同名追加 `.1`/`.2` 序号，不覆盖既有文件
    fn pick_download_path(dir: &std::path::Path, file_name: &str) -> std::path::PathBuf {
        let first = dir.join(file_name);
        if !first.exists() {
            return first;
        }
        let p = std::path::Path::new(file_name);
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
        let ext = p.extension().and_then(|s| s.to_str());
        for i in 1..1000u32 {
            let name = match ext {
                Some(e) => format!("{stem}.{i}.{e}"),
                None => format!("{stem}.{i}"),
            };
            let candidate = dir.join(name);
            if !candidate.exists() {
                return candidate;
            }
        }
        first
    }

    /// 写/替换共用执行段：本地备份 → 风险判定 → 人工确认流 → 远程写回 → 审计（§4.5/4.6）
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
        is_windows: bool,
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

        // 风险判定 + 确认流（根据模型判定等级 + 系统配置阈值决定是否需要确认）；
        // 判定串为语义化工具命令（与 enrich_start_args 预评估同串，命中判定缓存），
        // 实际写回命令按目标系统在写回执行段内构造
        let tool_command = format!("{tool_name} {path}");
        let judged = self.deps.judge_risk(&[server_id.to_string()], &tool_command, intent);
        let verdict = OpsRiskVerdict {
            level: judged.level.clone(),
            explanation: if intent.is_empty() {
                judged.explanation.clone()
            } else {
                intent.to_string()
            },
            impact: judged.impact.clone(),
        };

        // 确认门（非交互流程命中阈值即拒）+ 写回 + 审计；
        // 交互式 agent 的确认由引擎权限卡承担（工具参数 content 随权限卡展示）
        confirmed_remote_content_write(
            &self.deps,
            &po,
            is_windows,
            &tool_command,
            intent,
            &verdict,
            path,
            content.as_bytes(),
            tool_name,
        )
    }

    /// 目录列表解析（`ls -la --time-style=long-iso` 形状；Windows 侧命令对齐同形状）
    fn parse_dir_listing(output: &str) -> Vec<OpsRemoteDirEntryVo> {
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
        entries
    }
}

impl OpsFileHandler for TauriOpsFileHandler {
    fn read_remote_file(&self, server_id: &str, path: &str) -> Result<RemoteReadOutcome, String> {
        validate_remote_path_any(path)?;
        let (_, is_windows) = self.resolve_target(server_id, path)?;

        // 先取文件大小决定全量/采样；再按现有逻辑读取全量（超 64KB 截断）
        let size_out = self.exec_readonly(server_id, &file_size(path, is_windows))?;
        let size: u64 = size_out
            .trim()
            .parse()
            .map_err(|_| format!("无法获取远程文件大小: {path}"))?;
        let content = self.exec_readonly(server_id, &read_file(path, is_windows))?;

        if size <= MAX_WRITE_BYTES as u64 && content.len() <= MAX_WRITE_BYTES {
            // ≤64KB 全量：hash 基于实际拉取的字节（长度参与 hash，与编辑侧 hash_bytes 一致）
            return Ok(RemoteReadOutcome {
                total_lines: Some(content.lines().count()),
                hash: hash_bytes(content.as_bytes()),
                size_bytes: content.len() as u64,
                truncated: false,
                content,
            });
        }

        // >64KB（或 stat/cat 之间文件变大导致截断）：保留 64KB 截断内容，
        // 追加远端命令取大小 + 头/中/尾三个 8KB 采样段，本地算采样 hash
        let (size, total_lines, sample) = self.fetch_remote_sample(server_id, path, is_windows)?;
        Ok(RemoteReadOutcome {
            content,
            size_bytes: size,
            total_lines,
            hash: hash_content(size, &sample),
            truncated: true,
        })
    }

    fn query_logs(
        &self,
        server_id: &str,
        path: &str,
        lines: Option<u32>,
        grep: Option<&str>,
    ) -> Result<String, String> {
        let (_, is_windows) = self.resolve_target(server_id, path)?;
        let lines = lines.unwrap_or(100).clamp(1, 1000);
        let command = match grep {
            Some(kw) if !kw.trim().is_empty() => {
                validate_no_injection(kw)?;
                grep_tail(path, kw.trim(), lines, is_windows)
            }
            _ => tail(path, lines, is_windows),
        };
        self.exec_readonly(server_id, &command)
    }

    fn list_remote_dir(
        &self,
        server_id: &str,
        path: &str,
    ) -> Result<Vec<OpsRemoteDirEntryVo>, String> {
        validate_remote_path_any(path)?;
        let (_, is_windows) = self.resolve_target(server_id, path)?;
        let output = self.exec_readonly(server_id, &list_dir(path, is_windows))?;
        Ok(Self::parse_dir_listing(&output))
    }

    fn find_remote_files(
        &self,
        server_id: &str,
        path: &str,
        pattern: &str,
        max_depth: Option<u32>,
    ) -> Result<Vec<String>, String> {
        validate_remote_path_any(path)?;
        if pattern.trim().is_empty() {
            return Err("正则表达式不能为空".to_string());
        }
        // 正则仅本地过滤、不拼入远程命令，无注入风险
        let re = Regex::new(pattern).map_err(|e| format!("正则表达式无效: {e}"))?;
        let (_, is_windows) = self.resolve_target(server_id, path)?;

        let depth = max_depth.unwrap_or(5).clamp(1, 20);
        // path 已校验为绝对路径且无注入字符，find 参数安全
        let output = self.exec_readonly(server_id, &find_files(path, depth, is_windows))?;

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
        validate_remote_path_any(path)?;
        if pattern.trim().is_empty() {
            return Err("正则表达式不能为空".to_string());
        }
        validate_no_injection(pattern)?;
        let (_, is_windows) = self.resolve_target(server_id, path)?;

        if let Some(inc) = include.filter(|i| !i.trim().is_empty()) {
            validate_no_injection(inc)?;
        }
        let command = grep_recursive(path, pattern.trim(), include, is_windows);

        let result = block_on_async(self.deps.ssh_pool.exec(server_id, &command, None))?;
        // grep 退出码：0 = 有匹配；1 = 无匹配；其余为执行失败。
        // Windows 侧 Select-String 无匹配仍是退出码 0（输出为空），故一并按输出为空归一
        if result.exit_code == 1 || (result.exit_code == 0 && result.stdout.trim().is_empty()) {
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

    fn download_remote_file(
        &self,
        server_id: &str,
        path: &str,
    ) -> Result<RemoteDownloadOutcome, String> {
        validate_remote_path_any(path)?;
        let (po, is_windows) = self.resolve_target(server_id, path)?;

        // 1. 远端预检：目录直接拒绝（remoteDownloadFile 仅支持单文件），并取大小做上限校验
        let stat_out = self.exec_readonly(server_id, &path_kind(path, is_windows))?;
        let stat_out = stat_out.trim();
        if stat_out == "DIR" {
            return Err(format!(
                "远端路径是目录，remoteDownloadFile 仅支持单文件: {path}"
            ));
        }
        let size: u64 = stat_out
            .parse()
            .map_err(|_| format!("无法获取远程文件大小: {path}"))?;
        if size > DOWNLOAD_MAX_BYTES {
            return Err(format!(
                "文件大小 {size} 字节超过下载上限 {}MB，超限请用 remoteRunCommand 分块处理",
                DOWNLOAD_MAX_BYTES / (1024 * 1024)
            ));
        }

        // 2. 本地落盘路径：downloads/<serverId>/ 保留原文件名，同名递增序号不覆盖
        let file_name = std::path::Path::new(path)
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("无法从路径解析文件名: {path}"))?;
        let dir = self.deps.data_dir.join("downloads").join(server_id);
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("创建下载目录失败 {}: {e}", dir.display()))?;
        let local_path = Self::pick_download_path(&dir, file_name);

        // 3. SSH 下载 + 审计（下载将服务器数据落地本机，记入审计）
        let tool_command = format!("remoteDownloadFile {path}");
        let started = std::time::Instant::now();
        let result = block_on_async(
            self.deps
                .ssh_pool
                .download_file(server_id, path, &local_path.to_string_lossy(), None),
        );
        let (status, output) = match &result {
            Ok(()) => (AUDIT_SUCCESS, None),
            Err(e) => (AUDIT_FAILED, Some(e.clone())),
        };
        self.deps.write_audit(OpsAuditEntry {
            session_id: None,
            server_id: po.id.clone(),
            server_name: po.name.clone(),
            operator: "agent".to_string(),
            intent: String::new(),
            explanation: Some("下载远程文件到本地应用数据区".to_string()),
            command: tool_command,
            risk: LEVEL_LOW.to_string(),
            status: status.to_string(),
            output,
            exit_code: None,
            duration_ms: started.elapsed().as_millis() as i64,
            confirmed_by: Some("auto".to_string()),
        });
        let local_path_str = local_path.to_string_lossy().to_string();
        result?;

        // 落盘实测大小回填（与远端 stat 不一致时以本地为准）
        let size_bytes = std::fs::metadata(&local_path)
            .map(|m| m.len())
            .unwrap_or(size);
        Ok(RemoteDownloadOutcome {
            local_path: local_path_str,
            size_bytes,
        })
    }

    fn upload_remote_file(
        &self,
        server_id: &str,
        local_path: &str,
        path: &str,
        intent: &str,
    ) -> Result<RemoteUploadOutcome, String> {
        validate_remote_path_any(path)?;
        let (po, is_windows) = self.resolve_target(server_id, path)?;

        // 1. 本地源文件校验：必须存在且为文件，大小 ≤100MB
        let meta = std::fs::metadata(local_path)
            .map_err(|e| format!("本地文件不存在或不可读: {local_path}（{e}）"))?;
        if !meta.is_file() {
            return Err(format!("本地路径不是文件: {local_path}"));
        }
        let size = meta.len();
        if size > UPLOAD_MAX_BYTES {
            return Err(format!(
                "文件大小 {size} 字节超过上传上限 {}MB，超限请用 remoteRunCommand 分块处理",
                UPLOAD_MAX_BYTES / (1024 * 1024)
            ));
        }

        // 2. 远端预检：目录直接拒绝（remoteUploadFile 仅支持单文件）；
        //    已存在文件须 ≤1MB 备份上限（覆盖前快照原文件，超限拒绝覆盖）
        let stat_out = self.exec_readonly(server_id, &path_kind_or_new(path, is_windows))?;
        let stat_out = stat_out.trim();
        if stat_out == "DIR" {
            return Err(format!(
                "远端路径是目录，remoteUploadFile 仅支持单文件: {path}"
            ));
        }
        let exists = stat_out != "NEW";
        if exists {
            let remote_size: u64 = stat_out
                .parse()
                .map_err(|_| format!("无法获取远程文件大小: {path}"))?;
            if remote_size > REMOTE_BACKUP_MAX_BYTES as u64 {
                return Err(format!(
                    "远端文件已存在且大小 {remote_size} 字节超过 1MB 备份上限，不允许覆盖: {path}；请改用其他目标路径或先 remoteDeleteFile"
                ));
            }

            // 3. 覆盖前快照：SFTP 拉取原文件字节（字节安全，cat 会损坏二进制）后本地备份，
            //    备份失败中止上传
            let tmp_dir = self.deps.data_dir.join("downloads");
            std::fs::create_dir_all(&tmp_dir)
                .map_err(|e| format!("创建临时目录失败 {}: {e}", tmp_dir.display()))?;
            let tmp_path = tmp_dir.join(format!("upload-backup-{}", uuid::Uuid::new_v4()));
            let fetch = block_on_async(
                self.deps
                    .ssh_pool
                    .download_file(server_id, path, &tmp_path.to_string_lossy(), None),
            );
            let old_bytes = match fetch {
                Ok(()) => std::fs::read(&tmp_path)
                    .map_err(|e| format!("读取快照临时文件失败 {}: {e}", tmp_path.display())),
                Err(e) => Err(format!("拉取远程原文件失败: {e}")),
            };
            std::fs::remove_file(&tmp_path).ok();
            let old_bytes = old_bytes?;
            backup_remote(
                &self.deps,
                path,
                server_id,
                Some(&old_bytes),
                None,
                CHANGE_MODIFIED,
            )?;
        }

        // 4. 风险判定 + 执行门（与写工具同款：无人值守流程超限 / 非交互流程命中确认阈值
        //    均写 blocked 审计并拒绝；交互式 agent 的确认由引擎权限卡承担）；
        //    判定串为语义化工具命令（与 enrich_start_args 预评估同串，命中判定缓存）
        let tool_command = format!("remoteUploadFile {path}");
        let judged = self.deps.judge_risk(&[server_id.to_string()], &tool_command, intent);
        let verdict = OpsRiskVerdict {
            level: judged.level.clone(),
            explanation: if intent.is_empty() {
                judged.explanation.clone()
            } else {
                intent.to_string()
            },
            impact: judged.impact.clone(),
        };
        if self.deps.should_reject_in_auto_flow(&verdict.level) {
            let reason = format!(
                "操作风险等级为{level}（{explanation}），无人值守自动化流程拒绝执行，请在结论中给出手动处理建议",
                level = verdict.level,
                explanation = verdict.explanation
            );
            self.deps.write_audit(OpsAuditEntry {
                session_id: None,
                server_id: po.id.clone(),
                server_name: po.name.clone(),
                operator: "agent".to_string(),
                intent: intent.to_string(),
                explanation: Some(verdict.explanation.clone()),
                command: tool_command,
                risk: verdict.level.clone(),
                status: AUDIT_BLOCKED.to_string(),
                output: Some(reason.clone()),
                exit_code: None,
                duration_ms: 0,
                confirmed_by: None,
            });
            return Err(reason);
        }
        if self.deps.needs_confirm("remoteUploadFile", &verdict.level) {
            let reason = format!(
                "操作风险等级为{level}（{explanation}），需人工确认，当前流程无人值守，操作未执行",
                level = verdict.level,
                explanation = verdict.explanation
            );
            self.deps.write_audit(OpsAuditEntry {
                session_id: None,
                server_id: po.id.clone(),
                server_name: po.name.clone(),
                operator: "agent".to_string(),
                intent: intent.to_string(),
                explanation: Some(verdict.explanation.clone()),
                command: tool_command,
                risk: verdict.level.clone(),
                status: AUDIT_BLOCKED.to_string(),
                output: Some(reason.clone()),
                exit_code: None,
                duration_ms: 0,
                confirmed_by: None,
            });
            return Err(reason);
        }

        // 5. SFTP 上传 + 审计
        let started = std::time::Instant::now();
        let result = block_on_async(
            self.deps
                .ssh_pool
                .upload_file(server_id, local_path, path, None),
        );
        let (status, output) = match &result {
            Ok(()) => (AUDIT_SUCCESS, None),
            Err(e) => (AUDIT_FAILED, Some(e.clone())),
        };
        self.deps.write_audit(OpsAuditEntry {
            session_id: None,
            server_id: po.id.clone(),
            server_name: po.name.clone(),
            operator: "agent".to_string(),
            intent: intent.to_string(),
            explanation: Some(format!("上传本地文件 {local_path}（{size} 字节）到远程")),
            command: tool_command,
            risk: verdict.level.clone(),
            status: status.to_string(),
            output,
            exit_code: None,
            duration_ms: started.elapsed().as_millis() as i64,
            confirmed_by: Some("auto".to_string()),
        });
        result?;

        Ok(RemoteUploadOutcome {
            local_path: local_path.to_string(),
            remote_path: path.to_string(),
            size_bytes: size,
        })
    }

    fn write_remote_file(
        &self,
        server_id: &str,
        path: &str,
        content: &str,
        intent: &str,
    ) -> Result<(), String> {
        validate_remote_path_any(path)?;
        if content.len() > REMOTE_WRITE_MAX_BYTES {
            return Err(format!(
                "写入内容超过 {}KB 上限，请改用 remoteRunCommand",
                REMOTE_WRITE_MAX_BYTES / 1024
            ));
        }

        // 0. 绑定校验（目标服务器必须在当前 quest 绑定的白名单内）+ 目标系统严格路径校验
        let (_, is_windows) = self.resolve_target(server_id, path)?;

        // 1. 拉取原文件（§4.6 写前快照；拉取失败中止）
        let (exists, old) = self.fetch_remote(server_id, path, is_windows)?;
        if exists && old.len() > REMOTE_BACKUP_MAX_BYTES {
            return Err("原文件超过 1MB 备份上限，不允许走 remoteWriteFile，请改用 remoteRunCommand".to_string());
        }

        // 2. 备份 + 风险判定 + 确认流 + 写回 + 审计
        self.commit_remote_write(
            server_id,
            path,
            content,
            intent,
            exists,
            &old,
            "remoteWriteFile",
            is_windows,
        )
    }

    fn create_remote_file(
        &self,
        server_id: &str,
        path: &str,
        content: &str,
        intent: &str,
    ) -> Result<WriteOutcome, String> {
        validate_remote_path_any(path)?;
        if content.len() > MAX_WRITE_BYTES {
            return Err(format!(
                "写入内容 {} 字节超出单次写入上限 {} 字节（64KB），已拒绝执行；超长内容请用占位符骨架分段填充（见 remoteCreateFile 说明）",
                content.len(),
                MAX_WRITE_BYTES
            ));
        }

        // 0. 绑定校验（目标服务器必须在当前 quest 绑定的白名单内）+ 目标系统严格路径校验
        let (_, is_windows) = self.resolve_target(server_id, path)?;

        // 1. 仅创建：远端已存在即报错（无 overwrite）
        let result = block_on_async(
            self.deps
                .ssh_pool
                .exec(server_id, &path_exists(path, is_windows), None),
        )?;
        if result.exit_code == 0 {
            return Err(format!(
                "远程文件已存在，remoteCreateFile 仅创建新文件、不覆盖: {path}（如需覆盖请用 remoteWriteFile）"
            ));
        }

        // 2. 备份（新增快照）+ 风险判定 + 确认流 + 写回 + 审计
        self.commit_remote_write(
            server_id,
            path,
            content,
            intent,
            false,
            "",
            "remoteCreateFile",
            is_windows,
        )?;

        Ok(WriteOutcome {
            path: path.to_string(),
            line_count: content.lines().count(),
            size_bytes: content.len(),
            hash: hash_bytes(content.as_bytes()),
        })
    }

    fn edit_remote_file_by_replace(
        &self,
        server_id: &str,
        path: &str,
        edits: Vec<FileEdit>,
        expected_hash: &str,
        intent: &str,
    ) -> Result<EditOutcome, String> {
        validate_remote_path_any(path)?;
        let (_, is_windows) = self.resolve_target(server_id, path)?;

        // 1. 拉取全文（必须存在；可编辑文件 ≤64KB）
        let (exists, old) = self.fetch_remote(server_id, path, is_windows)?;
        if !exists {
            return Err(format!("远程文件不存在或不可读: {path}"));
        }
        if old.len() > MAX_WRITE_BYTES {
            return Err(format!(
                "文件大小 {} 字节超出可编辑上限 {} 字节（64KB），不支持 remoteEditFileByReplace，请改用 remoteRunCommand",
                old.len(),
                MAX_WRITE_BYTES
            ));
        }

        // 2. 先校验 expectedHash（不匹配直接返回当前 hash，不进入确认与写回流程）
        let current_hash = hash_bytes(old.as_bytes());
        if current_hash != expected_hash {
            return Err(format!(
                "expectedHash 不匹配：当前文件 hash 为 {current_hash}（期望 {expected_hash}），文件可能已被修改；请重新 remoteReadFile 获取最新 hash 后再编辑"
            ));
        }

        // 3. 逐条验证并原子合成新全文（合成结果 >64KB 由引擎拒绝）
        let outcome = apply_edits(&old, &edits)?;

        // 4. 写回前二次校验：重新拉取全文比对 hash，不符则中止（TOCTOU 收口）
        let (still_exists, fresh) = self.fetch_remote(server_id, path, is_windows)?;
        if !still_exists || hash_bytes(fresh.as_bytes()) != current_hash {
            return Err(
                "写回前二次校验失败：远程文件在校验后被修改或删除，已中止写入；请重新 remoteReadFile 获取最新 hash 后重试"
                    .to_string(),
            );
        }

        // 5. 备份 + 风险判定 + 确认流 + 写回 + 审计（一次写回，天然原子）
        self.commit_remote_write(
            server_id,
            path,
            &outcome.new_content,
            intent,
            true,
            &old,
            "remoteEditFileByReplace",
            is_windows,
        )?;

        Ok(EditOutcome {
            applied_edits: outcome.applied_edits,
            replaced: outcome.replaced,
            old_line_count: old.lines().count(),
            new_line_count: outcome.new_content.lines().count(),
            new_hash: hash_bytes(outcome.new_content.as_bytes()),
        })
    }

    fn delete_remote_file(&self, server_id: &str, path: &str, intent: &str) -> Result<(), String> {
        validate_remote_path_any(path)?;
        let (po, is_windows) = self.resolve_target(server_id, path)?;

        // 1. 拉取原文件（必须存在；§4.6 删除前快照）
        let (exists, old) = self.fetch_remote(server_id, path, is_windows)?;
        if !exists {
            return Err(format!("远程文件不存在或不可读: {path}"));
        }
        if old.len() > REMOTE_BACKUP_MAX_BYTES {
            return Err("原文件超过 1MB 备份上限，不允许走 remoteDeleteFile，请改用 remoteRunCommand".to_string());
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

        // 3. 风险判定 + 确认流（根据模型判定等级 + 系统配置阈值决定是否需要确认）；
        //    判定串为语义化工具命令（与 enrich_start_args 预评估同串，命中判定缓存），
        //    rm / Remove-Item 命令仅用于执行
        let remote_cmd = remove(path, is_windows);
        let tool_command = format!("remoteDeleteFile {}", path);
        let judged = self.deps.judge_risk(&[server_id.to_string()], &tool_command, intent);
        let verdict = OpsRiskVerdict {
            level: judged.level.clone(),
            explanation: if intent.is_empty() {
                judged.explanation.clone()
            } else {
                intent.to_string()
            },
            impact: judged.impact.clone(),
        };

        // 4. 确认门（非交互流程命中阈值即拒）+ SSH 删除 + 审计
        confirmed_remote_mutation(&self.deps, &po, &tool_command, intent, &verdict, &remote_cmd, "remoteDeleteFile")
    }

    fn regex_replace_remote_file(
        &self,
        server_id: &str,
        path: &str,
        pattern: &str,
        replacement: &str,
        intent: &str,
    ) -> Result<usize, String> {
        validate_remote_path_any(path)?;
        if pattern.trim().is_empty() {
            return Err("正则表达式不能为空".to_string());
        }
        // 按行匹配语义（与 sed/grep 一致）：(?m) 下 ^/$ 为行首/行尾锚；
        // 默认模式 $ 只匹配整个内容的末尾，带换行的文件上行尾锚会全部落空
        let re = Regex::new(&format!("(?m){pattern}")).map_err(|e| format!("正则表达式无效: {e}"))?;
        let (_, is_windows) = self.resolve_target(server_id, path)?;

        // 1. 拉取原文件（必须存在；§4.6 替换前快照）
        let (exists, old) = self.fetch_remote(server_id, path, is_windows)?;
        if !exists {
            return Err(format!("远程文件不存在或不可读: {path}"));
        }
        if old.len() > REMOTE_BACKUP_MAX_BYTES {
            return Err("原文件超过 1MB 备份上限，不允许走 remoteRegexReplaceFile，请改用 remoteRunCommand".to_string());
        }

        // 2. 本地正则替换（replacement 支持 $1/${name} 捕获组）
        let count = re.find_iter(&old).count();
        if count == 0 {
            return Ok(0);
        }
        let new = re.replace_all(&old, replacement).into_owned();
        if new.len() > REMOTE_WRITE_MAX_BYTES {
            return Err(format!(
                "替换后内容超过 {}KB 上限，请改用 remoteRunCommand",
                REMOTE_WRITE_MAX_BYTES / 1024
            ));
        }

        // 3. 备份 + 风险判定 + 确认流 + 写回 + 审计（与 remoteWriteFile 同一执行段）
        self.commit_remote_write(
            server_id,
            path,
            &new,
            intent,
            true,
            &old,
            "remoteRegexReplaceFile",
            is_windows,
        )?;
        Ok(count)
    }

    fn assess_mutation_risk(
        &self,
        server_id: &str,
        tool_command: &str,
        intent: &str,
    ) -> OpsRiskAssessVo {
        let v = self.deps.judge_risk(&[server_id.to_string()], tool_command, intent);
        OpsRiskAssessVo {
            level: v.level,
            explanation: v.explanation,
            impact: v.impact,
        }
    }
}#[cfg(test)]
mod tests {
    use super::*;

    /// 解析器对 Linux `ls -la --time-style=long-iso` 真实输出（本文档实测抓取）
    #[test]
    fn parse_linux_long_iso_listing() {
        let output = "total 214\n\
drwxr-xr-x 1 pucong 197121      0 2026-09-26 20:56 .\n\
drwxr-xr-x 1 pucong 197121      0 2026-09-26 20:59 ..\n\
-rw-r--r-- 1 pucong 197121      3 2026-09-26 20:56 a&b (x).txt\n\
-rw-r--r-- 1 pucong 197121 204820 2026-09-26 20:54 big.log\n\
lrwxrwxrwx 1 root   root       11 2026-09-26 20:54 link -> big.log\n\
drwxr-xr-x 1 pucong 197121      0 2026-09-26 20:54 中文 目录\n";
        let entries = TauriOpsFileHandler::parse_dir_listing(output);
        assert_eq!(entries.len(), 4, "{entries:?}");
        assert_eq!(entries[0].name, "a&b (x).txt");
        assert_eq!(entries[0].entry_type, "file");
        assert_eq!(entries[0].size, Some(3));
        assert_eq!(entries[0].modify_time.as_deref(), Some("2026-09-26 20:56"));
        assert_eq!(entries[1].name, "big.log");
        assert_eq!(entries[1].size, Some(204820));
        // 符号链接只展示 link 名，类型为 link
        assert_eq!(entries[2].name, "link");
        assert_eq!(entries[2].entry_type, "link");
        assert_eq!(entries[3].name, "中文 目录");
        assert_eq!(entries[3].entry_type, "dir");
        assert_eq!(entries[3].size, None);
    }

    /// 解析器对 Windows 侧命令真实输出（cmd.exe /C 实测抓取）无需分叉即可复用
    #[test]
    fn parse_windows_aligned_listing() {
        let output = "d--------- 1 - - 0 2026-09-26 20:54 sub\r\n\
d--------- 1 - - 0 2026-09-26 20:54 中文 目录\r\n\
---------- 1 - - 3 2026-09-26 20:56 a&b (x).txt\r\n\
---------- 1 - - 204820 2026-09-26 20:54 big.log\r\n\
---------- 1 - - 15 2026-09-26 20:54 crlf.txt\r\n";
        let entries = TauriOpsFileHandler::parse_dir_listing(output);
        assert_eq!(entries.len(), 5, "{entries:?}");
        assert_eq!(entries[0].name, "sub");
        assert_eq!(entries[0].entry_type, "dir");
        assert_eq!(entries[0].size, None);
        assert_eq!(entries[1].name, "中文 目录");
        assert_eq!(entries[1].entry_type, "dir");
        assert_eq!(entries[2].name, "a&b (x).txt");
        assert_eq!(entries[2].size, Some(3));
        assert_eq!(entries[2].modify_time.as_deref(), Some("2026-09-26 20:56"));
        assert_eq!(entries[3].name, "big.log");
        assert_eq!(entries[3].size, Some(204820));
        assert_eq!(entries[4].name, "crlf.txt");
    }
}