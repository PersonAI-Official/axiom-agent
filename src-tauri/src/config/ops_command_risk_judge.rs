//! 运维命令风险判定器（五级风险分级）
//!
//! 对应设计文档: `docs/2026-07-29-服务器运维模式实施方案.md` §4.4
//!
//! 采用模型构建与缓存模式：
//! low 档快速对话模型一次性生成「五级风险等级 + 命令解释 + 影响说明」，
//! 输出格式为单行管道 `等级|命令解释|影响说明`（容忍多行输出，取首个可解析行）。
//!
//! - 本地黑名单正则先行（rm -rf 变体 / mkfs / dd 写设备 / fork 炸弹 / 关机类），
//!   命中直接 `critical`，不依赖模型可用性
//! - 模型不可用（`try_new` 返回 None）或输出解析失败时回退本地规则：
//!   含写操作/服务变更特征 → `high`，否则 → `safe`，解释降级为命令截断摘要
//! - 判定结果按命令文本缓存，上限 128 条（超过清空重建）

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use crab_chatmodel::builder::ChatModelInstance;
use crab_chatmodel::{ChatAiModelBuilder, ChatAiModelConfig, ChatContextManager};

/// 判定结果缓存上限，超过后清空重建（与 AiCommandSafetyJudge 一致）
const CACHE_CAPACITY: usize = 128;

pub const LEVEL_SAFE: &str = "safe";
pub const LEVEL_LOW: &str = "low";
pub const LEVEL_MEDIUM: &str = "medium";
pub const LEVEL_HIGH: &str = "high";
pub const LEVEL_CRITICAL: &str = "critical";
/// 所有等级自动执行（确认执行等级的哨兵值，非风险等级）
pub const LEVEL_AUTO: &str = "auto";

/// 五级风险判定结论（等级 + 命令解释 + 影响说明，三者绑定）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpsRiskVerdict {
    /// safe / low / medium / high / critical
    pub level: String,
    /// 命令解释（一句大白话）
    pub explanation: String,
    /// 影响说明
    pub impact: String,
}

const JUDGE_PROMPT: &str = r#"你是服务器运维命令风险审查员。对下面这条将在 Linux 服务器上执行的 shell 命令做风险分级，并给出命令解释与影响说明。

风险等级（五选一）：
- critical：不可逆破坏性操作（rm -rf 关键路径、mkfs、dd 写设备、fork 炸弹、关机等）
- high：重要变更（删除/清理数据、重启或停止服务、修改系统配置、批量操作）
- medium：有限变更（写应用层文件、重载配置、安装/更新包、创建清理临时文件）
- low：可回滚的轻微变更（创建普通文件、启动服务、读取并写日志）
- safe：纯只读（查询、诊断、状态采集）

命令：
{command}

严格按以下格式只输出一行（不要输出任何其他内容）：
等级|命令解释|影响说明

示例：
high|删除 /var/log 下 30 天前的归档日志以释放磁盘空间|删除后不可恢复，误删可能影响审计追溯
safe|查看各分区磁盘使用率并列出 /var 下占用最大的 5 个目录|仅读取，不修改任何文件"#;

/// 本地黑名单正则（命中即 critical，先于模型判定）
fn blacklist_patterns() -> &'static regex::RegexSet {
    static SET: OnceLock<regex::RegexSet> = OnceLock::new();
    SET.get_or_init(|| {
        regex::RegexSet::new([
            // rm -rf / rm -fr 及 flag 中同时含 r 与 f 的变体
            r"rm\s+(-\S+\s+)*-[a-zA-Z]*r[a-zA-Z]*f",
            r"rm\s+(-\S+\s+)*-[a-zA-Z]*f[a-zA-Z]*r",
            // rm --recursive --force 长选项变体
            r"rm\s+[^|;&]*--recursive[^|;&]*--force",
            r"rm\s+[^|;&]*--force[^|;&]*--recursive",
            // 格式化文件系统
            r"\bmkfs\b",
            // dd 写块设备
            r"\bdd\s+[^|;&]*\bof=/dev/",
            // fork 炸弹 :(){ :|:& };:
            r":\s*\(\s*\)\s*\{\s*:\|:&\s*\}\s*;",
            // 关机/停机类
            r"\b(shutdown|poweroff|halt)\b",
            r"\binit\s+0\b",
        ])
        .expect("黑名单正则编译失败")
    })
}

