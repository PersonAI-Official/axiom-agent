//! 命令安全分级：本地规则引擎，按 forbidden > high > low > readonly 优先级判定。
//! LLM 返回的 risk 不可信，一律以本模块 classify 结果为准。

use regex::Regex;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RiskLevel {
    Readonly,
    Low,
    High,
    Forbidden,
}

impl RiskLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            RiskLevel::Readonly => "readonly",
            RiskLevel::Low => "low",
            RiskLevel::High => "high",
            RiskLevel::Forbidden => "forbidden",
        }
    }
}

struct Rule {
    level: RiskLevel,
    pattern: &'static str,
}

/// 规则表：集中维护，按优先级从高到低排列（前面的先命中）。
/// 注意顺序即优先级，forbidden 规则必须排在最前。
const RULES: &[Rule] = &[
    // ============ forbidden：不可逆破坏性操作 ============
    Rule { level: RiskLevel::Forbidden, pattern: r"\brm\s+(-[a-zA-Z]+\s+)*-[a-zA-Z]*[rf][a-zA-Z]*[rf]?[a-zA-Z]*\s+(--\S+\s+)*(/\s*$|/\*\s*$)" }, // rm -rf / 或 /*
    Rule { level: RiskLevel::Forbidden, pattern: r"\bmkfs(\.\w+)?\b" },
    Rule { level: RiskLevel::Forbidden, pattern: r"\bdd\b[^;|&]*\bof=/dev/" }, // dd 写块设备
    Rule { level: RiskLevel::Forbidden, pattern: r":\s*\(\s*\)\s*\{\s*:\s*\|\s*:\s*&\s*\}\s*;\s*:" }, // fork 炸弹 :(){:|:&};:
    Rule { level: RiskLevel::Forbidden, pattern: r"\b(shutdown|poweroff|halt)\b" },
    Rule { level: RiskLevel::Forbidden, pattern: r">\s*/dev/sd[a-z]" }, // 重定向写裸盘
    Rule { level: RiskLevel::Forbidden, pattern: r"\bchmod\s+(-[a-zA-Z]+\s+)*-[a-zA-Z]*R[a-zA-Z]*\s+.*777\s+/\s*$" }, // chmod -R 777 /
    Rule { level: RiskLevel::Forbidden, pattern: r"\bchown\s+(-[a-zA-Z]+\s+)*-[a-zA-Z]*R[a-zA-Z]*\s+\S+\s+/\s*$" }, // chown -R xxx /
    Rule { level: RiskLevel::Forbidden, pattern: r"\bwipefs\b" },
    // ============ high：影响服务/数据/系统的写操作 ============
    Rule { level: RiskLevel::High, pattern: r"\brm\b" }, // rm 任意
    Rule { level: RiskLevel::High, pattern: r"\bsystemctl\s+(restart|stop|disable|mask)\b" },
    Rule { level: RiskLevel::High, pattern: r"\b(kill|killall|pkill)\b" },
    Rule { level: RiskLevel::High, pattern: r"\b(useradd|userdel|usermod|passwd)\b" },
    Rule { level: RiskLevel::High, pattern: r"\b(apt|apt-get|yum|dnf|zypper|pacman)\b[^;|&]*\b(install|remove|purge|erase|autoremove)\b" }, // 包管理安装/卸载
    Rule { level: RiskLevel::High, pattern: r"(>|>>)\s*/(etc|bin|sbin|usr|boot|lib|lib64)(/|\s|$)" }, // 重定向写系统路径
    Rule { level: RiskLevel::High, pattern: r"\bcrontab\s+(-\S*\s*)*-r\b" },
    Rule { level: RiskLevel::High, pattern: r"\biptables\b" },
    Rule { level: RiskLevel::High, pattern: r"\breboot\b" },
    Rule { level: RiskLevel::High, pattern: r"\bdocker\s+(stop|rm|kill|rmi)\b" }, // docker 停止/删除容器与镜像
    // ============ low：一般写操作 ============
    Rule { level: RiskLevel::Low, pattern: r"\b(mkdir|touch|cp|mv|ln)\b" },
    Rule { level: RiskLevel::Low, pattern: r"\bsed\b[^;|&]*\s-i\b" }, // sed -i 原地编辑
    Rule { level: RiskLevel::Low, pattern: r"\bsystemctl\s+(start|enable|reload|unmask)\b" },
    Rule { level: RiskLevel::Low, pattern: r"\bjournalctl\b[^;|&]*--vacuum" },
    Rule { level: RiskLevel::Low, pattern: r"\bdocker\s+(run|build|create|exec|start|restart|pull|push|tag|compose)\b" }, // docker stop/rm 之外的写
    Rule { level: RiskLevel::Low, pattern: r"\becho\b[^;|&]*>{1,2}" }, // echo > / >> 写文件（非系统路径）
    Rule { level: RiskLevel::Low, pattern: r"(^|[;&|]\s*)(cat\b[^;|&]*|printf\b[^;|&]*)>{1,2}\s*[^/]" }, // 重定向写相对路径
];

