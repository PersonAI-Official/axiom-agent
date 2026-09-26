//! 运维命令风险判定器（五级风险分级）
//!
//! 对应设计文档: `docs/2026-07-29-服务器运维模式实施方案.md` §4.4
//!
//! 采用模型构建与缓存模式：
//! low 档快速对话模型一次性生成「五级风险等级 + 命令解释 + 影响说明」，
//! 输出格式为单行管道 `等级|命令解释|影响说明`（容忍多行输出，取首个可解析行）。
//!
//! - 完全依赖 low 档模型判定，不做本地黑名单/特征正则拦截（避免对引号内字符串误判）
//! - 模型不可用（`try_new` 返回 None）或输出解析失败时回退保守默认：
//!   统一按 `high`（需人工确认）处理，解释降级为命令截断摘要
//! - 判定结果按命令文本缓存，上限 128 条（超过清空重建）

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crab_chatmodel::builder::ChatModelInstance;
use crab_chatmodel::{ChatAiModelBuilder, ChatAiModelConfig, ChatContextManager};

/// 判定结果缓存上限，超过后清空重建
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

/// 历史命令与判定结果（供风险判定模型结合上下文判断，最多 10 条）
#[derive(Debug, Clone)]
pub struct OpsRiskHistoryItem {
    /// 历史命令原文
    pub command: String,
    /// 历史判定结果（safe / low / medium / high / critical）
    pub risk: String,
}

const JUDGE_PROMPT: &str = r#"你是服务器运维命令风险审查员。对下面这条将在目标服务器（Linux 或 Windows）上执行的操作命令做风险分级，并给出命令解释与影响说明。

风险等级（五选一）：
- critical：不可逆破坏性操作（rm -rf 关键路径、mkfs、dd 写设备、fork 炸弹、关机等）
- high：重要变更（删除/清理数据、重启或停止服务、修改系统配置、批量操作）
- medium：有限变更（写应用层文件、重载配置、安装/更新包、创建清理临时文件）
- low：可回滚的轻微变更（创建普通文件、启动服务、读取并写日志）
- safe：纯只读（查询、诊断、状态采集）

{history_section}命令：
{command}

严格按以下格式只输出一行（不要输出任何其他内容）：
等级|命令解释|影响说明

示例：
high|删除 /var/log 下 30 天前的归档日志以释放磁盘空间|删除后不可恢复，误删可能影响审计追溯
safe|查看各分区磁盘使用率并列出 /var 下占用最大的 5 个目录|仅读取，不修改任何文件"#;

/// 组装历史命令上下文段落（无历史时返回空串）
fn build_history_section(history: &[OpsRiskHistoryItem]) -> String {
    if history.is_empty() {
        return String::new();
    }
    let mut s = String::from(
        "该服务器近期已执行并判定的历史命令（当前命令可能是执行其中写入的脚本，请结合历史判断其真实风险）：\n",
    );
    for (i, h) in history.iter().enumerate() {
        s.push_str(&format!("{}. [{}] {}\n", i + 1, h.risk, h.command));
    }
    s.push('\n');
    s
}

