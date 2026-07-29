//! 本地规则引擎：LLM 未配置或失败时的回退方案。
//! 规则移植自前端 mock（输入包含关键字即命中），兜底「通用诊断」。

use super::GeneratedCommand;

struct Rule {
    keywords: &'static [&'static str],
    command: &'static str,
    intent: &'static str,
    explanation: &'static str,
    impact: Option<&'static str>,
}

const RULES: &[Rule] = &[
    Rule {
        keywords: &["磁盘", "disk", "df", "空间"],
        command: "df -h && du -sh /var/* 2>/dev/null | sort -h | tail -5",
        intent: "磁盘诊断",
        explanation: "查看各分区使用率，并列出 /var 下占用最大的 5 个目录",
        impact: None,
    },
    Rule {
        keywords: &["内存", "memory", "free", "ram"],
        command: "free -h && echo --- && ps aux --sort=-%mem | head -6",
        intent: "内存诊断",
        explanation: "查看内存使用情况，并列出占用内存最高的 5 个进程",
        impact: None,
    },
    Rule {
        keywords: &["重启", "nginx", "reload", "restart"],
        command: "systemctl reload nginx",
        intent: "服务管理",
        explanation: "平滑重载 nginx 配置（不中断现有连接）",
        impact: Some("会使 nginx 重新加载配置，期间配置错误可能导致重载失败"),
    },
    Rule {
        keywords: &["慢", "slow", "日志", "log"],
        command: "tail -n 50 /var/log/postgresql/pg-slow.log",
        intent: "日志诊断",
        explanation: "查看 PostgreSQL 慢查询日志最近 50 条",
        impact: None,
    },
    Rule {
        keywords: &["rm", "删除", "清理", "delete"],
        command: "rm -rf /var/log/*.old",
        intent: "清理操作",
        explanation: "删除 /var/log 下所有 .old 后缀的历史日志文件",
        impact: Some("文件删除后不可恢复，请确认这些日志不再需要"),
    },
    Rule {
        keywords: &["进程", "top", "cpu", "ps"],
        command: "ps aux --sort=-%cpu | head -8",
        intent: "进程诊断",
        explanation: "列出 CPU 占用最高的 7 个进程",
        impact: None,
    },
];

/// 按关键字命中规则生成命令；全部未命中时回退「通用诊断」。
pub fn generate(user_text: &str) -> GeneratedCommand {
    let text = user_text.to_lowercase();
    for rule in RULES {
        if rule.keywords.iter().any(|kw| text.contains(&kw.to_lowercase())) {
            return GeneratedCommand {
                intent: rule.intent.to_string(),
                command: rule.command.to_string(),
                explanation: rule.explanation.to_string(),
                impact: rule.impact.map(|s| s.to_string()),
            };
        }
    }
    // 兜底：通用诊断
    GeneratedCommand {
        intent: "通用诊断".to_string(),
        command: "uptime && systemctl --failed".to_string(),
        explanation: "查看系统负载与运行时长，并列出处于失败状态的服务".to_string(),
        impact: None,
    }
}
