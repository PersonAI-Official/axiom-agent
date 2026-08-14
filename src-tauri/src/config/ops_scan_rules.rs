//! 自动扫描内置规则库（§3.2）
//!
//! 规则全部为**只读命令**（safe 级，不经人工确认），覆盖三类：
//! - **security**：安全基线（空密码账户 / UID 0 / SSH 配置 / 关键文件权限 / 可疑监听 / 暴破迹象
//!   / sudo NOPASSWD / 高危端口暴露 / Docker API 暴露 / ld.so.preload 注入 / SELinux / 密码不过期）
//! - **fault**：故障类（inode 耗尽 / 只读挂载 / OOM / core dump / 僵尸进程 / systemd failed 单元
//!   / 磁盘 I/O 错误 / D 状态进程 / SMART 异常）
//! - **anomaly**：异常隐患（日志体积 / /tmp 堆积 / 句柄接近上限 / TIME_WAIT / 负载核数比
//!   / 已删除文件被占用 / swap 高占用 / journal 超限 / 疑似挖矿进程）
//!
//! 命中约定：规则命令输出**为空或 "0" 视为通过**，否则输出作为 evidence 整条生成 finding。
//!
//! `heavy = true` 为重规则（全盘遍历 / 全包校验等高开销探测），默认禁用；
//! 用户级启停覆盖持久化在 `system_config` 的 `opsScanRuleStates`
//!（逗号分隔 `id=0`/`id=1`），无覆盖时默认 `!heavy`。

use std::collections::HashMap;

use serde::Serialize;

/// 规则启停覆盖的 system_config 键
pub const RULE_STATES_KEY: &str = "opsScanRuleStates";

/// 扫描规则（内置静态表，id 仅含小写字母/数字/下划线，供 `@@RULE_<id>@@` 分段标记）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanRule {
    pub id: &'static str,
    /// security / fault / anomaly
    pub category: &'static str,
    /// info / warning / critical
    pub level: &'static str,
    pub title: &'static str,
    /// 隐患说明（写入 finding.detail）
    pub desc: &'static str,
    /// 只读探测命令；输出为空或 "0" 视为通过，否则输出即证据
    pub command: &'static str,
    /// 重规则（高开销探测），无用户覆盖时默认禁用
    pub heavy: bool,
}

/// 内置规则库
pub fn builtin_rules() -> &'static [ScanRule] {
    &BUILTIN_RULES
}

/// 解析 `opsScanRuleStates` 配置值（逗号分隔 `id=0`/`id=1`），非法项忽略
pub fn parse_rule_states(value: &str) -> HashMap<String, bool> {
    let mut states = HashMap::new();
    for item in value.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let Some((id, flag)) = item.split_once('=') else {
            continue;
        };
        let id = id.trim();
        if id.is_empty() {
            continue;
        }
        match flag.trim() {
            "1" => states.insert(id.to_string(), true),
            "0" => states.insert(id.to_string(), false),
            _ => continue,
        };
    }
    states
}

/// 序列化规则启停覆盖（按 id 排序，保证输出稳定）
pub fn serialize_rule_states(states: &HashMap<String, bool>) -> String {
    let mut items: Vec<(&String, &bool)> = states.iter().collect();
    items.sort_unstable_by(|a, b| a.0.cmp(b.0));
    items
        .into_iter()
        .map(|(id, enabled)| format!("{}={}", id, if *enabled { 1 } else { 0 }))
        .collect::<Vec<_>>()
        .join(",")
}

/// 规则的有效启用状态：有覆盖按覆盖，否则轻规则启用、重规则禁用
pub fn rule_enabled(rule: &ScanRule, states: &HashMap<String, bool>) -> bool {
    states.get(rule.id).copied().unwrap_or(!rule.heavy)
}