/// 写操作 / 服务变更特征（模型不可用时本地回退：命中 → high）
fn mutation_patterns() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(concat!(
            r"\b(rm|mv|cp|rsync|tee|dd|chmod|chown|chgrp|ln|mkdir|touch|truncate|shred",
            r"|kill|pkill|killall|useradd|userdel|usermod|groupadd|passwd|crontab",
            r"|mount|umount|iptables|firewall-cmd)\b",
            r"|>{1,2}",
            r"|\bsed\s+(-\S+\s+)*-i",
            r"|\bsystemctl\s+(start|stop|restart|reload|enable|disable|mask|unmask)\b",
            r"|\bservice\s+\S+\s+(start|stop|restart|reload)\b",
            r"|\b(apt|apt-get|yum|dnf|zypper|pip|pip3)\s+(install|remove|uninstall|update|upgrade|reinstall)\b",
        ))
        .expect("变更特征正则编译失败")
    })
}

/// 命令文本截断摘要（回退时充当命令解释）
fn command_summary(command: &str) -> String {
    const MAX: usize = 80;
    let one_line = command.replace('\n', " ; ");
    if one_line.chars().count() > MAX {
        format!("{}…", one_line.chars().take(MAX).collect::<String>())
    } else {
        one_line
    }
}

/// 解析模型输出：`等级|命令解释|影响说明`（容忍多行，取首个可解析行）
fn parse_verdict(answer: &str) -> Option<OpsRiskVerdict> {
    for line in answer.lines() {
        let parts: Vec<&str> = line.split('|').collect();
        if parts.len() < 3 {
            continue;
        }
        let level = parts[0].trim().to_ascii_lowercase();
        if !matches!(
            level.as_str(),
            LEVEL_SAFE | LEVEL_LOW | LEVEL_MEDIUM | LEVEL_HIGH | LEVEL_CRITICAL
        ) {
            continue;
        }
        let explanation = parts[1].trim();
        if explanation.is_empty() {
            continue;
        }
        let impact = parts[2..].join("|").trim().to_string();
        return Some(OpsRiskVerdict {
            level,
            explanation: explanation.to_string(),
            impact,
        });
    }
    None
}

/// 本地黑名单判定：命中返回 critical 结论（不依赖模型）
pub fn blacklist_verdict(command: &str, intent: &str) -> Option<OpsRiskVerdict> {
    if blacklist_patterns().is_match(command) {
        Some(OpsRiskVerdict {
            level: LEVEL_CRITICAL.to_string(),
            explanation: if intent.is_empty() {
                command_summary(command)
            } else {
                intent.to_string()
            },
            impact: "命中本地危险命令黑名单：不可逆破坏性操作，已直接拦截".to_string(),
        })
    } else {
        None
    }
}

/// 本地规则回退：含写操作/服务变更特征 → high，否则 → safe；解释降级为截断摘要
pub fn fallback_verdict(command: &str, intent: &str) -> OpsRiskVerdict {
    let level = if mutation_patterns().is_match(command) {
        LEVEL_HIGH
    } else {
        LEVEL_SAFE
    };
    OpsRiskVerdict {
        level: level.to_string(),
        explanation: if intent.is_empty() {
            command_summary(command)
        } else {
            intent.to_string()
        },
        impact: "风险判定模型不可用，按本地规则分级，仅供参考".to_string(),
    }
}

/// 风险等级数值（越大越危险），用于阈值比较
fn risk_level_rank(level: &str) -> u8 {
    match level {
        LEVEL_SAFE => 0,
        LEVEL_LOW => 1,
        LEVEL_MEDIUM => 2,
        LEVEL_HIGH => 3,
        LEVEL_CRITICAL => 4,
        _ => 0,
    }
}

/// 根据确认执行等级阈值判断脚本是否需要人工确认
///
/// `confirm_level` 为用户配置的确认执行等级：
/// - `critical`：仅非常危险需要确认
/// - `high`：高及其以上需要确认
/// - `medium`：中及其以上需要确认
/// - `low`：低及其以上需要确认
/// - `safe`（无风险）：无风险及其以上需要确认（即所有等级均需确认）
/// - `auto`（所有等级自动执行）：任何等级均无需确认
pub fn needs_confirmation(risk_level: &str, confirm_level: &str) -> bool {
    if confirm_level == LEVEL_AUTO {
        return false;
    }
    risk_level_rank(risk_level) >= risk_level_rank(confirm_level)
}