/// 判定缓存键：命令 + 历史命令与判定结果（历史变化时结果可能不同，须参与缓存）
fn build_cache_key(command: &str, history: &[OpsRiskHistoryItem]) -> String {
    if history.is_empty() {
        return command.to_string();
    }
    let mut key = String::with_capacity(command.len() + history.len() * 32);
    key.push_str(command);
    for h in history {
        key.push('\u{1}');
        key.push_str(&h.command);
        key.push('\u{1}');
        key.push_str(&h.risk);
    }
    key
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

/// 模型不可用/输出解析失败时的兜底判定：不做正则判断，统一按高风险（需人工确认）处理
pub fn fallback_verdict(command: &str, intent: &str) -> OpsRiskVerdict {
    OpsRiskVerdict {
        level: LEVEL_HIGH.to_string(),
        explanation: if intent.is_empty() {
            command_summary(command)
        } else {
            intent.to_string()
        },
        impact: "风险判定模型不可用，无法自动分级，按高风险处理，需人工确认".to_string(),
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

/// 风险等级是否超过阈值（严格大于）
///
/// 用于无人值守告警分析处理流程的执行等级限制：配置值为允许自动执行的最高等级，
/// 超过该等级才直接拒绝执行（`should_reject_in_auto_flow` / `should_reject_in_db_auto_flow`）
pub fn exceeds_level(risk_level: &str, threshold: &str) -> bool {
    risk_level_rank(risk_level) > risk_level_rank(threshold)
}

/// 基于 low 档快速对话模型的运维命令风险判定器
///
/// 判定结果按命令文本缓存；模型配置不完整时 `try_new` 返回 `None`，
/// 调用方回退 [`fallback_verdict`]。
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

    /// 判定单条命令：缓存 → 模型判定 → 解析失败回退保守默认。
    /// `history` 为该服务器近期的历史命令与判定结果（可为空），随当前命令一并提供给模型参考。
    pub async fn judge(
        &self,
        command: &str,
        intent: &str,
        history: &[OpsRiskHistoryItem],
    ) -> OpsRiskVerdict {
        let cache_key = build_cache_key(command, history);
        if let Some(v) = self.cache.lock().unwrap().get(&cache_key) {
            return v.clone();
        }

        let verdict = match self.ask_model(command, history).await {
            Ok(answer) => parse_verdict(&answer).unwrap_or_else(|| {
                tracing::warn!(answer = %answer, "[ops] 风险判定模型输出解析失败，回退保守默认");
                fallback_verdict(command, intent)
            }),
            Err(e) => {
                tracing::warn!(error = %e, "[ops] 风险判定模型调用失败，回退保守默认");
                fallback_verdict(command, intent)
            }
        };

        let mut cache = self.cache.lock().unwrap();
        if cache.len() >= CACHE_CAPACITY {
            cache.clear();
        }
        cache.insert(cache_key, verdict.clone());
        verdict
    }

    async fn ask_model(&self, command: &str, history: &[OpsRiskHistoryItem]) -> Result<String, String> {
        use crab_chatmodel::ChatAiModel;
        let prompt = JUDGE_PROMPT
            .replace("{history_section}", &build_history_section(history))
            .replace("{command}", command);
        let mut ctx = ChatContextManager::new();
        ctx.add_user_message(&prompt);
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

    // ─── 兜底判定 ────────────────────────────────────────────

    #[test]
    fn fallback_defaults_to_high_when_model_unavailable() {
        // 模型不可用/解析失败时不做正则判断，统一按高风险（需人工确认）处理
        let cases = [
            "df -h",
            "rm -rf /",
            "systemctl restart nginx",
            "echo hello > /etc/app.conf",
            "awk -F: '$7 !~ /nologin|false|sync|halt|shutdown/ {print $1}' /etc/shadow",
        ];
        for cmd in cases {
            let v = fallback_verdict(cmd, "");
            assert_eq!(v.level, LEVEL_HIGH, "应判定 high: {}", cmd);
            assert!(
                v.impact.contains("人工确认"),
                "影响说明应提示人工确认: {}",
                cmd
            );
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

    // ─── 历史命令上下文 ──────────────────────────────────────

    #[test]
    fn history_section_empty_when_no_history() {
        assert_eq!(build_history_section(&[]), "");
    }

    #[test]
    fn history_section_lists_commands_with_risk() {
        let history = vec![
            OpsRiskHistoryItem {
                command: "cat > /tmp/x.sh <<'EOF'\nrm -rf /data\nEOF".to_string(),
                risk: "high".to_string(),
            },
            OpsRiskHistoryItem {
                command: "df -h".to_string(),
                risk: "safe".to_string(),
            },
        ];
        let s = build_history_section(&history);
        assert!(s.contains("1. [high] cat > /tmp/x.sh <<'EOF'"), "{}", s);
        assert!(s.contains("2. [safe] df -h"), "{}", s);
    }

    #[test]
    fn cache_key_changes_with_history() {
        let item = OpsRiskHistoryItem {
            command: "cat > /tmp/x.sh".to_string(),
            risk: "high".to_string(),
        };
        assert_ne!(
            build_cache_key("bash /tmp/x.sh", &[]),
            build_cache_key("bash /tmp/x.sh", std::slice::from_ref(&item))
        );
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

    #[test]
    fn exceeds_level_strictly_greater() {
        // 超过阈值才为 true，等于阈值不算超过
        assert!(exceeds_level(LEVEL_CRITICAL, LEVEL_HIGH));
        assert!(exceeds_level(LEVEL_HIGH, LEVEL_MEDIUM));
        assert!(!exceeds_level(LEVEL_HIGH, LEVEL_HIGH));
        assert!(!exceeds_level(LEVEL_MEDIUM, LEVEL_HIGH));
        assert!(!exceeds_level(LEVEL_CRITICAL, LEVEL_CRITICAL));
        assert!(!exceeds_level(LEVEL_SAFE, LEVEL_SAFE));
    }
}