static BUILTIN_RULES: [ScanRule; 34] = [
    // ─── security ────────────────────────────────────────────
    ScanRule {
        id: "sec_empty_password",
        category: "security",
        level: "critical",
        title: "存在空密码账户",
        desc: "/etc/shadow 中存在密码字段为空的账户，可被无密码直接登录。",
        command: "awk -F: '$2==\"\" {print $1}' /etc/shadow 2>/dev/null | head -20",
        heavy: false,
    },
    ScanRule {
        id: "sec_uid0",
        category: "security",
        level: "critical",
        title: "存在 root 以外的 UID 0 账户",
        desc: "UID 0 账户拥有 root 同等权限，通常意味着后门账户。",
        command: "awk -F: '$3==0 && $1!=\"root\" {print $1}' /etc/passwd 2>/dev/null",
        heavy: false,
    },
    ScanRule {
        id: "sec_ssh_root_login",
        category: "security",
        level: "warning",
        title: "SSH 允许 root 直接登录",
        desc: "sshd_config 中 PermitRootLogin yes，建议改为 no 并使用普通账户提权。",
        command: "grep -Ei '^[[:space:]]*PermitRootLogin[[:space:]]+yes' /etc/ssh/sshd_config 2>/dev/null",
        heavy: false,
    },
    ScanRule {
        id: "sec_ssh_password_auth",
        category: "security",
        level: "info",
        title: "SSH 开启口令认证",
        desc: "sshd_config 中 PasswordAuthentication yes，存在口令暴破风险，建议仅密钥登录。",
        command: "grep -Ei '^[[:space:]]*PasswordAuthentication[[:space:]]+yes' /etc/ssh/sshd_config 2>/dev/null",
        heavy: false,
    },
    ScanRule {
        id: "sec_world_writable_keyfile",
        category: "security",
        level: "critical",
        title: "关键系统文件全局可写",
        desc: "/etc/passwd、/etc/shadow、/etc/sudoers 存在其他用户可写权限，可被提权篡改。",
        command: "find /etc/passwd /etc/shadow /etc/sudoers -perm -o+w 2>/dev/null",
        heavy: false,
    },
    ScanRule {
        id: "sec_telnet_listen",
        category: "security",
        level: "warning",
        title: "检测到 Telnet 端口监听",
        desc: "23 端口处于监听状态，Telnet 明文传输口令，建议停用并改用 SSH。",
        command: "ss -tln 2>/dev/null | awk '$4 ~ /:23$/ {print}' | head -10",
        heavy: false,
    },
    ScanRule {
        id: "sec_failed_logins",
        category: "security",
        level: "warning",
        title: "近期存在大量失败登录",
        desc: "lastb / secure / auth.log 中记录近期失败登录，可能存在口令暴破尝试。",
        command: "{ lastb -n 20 2>/dev/null | grep -v 'begins'; grep 'Failed password' /var/log/secure 2>/dev/null | tail -10; grep 'Failed password' /var/log/auth.log 2>/dev/null | tail -10; } | head -20",
        heavy: false,
    },
    ScanRule {
        id: "sec_sudo_nopasswd",
        category: "security",
        level: "critical",
        title: "sudoers 存在 NOPASSWD 配置",
        desc: "sudoers 或 sudoers.d 中配置了 NOPASSWD，对应账户可免密提权，易被利用横向移动。",
        command: "grep -rE 'NOPASSWD' /etc/sudoers /etc/sudoers.d/ 2>/dev/null | head -10",
        heavy: false,
    },
    ScanRule {
        id: "sec_ssh_empty_password",
        category: "security",
        level: "critical",
        title: "SSH 允许空口令登录",
        desc: "sshd_config 中 PermitEmptyPasswords yes，空密码账户可直接通过 SSH 登录。",
        command: "grep -Ei '^[[:space:]]*PermitEmptyPasswords[[:space:]]+yes' /etc/ssh/sshd_config 2>/dev/null",
        heavy: false,
    },
    ScanRule {
        id: "sec_exposed_ports",
        category: "security",
        level: "critical",
        title: "高危服务端口对外监听",
        desc: "Redis/MySQL/MongoDB/ES/Memcached 绑定在 0.0.0.0 或 :: 上，数据服务直接暴露公网。",
        command: "ss -tln 2>/dev/null | grep -E '(0\\.0\\.0\\.0|\\*|\\[::\\]):(6379|3306|27017|9200|11211)' | head -10",
        heavy: false,
    },
    ScanRule {
        id: "sec_docker_api",
        category: "security",
        level: "critical",
        title: "Docker API 2375 端口未加密暴露",
        desc: "Docker daemon 的 2375 端口明文监听，任何可访问者均可直接控制容器等同 root。",
        command: "ss -tln 2>/dev/null | grep ':2375' | head -5",
        heavy: false,
    },
    ScanRule {
        id: "sec_ld_preload",
        category: "security",
        level: "critical",
        title: "/etc/ld.so.preload 非空",
        desc: "ld.so.preload 存在有效条目，动态链接预加载是常见 rootkit 注入点，需人工确认来源。",
        command: "grep -v '^[[:space:]]*#' /etc/ld.so.preload 2>/dev/null | grep . | head -5",
        heavy: false,
    },
    ScanRule {
        id: "sec_selinux_off",
        category: "security",
        level: "warning",
        title: "SELinux 未处于 Enforcing",
        desc: "SELinux 为 Permissive 或 Disabled，失去强制访问控制保护（未安装 SELinux 时输出为空，视为通过）。",
        command: "getenforce 2>/dev/null | grep -viE '^enforcing'",
        heavy: false,
    },
    ScanRule {
        id: "sec_password_no_expire",
        category: "security",
        level: "info",
        title: "可登录账户密码超过 90 天不过期",
        desc: "/etc/shadow 中可登录账户未设置密码有效期或超过 90 天，长期不换密码增加泄露风险。",
        command: "awk -F: '$2!~/^[!*]/ && ($5==\"\" || $5+0>90) {print $1}' /etc/shadow 2>/dev/null | head -20",
        heavy: false,
    },
    // ─── fault ───────────────────────────────────────────────
    ScanRule {
        id: "fault_inode_exhaust",
        category: "fault",
        level: "warning",
        title: "文件系统 inode 即将耗尽",
        desc: "存在 inode 使用率 ≥90% 的挂载点，耗尽后将无法新建文件。",
        command: "df -i 2>/dev/null | awk 'NR>1 && $5+0 >= 90 {print}'",
        heavy: false,
    },
    ScanRule {
        id: "fault_readonly_mount",
        category: "fault",
        level: "critical",
        title: "存在只读挂载的文件系统",
        desc: "业务文件系统被以只读方式重新挂载，通常是内核检测到磁盘错误后的保护动作。",
        command: "awk '$4 ~ /(^|,)ro(,|$)/ && $3 !~ /^(proc|sysfs|devpts|devtmpfs|tmpfs|cgroup|cgroup2|securityfs|debugfs|pstore|bpf|tracefs|configfs|fusectl|mqueue|hugetlbfs|selinuxfs|squashfs|overlay|autofs|binfmt_misc|nsfs|efivarfs|rpc_pipefs|sunrpc|iso9660)$/ {print $1, $2}' /proc/mounts 2>/dev/null",
        heavy: false,
    },
    ScanRule {
        id: "fault_oom_killer",
        category: "fault",
        level: "critical",
        title: "近期触发过 OOM Killer",
        desc: "内核日志存在 out of memory / oom-kill 记录，有进程因内存耗尽被强杀。",
        command: "{ dmesg 2>/dev/null | grep -iE 'out of memory|oom-kill' | tail -5; journalctl -k -n 500 --no-pager 2>/dev/null | grep -iE 'out of memory|oom-kill' | tail -5; } | head -10",
        heavy: false,
    },
    ScanRule {
        id: "fault_coredump_pileup",
        category: "fault",
        level: "warning",
        title: "core dump 文件堆积",
        desc: "/var/crash 或 /var/lib/systemd/coredump 存在转储文件，说明有进程异常崩溃且占用磁盘。",
        command: "ls /var/crash /var/lib/systemd/coredump 2>/dev/null | grep -v '^$' | head -20",
        heavy: false,
    },
    ScanRule {
        id: "fault_zombie_process",
        category: "fault",
        level: "warning",
        title: "存在僵尸进程",
        desc: "输出僵尸进程数量，父进程未回收子进程，长期堆积会耗尽 PID。",
        command: "ps -eo stat 2>/dev/null | grep -c '^Z'",
        heavy: false,
    },
    ScanRule {
        id: "fault_systemd_failed",
        category: "fault",
        level: "warning",
        title: "存在 failed 状态的 systemd 服务",
        desc: "systemctl 列出处于 failed 状态的单元，服务启动失败或运行中崩溃，需检查日志。",
        command: "systemctl list-units --failed --no-legend --no-pager 2>/dev/null | head -20",
        heavy: false,
    },
    ScanRule {
        id: "fault_disk_io_error",
        category: "fault",
        level: "critical",
        title: "内核日志存在磁盘 I/O 错误",
        desc: "dmesg 中出现 I/O error / blk_update_request / medium error，磁盘或链路可能即将故障。",
        command: "dmesg 2>/dev/null | grep -iE 'I/O error|blk_update_request|medium error' | tail -5",
        heavy: false,
    },
    ScanRule {
        id: "fault_d_state",
        category: "fault",
        level: "warning",
        title: "D 状态进程过多",
        desc: "不可中断睡眠（D 状态）进程超过 5 个，通常是磁盘 IO 卡死或 NFS 挂起的征兆。",
        command: "ps -eo stat 2>/dev/null | grep -c '^D' | awk '$1 > 5 {print $1\" 个D状态进程\"}'",
        heavy: false,
    },
    ScanRule {
        id: "fault_smart",
        category: "fault",
        level: "warning",
        title: "磁盘 SMART 健康状态异常",
        desc: "smartctl 检测到磁盘整体健康 FAILED! 或存在 PRE-FAIL 属性，磁盘面临故障风险。",
        command: "command -v smartctl >/dev/null 2>&1 && { for d in $(smartctl --scan 2>/dev/null | awk '{print $1}'); do smartctl -H \"$d\" 2>/dev/null | grep -iE 'FAILED!|PRE-FAIL'; done; } | head -10",
        heavy: false,
    },
    // ─── anomaly ─────────────────────────────────────────────
    ScanRule {
        id: "anomaly_log_oversize",
        category: "anomaly",
        level: "warning",
        title: "日志目录体积超过阈值",
        desc: "/var/log 超过 2GB，可能挤占系统盘空间，建议检查日志轮转配置。",
        command: "du -sm /var/log 2>/dev/null | awk '$1 > 2048 {print $1\" MB /var/log\"}'",
        heavy: false,
    },
    ScanRule {
        id: "anomaly_tmp_pileup",
        category: "anomaly",
        level: "info",
        title: "/tmp 文件数量堆积",
        desc: "/tmp 下文件超过 10000 个，可能存在未清理的临时文件泄漏。",
        command: "find /tmp -xdev -type f 2>/dev/null | wc -l | awk '$1 > 10000 {print $1}'",
        heavy: false,
    },
    ScanRule {
        id: "anomaly_fd_near_limit",
        category: "anomaly",
        level: "warning",
        title: "系统句柄数接近上限",
        desc: "file-nr 已分配句柄超过上限的 80%，耗尽后无法打开文件与连接。",
        command: "awk '$3 > 0 && $1/$3 > 0.8 {print \"allocated=\"$1\" max=\"$3}' /proc/sys/fs/file-nr 2>/dev/null",
        heavy: false,
    },
    ScanRule {
        id: "anomaly_time_wait_pileup",
        category: "anomaly",
        level: "warning",
        title: "TIME_WAIT 连接堆积",
        desc: "TIME_WAIT 状态 TCP 连接超过 5000，高并发短连接场景可能耗尽本地端口。",
        command: "ss -tan state time-wait 2>/dev/null | wc -l | awk '$1 > 5000 {print $1}'",
        heavy: false,
    },
    ScanRule {
        id: "anomaly_load_high",
        category: "anomaly",
        level: "warning",
        title: "负载/核数比过高",
        desc: "5 分钟平均负载超过核数 2 倍，系统持续过载，可能存在进程堆积或 IO 瓶颈。",
        command: "awk -v n=\"$(nproc 2>/dev/null || echo 1)\" 'n > 0 && $2/n > 2 {print \"load5=\"$2\" cores=\"n}' /proc/loadavg 2>/dev/null",
        heavy: false,
    },
    ScanRule {
        id: "anomaly_deleted_open_files",
        category: "anomaly",
        level: "warning",
        title: "存在已删除但仍被占用的文件",
        desc: "文件已删除但仍被进程持有句柄，空间不释放，常见于日志未 reload 的服务。",
        command: "find /proc/[0-9]*/fd -lname '*deleted*' 2>/dev/null | head -20",
        heavy: false,
    },
    ScanRule {
        id: "anomaly_swap_high",
        category: "anomaly",
        level: "warning",
        title: "swap 使用率超过 50%",
        desc: "swap 使用过半，物理内存不足或存在内存泄漏，性能可能已明显下降。",
        command: "free 2>/dev/null | awk '/^Swap:/ && $2>0 && $3/$2 > 0.5 {print \"used=\"$3\" total=\"$2}'",
        heavy: false,
    },
    ScanRule {
        id: "anomaly_journal_oversize",
        category: "anomaly",
        level: "info",
        title: "systemd journal 日志超过 1GB",
        desc: "/var/log/journal 体积超过 1GB，建议通过 journalctl --vacuum 或 SystemMaxUse 收敛。",
        command: "du -sm /var/log/journal 2>/dev/null | awk '$1 > 1024 {print $1\" MB\"}'",
        heavy: false,
    },
    ScanRule {
        id: "anomaly_miner_process",
        category: "anomaly",
        level: "critical",
        title: "检测到疑似挖矿进程",
        desc: "进程列表中出现 xmrig / minerd / kdevtmpfsi / kinsing / watchbog 等已知挖矿程序特征。",
        command: "ps -eo args 2>/dev/null | grep -iE 'xmrig|minerd|kdevtmpfsi|kinsing|watchbog' | grep -v grep | head -10",
        heavy: false,
    },
    // ─── 重规则（默认禁用，可在规则管理中手动开启）─────────────
    ScanRule {
        id: "heavy_large_files",
        category: "anomaly",
        level: "warning",
        title: "全盘扫描大文件（>2GB）",
        desc: "全盘遍历查找超过 2GB 的文件，可能为失控的日志、转储或备份文件；扫描开销大，默认禁用。",
        command: "find / -xdev -type f -size +2G 2>/dev/null | head -20",
        heavy: true,
    },
    ScanRule {
        id: "heavy_pkg_integrity",
        category: "security",
        level: "info",
        title: "软件包完整性校验",
        desc: "rpm -Va / dpkg -V 校验已安装软件包文件是否被篡改；全量校验耗时长，默认禁用。",
        command: "{ command -v rpm >/dev/null 2>&1 && rpm -Va 2>/dev/null | head -30; command -v dpkg >/dev/null 2>&1 && dpkg -V 2>/dev/null | head -30; }",
        heavy: true,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_builtin_rules_basic() {
        let rules = builtin_rules();
        assert_eq!(rules.len(), 34);
        // id 唯一且只含安全字符（供 @@RULE_<id>@@ 标记拼接）
        let mut ids: Vec<&str> = rules.iter().map(|r| r.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), rules.len());
        for rule in rules {
            assert!(rule
                .id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'));
            assert!(["security", "fault", "anomaly"].contains(&rule.category));
            assert!(["info", "warning", "critical"].contains(&rule.level));
            assert!(!rule.command.is_empty());
        }
        // 三类均有覆盖
        for category in ["security", "fault", "anomaly"] {
            assert!(rules.iter().any(|r| r.category == category));
        }
    }

    #[test]
    fn test_heavy_rules() {
        let rules = builtin_rules();
        let heavy: Vec<&str> = rules.iter().filter(|r| r.heavy).map(|r| r.id).collect();
        assert_eq!(heavy, ["heavy_large_files", "heavy_pkg_integrity"]);
        // 轻规则远多于重规则
        assert!(rules.iter().filter(|r| !r.heavy).count() >= 30);
    }

    #[test]
    fn test_parse_rule_states() {
        let states = parse_rule_states("sec_uid0=0, heavy_large_files=1 ,bad,foo=2,=1,sec_telnet_listen=0");
        assert_eq!(states.len(), 3);
        assert_eq!(states.get("sec_uid0"), Some(&false));
        assert_eq!(states.get("heavy_large_files"), Some(&true));
        assert_eq!(states.get("sec_telnet_listen"), Some(&false));
        assert!(parse_rule_states("").is_empty());
        assert!(parse_rule_states("  , , ").is_empty());
    }

    #[test]
    fn test_serialize_rule_states_roundtrip() {
        let mut states = HashMap::new();
        states.insert("sec_uid0".to_string(), false);
        states.insert("heavy_large_files".to_string(), true);
        let serialized = serialize_rule_states(&states);
        assert_eq!(serialized, "heavy_large_files=1,sec_uid0=0");
        assert_eq!(parse_rule_states(&serialized), states);
        assert_eq!(serialize_rule_states(&HashMap::new()), "");
    }

    #[test]
    fn test_rule_enabled_default_and_override() {
        let light = builtin_rules().iter().find(|r| r.id == "sec_uid0").unwrap();
        let heavy = builtin_rules()
            .iter()
            .find(|r| r.id == "heavy_large_files")
            .unwrap();
        let empty = HashMap::new();
        // 无覆盖：轻启用、重禁用
        assert!(rule_enabled(light, &empty));
        assert!(!rule_enabled(heavy, &empty));
        // 覆盖优先于默认
        let mut states = HashMap::new();
        states.insert("sec_uid0".to_string(), false);
        states.insert("heavy_large_files".to_string(), true);
        assert!(!rule_enabled(light, &states));
        assert!(rule_enabled(heavy, &states));
    }
}