fn compiled_rules() -> &'static Vec<(RiskLevel, Regex)> {
    static RULES_COMPILED: OnceLock<Vec<(RiskLevel, Regex)>> = OnceLock::new();
    RULES_COMPILED.get_or_init(|| {
        RULES.iter()
            .map(|r| (r.level, Regex::new(r.pattern).expect("安全分级规则正则无效")))
            .collect()
    })
}

/// 只读命令白名单（显式标注，默认也是 readonly；用于可读性与防御未知写法）
fn readonly_whitelist() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"^\s*(ls|cat|df|free|ps|top|uptime|systemctl\s+status|journalctl|tail|head|grep|find|ss|netstat|ip\s+a|ip\s+addr|uname|whoami|pwd|env|lsof|du|stat|wc|date)\b",
        )
        .expect("只读白名单正则无效")
    })
}

/// 对命令进行安全分级。返回 readonly/low/high/forbidden 之一。
pub fn classify(cmd: &str) -> RiskLevel {
    let cmd = cmd.trim();
    if cmd.is_empty() {
        return RiskLevel::Readonly;
    }
    for (level, re) in compiled_rules() {
        if re.is_match(cmd) {
            return *level;
        }
    }
    // 显式只读白名单与兜底默认均为 readonly
    let _ = readonly_whitelist();
    RiskLevel::Readonly
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forbidden_examples() {
        assert_eq!(classify("rm -rf /"), RiskLevel::Forbidden);
        assert_eq!(classify("rm -rf /*"), RiskLevel::Forbidden);
        assert_eq!(classify("shutdown -h now"), RiskLevel::Forbidden);
        assert_eq!(classify("poweroff"), RiskLevel::Forbidden);
        assert_eq!(classify("dd if=/dev/zero of=/dev/sda bs=1M"), RiskLevel::Forbidden);
        assert_eq!(classify("mkfs.ext4 /dev/sdb1"), RiskLevel::Forbidden);
        assert_eq!(classify(":(){:|:&};:"), RiskLevel::Forbidden);
        assert_eq!(classify("chmod -R 777 /"), RiskLevel::Forbidden);
        assert_eq!(classify("wipefs -a /dev/sda"), RiskLevel::Forbidden);
    }

    #[test]
    fn high_examples() {
        assert_eq!(classify("rm -rf /var/log/*.old"), RiskLevel::High);
        assert_eq!(classify("rm /tmp/a.txt"), RiskLevel::High);
        assert_eq!(classify("systemctl restart nginx"), RiskLevel::High);
        assert_eq!(classify("systemctl stop postgresql"), RiskLevel::High);
        assert_eq!(classify("kill -9 1234"), RiskLevel::High);
        assert_eq!(classify("apt-get install nginx"), RiskLevel::High);
        assert_eq!(classify("yum remove httpd"), RiskLevel::High);
        assert_eq!(classify("echo 1 > /etc/sysctl.conf"), RiskLevel::High);
        assert_eq!(classify("iptables -A INPUT -p tcp --dport 80 -j ACCEPT"), RiskLevel::High);
        assert_eq!(classify("reboot"), RiskLevel::High);
        assert_eq!(classify("docker stop web"), RiskLevel::High);
    }

    #[test]
    fn low_examples() {
        assert_eq!(classify("mkdir /tmp/test"), RiskLevel::Low);
        assert_eq!(classify("touch /tmp/a"), RiskLevel::Low);
        assert_eq!(classify("cp /tmp/a /tmp/b"), RiskLevel::Low);
        assert_eq!(classify("systemctl reload nginx"), RiskLevel::Low);
        assert_eq!(classify("systemctl start redis"), RiskLevel::Low);
        assert_eq!(classify("sed -i 's/a/b/' /tmp/f.txt"), RiskLevel::Low);
        assert_eq!(classify("journalctl --vacuum-time=7d"), RiskLevel::Low);
        assert_eq!(classify("docker run -d nginx"), RiskLevel::Low);
        assert_eq!(classify("echo hello > /tmp/out.txt"), RiskLevel::Low);
    }

    #[test]
    fn readonly_examples() {
        assert_eq!(classify("ls -la /var/log"), RiskLevel::Readonly);
        assert_eq!(classify("df -h"), RiskLevel::Readonly);
        assert_eq!(classify("free -h"), RiskLevel::Readonly);
        assert_eq!(classify("ps aux --sort=-%cpu | head -8"), RiskLevel::Readonly);
        assert_eq!(classify("uptime"), RiskLevel::Readonly);
        assert_eq!(classify("systemctl status nginx"), RiskLevel::Readonly);
        assert_eq!(classify("tail -n 50 /var/log/postgresql/pg-slow.log"), RiskLevel::Readonly);
        assert_eq!(classify("ss -tlnp"), RiskLevel::Readonly);
        assert_eq!(classify("cat /etc/os-release"), RiskLevel::Readonly);
        assert_eq!(classify("df -h && du -sh /var/* 2>/dev/null | sort -h | tail -5"), RiskLevel::Readonly);
    }

    #[test]
    fn compound_commands_take_highest_risk() {
        // 复合命令中包含 rm，整体应为 high
        assert_eq!(classify("uptime && rm -rf /var/log/*.old"), RiskLevel::High);
    }
}