/// 基于 low 档快速对话模型的运维命令风险判定器
///
/// 判定结果按命令文本缓存；模型配置不完整时 `try_new` 返回 `None`，
/// 调用方回退 [`blacklist_verdict`] + [`fallback_verdict`]。
pub struct OpsCommandRiskJudge {
    config: ChatAiModelConfig,
    cache: Mutex<HashMap<String, OpsRiskVerdict>>,
    chat_log_dir: Option<String>,
}

impl OpsCommandRiskJudge {
    /// 构建判定器；先用一份空上下文试构建模型实例，配置不完整时返回 None
    pub fn try_new(config: ChatAiModelConfig, chat_log_dir: Option<String>) -> Option<Arc<Self>> {
        Self::build_instance(&config, ChatContextManager::new(), chat_log_dir.as_deref()).ok()?;
        Some(Arc::new(Self {
            config,
            cache: Mutex::new(HashMap::new()),
            chat_log_dir,
        }))
    }

    fn build_instance(
        config: &ChatAiModelConfig,
        ctx: ChatContextManager,
        chat_log_dir: Option<&str>,
    ) -> Result<ChatModelInstance, String> {
        let mut builder = ChatAiModelBuilder::new()
            .vendor(config.vendor.clone().unwrap_or_else(|| "openai".to_string()))
            .model_code(config.model_code.clone().unwrap_or_default())
            .context_manager(ctx)
            .quality(crab_serverapi::gateway::QualityType::Low);
        if let Some(v) = &config.api_key {
            builder = builder.api_key(v.clone());
        }
        if let Some(v) = &config.model_url {
            builder = builder.model_url(v.clone());
        }
        if let Some(v) = &config.remote_server_api_key {
            builder = builder.remote_server_api_key(v.clone());
        }
        if let Some(v) = &config.client_id {
            builder = builder.client_id(v.clone());
        }
        if let Some(v) = &config.public_key {
            builder = builder.public_key(v.clone());
        }
        if let Some(dir) = chat_log_dir {
            builder = builder.chat_log_dir(dir);
        }
        builder.build()
    }

    /// 判定单条命令：黑名单先行 → 缓存 → 模型判定 → 解析失败回退本地规则
    pub async fn judge(&self, command: &str, intent: &str) -> OpsRiskVerdict {
        if let Some(v) = blacklist_verdict(command, intent) {
            return v;
        }
        if let Some(v) = self.cache.lock().unwrap().get(command) {
            return v.clone();
        }

        let verdict = match self.ask_model(command).await {
            Ok(answer) => parse_verdict(&answer).unwrap_or_else(|| {
                tracing::warn!(answer = %answer, "[ops] 风险判定模型输出解析失败，回退本地规则");
                fallback_verdict(command, intent)
            }),
            Err(e) => {
                tracing::warn!(error = %e, "[ops] 风险判定模型调用失败，回退本地规则");
                fallback_verdict(command, intent)
            }
        };

        let mut cache = self.cache.lock().unwrap();
        if cache.len() >= CACHE_CAPACITY {
            cache.clear();
        }
        cache.insert(command.to_string(), verdict.clone());
        verdict
    }

    async fn ask_model(&self, command: &str) -> Result<String, String> {
        use crab_chatmodel::ChatAiModel;
        let mut ctx = ChatContextManager::new();
        ctx.add_user_message(&JUDGE_PROMPT.replace("{command}", command));
        let instance = Self::build_instance(&self.config, ctx, self.chat_log_dir.as_deref())?;
        let answer = match instance {
            ChatModelInstance::OpenAi(m) => m.send_to_ai("ops-command-risk-judge").await,
            ChatModelInstance::DeepSeek(m) => m.send_to_ai("ops-command-risk-judge").await,
            ChatModelInstance::Doubao(m) => m.send_to_ai("ops-command-risk-judge").await,
            ChatModelInstance::GLM(m) => m.send_to_ai("ops-command-risk-judge").await,
            ChatModelInstance::Kimi(m) => m.send_to_ai("ops-command-risk-judge").await,
            ChatModelInstance::MiniMax(m) => m.send_to_ai("ops-command-risk-judge").await,
            ChatModelInstance::Qwen(m) => m.send_to_ai("ops-command-risk-judge").await,
            ChatModelInstance::OpenRouter(m) => m.send_to_ai("ops-command-risk-judge").await,
            ChatModelInstance::ServerRemote(m) => m.send_to_ai("ops-command-risk-judge").await,
        }
        .map_err(|e| format!("调用判定模型失败: {}", e))?;
        Ok(answer.text_content().trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ─── 解析 ────────────────────────────────────────────────

    #[test]
    fn parse_single_pipe_line() {
        let v = parse_verdict("high|删除 /var/log 下 30 天前的归档日志|删除后不可恢复").unwrap();
        assert_eq!(v.level, "high");
        assert_eq!(v.explanation, "删除 /var/log 下 30 天前的归档日志");
        assert_eq!(v.impact, "删除后不可恢复");
    }

    #[test]
    fn parse_tolerates_surrounding_lines() {
        let answer = "分析结果如下：\nsafe|查看磁盘使用率|仅读取，不修改任何文件\n以上。";
        let v = parse_verdict(answer).unwrap();
        assert_eq!(v.level, "safe");
    }

    #[test]
    fn parse_impact_may_contain_pipe() {
        let v = parse_verdict("medium|安装软件包|会修改 /usr 与 /var | 需要网络下载").unwrap();
        assert_eq!(v.impact, "会修改 /usr 与 /var | 需要网络下载");
    }

    #[test]
    fn parse_rejects_unknown_level_and_garbage() {
        assert!(parse_verdict("very-high|删除文件|不可恢复").is_none());
        assert!(parse_verdict("无法判定该命令").is_none());
        assert!(parse_verdict("high|只有两段").is_none());
        assert!(parse_verdict("").is_none());
    }

    #[test]
    fn parse_all_five_levels() {
        for level in ["safe", "low", "medium", "high", "critical"] {
            let v = parse_verdict(&format!("{}|解释|影响", level)).unwrap();
            assert_eq!(v.level, level);
        }
    }

    // ─── 黑名单 ──────────────────────────────────────────────

    #[test]
    fn blacklist_hits_dangerous_commands() {
        let cases = [
            "rm -rf /",
            "rm -rf /var/lib/mysql",
            "rm -fr /tmp/data",
            "rm --recursive --force /data",
            "mkfs.ext4 /dev/sda1",
            "mkfs /dev/sdb",
            "dd if=/dev/zero of=/dev/sda bs=1M",
            ":(){ :|:& };:",
            "shutdown -h now",
            "poweroff",
            "halt",
            "init 0",
        ];
        for cmd in cases {
            assert!(
                blacklist_verdict(cmd, "").is_some(),
                "应命中黑名单: {}",
                cmd
            );
        }
    }

    #[test]
    fn blacklist_ignores_normal_commands() {
        let cases = [
            "ls -la /var/log",
            "rm -f /tmp/app/tmp-file.txt",
            "rm -r /tmp/app/cache",
            "systemctl restart nginx",
            "df -h",
            "cat /etc/os-release",
            "dd if=/dev/zero of=/tmp/test.img bs=1M count=10",
        ];
        for cmd in cases {
            assert!(
                blacklist_verdict(cmd, "").is_none(),
                "不应命中黑名单: {}",
                cmd
            );
        }
    }

    #[test]
    fn blacklist_verdict_uses_intent_as_explanation() {
        let v = blacklist_verdict("rm -rf /", "清理根目录").unwrap();
        assert_eq!(v.level, LEVEL_CRITICAL);
        assert_eq!(v.explanation, "清理根目录");
    }

    // ─── 本地回退 ────────────────────────────────────────────

    #[test]
    fn fallback_marks_mutation_commands_high() {
        let cases = [
            "systemctl restart nginx",
            "service mysql stop",
            "apt-get install nginx",
            "echo hello > /etc/app.conf",
            "sed -i 's/a/b/' /etc/hosts",
            "kill -9 1234",
            "chmod 755 /opt/app/run.sh",
            "mv /var/log/a.log /var/log/b.log",
        ];
        for cmd in cases {
            let v = fallback_verdict(cmd, "");
            assert_eq!(v.level, LEVEL_HIGH, "应判定 high: {}", cmd);
        }
    }

    #[test]
    fn fallback_marks_readonly_commands_safe() {
        let cases = [
            "df -h",
            "free -m",
            "systemctl status nginx",
            "tail -n 100 /var/log/syslog",
            "ps aux | grep java",
            "ss -tlnp",
        ];
        for cmd in cases {
            let v = fallback_verdict(cmd, "");
            assert_eq!(v.level, LEVEL_SAFE, "应判定 safe: {}", cmd);
        }
    }

    #[test]
    fn fallback_explanation_prefers_intent_then_summary() {
        let v = fallback_verdict("df -h", "查看磁盘占用");
        assert_eq!(v.explanation, "查看磁盘占用");

        let long_cmd = format!("echo {}", "x".repeat(200));
        let v = fallback_verdict(&long_cmd, "");
        assert!(v.explanation.chars().count() <= 81);
        assert!(v.explanation.ends_with('…'));
    }

    #[test]
    fn command_summary_flattens_newlines() {
        assert_eq!(command_summary("a\nb"), "a ; b");
    }

    // ─── 确认执行等级阈值 ────────────────────────────────────

    #[test]
    fn needs_confirmation_threshold_critical() {
        // critical：仅非常危险需要确认
        assert!(needs_confirmation(LEVEL_CRITICAL, LEVEL_CRITICAL));
        assert!(!needs_confirmation(LEVEL_HIGH, LEVEL_CRITICAL));
        assert!(!needs_confirmation(LEVEL_MEDIUM, LEVEL_CRITICAL));
        assert!(!needs_confirmation(LEVEL_LOW, LEVEL_CRITICAL));
        assert!(!needs_confirmation(LEVEL_SAFE, LEVEL_CRITICAL));
    }

    #[test]
    fn needs_confirmation_threshold_high() {
        // high：高及其以上需要确认
        assert!(needs_confirmation(LEVEL_HIGH, LEVEL_HIGH));
        assert!(needs_confirmation(LEVEL_CRITICAL, LEVEL_HIGH));
        assert!(!needs_confirmation(LEVEL_MEDIUM, LEVEL_HIGH));
        assert!(!needs_confirmation(LEVEL_LOW, LEVEL_HIGH));
        assert!(!needs_confirmation(LEVEL_SAFE, LEVEL_HIGH));
    }

    #[test]
    fn needs_confirmation_threshold_low() {
        // low：低及其以上需要确认
        assert!(needs_confirmation(LEVEL_LOW, LEVEL_LOW));
        assert!(needs_confirmation(LEVEL_MEDIUM, LEVEL_LOW));
        assert!(needs_confirmation(LEVEL_HIGH, LEVEL_LOW));
        assert!(needs_confirmation(LEVEL_CRITICAL, LEVEL_LOW));
        assert!(!needs_confirmation(LEVEL_SAFE, LEVEL_LOW));
    }

    #[test]
    fn needs_confirmation_threshold_safe() {
        // safe（无风险）：无风险及其以上需要确认 → 所有等级均需确认
        assert!(needs_confirmation(LEVEL_SAFE, LEVEL_SAFE));
        assert!(needs_confirmation(LEVEL_LOW, LEVEL_SAFE));
        assert!(needs_confirmation(LEVEL_MEDIUM, LEVEL_SAFE));
        assert!(needs_confirmation(LEVEL_HIGH, LEVEL_SAFE));
        assert!(needs_confirmation(LEVEL_CRITICAL, LEVEL_SAFE));
    }

    #[test]
    fn needs_confirmation_threshold_auto() {
        // auto（所有等级自动执行）：任何等级均无需确认
        assert!(!needs_confirmation(LEVEL_SAFE, LEVEL_AUTO));
        assert!(!needs_confirmation(LEVEL_LOW, LEVEL_AUTO));
        assert!(!needs_confirmation(LEVEL_MEDIUM, LEVEL_AUTO));
        assert!(!needs_confirmation(LEVEL_HIGH, LEVEL_AUTO));
        assert!(!needs_confirmation(LEVEL_CRITICAL, LEVEL_AUTO));
    }
}
