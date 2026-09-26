//! 自动扫描内置规则库（§3.2）
//!
//! 规则全部为**只读命令**（safe 级，不经人工确认），覆盖四类：
//! - **security**：安全基线（空密码账户 / UID 0 / SSH 配置 / 关键文件权限 / 可疑监听 / 暴破迹象
//!   / sudo NOPASSWD / 高危端口暴露 / Docker API 暴露 / ld.so.preload 注入 / SELinux / 密码不过期
//!   / cron 远程拉取 / 临时目录 SUID / /dev/shm 可执行 / authorized_keys 近期变更 / 矿池外连
//!   / 网卡混杂模式 / rhosts/netrc 后门 / 防火墙未启用 / 端口全开放 / 配置文件明文密码
//!   / 密码最小长度 / 密码复杂度模块 / 弱哈希算法 / 登录失败锁定 / 关键文件权限扩展
//!   / /tmp、/dev/shm 挂载选项 / auditd 审计 / 明文服务监听 / 隐藏进程 / 安全补丁 / 不活跃账户
//!   扩充：GRUB 口令 / login.defs 口令策略 / 密码历史 / umask / PAM nullok / SSH 加固细项与弱算法
//!   / TMOUT 会话超时 / su wheel 限制 / sudo、polkit 提权 CVE / sudo 独立日志
//!   / Docker 容器与 daemon 加固 / K8s 端口暴露 / Web 敏感文件与后台暴露 / HTTP 探测
//!   / 未授权服务探测 / TLS 证书与弱协议 / 内核与网络栈加固 / EOL 系统 / 时间同步
//!   / 关键二进制篡改 / 硬编码密钥 / 危险 file capabilities / hosts、DNS 篡改
//!   / LD_PRELOAD 环境变量 / 已删除映射 / 反弹 shell / WebShell / SSH 转发 / 隐藏内核模块
//!   / systemd 后门 / 日志文件与审计完整性 / 远程日志与轮转 / at、rc.local、旧版服务
//!   / 防火墙全放行 / NFS / SNMP 默认团体字）
//! - **fault**：故障类（inode 耗尽与占用大户目录排行 / 只读挂载 / OOM / core dump / 僵尸进程 / systemd failed 单元
//!   / 磁盘 I/O 错误 / D 状态进程 / SMART 异常）
//! - **anomaly**：异常隐患（日志体积 / /tmp 堆积 / 句柄接近上限 / 进程句柄泄漏 / TIME_WAIT / 负载核数比
//!   / 已删除文件被占用 / swap 高占用 / journal 超限 / 疑似挖矿进程 / 单进程 CPU 异常）
//! - **virus**：病毒/恶意程序（已知恶意进程指纹 / rootkit 模块 / 服务名与路径不符 / 系统目录新增非包管理二进制
//!   / 动态库驻留 / 隐藏命名可执行文件 / 持久化点位新增与下载执行 / /etc 新增可执行 / memfd 内存马 / 临时目录外连
//!   / 全盘 SUID 新增 / 全盘特征 / ELF 加壳）
//!
//! 另含 **数据库安全巡检**规则（§8，`db_sec_*` / `db_redis_*` 前缀、`probe = RuleProbe::Sql`、
//! category 仍归 security）：command 字段为检查项描述，实际只读查询按 (rule_id, db_type)
//! 由 `db_scan_queries` 提供，经数据源连接执行（不经 SSH）。
//!
//! **平台维度（`platform` 字段）**：上述 Linux 资产路径 / `proc` / `ss` 类规则一律
//! `RulePlatform::Linux`；数据库巡检规则（`probe = Sql`）与操作系统无关，为
//! `RulePlatform::Any`；`win_*` 前缀的 Windows 规则为 `RulePlatform::Windows`，command 是
//! **只读单行 PowerShell**，由 `cmd.exe /C` 在目标机执行，因此：
//! - 命令内**不得出现 `%`**（cmd 会先做 `%VAR%` 展开），环境变量用 `$env:XXX`，
//!   百分比数值一律用乘 100 + `[math]::Round` 表达；
//! - 命令内**不得出现双引号**（会提前闭合 `-Command "..."` 的引号），需要引号用 `[char]34`；
//!   其余字符串一律单引号；
//! - 缺失的注册表键 / 命令一律 `-ErrorAction SilentlyContinue` 或 `Test-Path` 兜底——
//!   报错文本会落到 stdout 被当成命中证据；
//! - Windows 规则集见 `win_sec_*` / `win_fault_*` / `win_anomaly_*` / `win_virus_*`。
//! 引擎按目标 OS 只下发匹配平台的规则（见 `ops_scan_engine::scan_server`）。
//!
//! 命中约定：规则命令输出**为空或 "0" 视为通过**，否则输出作为 evidence 整条生成 finding。
//!
//! `heavy = true` 为重规则（全盘遍历等高开销探测），默认禁用；
//! 用户级启停覆盖持久化在 `system_config` 的 `opsScanRuleStates`
//!（逗号分隔 `id=0`/`id=1`），无覆盖时默认 `!heavy`。
//!
//! 名单型病毒规则（`@@VIRUS_*@@` 占位符）的指纹名单见 `VirusFingerprints`：
//! `system_config` 的 `opsVirusProcFp` / `opsVirusLkmFp` / `opsVirusFilePattern`
//! 可配（运维配置面板「病毒特征库」），无配置或空值回退内置默认常量。

use std::collections::HashMap;

use serde::Serialize;

/// 规则启停覆盖的 system_config 键
pub const RULE_STATES_KEY: &str = "opsScanRuleStates";

/// 规则探测通道（§8.1 改造点 1）
///
/// - `Shell`（默认）：存量服务器规则，`command` 为经 SSH 在目标服务器执行的只读 Shell 命令；
/// - `Sql`：数据库安全巡检规则（`db_sec_*` / `db_redis_*`），经数据源连接执行只读查询。
///   此时 `command` 字段退化为「检查项描述」（不存 SQL），实际查询按 (rule_id, db_type)
///   由 `db_scan_queries` 提供
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleProbe {
    Shell,
    Sql,
}

impl Default for RuleProbe {
    fn default() -> Self {
        RuleProbe::Shell
    }
}

/// 规则适用的目标操作系统
///
/// - `Linux`（默认）：存量 Shell 规则（资产路径 / `proc` / `ss` 类探测），只对 Linux 目标执行；
/// - `Windows`：PowerShell 只读探测，只对 Windows 目标执行；
/// - `Any`：与操作系统无关（数据库巡检 `probe = Sql` 规则），任何目标都执行。
///
/// 平台不匹配的规则**不执行、不判定、不自动恢复**（见 `ops_scan_engine::scan_server`），
/// 避免把另一个平台必然失败的规则当成「未命中」从而误恢复既有隐患。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RulePlatform {
    Linux,
    Windows,
    Any,
}

impl Default for RulePlatform {
    fn default() -> Self {
        RulePlatform::Linux
    }
}

impl RulePlatform {
    /// 规则是否适用于目标平台（`Any` 匹配任何目标；目标只有 Linux / Windows 两种）
    pub fn matches(self, target: RulePlatform) -> bool {
        match self {
            RulePlatform::Any => true,
            platform => platform == target,
        }
    }

    /// 列表接口契约值：固定 `"linux"` / `"windows"` / `"any"`
    pub fn as_str(self) -> &'static str {
        match self {
            RulePlatform::Linux => "linux",
            RulePlatform::Windows => "windows",
            RulePlatform::Any => "any",
        }
    }
}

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
    /// probe=Shell：只读探测命令，输出为空或 "0" 视为通过，否则输出即证据；
    /// probe=Sql：检查项描述（实际查询见 `db_scan_queries`）
    pub command: &'static str,
    /// 重规则（高开销探测），无用户覆盖时默认禁用
    pub heavy: bool,
    /// 探测通道；`serde(default)` 兜底为 Shell，存量规则与持久化数据无需任何变更
    #[serde(default)]
    pub probe: RuleProbe,
    /// 适用目标操作系统；`serde(default)` 兜底为 Linux
    #[serde(default)]
    pub platform: RulePlatform,
}

/// 内置规则库
pub fn builtin_rules() -> &'static [ScanRule] {
    &BUILTIN_RULES
}

/// 按目标平台筛选规则：Linux 目标取 Linux/Any，Windows 目标取 Windows/Any
///
/// 只做平台维度筛选，不区分 `probe`（调用方按通道再过滤）。另一个平台的规则必须
/// **完全不参与执行与判定**，否则必然失败的命令会被当成「未命中」并误恢复既有隐患。
pub fn rules_for_platform<'a>(
    rules: &'a [ScanRule],
    target: RulePlatform,
) -> Vec<&'a ScanRule> {
    rules.iter().filter(|r| r.platform.matches(target)).collect()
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

// ─── 病毒指纹名单（system_config 可配，无配置时内置默认兜底）────────────
//
// 名单型规则（virus_known_process_fp / virus_rootkit_lkm_fp / heavy_virus_fingerprint_scan）
// 的命令里以 `@@VIRUS_PROC@@` / `@@VIRUS_LKM@@` / `@@VIRUS_FILE_PATTERN@@` 占位符引用名单，
// 引擎执行前用本结构替换。与 opsScanEnabled 等键同为「纯代码默认值生效」：不做种子行，
// 旧库无此键时回退内置默认，升级兼容。

/// 病毒进程名指纹的 system_config 键（值为 grep -E 正则 alternation）
pub const VIRUS_PROC_FP_KEY: &str = "opsVirusProcFp";
/// 恶意内核模块指纹的 system_config 键
pub const VIRUS_LKM_FP_KEY: &str = "opsVirusLkmFp";
/// 恶意文件命名特征的 system_config 键
pub const VIRUS_FILE_PATTERN_KEY: &str = "opsVirusFilePattern";

/// 内置默认病毒进程名指纹（已知扫描器/爆破工具与木马组件进程名；
/// 与 anomaly 挖矿规则的 xmrig|minerd|kdevtmpfsi|kinsing|watchbog 去重，不重复收录）
pub const DEFAULT_VIRUS_PROC_FP: &str =
    "masscan|pnscan|zmap|zgrab|hydra|medusa|ncrack|kthreaddi|sysupdate|sysguard|gates\\.lod|moni\\.lod";
/// 内置默认恶意内核模块指纹（已知 rootkit 模块名）
pub const DEFAULT_VIRUS_LKM_FP: &str =
    "diamorphine|suterusu|reptile|adore|knark|enyelkm|mod_rootme";
/// 内置默认恶意文件命名特征（作用于 find 输出的全路径；含挖矿落盘文件名，
/// 覆盖默认禁用的 heavy_virus_fingerprint_scan 重规则，误报需人工确认）
pub const DEFAULT_VIRUS_FILE_PATTERN: &str =
    "kinsing|kdevtmpfsi|xmrig|minerd|watchbog|kthreaddi|sysguard|gates\\.lod|moni\\.lod|masscan";

/// 病毒指纹名单（三项均为 grep -E 正则 alternation），执行前替换规则命令占位符
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VirusFingerprints {
    pub proc_fp: String,
    pub lkm_fp: String,
    pub file_pattern: String,
}

/// 净化名单值：剔除单引号与换行（名单被嵌入单引号包裹的 shell 命令片段，
/// 单引号会破坏引号闭合造成注入），净化后为空则回退内置默认
fn sanitize_fp(value: Option<&str>, default: &str) -> String {
    let cleaned: String = value
        .unwrap_or("")
        .chars()
        .filter(|c| !matches!(c, '\'' | '\n' | '\r'))
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        default.to_string()
    } else {
        cleaned.to_string()
    }
}

impl VirusFingerprints {
    /// 从三项配置值构建（None / 空白 / 净化后为空 → 内置默认兜底）
    pub fn from_config(
        proc_fp: Option<&str>,
        lkm_fp: Option<&str>,
        file_pattern: Option<&str>,
    ) -> Self {
        Self {
            proc_fp: sanitize_fp(proc_fp, DEFAULT_VIRUS_PROC_FP),
            lkm_fp: sanitize_fp(lkm_fp, DEFAULT_VIRUS_LKM_FP),
            file_pattern: sanitize_fp(file_pattern, DEFAULT_VIRUS_FILE_PATTERN),
        }
    }

    /// 替换规则命令中的指纹占位符；无占位符的命令原样返回
    pub fn substitute(&self, command: &str) -> String {
        command
            .replace("@@VIRUS_PROC@@", &self.proc_fp)
            .replace("@@VIRUS_LKM@@", &self.lkm_fp)
            .replace("@@VIRUS_FILE_PATTERN@@", &self.file_pattern)
    }
}

static BUILTIN_RULES: [ScanRule; 213] = [
    // ─── security ────────────────────────────────────────────
    ScanRule {
        id: "sec_empty_password",
        category: "security",
        level: "critical",
        title: "存在空密码账户",
        desc: "/etc/shadow 中存在密码字段为空的账户，可被无密码直接登录。",
        command: "awk -F: '$2==\"\" {print $1}' /etc/shadow 2>/dev/null | head -20",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_uid0",
        category: "security",
        level: "critical",
        title: "存在 root 以外的 UID 0 账户",
        desc: "UID 0 账户拥有 root 同等权限，通常意味着后门账户。",
        command: "awk -F: '$3==0 && $1!=\"root\" {print $1}' /etc/passwd 2>/dev/null",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_ssh_root_login",
        category: "security",
        level: "warning",
        title: "SSH 允许 root 直接登录",
        desc: "sshd_config 中 PermitRootLogin yes，建议改为 no 并使用普通账户提权。",
        command: "grep -Ei '^[[:space:]]*PermitRootLogin[[:space:]]+yes' /etc/ssh/sshd_config 2>/dev/null",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_ssh_password_auth",
        category: "security",
        level: "info",
        title: "SSH 开启口令认证",
        desc: "sshd_config 中 PasswordAuthentication yes，存在口令暴破风险，建议仅密钥登录。",
        command: "grep -Ei '^[[:space:]]*PasswordAuthentication[[:space:]]+yes' /etc/ssh/sshd_config 2>/dev/null",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_world_writable_keyfile",
        category: "security",
        level: "critical",
        title: "关键系统文件全局可写",
        desc: "/etc/passwd、/etc/shadow、/etc/sudoers 存在其他用户可写权限，可被提权篡改。",
        command: "find /etc/passwd /etc/shadow /etc/sudoers -perm -o+w 2>/dev/null",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_telnet_listen",
        category: "security",
        level: "warning",
        title: "检测到 Telnet 端口监听",
        desc: "23 端口处于监听状态，Telnet 明文传输口令，建议停用并改用 SSH。",
        command: "ss -tln 2>/dev/null | awk '$4 ~ /:23$/ {print}' | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_failed_logins",
        category: "security",
        level: "warning",
        title: "近期存在大量失败登录",
        desc: "lastb / secure / auth.log 中记录近期失败登录，可能存在口令暴破尝试。",
        command: "{ lastb -n 20 2>/dev/null | grep -v 'begins'; grep 'Failed password' /var/log/secure 2>/dev/null | tail -10; grep 'Failed password' /var/log/auth.log 2>/dev/null | tail -10; } | head -20",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_sudo_nopasswd",
        category: "security",
        level: "critical",
        title: "sudoers 存在 NOPASSWD 配置",
        desc: "sudoers 或 sudoers.d 中配置了 NOPASSWD，对应账户可免密提权，易被利用横向移动。",
        command: "grep -rE 'NOPASSWD' /etc/sudoers /etc/sudoers.d/ 2>/dev/null | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_ssh_empty_password",
        category: "security",
        level: "critical",
        title: "SSH 允许空口令登录",
        desc: "sshd_config 中 PermitEmptyPasswords yes，空密码账户可直接通过 SSH 登录。",
        command: "grep -Ei '^[[:space:]]*PermitEmptyPasswords[[:space:]]+yes' /etc/ssh/sshd_config 2>/dev/null",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_exposed_ports",
        category: "security",
        level: "critical",
        title: "高危服务端口对外监听",
        desc: "Redis/MySQL/MongoDB/ES/Memcached 绑定在 0.0.0.0 或 :: 上，数据服务直接暴露公网。",
        command: "ss -tln 2>/dev/null | grep -E '(0\\.0\\.0\\.0|\\*|\\[::\\]):(6379|3306|27017|9200|11211)' | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_docker_api",
        category: "security",
        level: "critical",
        title: "Docker API 2375 端口未加密暴露",
        desc: "Docker daemon 的 2375 端口明文监听，任何可访问者均可直接控制容器等同 root。",
        command: "ss -tln 2>/dev/null | grep ':2375' | head -5",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_ld_preload",
        category: "security",
        level: "critical",
        title: "/etc/ld.so.preload 非空",
        desc: "ld.so.preload 存在有效条目，动态链接预加载是常见 rootkit 注入点，需人工确认来源。",
        command: "grep -v '^[[:space:]]*#' /etc/ld.so.preload 2>/dev/null | grep . | head -5",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_selinux_off",
        category: "security",
        level: "warning",
        title: "SELinux 未处于 Enforcing",
        desc: "SELinux 为 Permissive 或 Disabled，失去强制访问控制保护（未安装 SELinux 时输出为空，视为通过）。",
        command: "getenforce 2>/dev/null | grep -viE '^enforcing'",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_password_no_expire",
        category: "security",
        level: "info",
        title: "可登录账户密码超过 90 天不过期",
        desc: "/etc/shadow 中可登录账户未设置密码有效期或超过 90 天，长期不换密码增加泄露风险。",
        command: "awk -F: '$2!~/^[!*]/ && ($5==\"\" || $5+0>90) {print $1}' /etc/shadow 2>/dev/null | head -20",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_crontab_suspicious",
        category: "security",
        level: "warning",
        title: "cron 任务存在可疑下载执行特征",
        desc: "crontab / cron.d / spool 中出现 curl|wget 拉取、base64 -d 解码或 |sh 管道执行，常见于挖矿、后门的持久化下发，需人工确认来源。",
        command: "grep -rE 'curl|wget|base64[[:space:]]+(-d|--decode)|\\|[[:space:]]*(ba)?sh([[:space:]]|$)' /etc/crontab /etc/cron.d/ /var/spool/cron/ 2>/dev/null | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_tmp_suid",
        category: "security",
        level: "critical",
        title: "临时目录存在 SUID 文件",
        desc: "/tmp、/var/tmp、/dev/shm 下出现 SUID 可执行文件，典型提权后门落点。",
        command: "find /tmp /var/tmp /dev/shm -xdev -type f -perm -4000 2>/dev/null | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_devshm_exec",
        category: "security",
        level: "warning",
        title: "/dev/shm 存在可执行文件",
        desc: "/dev/shm 为内存文件系统，正常服务不应在其中放置可执行文件，常见于挖矿/后门驻留。",
        command: "find /dev/shm -type f -executable 2>/dev/null | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_authorized_keys_changed",
        category: "security",
        level: "warning",
        title: "authorized_keys 近 7 天被修改",
        desc: "SSH 公钥文件近期被写入，可能是正常运维，也可能是攻击者植入后门公钥，需核对变更记录。",
        command: "find /root /home -name authorized_keys -mtime -7 2>/dev/null | head -20",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_miner_pool_conn",
        category: "security",
        level: "critical",
        title: "存在矿池端口外连",
        desc: "对外已建立连接到常见矿池端口（3333/5555/7777/14444），高度疑似挖矿行为。",
        command: "ss -tnp state established 2>/dev/null | grep -E ':(3333|5555|7777|14444)([[:space:]]|$)' | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_promisc_nic",
        category: "security",
        level: "warning",
        title: "网卡处于混杂模式",
        desc: "存在 PROMISC 状态的网卡，可能是抓包排障，也可能是嗅探窃取口令的恶意程序。",
        command: "ip -o link 2>/dev/null | grep -i promisc | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_rhosts_backdoor",
        category: "security",
        level: "warning",
        title: "存在 rhosts/netrc 信任后门文件",
        desc: "/etc/hosts.equiv、用户 .rhosts 或 .netrc 存在，可绕过口令直接信任登录或明文存储凭证，现代系统不应使用。",
        command: "{ ls /etc/hosts.equiv 2>/dev/null; find /root /home -maxdepth 2 -name '.rhosts' 2>/dev/null; find /root /home -maxdepth 2 -name '.netrc' 2>/dev/null; } | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_firewall_off",
        category: "security",
        level: "warning",
        title: "未检测到运行中的防火墙",
        desc: "firewalld、ufw、iptables 均无有效防护，主机端口直接暴露在网络边界。",
        command: "fw=none; command -v firewall-cmd >/dev/null 2>&1 && firewall-cmd --state 2>/dev/null | grep -q '^running' && fw=ok; command -v ufw >/dev/null 2>&1 && ufw status 2>/dev/null | grep -q 'Status: active' && fw=ok; iptables -L INPUT -n 2>/dev/null | awk 'NR>2' | grep -q . && fw=ok; [ \"$fw\" = none ] && echo 'firewalld/ufw 未运行且 iptables INPUT 链无规则'",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_all_ports_open",
        category: "security",
        level: "warning",
        title: "防火墙等同端口全开放",
        desc: "iptables INPUT 链 policy ACCEPT 且无任何规则，且 nftables 规则集为空，所有端口对外放行。",
        command: "iptables -L INPUT -n 2>/dev/null | awk 'NR==1 {p=($0 ~ /policy ACCEPT/)} NR>2 {r=1} END {exit !(p && !r)}' && { command -v nft >/dev/null 2>&1 && nft list ruleset 2>/dev/null | grep -q . || echo 'iptables INPUT policy ACCEPT 且无规则，nftables 为空，端口全开放'; }",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_config_plaintext_password",
        category: "security",
        level: "info",
        title: "配置文件疑似存在明文密码",
        desc: "/etc 下配置文件中检出 password/passwd/pwd 赋值，可能为明文口令，泄露后可直接登录对应服务；命中需人工甄别是否为占位符或注释。",
        command: "grep -rIEi '(password|passwd|pwd)[[:space:]]*[:=][[:space:]]*[^[:space:]#]' /etc --include='*.conf' --include='*.ini' --include='*.cfg' --include='*.yml' --include='*.yaml' --include='*.properties' --include='*.env' 2>/dev/null | grep -vE ':[[:space:]]*#' | head -20",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_pw_min_len",
        category: "security",
        level: "warning",
        title: "未配置密码最小长度",
        desc: "login.defs 的 PASS_MIN_LEN 与 pam_pwquality 的 minlen 均未配置 ≥8，短口令易被暴破。",
        command: "{ awk '$1==\"PASS_MIN_LEN\" {v=$2+0} END {exit !(v>=8)}' /etc/login.defs 2>/dev/null || grep -rqE 'pam_pwquality\\.so.*minlen=([89]|[1-9][0-9])([^0-9]|$)' /etc/pam.d/ 2>/dev/null; } || echo '未配置密码最小长度≥8（login.defs PASS_MIN_LEN 或 pam_pwquality minlen）'",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_pw_complexity",
        category: "security",
        level: "warning",
        title: "未启用密码复杂度模块",
        desc: "PAM 未加载 pam_pwquality/pam_cracklib，无法强制口令包含大小写、数字、特殊字符。",
        command: "grep -rqE 'pam_pwquality\\.so|pam_cracklib\\.so' /etc/pam.d/ 2>/dev/null || echo 'PAM 未启用密码复杂度模块 pam_pwquality/pam_cracklib'",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_weak_hash",
        category: "security",
        level: "warning",
        title: "账户使用弱口令哈希算法",
        desc: "/etc/shadow 中存在 MD5($1$) 或 DES（13 位无前缀）哈希的口令，可被快速离线破解，建议迁移至 yescrypt/sha512。",
        command: "awk -F: '$2 ~ /^\\$1\\$/ || ($2 !~ /^[!*\\$]/ && length($2)==13) {print $1}' /etc/shadow 2>/dev/null | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_no_lockout",
        category: "security",
        level: "warning",
        title: "未配置登录失败锁定策略",
        desc: "PAM 未配置 pam_faillock/pam_tally2，口令暴破无锁定保护，建议 deny=5 unlock_time=600。",
        command: "grep -rqE 'pam_faillock\\.so|pam_tally2?\\.so' /etc/pam.d/ 2>/dev/null || echo 'PAM 未配置登录失败锁定（pam_faillock/pam_tally2，建议 deny=5 unlock_time=600）'",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_keyfile_perms",
        category: "security",
        level: "critical",
        title: "关键文件权限过宽",
        desc: "/etc/shadow、/etc/gshadow 其他用户有任何权限（哈希可读即可离线暴破），或 shadow/gshadow/sudoers 组可写。",
        command: "{ find /etc/shadow /etc/gshadow -perm /007 2>/dev/null; find /etc/shadow /etc/gshadow /etc/sudoers -perm -g+w 2>/dev/null; } | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_tmp_mount_opts",
        category: "security",
        level: "warning",
        title: "临时目录缺少安全挂载选项",
        desc: "/tmp、/var/tmp、/dev/shm 挂载缺少 nosuid/nodev/noexec，攻击者可利用其落地提权程序（未单独挂载的目录跳过）。",
        command: "for m in /tmp /var/tmp /dev/shm; do opts=$(awk -v m=\"$m\" '$2==m {print $4}' /proc/mounts); [ -z \"$opts\" ] && continue; miss=\"\"; echo \",$opts,\" | grep -q ',nosuid,' || miss=\"$miss nosuid\"; echo \",$opts,\" | grep -q ',nodev,' || miss=\"$miss nodev\"; echo \",$opts,\" | grep -q ',noexec,' || miss=\"$miss noexec\"; [ -n \"$miss\" ] && echo \"$m 缺少挂载选项:$miss\"; done",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_auditd_off",
        category: "security",
        level: "warning",
        title: "auditd 审计未运行或无规则",
        desc: "auditd 未安装/未运行或未加载任何审计规则，安全事件（提权、文件篡改、登录）无法追溯。",
        command: "{ pidof auditd >/dev/null 2>&1 || systemctl is-active auditd 2>/dev/null | grep -q '^active'; } && auditctl -l 2>/dev/null | grep -q . || echo 'auditd 未安装/未运行或未加载任何审计规则'",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_insecure_services",
        category: "security",
        level: "warning",
        title: "明文不安全服务监听",
        desc: "FTP(21)/rlogin(513)/rsh(514) 等明文协议端口处于监听状态，口令与数据可被嗅探（Telnet 由单独规则覆盖）。",
        command: "ss -tln 2>/dev/null | awk '$4 ~ /:(21|513|514)$/ {print}' | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_hidden_process",
        category: "security",
        level: "critical",
        title: "检测到疑似隐藏进程",
        desc: "/proc 中存在 ps 不可见的 PID，典型的 rootkit 进程隐藏特征，需立即人工排查。",
        command: "for p in /proc/[0-9]*; do pid=${p#/proc/}; ps -p \"$pid\" >/dev/null 2>&1 || echo \"pid=$pid 在 ps 中不可见，疑似隐藏进程\"; done | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_pending_security_updates",
        category: "security",
        level: "warning",
        title: "存在未安装的安全更新补丁",
        desc: "检出待安装的安全更新（含 CVE 修复），长期不打补丁存在已知漏洞暴露面；RHEL 系用 yum/dnf updateinfo，Debian/Ubuntu 用 apt 可升级列表中的 -security 源。",
        command: "{ command -v dnf >/dev/null 2>&1 && dnf updateinfo list security 2>/dev/null | grep -E '^[A-Z]+SA-[0-9]'; ! command -v dnf >/dev/null 2>&1 && command -v yum >/dev/null 2>&1 && yum updateinfo list security 2>/dev/null | grep -E '^[A-Z]+SA-[0-9]'; command -v apt >/dev/null 2>&1 && apt list --upgradable 2>/dev/null | grep -iE '[-/]security'; } | head -20",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_inactive_accounts",
        category: "security",
        level: "info",
        title: "存在从未登录的可登录账户",
        desc: "UID≥1000 且 shell 可登录的账户从未登录过，可能是遗留/多余账户，建议禁用或删除。",
        command: "awk -F: '$3>=1000 && $3<65534 && $7 ~ /sh$/ {print $1}' /etc/passwd 2>/dev/null | while read u; do lastlog -u \"$u\" 2>/dev/null | grep -q 'Never' && echo \"$u 可登录但从未登录\"; done | head -20",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    // ─── security 扩充：认证与访问控制 ────────────────────────
    ScanRule {
        id: "sec_grub_no_password",
        category: "security",
        level: "warning",
        title: "GRUB 引导未设置密码",
        desc: "grub.cfg 未配置 superusers 密码，物理接触者可编辑引导参数进入单用户模式直接获取 root。",
        command: "for f in /boot/grub2/grub.cfg /boot/grub/grub.cfg; do [ -f \"$f\" ] || continue; grep -qE '^[[:space:]]*(set[[:space:]]+)?superusers=' \"$f\" || echo \"$f 未设置 GRUB superusers 密码\"; done",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_logindefs_pass_policy",
        category: "security",
        level: "warning",
        title: "login.defs 密码有效期策略缺失",
        desc: "login.defs 中 PASS_MAX_DAYS（建议≤90）、PASS_MIN_DAYS、PASS_WARN_AGE 缺失或超阈值，新建账户将无密码 aging 约束。",
        command: "awk 'BEGIN{max=-1;min=-1;warn=-1} $1==\"PASS_MAX_DAYS\"{max=$2+0} $1==\"PASS_MIN_DAYS\"{min=$2+0} $1==\"PASS_WARN_AGE\"{warn=$2+0} END{if(max<0) print \"PASS_MAX_DAYS 未配置（建议≤90）\"; else if(max>90) print \"PASS_MAX_DAYS=\"max\" 超过90天\"; if(min<0) print \"PASS_MIN_DAYS 未配置\"; if(warn<0) print \"PASS_WARN_AGE 未配置\"}' /etc/login.defs 2>/dev/null",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_pw_history",
        category: "security",
        level: "warning",
        title: "未配置密码历史",
        desc: "PAM 未加载 pam_pwhistory.so 且 pam_unix.so 未带 remember≥5，用户可轮换回旧密码，口令策略形同虚设。",
        command: "grep -rqE 'pam_pwhistory\\.so|remember=([5-9]|[1-9][0-9])([^0-9]|$)' /etc/pam.d/ 2>/dev/null || echo 'PAM 未配置密码历史（pam_pwhistory.so 或 pam_unix.so remember>=5）'",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_umask_loose",
        category: "security",
        level: "warning",
        title: "用户 UMASK 过于宽松",
        desc: "login.defs / profile 中 umask 为 002/000 等弱于 022 的值，新建文件默认同组甚至全局可写；进一步可强化至 027（信息级建议）。",
        command: "{ awk '$1==\"UMASK\" && $2 ~ /^(0+|0*[02])$/ {print \"login.defs UMASK=\"$2\" 弱于 022\"}' /etc/login.defs 2>/dev/null; grep -hE '^[[:space:]]*umask[[:space:]]+(0+|0*[02])([[:space:]]|$)' /etc/profile /etc/bashrc /etc/bash.bashrc /etc/profile.d/*.sh 2>/dev/null; } | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_pam_nullok",
        category: "security",
        level: "critical",
        title: "PAM 配置允许空密码",
        desc: "/etc/pam.d 中存在 nullok/nullok_secure，空密码账户可直接通过对应服务认证登录。",
        command: "grep -rE '\\bnullok(_secure)?\\b' /etc/pam.d/ /etc/pam.conf 2>/dev/null | grep -vE ':[[:space:]]*#' | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_ssh_hardening",
        category: "security",
        level: "warning",
        title: "SSH 加固细项缺失",
        desc: "MaxAuthTries>4、LoginGraceTime>60s 或未配置 AllowUsers/AllowGroups 白名单，暴破窗口与可达账户面过大。",
        command: "cfg=/etc/ssh/sshd_config; out=''; v=$(awk 'tolower($1)==\"maxauthtries\"{print $2}' \"$cfg\" 2>/dev/null | tail -1); case \"$v\" in ''|*[!0-9]*) ;; *) [ \"$v\" -gt 4 ] && out=\"${out}MaxAuthTries=$v（建议≤4）; \";; esac; g=$(awk 'tolower($1)==\"logingracetime\"{print $2}' \"$cfg\" 2>/dev/null | tail -1 | tr -d 'sS'); case \"$g\" in ''|*[!0-9]*) ;; *) [ \"$g\" -gt 60 ] && out=\"${out}LoginGraceTime=${g}s（建议≤60s）; \";; esac; grep -qiE '^[[:space:]]*(AllowUsers|AllowGroups)' \"$cfg\" 2>/dev/null || out=\"${out}未配置 AllowUsers/AllowGroups 登录白名单; \"; [ -n \"$out\" ] && echo \"$out\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_ssh_weak_algos",
        category: "security",
        level: "warning",
        title: "SSH 使用弱加密算法",
        desc: "sshd_config 显式启用 arcfour、3des-cbc、hmac-md5、diffie-hellman-group1-sha1、ssh-rsa(SHA1) 等弱算法，存在降级与伪造风险。",
        command: "grep -iE '^[[:space:]]*(Ciphers|MACs|KexAlgorithms|HostKeyAlgorithms)[[:space:]]+' /etc/ssh/sshd_config 2>/dev/null | grep -iE 'arcfour|3des-cbc|blowfish-cbc|cast128-cbc|hmac-md5|hmac-sha1-96|diffie-hellman-group1-sha1|diffie-hellman-group14-sha1|ssh-rsa|ssh-dss' | head -5",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_no_tmout",
        category: "security",
        level: "info",
        title: "shell 会话无空闲超时",
        desc: "/etc/profile、/etc/profile.d/ 未设置 TMOUT（建议≤900s），遗留的登录会话可被他人接管。",
        command: "grep -rqE '^[[:space:]]*(readonly[[:space:]]+)?(export[[:space:]]+)?TMOUT=' /etc/profile /etc/profile.d/ /etc/bashrc /etc/bash.bashrc 2>/dev/null || echo '未设置 TMOUT 交互会话空闲超时（建议≤900s）'",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_su_wheel",
        category: "security",
        level: "info",
        title: "su 未限制 wheel 组",
        desc: "pam_wheel.so 未启用或未带 use_uid，任意本地用户均可尝试 su 到 root，扩大口令暴破面。",
        command: "grep -hE '^[[:space:]]*auth[[:space:]]+.*pam_wheel\\.so' /etc/pam.d/su /etc/pam.d/su-l 2>/dev/null | grep -q 'use_uid' || echo 'pam_wheel.so 未启用 use_uid，任意用户可尝试 su 提权'",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_sudo_polkit_cve",
        category: "security",
        level: "warning",
        title: "sudo/polkit 疑似存在已知提权漏洞",
        desc: "sudo<1.9.5p2（CVE-2021-3156 Baron Samedit）或 polkit<0.120（CVE-2021-4034 PwnKit）；发行版回补补丁可能保留旧版本号，命中需核对 changelog 排除误报。",
        command: "{ v=$(sudo -V 2>/dev/null | head -1 | grep -oE '[0-9]+\\.[0-9]+\\.[0-9]+' | head -1); [ -n \"$v\" ] && echo \"$v\" | awk -F. '{exit !($1<1 || ($1==1 && $2<9) || ($1==1 && $2==9 && $3<5))}' && echo \"sudo $v 低于 1.9.5p2，疑似 CVE-2021-3156(Baron Samedit)（回补补丁可能误报）\"; p=$(pkaction --version 2>/dev/null | grep -oE '[0-9]+(\\.[0-9]+)+' | head -1); [ -z \"$p\" ] && p=$(dpkg-query -W -f='${Version}' policykit-1 2>/dev/null | grep -oE '^[0-9.]+'); [ -z \"$p\" ] && p=$(rpm -q polkit --qf '%{VERSION}' 2>/dev/null); [ -n \"$p\" ] && echo \"$p\" | awk -F. '{exit !($1==0 && $2+0<120)}' && echo \"polkit $p 低于 0.120，疑似 CVE-2021-4034(PwnKit)（回补补丁可能误报）\"; }",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_sudo_logfile",
        category: "security",
        level: "info",
        title: "sudo 未配置独立日志",
        desc: "sudo 未配置 Defaults logfile，提权操作散落在通用日志中，审计追溯与抗抵赖能力弱。",
        command: "grep -rqsE '^[[:space:]]*Defaults[^#]*logfile=' /etc/sudoers /etc/sudoers.d/ 2>/dev/null || echo 'sudo 未配置独立 logfile'",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    // ─── security 扩充：容器与虚拟化 ──────────────────────────
    ScanRule {
        id: "sec_docker_root_container",
        category: "security",
        level: "warning",
        title: "容器以 root 用户运行",
        desc: "运行中容器未配置 Config.User（默认 UID=0）且 daemon 未启用 userns-remap，容器逃逸即宿主机 root。",
        command: "command -v docker >/dev/null 2>&1 && docker ps -q 2>/dev/null | while read id; do docker inspect --format '{{.Name}} user={{.Config.User}}' \"$id\" 2>/dev/null; done | awk '$2==\"user=\" || $2==\"user=0\"' | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_docker_privileged",
        category: "security",
        level: "critical",
        title: "存在特权模式容器",
        desc: "容器以 --privileged 启动或添加了 SYS_ADMIN，等同持有宿主机 root 能力，逃逸无门槛。",
        command: "command -v docker >/dev/null 2>&1 && docker ps -q 2>/dev/null | while read id; do docker inspect --format '{{.Name}} privileged={{.HostConfig.Privileged}} caps={{.HostConfig.CapAdd}}' \"$id\" 2>/dev/null; done | grep -E 'privileged=true|SYS_ADMIN' | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_docker_sensitive_mount",
        category: "security",
        level: "critical",
        title: "容器挂载宿主机敏感目录",
        desc: "容器挂载了 /、/etc、/root、/proc、/sys 或 /var/run/docker.sock，可直接读写宿主机或控制 Docker daemon。",
        command: "command -v docker >/dev/null 2>&1 && docker ps -q 2>/dev/null | while read id; do docker inspect --format '{{.Name}} {{range .Mounts}}{{.Source}} {{end}}' \"$id\" 2>/dev/null; done | grep -E '(^|[[:space:]])(/|/etc|/root|/proc|/sys|/var/run/docker\\.sock)([[:space:]]|$)' | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_docker_dangerous_caps",
        category: "security",
        level: "warning",
        title: "容器添加危险 capabilities",
        desc: "容器 CapAdd 含 SYS_PTRACE/DAC_READ_SEARCH/SYS_MODULE/NET_RAW 等，可用于注入、越权读文件或加载内核模块。",
        command: "command -v docker >/dev/null 2>&1 && docker ps -q 2>/dev/null | while read id; do docker inspect --format '{{.Name}} caps={{.HostConfig.CapAdd}}' \"$id\" 2>/dev/null; done | grep -E 'SYS_PTRACE|DAC_READ_SEARCH|SYS_MODULE|NET_RAW|SYS_ADMIN|ALL' | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_docker_daemon_hardening",
        category: "security",
        level: "warning",
        title: "Docker daemon 加固缺失",
        desc: "daemon.json 未配置 userns-remap、no-new-privileges、icc=false、live-restore，容器隔离与提权保护不足。",
        command: "if docker ps -q 2>/dev/null | grep -q .; then f=/etc/docker/daemon.json; miss=''; grep -q '\"userns-remap\"' \"$f\" 2>/dev/null || miss=\"$miss userns-remap\"; grep -qE '\"no-new-privileges\"[[:space:]]*:[[:space:]]*true' \"$f\" 2>/dev/null || miss=\"$miss no-new-privileges\"; grep -qE '\"icc\"[[:space:]]*:[[:space:]]*false' \"$f\" 2>/dev/null || miss=\"$miss icc=false\"; grep -qE '\"live-restore\"[[:space:]]*:[[:space:]]*true' \"$f\" 2>/dev/null || miss=\"$miss live-restore\"; [ -n \"$miss\" ] && echo \"docker daemon 加固缺失:$miss\"; fi",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_docker_host_ns",
        category: "security",
        level: "critical",
        title: "容器共享宿主机命名空间",
        desc: "容器配置了 hostPID/hostNetwork/hostIPC，与宿主机共享进程、网络或 IPC 命名空间，隔离失效。",
        command: "command -v docker >/dev/null 2>&1 && docker ps -q 2>/dev/null | while read id; do docker inspect --format '{{.Name}} pid={{.HostConfig.PidMode}} net={{.HostConfig.NetworkMode}} ipc={{.HostConfig.IpcMode}}' \"$id\" 2>/dev/null; done | grep -E 'pid=host([[:space:]]|$)|net=host([[:space:]]|$)|ipc=host([[:space:]]|$)' | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_docker_latest_tag",
        category: "security",
        level: "info",
        title: "镜像使用 latest 标签",
        desc: "本地镜像使用 latest 标签，版本不可追溯，无法对应漏洞库与变更审计。",
        command: "command -v docker >/dev/null 2>&1 && docker images --format '{{.Repository}}:{{.Tag}}' 2>/dev/null | grep -E ':latest$' | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_k8s_exposed",
        category: "security",
        level: "critical",
        title: "Kubernetes 组件端口对外暴露",
        desc: "kubelet(10250)、API Server(6443)、etcd(2379/2380)、controller/scheduler(10257/10259) 绑定在所有网卡，未授权可接管集群（10255 仅旧版本只读端口）。",
        command: "ss -tln 2>/dev/null | grep -E '(0\\.0\\.0\\.0|\\*|\\[::\\]):(6443|10250|10255|10257|10259|2379|2380)([[:space:]]|$)' | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    // ─── security 扩充：Web 与中间件 ──────────────────────────
    ScanRule {
        id: "sec_web_sensitive_files",
        category: "security",
        level: "warning",
        title: "Web 目录存在敏感文件",
        desc: "Web 目录下发现 .git/.svn/.env/*.bak/.htaccess/.DS_Store/web.xml 等文件，可能泄露源码、配置与凭据。",
        command: "find /var/www /srv/www /usr/share/nginx/html /usr/local/apache2/htdocs /opt/www -maxdepth 4 \\( -name '.git' -o -name '.svn' -o -name '.env' -o -name '*.bak' -o -name '.DS_Store' -o -name '.htaccess' -o -name 'web.xml' \\) 2>/dev/null | head -20",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_web_dir_writable",
        category: "security",
        level: "warning",
        title: "Web 目录全局可写",
        desc: "Web 根目录下存在其他用户可写（777）的目录，可被写入 WebShell（已按名称排除 upload/tmp/cache 等白名单目录）。",
        command: "find /var/www /srv/www /usr/share/nginx/html -maxdepth 4 -type d -perm -o+w 2>/dev/null | grep -viE 'upload|tmp|cache|storage|session' | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_web_admin_exposed",
        category: "security",
        level: "warning",
        title: "中间件管理后台可访问",
        desc: "本地常见端口探测到 /manager、/phpmyadmin、/actuator、/druid、/solr 等路径返回 200，管理/监控端点暴露（本机回环探测，需结合外部访问面确认）。",
        command: "command -v curl >/dev/null 2>&1 && for port in 80 8080 8081 8443 8000 9000; do ss -tln 2>/dev/null | grep -q \":$port \" || continue; for path in /manager/html /phpmyadmin /actuator /druid /solr; do code=$(curl -s -o /dev/null -w '%{http_code}' --max-time 3 \"http://127.0.0.1:$port$path\" 2>/dev/null); [ \"$code\" = 200 ] && echo \"http://127.0.0.1:$port$path 返回 200，管理后台/监控端点暴露\"; done; done | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_http_security_headers",
        category: "security",
        level: "info",
        title: "HTTP 安全响应头缺失",
        desc: "本地 Web 端口响应缺少 X-Frame-Options/X-Content-Type-Options/HSTS/CSP 安全响应头，点击劫持与 MIME 嗅探风险。",
        command: "command -v curl >/dev/null 2>&1 && for port in 80 443 8080 8443; do ss -tln 2>/dev/null | grep -q \":$port \" || continue; scheme=http; { [ \"$port\" = 443 ] || [ \"$port\" = 8443 ]; } && scheme=https; hdr=$(curl -skI --max-time 3 \"$scheme://127.0.0.1:$port/\" 2>/dev/null); [ -z \"$hdr\" ] && continue; miss=''; echo \"$hdr\" | grep -qi 'X-Frame-Options' || miss=\"$miss X-Frame-Options\"; echo \"$hdr\" | grep -qi 'X-Content-Type-Options' || miss=\"$miss X-Content-Type-Options\"; echo \"$hdr\" | grep -qi 'Strict-Transport-Security' || miss=\"$miss HSTS\"; echo \"$hdr\" | grep -qi 'Content-Security-Policy' || miss=\"$miss CSP\"; [ -n \"$miss\" ] && echo \"$scheme://127.0.0.1:$port 缺少安全响应头:$miss\"; done | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_unauth_services",
        category: "security",
        level: "critical",
        title: "常见服务未授权可访问",
        desc: "Redis/Elasticsearch/Memcached/ZooKeeper/MongoDB 在本机无需认证即可读写，属国内攻防高频失分点（未安装对应客户端的服务跳过探测）。",
        command: "{ if ss -tln 2>/dev/null | grep -q ':6379 '; then command -v redis-cli >/dev/null 2>&1 && redis-cli -h 127.0.0.1 -p 6379 ping 2>/dev/null | grep -q PONG && echo 'Redis 6379 无需认证可访问'; fi; if ss -tln 2>/dev/null | grep -q ':9200 '; then command -v curl >/dev/null 2>&1 && curl -s --max-time 3 http://127.0.0.1:9200/ 2>/dev/null | grep -q 'cluster_name' && echo 'Elasticsearch 9200 无需认证可访问'; fi; if ss -tln 2>/dev/null | grep -q ':11211 '; then command -v nc >/dev/null 2>&1 && echo stats | nc -w 2 127.0.0.1 11211 2>/dev/null | grep -q 'STAT' && echo 'Memcached 11211 无需认证可访问'; fi; if ss -tln 2>/dev/null | grep -q ':2181 '; then command -v nc >/dev/null 2>&1 && echo stat | nc -w 2 127.0.0.1 2181 2>/dev/null | grep -qi 'zookeeper' && echo 'ZooKeeper 2181 无需认证可访问'; fi; if ss -tln 2>/dev/null | grep -q ':27017 '; then command -v mongosh >/dev/null 2>&1 && mongosh --quiet --eval 'db.runCommand({listDatabases:1})' 2>/dev/null | grep -q databases && echo 'MongoDB 27017 无需认证可访问'; fi; }",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_http_dangerous_methods",
        category: "security",
        level: "info",
        title: "开放危险 HTTP 方法",
        desc: "本地 Web 端口 OPTIONS 响应的 Allow 头包含 PUT/DELETE/TRACE，可被用于上传篡改或跨站追踪。",
        command: "command -v curl >/dev/null 2>&1 && for port in 80 8080 8081 8000 9000; do ss -tln 2>/dev/null | grep -q \":$port \" || continue; allow=$(curl -s -D - -o /dev/null -X OPTIONS --max-time 3 \"http://127.0.0.1:$port/\" 2>/dev/null | tr -d '\\r' | grep -i '^Allow:'); echo \"$allow\" | grep -qiE 'PUT|DELETE|TRACE' && echo \"http://127.0.0.1:$port 开放危险 HTTP 方法:$allow\"; done | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_web_debug_mode",
        category: "security",
        level: "warning",
        title: "Web 框架调试模式开启",
        desc: "检出 Django DEBUG=True、ThinkPHP APP_DEBUG=true 等调试配置，报错将泄露堆栈与敏感信息，生产环境必须关闭。",
        command: "{ find /var/www /srv/www /opt/www -maxdepth 5 -name 'settings.py' -exec grep -lE '^[[:space:]]*DEBUG[[:space:]]*=[[:space:]]*True' {} + 2>/dev/null; grep -rEl \"APP_DEBUG[[:space:]]*=[[:space:]]*true|'debug'[[:space:]]*=>[[:space:]]*true\" /var/www /srv/www /opt/www --include='*.php' --include='*.env' --include='.env' 2>/dev/null; } | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_upload_dir_scripts",
        category: "security",
        level: "warning",
        title: "上传目录存在可执行脚本",
        desc: "upload 命名的目录下存在 php/jsp/asp 等脚本文件，若中间件对其保留解析权限，等同 WebShell 落地。",
        command: "find /var/www /srv/www /opt/www /usr/share/nginx/html -maxdepth 5 -type d -iname '*upload*' 2>/dev/null | while read d; do find \"$d\" -maxdepth 2 -type f \\( -name '*.php' -o -name '*.jsp' -o -name '*.jspx' -o -name '*.asp' -o -name '*.aspx' -o -name '*.py' \\) 2>/dev/null; done | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    // ─── security 扩充：SSL/TLS 与加密 ────────────────────────
    ScanRule {
        id: "sec_cert_expiry",
        category: "security",
        level: "warning",
        title: "TLS 证书过期或即将过期",
        desc: "本机 443/8443/993/995/636 端口证书剩余有效期不足 30 天（含已过期），将影响业务可用性与信任链。",
        command: "command -v openssl >/dev/null 2>&1 && for port in 443 8443 993 995 636; do ss -tln 2>/dev/null | grep -q \":$port \" || continue; end=$(echo | openssl s_client -connect 127.0.0.1:$port -servername localhost 2>/dev/null | openssl x509 -noout -enddate 2>/dev/null | cut -d= -f2); [ -z \"$end\" ] && continue; days=$(( ( $(date -d \"$end\" +%s 2>/dev/null || echo 0) - $(date +%s) ) / 86400 )); [ \"$days\" -lt 30 ] 2>/dev/null && echo \"端口 $port 证书剩余 $days 天（$end）\"; done | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_tls_weak",
        category: "security",
        level: "warning",
        title: "启用弱 TLS 协议版本",
        desc: "本机 443/8443 端口仍可协商 TLS 1.0/1.1，存在 POODLE/BEAST 等降级攻击面，建议仅保留 TLS 1.2+。",
        command: "command -v openssl >/dev/null 2>&1 && for port in 443 8443; do ss -tln 2>/dev/null | grep -q \":$port \" || continue; for v in tls1 tls1_1; do echo | openssl s_client -connect 127.0.0.1:$port -$v 2>/dev/null | grep -q 'BEGIN CERTIFICATE' && echo \"端口 $port 支持弱协议 $v\"; done; done | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_cert_selfsigned",
        category: "security",
        level: "info",
        title: "使用自签名证书",
        desc: "本机 TLS 端口证书 Issuer=Subject 为自签名，不在公共信任链中；暴露公网时易被中间人仿冒，应升为中危关注。",
        command: "command -v openssl >/dev/null 2>&1 && for port in 443 8443; do ss -tln 2>/dev/null | grep -q \":$port \" || continue; pem=$(echo | openssl s_client -connect 127.0.0.1:$port -servername localhost 2>/dev/null); i=$(echo \"$pem\" | openssl x509 -noout -issuer 2>/dev/null | sed 's/^issuer=//'); s=$(echo \"$pem\" | openssl x509 -noout -subject 2>/dev/null | sed 's/^subject=//'); [ -n \"$i\" ] && [ \"$i\" = \"$s\" ] && echo \"端口 $port 使用自签名证书（$i）\"; done | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_private_key_perms",
        category: "security",
        level: "warning",
        title: "TLS 私钥文件权限过宽",
        desc: "/etc/ssl/private、/etc/pki 下 .key 文件权限非 600/400，私钥泄露即可被仿冒与解密流量。",
        command: "find /etc/ssl/private /etc/pki -type f -name '*.key' ! -perm 600 ! -perm 400 2>/dev/null | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_weak_private_key",
        category: "security",
        level: "warning",
        title: "RSA 私钥强度不足 2048 位",
        desc: "TLS 相关目录下发现 <2048 位的 RSA 私钥，已可被现实算力威胁，建议更换 2048 位以上或 ECDSA 密钥。",
        command: "find /etc/ssl/private /etc/pki /etc/nginx /etc/apache2 /etc/httpd -type f \\( -name '*.key' -o -name '*.pem' \\) 2>/dev/null | head -50 | while read f; do bits=$(openssl rsa -in \"$f\" -text -noout 2>/dev/null | grep -oE 'Private-Key: \\([0-9]+' | grep -oE '[0-9]+'); [ -n \"$bits\" ] && [ \"$bits\" -lt 2048 ] && echo \"$f RSA $bits 位，低于 2048\"; done | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    // ─── security 扩充：内核加固与启动安全 ────────────────────
    ScanRule {
        id: "sec_kernel_hardening",
        category: "security",
        level: "warning",
        title: "内核安全参数未加固",
        desc: "randomize_va_space≠2 / kptr_restrict=0 / dmesg_restrict=0 / yama.ptrace_scope=0，内核地址泄露与进程注入防护缺失。",
        command: "{ [ \"$(cat /proc/sys/kernel/randomize_va_space 2>/dev/null)\" != 2 ] && echo \"kernel.randomize_va_space=$(cat /proc/sys/kernel/randomize_va_space 2>/dev/null) 应为 2\"; [ \"$(cat /proc/sys/kernel/kptr_restrict 2>/dev/null)\" = 0 ] && echo 'kernel.kptr_restrict=0 应≥1'; [ \"$(cat /proc/sys/kernel/dmesg_restrict 2>/dev/null)\" = 0 ] && echo 'kernel.dmesg_restrict=0 应为 1'; [ \"$(cat /proc/sys/kernel/yama/ptrace_scope 2>/dev/null)\" = 0 ] && echo 'kernel.yama.ptrace_scope=0 应≥1'; }",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_ip_forward",
        category: "security",
        level: "info",
        title: "IP 转发已开启",
        desc: "net.ipv4.ip_forward=1，主机可作为路由器转发流量（路由器/容器宿主机属正常，可加白名单）。",
        command: "[ \"$(cat /proc/sys/net/ipv4/ip_forward 2>/dev/null)\" = 1 ] && echo 'net.ipv4.ip_forward=1（路由器/容器宿主机可忽略）'",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_source_route",
        category: "security",
        level: "warning",
        title: "接受源路由数据包",
        desc: "accept_source_route=1，攻击者可指定转发路径进行地址欺骗与中间人攻击。",
        command: "for f in /proc/sys/net/ipv4/conf/all/accept_source_route /proc/sys/net/ipv4/conf/default/accept_source_route; do [ \"$(cat $f 2>/dev/null)\" = 1 ] && echo \"$f=1\"; done",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_icmp_redirect",
        category: "security",
        level: "warning",
        title: "ICMP 重定向未关闭",
        desc: "accept_redirects=1 或 send_redirects=1，可被伪造重定向报文劫持路由。",
        command: "{ [ \"$(cat /proc/sys/net/ipv4/conf/all/accept_redirects 2>/dev/null)\" = 1 ] && echo 'net.ipv4.conf.all.accept_redirects=1'; [ \"$(cat /proc/sys/net/ipv4/conf/all/send_redirects 2>/dev/null)\" = 1 ] && echo 'net.ipv4.conf.all.send_redirects=1'; }",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_module_sig",
        category: "security",
        level: "info",
        title: "内核模块签名校验未强制",
        desc: "Secure Boot 未启用且 module.sig_enforce 未开，可加载未签名/恶意内核模块（无 Secure Boot 环境降为信息级关注）。",
        command: "if command -v mokutil >/dev/null 2>&1 && mokutil --sb-state 2>/dev/null | grep -qi 'SecureBoot enabled'; then :; elif [ \"$(cat /sys/module/module/parameters/sig_enforce 2>/dev/null)\" = Y ]; then :; else echo 'Secure Boot 未启用且内核模块签名未强制（module.sig_enforce）'; fi",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_kexec_enabled",
        category: "security",
        level: "warning",
        title: "kexec 未禁用",
        desc: "kernel.kexec_load_disabled=0，root 可加载任意新内核，绕过 Secure Boot 信任链与运行中防护。",
        command: "[ \"$(cat /proc/sys/kernel/kexec_load_disabled 2>/dev/null)\" = 0 ] && echo 'kernel.kexec_load_disabled=0，可 kexec 加载任意内核'",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_apparmor_off",
        category: "security",
        level: "info",
        title: "AppArmor 未启用",
        desc: "AppArmor 模块已加载但未处于 enabled，失去强制访问控制保护（SELinux 系统或未加载模块时不触发）。",
        command: "[ -d /sys/module/apparmor ] && { ! aa-status --enabled 2>/dev/null; } && echo 'AppArmor 已加载但未启用（aa-status 未确认 enabled）'",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_net_stack_hardening",
        category: "security",
        level: "warning",
        title: "网络栈加固参数缺失",
        desc: "rp_filter≠1 / tcp_syncookies=0 / log_martians=0，源地址校验与 SYN 洪泛防护不足。",
        command: "{ [ \"$(cat /proc/sys/net/ipv4/conf/all/rp_filter 2>/dev/null)\" != 1 ] && echo \"net.ipv4.conf.all.rp_filter=$(cat /proc/sys/net/ipv4/conf/all/rp_filter 2>/dev/null) 应为 1\"; [ \"$(cat /proc/sys/net/ipv4/tcp_syncookies 2>/dev/null)\" != 1 ] && echo 'net.ipv4.tcp_syncookies 应为 1'; [ \"$(cat /proc/sys/net/ipv4/conf/all/log_martians 2>/dev/null)\" != 1 ] && echo 'net.ipv4.conf.all.log_martians 应为 1'; }",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_ipv6_enabled",
        category: "security",
        level: "info",
        title: "IPv6 未禁用",
        desc: "IPv6 处于启用状态，如无 IPv6 业务建议禁用，避免绕过 IPv4 防火墙策略的隐蔽通道。",
        command: "[ -d /proc/sys/net/ipv6 ] && [ \"$(cat /proc/sys/net/ipv6/conf/all/disable_ipv6 2>/dev/null)\" != 1 ] && echo 'IPv6 未禁用（无 IPv6 业务时建议 disable_ipv6=1）'",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_unpriv_bpf",
        category: "security",
        level: "warning",
        title: "普通用户可加载 BPF 程序",
        desc: "kernel.unprivileged_bpf_disabled=0，非特权 BPF 是大量内核提权漏洞的利用原语，建议禁用。",
        command: "[ \"$(cat /proc/sys/kernel/unprivileged_bpf_disabled 2>/dev/null)\" = 0 ] && echo 'kernel.unprivileged_bpf_disabled=0'",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_userns_open",
        category: "security",
        level: "info",
        title: "用户命名空间完全开放",
        desc: "user.max_user_namespaces 大于 0，无容器业务的主机建议设为 0，收敛内核提权面。",
        command: "n=$(cat /proc/sys/user/max_user_namespaces 2>/dev/null); case \"$n\" in ''|*[!0-9]*) ;; *) [ \"$n\" -gt 0 ] && echo \"user.max_user_namespaces=$n（无容器业务建议为 0）\";; esac",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_core_pattern_hijack",
        category: "security",
        level: "critical",
        title: "core_pattern 被管道劫持",
        desc: "/proc/sys/kernel/core_pattern 指向非常规管道程序（已排除 systemd-coredump/apport/abrt），是高危入侵痕迹或调试残留，崩溃数据将被攻击者程序接收。",
        command: "p=$(cat /proc/sys/kernel/core_pattern 2>/dev/null); case \"$p\" in '|'*systemd-coredump*|'|'*apport*|'|'*abrt*|'') ;; '|'*) echo \"core_pattern 指向非常规管道程序: $p\";; esac",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_os_eol",
        category: "security",
        level: "warning",
        title: "操作系统版本已停止安全支持",
        desc: "发行版已过 EOL（CentOS 5-8 / RHEL 5-6 / Ubuntu 14.04-18.04 / Debian 8-10 等），新漏洞不再获得官方补丁，需规划升级。",
        command: ". /etc/os-release 2>/dev/null; case \"${ID:-}:${VERSION_ID:-}\" in centos:5*|centos:6*|centos:7*|centos:8*|rhel:5*|rhel:6*|ubuntu:14.04*|ubuntu:16.04*|ubuntu:18.04*|debian:8*|debian:9*|debian:10*|amzn:1|opensuse-leap:15.[0-4]*) echo \"${PRETTY_NAME:-$ID} 已停止主流安全支持（EOL）\";; esac",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_no_timesync",
        category: "security",
        level: "warning",
        title: "时间同步服务未运行",
        desc: "chronyd/ntpd/systemd-timesyncd 均未运行，系统时间漂移将使审计日志时间戳不可信。",
        command: "pidof chronyd ntpd systemd-timesyncd >/dev/null 2>&1 || systemctl is-active chronyd chrony ntpd ntp systemd-timesyncd 2>/dev/null | grep -q '^active' || timedatectl show -p NTPSynchronized --value 2>/dev/null | grep -q yes || echo '未检测到运行中的时间同步服务（chronyd/ntpd/systemd-timesyncd）'",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    // ─── security 扩充：文件完整性与敏感数据 ──────────────────
    ScanRule {
        id: "sec_binary_tamper",
        category: "security",
        level: "critical",
        title: "系统关键二进制被篡改",
        desc: "/bin、/usr/bin 下核心命令（ls/ps/ss/top/login/sshd）与 RPM/DPKG 数据库校验不一致（简易 FIM），典型 rootkit 替换特征。",
        command: "{ if command -v rpm >/dev/null 2>&1; then for f in /bin/ls /bin/ps /usr/bin/ss /usr/bin/top /bin/login /usr/sbin/sshd; do rpm -Vf \"$f\" 2>/dev/null | grep -F \"$f\" | grep -E '5|^missing'; done; elif command -v dpkg >/dev/null 2>&1; then for f in /bin/ls /bin/ps /usr/bin/top /bin/login /usr/sbin/sshd; do p=$(dpkg -S \"$f\" 2>/dev/null | head -1 | cut -d: -f1); [ -n \"$p\" ] && dpkg -V \"$p\" 2>/dev/null | grep -F \"$f\"; done; fi; } | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_hardcoded_secrets",
        category: "security",
        level: "warning",
        title: "环境变量/脚本疑似硬编码密钥",
        desc: "/etc/profile.d/、.bashrc、crontab 中检出 AKIA 格式密钥、PEM 私钥或 password=/token= 赋值（命中需人工甄别占位符），建议集成 gitleaks/trufflehog 降低误报。",
        command: "grep -rEn 'AKIA[0-9A-Z]{16}|-----BEGIN (RSA |EC |OPENSSH )?PRIVATE KEY-----|(password|passwd|token|secret)[[:space:]]*=[[:space:]]*[^[:space:]#]{8,}' /etc/profile /etc/profile.d/ /etc/crontab /etc/cron.d/ /root/.bashrc /home/*/.bashrc 2>/dev/null | grep -vE ':[[:space:]]*#' | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_swap_unencrypted",
        category: "security",
        level: "info",
        title: "swap 未加密",
        desc: "swap 分区/文件未通过 LUKS(dm-crypt) 挂载，敏感内存数据可被离线读取（强化项）。",
        command: "swapon --show=NAME --noheadings 2>/dev/null | awk '$1 !~ /^\\/dev\\/mapper\\// {print $1\" 未使用 LUKS 加密（强化项）\"}'",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_coredump_config",
        category: "security",
        level: "warning",
        title: "core dump 配置不当",
        desc: "fs.suid_dumpable≠0 或 limits 配置 core unlimited，SUID 程序崩溃转储可能泄露内存中的敏感数据。",
        command: "{ v=$(cat /proc/sys/fs/suid_dumpable 2>/dev/null); [ -n \"$v\" ] && [ \"$v\" != 0 ] && echo \"fs.suid_dumpable=$v 应为 0\"; grep -hsE '^[[:space:]]*\\*[[:space:]]+(hard|soft)[[:space:]]+core[[:space:]]+unlimited' /etc/security/limits.conf /etc/security/limits.d/*.conf 2>/dev/null; }",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_dangerous_file_caps",
        category: "security",
        level: "critical",
        title: "解释器携带危险 file capabilities",
        desc: "python/perl/php 等解释器被赋予 cap_setuid/cap_sys_admin 等能力，任意用户可借此直接提权。",
        command: "command -v getcap >/dev/null 2>&1 && getcap -r /usr /bin /sbin /opt 2>/dev/null | grep -E 'cap_setuid|cap_sys_admin|cap_dac_read_search|cap_sys_module|cap_sys_ptrace' | grep -iE 'python|perl|php|ruby|node|lua' | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_hidden_exec_tmp",
        category: "security",
        level: "warning",
        title: "临时目录存在隐藏可执行文件",
        desc: "/tmp、/var/tmp、/dev/shm 下存在以 . 开头的隐藏可执行文件，常见于恶意程序驻留。",
        command: "find /tmp /var/tmp /dev/shm -xdev -type f -name '.*' -executable 2>/dev/null | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_hosts_tampered",
        category: "security",
        level: "warning",
        title: "hosts/DNS 配置疑似被篡改",
        desc: "/etc/hosts 存在指向非常规地址的知名域名静态解析，或 resolv.conf 使用非常见 DNS 服务器，挖矿/劫持常见手法（命中需人工确认是否为内网正常配置）。",
        command: "{ grep -vE '^[[:space:]]*(#|$)' /etc/hosts 2>/dev/null | grep -vE '^[[:space:]]*(127\\.|::1)' | grep -iE 'google\\.|baidu\\.|microsoft\\.|aliyun\\.|tencent\\.|qq\\.|ubuntu\\.|debian\\.|centos\\.|redhat\\.|archive\\.|security\\.|updates?\\.'; awk '$1==\"nameserver\" && $2 !~ /^(127\\.|::1|10\\.|172\\.|192\\.168\\.|100\\.|223\\.|114\\.|8\\.8\\.|1\\.1\\.1\\.1|1\\.0\\.0\\.1)/ {print \"resolv.conf 使用非常见 DNS 服务器: \"$2}' /etc/resolv.conf 2>/dev/null; } | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_no_fim_baseline",
        category: "security",
        level: "info",
        title: "未部署文件完整性基线工具",
        desc: "未安装 AIDE/Tripwire，关键文件被篡改时无独立基线可比对（强化建议）。",
        command: "command -v aide >/dev/null 2>&1 || command -v tripwire >/dev/null 2>&1 || echo '未部署 AIDE/Tripwire 等文件完整性基线工具（强化建议）'",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    // ─── security 扩充：后门与入侵痕迹 ────────────────────────
    ScanRule {
        id: "sec_ld_preload_env",
        category: "security",
        level: "warning",
        title: "环境变量导出 LD_PRELOAD/LD_LIBRARY_PATH",
        desc: "/etc/environment、/etc/profile.d/ 中导出 LD_PRELOAD/LD_LIBRARY_PATH，与 ld.so.preload 同为动态链接劫持注入点。",
        command: "grep -rE '^[[:space:]]*(export[[:space:]]+)?LD_(PRELOAD|LIBRARY_PATH)=' /etc/environment /etc/profile /etc/profile.d/ /etc/bashrc /etc/bash.bashrc 2>/dev/null | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_deleted_maps",
        category: "security",
        level: "warning",
        title: "进程存在已删除文件映射",
        desc: "/proc/[pid]/maps 出现 (deleted) 映射，可疑的进程注入/无文件内存马特征（已排除 memfd、JVM 等合法场景，快照式检测）。",
        command: "for p in /proc/[0-9]*; do grep -h ' (deleted)$' \"$p/maps\" 2>/dev/null | grep -vE 'memfd:|/dev/zero|/SYSV|/run/|/var/lib/sss|libjvm|JIT' | grep -q . && echo \"pid=${p#/proc/} comm=$(cat $p/comm 2>/dev/null) 存在已删除文件映射\"; done | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_reverse_shell",
        category: "security",
        level: "critical",
        title: "检测到反弹 shell 特征",
        desc: "进程列表出现 bash -i、/dev/tcp/、nc -e、socat EXEC 等反弹 shell 命令特征；快照式检测，建议结合常态化监控。",
        command: "ps -eo pid,args 2>/dev/null | grep -E '[b]ash -i|[s]h -i|/dev/tcp/|[n]c -e |[n]cat -e|[s]ocat .*EXEC|[s]ocket\\.socket' | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_webshell",
        category: "security",
        level: "warning",
        title: "Web 目录存在疑似 WebShell",
        desc: "Web 目录脚本中检出 eval($_POST)/assert/base64_decode($_) 等 WebShell 特征，单特征误报率较高，命中需人工确认或对接专业引擎。",
        command: "grep -rEl '(eval|assert)[[:space:]]*\\(\\$_(POST|GET|REQUEST)|base64_decode[[:space:]]*\\(\\$_|shell_exec[[:space:]]*\\(\\$_' /var/www /srv/www /opt/www /usr/share/nginx/html --include='*.php' --include='*.jsp' --include='*.asp' --include='*.aspx' 2>/dev/null | head -20",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_ssh_forwarding",
        category: "security",
        level: "info",
        title: "SSH 显式开启转发功能",
        desc: "sshd_config 显式配置 AllowTcpForwarding/GatewayPorts，可被用作内网穿透隧道；多数发行版默认允许，请按业务需要收敛。",
        command: "grep -iE '^[[:space:]]*(AllowTcpForwarding|GatewayPorts)[[:space:]]+(yes|all|local|remote)' /etc/ssh/sshd_config 2>/dev/null | head -5",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_hidden_module",
        category: "security",
        level: "warning",
        title: "检测到疑似隐藏内核模块",
        desc: "lsmod 中的模块在 /sys/module 下不可见，交叉比对不一致是典型 rootkit 隐藏特征（少数虚拟化内置模块可能误报）。",
        command: "lsmod 2>/dev/null | awk 'NR>1{print $1}' | sort | while read m; do [ -d \"/sys/module/$m\" ] || echo \"模块 $m 在 /sys/module 不可见\"; done | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_systemd_backdoor",
        category: "security",
        level: "critical",
        title: "systemd 单元存在后门特征",
        desc: "service/timer 单元的 ExecStart 指向 /tmp、/dev/shm 或含 curl|bash、base64 -d 下载执行内容，典型持久化后门（少数运维自研单元可能误报）。",
        command: "grep -rE '^[[:space:]]*ExecStart[[:space:]]*=' /etc/systemd/system /run/systemd/system /usr/lib/systemd/system /lib/systemd/system 2>/dev/null | grep -E '(/tmp/|/dev/shm|/var/tmp/)|(curl|wget)[^|]*\\|[[:space:]]*(ba)?sh|base64[[:space:]]+(-d|--decode)' | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    // ─── security 扩充：日志与审计 ────────────────────────────
    ScanRule {
        id: "sec_log_files_abnormal",
        category: "security",
        level: "critical",
        title: "关键登录日志缺失或可写",
        desc: "/var/log/wtmp、btmp、lastlog 缺失（疑似清除登录痕迹）或其他用户可写；容器/最小化镜像无 wtmp 时可忽略。",
        command: "{ for f in /var/log/wtmp /var/log/btmp /var/log/lastlog; do [ -e \"$f\" ] || echo \"$f 缺失，疑似日志被清除\"; done; find /var/log/wtmp /var/log/btmp /var/log/lastlog -perm -o+w 2>/dev/null; } | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_syslog_off",
        category: "security",
        level: "warning",
        title: "syslog 服务未运行",
        desc: "rsyslog/syslog-ng/syslogd 均未运行，系统日志未集中收集（仅用 systemd-journald 的环境可忽略）。",
        command: "pidof rsyslogd syslogd syslog-ng >/dev/null 2>&1 || echo 'rsyslog/syslog-ng 未运行，日志未集中收集'",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_audit_rules_missing",
        category: "security",
        level: "warning",
        title: "auditd 未监控关键文件",
        desc: "auditd 运行中但规则未覆盖 /etc/passwd、/etc/shadow 等关键路径，账户与凭据变更无法追溯（对照 CIS 清单配置）。",
        command: "pidof auditd >/dev/null 2>&1 && { auditctl -l 2>/dev/null | grep -qE '/etc/(passwd|shadow)' || echo 'auditd 规则未覆盖 /etc/passwd、/etc/shadow 等关键路径'; }",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_no_remote_log",
        category: "security",
        level: "info",
        title: "日志未远程转发",
        desc: "rsyslog 未配置 @@ 远程日志服务器，日志仅本地留存，主机失陷后可被整体清除，抗抵赖弱。",
        command: "if [ -f /etc/rsyslog.conf ]; then grep -rE '@@?[a-zA-Z0-9[]' /etc/rsyslog.conf /etc/rsyslog.d/ 2>/dev/null | grep -vE ':[[:space:]]*#' | grep -q . || echo 'rsyslog 未配置远程日志转发（@/@@ 目标）'; fi",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_journal_not_persistent",
        category: "security",
        level: "info",
        title: "systemd journal 未持久化",
        desc: "/var/log/journal 不存在，journal 仅驻留内存，重启后日志丢失。",
        command: "[ -d /run/systemd/system ] && [ ! -d /var/log/journal ] && echo 'journal 未持久化（/var/log/journal 不存在），重启后日志丢失'",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_logrotate_gap",
        category: "security",
        level: "info",
        title: "大日志文件缺少轮转配置",
        desc: "存在超过 100MB 的 .log 文件未被 logrotate 配置覆盖，磁盘撑爆即审计中断。",
        command: "command -v logrotate >/dev/null 2>&1 && for f in $(find /var/log -maxdepth 2 -name '*.log' -size +100M 2>/dev/null | head -20); do grep -rqF \"$f\" /etc/logrotate.conf /etc/logrotate.d/ 2>/dev/null || echo \"$f 超过100MB且无 logrotate 轮转配置\"; done",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_log_no_immutable",
        category: "security",
        level: "info",
        title: "关键日志未设防篡改属性",
        desc: "secure/messages/audit.log 未设置 append-only（chattr +a）且未远程备份，root 失陷后日志可被无痕清除（强化项，注意 +a 会影响 logrotate）。",
        command: "command -v lsattr >/dev/null 2>&1 && lsattr /var/log/secure /var/log/messages /var/log/syslog /var/log/audit/audit.log 2>/dev/null | grep -vE '^[^ ]*a[^ ]* ' | awk '{print $2\" 未设置 append-only（chattr +a，强化项）\"}' | head -5",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    // ─── security 扩充：定时任务与服务 ────────────────────────
    ScanRule {
        id: "sec_at_jobs",
        category: "security",
        level: "warning",
        title: "存在 at 计划任务",
        desc: "atq 或 at spool 目录存在待执行任务，at 是低频关注的持久化点，需人工确认是否为授权任务。",
        command: "{ atq 2>/dev/null; find /var/spool/at /var/spool/cron/atjobs -maxdepth 1 -type f ! -name '.SEQ' 2>/dev/null; } | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_rc_local",
        category: "security",
        level: "warning",
        title: "rc.local 存在可执行内容",
        desc: "/etc/rc.local 可执行且包含非注释命令，systemd 系统默认不应启用，传统启动后门常见落点。",
        command: "[ -f /etc/rc.local ] && [ -x /etc/rc.local ] && grep -vE '^[[:space:]]*(#|$|exit 0)' /etc/rc.local 2>/dev/null | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_legacy_services",
        category: "security",
        level: "warning",
        title: "旧版不安全服务运行中",
        desc: "xinetd/inetd/telnet/rsh/rlogin/ypbind(NIS)/tftp/vsftpd/talk/finger 等旧版明文服务处于 active 状态，无业务时应禁用。",
        command: "for s in xinetd inetd telnet.socket telnet rsh.socket rsh rlogin.socket rlogin ypbind tftp vsftpd talk talk-server finger; do systemctl is-active \"$s\" 2>/dev/null | grep -q '^active' && echo \"旧版不安全服务运行中: $s\"; done | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_firewall_permissive",
        category: "security",
        level: "warning",
        title: "防火墙存在全放行规则",
        desc: "iptables INPUT 链存在源/目的均为 0.0.0.0/0 的 ACCEPT 全放行规则（已排除 lo 与 ESTABLISHED），等同绕过防火墙策略。",
        command: "iptables -L INPUT -n -v 2>/dev/null | awk '$3==\"ACCEPT\" && $4==\"all\" && $6!=\"lo\" && $8==\"0.0.0.0/0\" && $9==\"0.0.0.0/0\" && $0 !~ /state|ctstate|RELATED/ {print}' | head -5",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_nfs_insecure",
        category: "security",
        level: "warning",
        title: "NFS 导出配置不当",
        desc: "/etc/exports 存在 no_root_squash（客户端 root 等同服务端 root）或通配符 * 导出，数据可被任意主机挂载读写。",
        command: "grep -vE '^[[:space:]]*(#|$)' /etc/exports /etc/exports.d/*.exports 2>/dev/null | grep -E 'no_root_squash|(^|[[:space:]])\\*' | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "sec_snmp_default",
        category: "security",
        level: "warning",
        title: "SNMP 使用默认团体字",
        desc: "snmpd 配置使用 public/private 默认 community（v1/v2c 明文认证），任何人可读取系统信息甚至写入配置。",
        command: "grep -rE '(rocommunity|rwcommunity|com2sec)[[:space:]]+(public|private)([[:space:]]|$)' /etc/snmp/snmpd.conf /etc/snmpd.conf 2>/dev/null | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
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
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "fault_inode_top_dirs",
        category: "fault",
        level: "warning",
        title: "inode 占用大户目录排行",
        desc: "对 inode 使用率 ≥90% 的挂载点，递归统计各一级子目录下的文件总数并降序排序，定位小文件堆积、占满 inode 的目录。",
        command: "df -i 2>/dev/null | awk 'NR>1 && $5+0 >= 90 {print $6}' | while read mnt; do for d in \"$mnt\"/*/; do case \"$d\" in */proc/|*/sys/|*/dev/|*/run/) continue;; esac; [ -d \"$d\" ] || continue; n=$(find \"$d\" -xdev -type f 2>/dev/null | wc -l); [ \"$n\" -gt 0 ] && echo \"$n $d\"; done; done | sort -rn | head -15",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "fault_readonly_mount",
        category: "fault",
        level: "critical",
        title: "存在只读挂载的文件系统",
        desc: "业务文件系统被以只读方式重新挂载，通常是内核检测到磁盘错误后的保护动作。",
        command: "awk '$4 ~ /(^|,)ro(,|$)/ && $3 !~ /^(proc|sysfs|devpts|devtmpfs|tmpfs|cgroup|cgroup2|securityfs|debugfs|pstore|bpf|tracefs|configfs|fusectl|mqueue|hugetlbfs|selinuxfs|squashfs|overlay|autofs|binfmt_misc|nsfs|efivarfs|rpc_pipefs|sunrpc|iso9660)$/ {print $1, $2}' /proc/mounts 2>/dev/null",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "fault_oom_killer",
        category: "fault",
        level: "critical",
        title: "近期触发过 OOM Killer",
        desc: "内核日志存在 out of memory / oom-kill 记录，有进程因内存耗尽被强杀。",
        command: "{ dmesg 2>/dev/null | grep -iE 'out of memory|oom-kill' | tail -5; journalctl -k -n 500 --no-pager 2>/dev/null | grep -iE 'out of memory|oom-kill' | tail -5; } | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "fault_coredump_pileup",
        category: "fault",
        level: "warning",
        title: "core dump 文件堆积",
        desc: "/var/crash 或 /var/lib/systemd/coredump 存在转储文件，说明有进程异常崩溃且占用磁盘。",
        command: "ls /var/crash /var/lib/systemd/coredump 2>/dev/null | grep -v '^$' | head -20",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "fault_zombie_process",
        category: "fault",
        level: "warning",
        title: "存在僵尸进程",
        desc: "输出僵尸进程数量，父进程未回收子进程，长期堆积会耗尽 PID。",
        command: "ps -eo stat 2>/dev/null | grep -c '^Z'",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "fault_systemd_failed",
        category: "fault",
        level: "warning",
        title: "存在 failed 状态的 systemd 服务",
        desc: "systemctl 列出处于 failed 状态的单元，服务启动失败或运行中崩溃，需检查日志。",
        command: "systemctl list-units --failed --no-legend --no-pager 2>/dev/null | head -20",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "fault_disk_io_error",
        category: "fault",
        level: "critical",
        title: "内核日志存在磁盘 I/O 错误",
        desc: "dmesg 中出现 I/O error / blk_update_request / medium error，磁盘或链路可能即将故障。",
        command: "dmesg 2>/dev/null | grep -iE 'I/O error|blk_update_request|medium error' | tail -5",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "fault_d_state",
        category: "fault",
        level: "warning",
        title: "D 状态进程过多",
        desc: "不可中断睡眠（D 状态）进程超过 5 个，通常是磁盘 IO 卡死或 NFS 挂起的征兆。",
        command: "ps -eo stat 2>/dev/null | grep -c '^D' | awk '$1 > 5 {print $1\" 个D状态进程\"}'",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "fault_smart",
        category: "fault",
        level: "warning",
        title: "磁盘 SMART 健康状态异常",
        desc: "smartctl 检测到磁盘整体健康 FAILED! 或存在 PRE-FAIL 属性，磁盘面临故障风险。",
        command: "command -v smartctl >/dev/null 2>&1 && { for d in $(smartctl --scan 2>/dev/null | awk '{print $1}'); do smartctl -H \"$d\" 2>/dev/null | grep -iE 'FAILED!|PRE-FAIL'; done; } | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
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
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "anomaly_tmp_pileup",
        category: "anomaly",
        level: "info",
        title: "/tmp 文件数量堆积",
        desc: "/tmp 下文件超过 10000 个，可能存在未清理的临时文件泄漏。",
        command: "find /tmp -xdev -type f 2>/dev/null | wc -l | awk '$1 > 10000 {print $1}'",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "anomaly_fd_near_limit",
        category: "anomaly",
        level: "warning",
        title: "系统句柄数接近上限",
        desc: "file-nr 已分配句柄超过上限的 80%，耗尽后无法打开文件与连接。",
        command: "awk '$3 > 0 && $1/$3 > 0.8 {print \"allocated=\"$1\" max=\"$3}' /proc/sys/fs/file-nr 2>/dev/null",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "anomaly_proc_fd_leak",
        category: "anomaly",
        level: "warning",
        title: "进程句柄数接近上限（疑似句柄泄漏）",
        desc: "单进程打开的文件句柄数超过其 soft limit 的 80%，疑似句柄泄漏，耗尽后该进程无法打开新文件与连接。",
        command: "for p in /proc/[0-9]*; do n=$(ls \"$p/fd\" 2>/dev/null | wc -l); s=$(awk '/^Max open files/{print $4}' \"$p/limits\" 2>/dev/null); case \"$s\" in ''|*[!0-9]*) continue;; esac; [ \"$n\" -gt 0 ] && awk -v n=\"$n\" -v s=\"$s\" -v pid=\"${p#/proc/}\" -v c=\"$(cat \"$p/comm\" 2>/dev/null)\" 'BEGIN{if(s>0 && n/s>0.8) print \"pid=\"pid\" comm=\"c\" fd=\"n\"/\"s}'; done | head -20",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "anomaly_time_wait_pileup",
        category: "anomaly",
        level: "warning",
        title: "TIME_WAIT 连接堆积",
        desc: "TIME_WAIT 状态 TCP 连接超过 5000，高并发短连接场景可能耗尽本地端口。",
        command: "ss -tan state time-wait 2>/dev/null | wc -l | awk '$1 > 5000 {print $1}'",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "anomaly_high_conn_proc",
        category: "anomaly",
        level: "warning",
        title: "存在建立连接数过高的程序",
        desc: "按进程聚合 ss 已建立 TCP 连接数，存在单程序连接数超过 1000 的进程，可能是连接泄漏或遭受连接洪泛（需 root 权限才能识别进程名）。",
        command: "ss -tnp state established 2>/dev/null | sed -n 's/.*users:((\"\\([^\"]*\\)\".*/\\1/p' | sort | uniq -c | sort -rn | awk '$1 > 1000 && $2 != \"\" {print $2\" 建立连接 \"$1\" 个\"}'",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "anomaly_load_high",
        category: "anomaly",
        level: "warning",
        title: "负载/核数比过高",
        desc: "5 分钟平均负载超过核数 2 倍，系统持续过载，可能存在进程堆积或 IO 瓶颈。",
        command: "awk -v n=\"$(nproc 2>/dev/null || echo 1)\" 'n > 0 && $2/n > 2 {print \"load5=\"$2\" cores=\"n}' /proc/loadavg 2>/dev/null",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "anomaly_deleted_open_files",
        category: "anomaly",
        level: "warning",
        title: "存在已删除但仍被占用的文件",
        desc: "文件已删除但仍被进程持有句柄，空间不释放，常见于日志未 reload 的服务。",
        command: "find /proc/[0-9]*/fd -lname '*deleted*' 2>/dev/null | head -20",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "anomaly_swap_high",
        category: "anomaly",
        level: "warning",
        title: "swap 使用率超过 50%",
        desc: "swap 使用过半，物理内存不足或存在内存泄漏，性能可能已明显下降。",
        command: "free 2>/dev/null | awk '/^Swap:/ && $2>0 && $3/$2 > 0.5 {print \"used=\"$3\" total=\"$2}'",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "anomaly_journal_oversize",
        category: "anomaly",
        level: "info",
        title: "systemd journal 日志超过 1GB",
        desc: "/var/log/journal 体积超过 1GB，建议通过 journalctl --vacuum 或 SystemMaxUse 收敛。",
        command: "du -sm /var/log/journal 2>/dev/null | awk '$1 > 1024 {print $1\" MB\"}'",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "anomaly_miner_process",
        category: "anomaly",
        level: "critical",
        title: "检测到疑似挖矿进程",
        desc: "进程列表中出现 xmrig / minerd / kdevtmpfsi / kinsing / watchbog 等已知挖矿程序特征。",
        command: "ps -eo args 2>/dev/null | grep -iE 'xmrig|minerd|kdevtmpfsi|kinsing|watchbog' | grep -v grep | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "anomaly_high_cpu_process",
        category: "anomaly",
        level: "warning",
        title: "单进程 CPU 占用异常",
        desc: "存在 CPU 占用超过 90% 的进程，可能是失控任务或挖矿等恶意程序，需核对进程身份。",
        command: "ps -eo pcpu,comm --sort=-pcpu 2>/dev/null | awk 'NR>1 && $1+0 > 90 {print}' | head -5",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    // ─── virus：病毒/恶意程序（仅指纹/特征检测，不依赖外部杀毒引擎）────
    ScanRule {
        id: "virus_known_process_fp",
        category: "virus",
        level: "critical",
        title: "命中已知恶意程序进程指纹",
        desc: "进程列表命中已知恶意程序/木马/后门进程名指纹（与挖矿规则去重），高度疑似恶意程序正在运行，需立即人工排查。",
        command: "ps -eo comm,args 2>/dev/null | grep -iE '@@VIRUS_PROC@@' | grep -v grep | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "virus_suspicious_sysbin",
        category: "virus",
        level: "warning",
        title: "系统目录近期新增非包管理可执行文件",
        desc: "/bin、/usr/bin、/usr/sbin 等系统命令目录近 7 天新增且不属于任何软件包（rpm -qf / dpkg -S 查无属主）的可执行文件，恶意程序替换或驻留系统目录的典型特征。",
        command: "for d in /bin /usr/bin /usr/sbin /usr/local/bin /usr/local/sbin; do find \"$d\" -maxdepth 1 -type f -executable -mtime -7 2>/dev/null; done | while read -r f; do if command -v rpm >/dev/null 2>&1; then rpm -qf \"$f\" >/dev/null 2>&1 || echo \"$f\"; elif command -v dpkg >/dev/null 2>&1; then dpkg -S \"$f\" >/dev/null 2>&1 || echo \"$f\"; else echo \"$f\"; fi; done | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "virus_hidden_name_fp",
        category: "virus",
        level: "warning",
        title: "系统/应用目录存在隐藏命名可执行文件",
        desc: "/bin、/usr/bin、/usr/sbin、/usr/local/bin、/opt 下存在以 . 开头命名的可执行文件，恶意程序常以隐藏命名驻留（区别于 sec_hidden_exec_tmp 仅查临时目录）。",
        command: "find /bin /usr/bin /usr/sbin /usr/local/bin /usr/local/sbin /opt -maxdepth 3 -type f -name '.*' -executable 2>/dev/null | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "virus_persistence_fp",
        category: "virus",
        level: "warning",
        title: "持久化点位近期新增或含下载执行特征",
        desc: "systemd 单元、init.d、rc.local、cron.d 等启动持久化点近 7 天新增脚本，或 rc/profile/bashrc 检出 curl|wget、base64 -d 下载执行特征，病毒自启动/持久化常见手法。",
        command: "{ find /etc/systemd/system /etc/init.d /etc/rc.d /etc/cron.d /etc/cron.hourly /etc/cron.daily -maxdepth 2 -type f -mtime -7 2>/dev/null; grep -lE 'curl|wget|base64[[:space:]]+-d' /etc/rc.local /etc/profile /etc/profile.d/*.sh /etc/bash.bashrc 2>/dev/null; find /root /home -maxdepth 3 -name '.bashrc' -mtime -7 2>/dev/null; } | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "virus_memfd_fp",
        category: "virus",
        level: "warning",
        title: "进程存在 memfd 匿名执行映射",
        desc: "/proc 下存在进程映射 memfd 匿名内存文件（(deleted) 无落盘），是无文件内存马/恶意程序的典型形态；systemd、部分守护进程与容器运行时会使用 memfd，命中需结合进程名与业务场景确认。",
        command: "for p in /proc/[0-9]*; do grep -qE '^[0-9a-f]+[[:space:]]+[0-9a-f]+[[:space:]]+.*memfd:.*\\(deleted\\)' \"$p/maps\" 2>/dev/null && echo \"pid=${p#/proc/} comm=$(cat \"$p/comm\" 2>/dev/null) 存在 memfd 匿名映射\"; done | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "virus_rootkit_lkm_fp",
        category: "virus",
        level: "critical",
        title: "命中已知恶意内核模块指纹",
        desc: "已加载内核模块列表命中已知 rootkit 模块名（Diamorphine / Suterusu / Reptile / adore-ng / knark 等），属内核级后门，需立即排查（区别于 sec_hidden_module 的隐藏模块检测）。",
        command: "lsmod 2>/dev/null | awk 'NR>1 {print $1}' | grep -iE '@@VIRUS_LKM@@' | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "virus_comm_path_mismatch",
        category: "virus",
        level: "warning",
        title: "服务名与可执行路径不符",
        desc: "comm 为常见系统服务名（systemd/sshd/cron/nginx 等）但主可执行文件位于 /tmp、/dev/shm 或已删除，伪装系统进程的典型特征；命中需结合业务场景确认。",
        command: "for p in /proc/[0-9]*; do c=$(cat \"$p/comm\" 2>/dev/null); e=$(readlink \"$p/exe\" 2>/dev/null); case \"$c\" in systemd|sshd|cron|crond|nginx|apache2|httpd|mysqld|postgres|named|dhclient|ntpd|syslogd) ;; *) continue;; esac; case \"$e\" in /tmp/*|/var/tmp/*|/dev/shm/*|/*\"(deleted)\") echo \"pid=${p#/proc/} comm=$c exe=$e 服务名与可执行路径不符\";; esac; done | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "virus_lib_recent_unowned",
        category: "virus",
        level: "warning",
        title: "动态库目录近期新增非包管理库文件",
        desc: "/usr/lib、/usr/local/lib 等动态库目录近 7 天新增且不属于任何软件包的 .so 文件，恶意动态库/注入载荷驻留特征（与 virus_suspicious_sysbin 同思路但针对库文件）。",
        command: "for d in /usr/lib /usr/lib64 /usr/local/lib /usr/local/lib64; do find \"$d\" -maxdepth 1 -type f -name '*.so*' -mtime -7 2>/dev/null; done | while read -r f; do if command -v rpm >/dev/null 2>&1; then rpm -qf \"$f\" >/dev/null 2>&1 || echo \"$f\"; elif command -v dpkg >/dev/null 2>&1; then dpkg -S \"$f\" >/dev/null 2>&1 || echo \"$f\"; else echo \"$f\"; fi; done | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "virus_etc_recent_exec",
        category: "virus",
        level: "warning",
        title: "/etc 目录近期新增可执行文件",
        desc: "/etc 及子目录近 7 天新增可执行文件（排除 init.d / cron / systemd / udev 等已知持久化点，其由 virus_persistence_fp 覆盖），攻击者常落 /etc 下伪装系统脚本。",
        command: "find /etc -maxdepth 3 -type f -executable -mtime -7 2>/dev/null | grep -vE '/(init\\.d|rc[0-9]?\\.d|rc\\.d|cron\\.|systemd|udev|alternatives|NetworkManager|dbus-1|pm-utils)/' | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "virus_net_suspicious_peer",
        category: "virus",
        level: "warning",
        title: "建立网络连接但可执行文件位于临时目录或已删除",
        desc: "进程建立网络连接但其主可执行文件位于 /tmp、/var/tmp、/dev/shm 或已删除（(deleted)），恶意回连/无文件载荷常见形态；软件包升级后残留的 (deleted) 进程为已知误报来源，命中需人工确认。",
        command: "ss -tnp 2>/dev/null | grep -oE 'pid=[0-9]+' | sed 's/pid=//' | sort -u | while read -r pid; do e=$(readlink \"/proc/$pid/exe\" 2>/dev/null); case \"$e\" in /tmp/*|/var/tmp/*|/dev/shm/*|/*\"(deleted)\") echo \"pid=$pid exe=$e 建立网络连接但可执行文件位于临时目录或已删除\";; esac; done | head -10",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "heavy_virus_suid_new",
        category: "virus",
        level: "critical",
        title: "近 7 天新增 SUID 文件",
        desc: "全盘检出近 7 天新增的 SUID 可执行文件，提权木马落点的高危特征；全盘遍历开销大，默认禁用（区别于 sec_tmp_suid 仅查临时目录）。",
        command: "find / -xdev \\( -path /proc -o -path /sys -o -path /dev -o -path /run \\) -prune -o -type f -perm -4000 -mtime -7 -print 2>/dev/null | head -10",
        heavy: true,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "heavy_virus_fingerprint_scan",
        category: "virus",
        level: "warning",
        title: "用户可写目录近 14 天新增可疑可执行文件",
        desc: "遍历 /home、/root、/var/www、/opt、/usr/local、/tmp、/var/tmp 等用户可写目录，检出近 14 天新增且文件名命中已知恶意命名特征的可执行文件；启发式扫描误报率较高，命中需人工确认，默认禁用。",
        command: "find /home /root /var/www /opt /usr/local /tmp /var/tmp -xdev -type f -mtime -14 \\( -executable -o -name '*.sh' \\) 2>/dev/null | grep -iE '@@VIRUS_FILE_PATTERN@@' | head -20",
        heavy: true,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "heavy_virus_elf_suspect",
        category: "virus",
        level: "warning",
        title: "可执行文件疑似加壳",
        desc: "对系统与用户目录下的 ELF 可执行文件做快速特征检查（UPX 加壳标记），加壳常被病毒用于免杀；需预装 binutils 的 strings，扫描开销大，默认禁用（未安装 strings 时静默通过）。",
        command: "command -v strings >/dev/null 2>&1 && find /usr/bin /usr/sbin /bin /sbin /usr/local/bin /opt /home /root /var/www -maxdepth 4 -type f -executable 2>/dev/null | head -300 | while read -r f; do [ \"$(head -c 4 \"$f\" 2>/dev/null | od -An -tx1 | tr -d ' \\n')\" = \"7f454c46\" ] || continue; strings \"$f\" 2>/dev/null | grep -qE 'UPX[0-9]!|UPX!' && echo \"$f 疑似 UPX 加壳（待确认）\"; done | head -20",
        heavy: true,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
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
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "heavy_docker_image_cve",
        category: "security",
        level: "warning",
        title: "Docker 镜像存在已知 CVE（Trivy）",
        desc: "调用本机 trivy 扫描本地镜像的 HIGH/CRITICAL 漏洞；需预装 trivy 且首次运行会拉取漏洞库，开销大，默认禁用（未安装 trivy 时静默通过）。",
        command: "command -v trivy >/dev/null 2>&1 && command -v docker >/dev/null 2>&1 && for img in $(docker images --format '{{.Repository}}:{{.Tag}}' 2>/dev/null | grep -v '<none>' | head -10); do trivy image --quiet --no-progress --severity HIGH,CRITICAL \"$img\" 2>/dev/null | grep -E 'Total: [1-9]' | sed \"s|^|$img |\"; done | head -20",
        heavy: true,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "heavy_rootkit_scan",
        category: "security",
        level: "warning",
        title: "rootkit 指纹扫描（rkhunter/chkrootkit）",
        desc: "调用 rkhunter/chkrootkit 扫描已知 rootkit 指纹；需预装工具并定期更新库，开销大，默认禁用（未安装时静默通过）。",
        command: "{ command -v rkhunter >/dev/null 2>&1 && rkhunter --check --skip-keypress --report-warnings-only --nocolors 2>/dev/null | grep -iE 'warning|infected'; command -v chkrootkit >/dev/null 2>&1 && chkrootkit 2>/dev/null | grep -i 'infected'; } | head -20",
        heavy: true,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "heavy_world_writable",
        category: "security",
        level: "warning",
        title: "存在世界可写文件",
        desc: "全盘遍历查找其他用户可写文件（排除 /proc、/sys、/dev 及 /tmp 等 sticky 目录），可被任意本地用户篡改；全盘扫描开销大，默认禁用。",
        command: "find / -xdev \\( -path /proc -o -path /sys -o -path /dev \\) -prune -o -type f -perm -o+w -print 2>/dev/null | grep -vE '^/(tmp|var/tmp|dev/shm)/' | head -20",
        heavy: true,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "heavy_suid_world_writable",
        category: "security",
        level: "critical",
        title: "SUID/SGID 文件全局可写",
        desc: "SUID/SGID 且全局可写的文件可被任意用户替换内容后借提权执行，属高危；全盘扫描开销大，默认禁用。",
        command: "find / -xdev \\( -path /proc -o -path /sys -o -path /dev \\) -prune -o -type f -perm -o+w -perm /6000 -print 2>/dev/null | head -10",
        heavy: true,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    ScanRule {
        id: "heavy_orphan_files",
        category: "security",
        level: "warning",
        title: "存在无主文件（nouser/nogroup）",
        desc: "全盘遍历查找属主/属组已不存在的文件，常见于账户删除后的残留或攻击者遗留载荷；全盘扫描开销大，默认禁用。",
        command: "find / -xdev \\( -path /proc -o -path /sys -o -path /dev \\) -prune -o \\( -nouser -o -nogroup \\) -print 2>/dev/null | head -20",
        heavy: true,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Linux,
    },
    // ─── 数据库安全巡检（§8，probe=Sql；command 为检查项描述而非 SQL，
    //     各 db_type 的实际只读查询见 db_scan_queries.rs，经数据源连接执行）────
    ScanRule {
        id: "db_sec_empty_pw",
        category: "security",
        level: "critical",
        title: "数据库存在空口令/默认账号",
        desc: "存在密码为空的数据库账号或匿名默认账号，可被无密码直接登录。",
        command: "检查密码为空或匿名（空用户名）的可登录账号：MySQL/MariaDB mysql.user、PostgreSQL pg_authid、MSSQL sys.sql_logins。",
        heavy: false,
        probe: RuleProbe::Sql,
        platform: RulePlatform::Any,
    },
    ScanRule {
        id: "db_sec_root_remote",
        category: "security",
        level: "critical",
        title: "root/高权限账号允许远程登录",
        desc: "root/sa/超级用户等高权限账号可从非本机地址登录，一旦被爆破或泄露即可完全控制数据库。",
        command: "检查高权限账号的远程可达性：MySQL/MariaDB mysql.user 中 root 或带 SUPER 权限的非本机 host 账号、PostgreSQL pg_hba 中对 all/任意地址放行的 host 规则、MSSQL sa 账号启用。",
        heavy: false,
        probe: RuleProbe::Sql,
        platform: RulePlatform::Any,
    },
    ScanRule {
        id: "db_sec_priv_wide",
        category: "security",
        level: "warning",
        title: "存在权限过大的应用账号",
        desc: "非内置账号被授予 SUPER/GRANT/全库增删改查或 sysadmin/rolsuper 等过大权限，违反最小权限原则，注入或拖库时损失被放大。",
        command: "检查非内置账号的过大授权：MySQL/MariaDB mysql.user 全局权限位、PostgreSQL pg_authid 的 rolsuper、MSSQL sysadmin 角色成员。",
        heavy: false,
        probe: RuleProbe::Sql,
        platform: RulePlatform::Any,
    },
    ScanRule {
        id: "db_sec_listen_addr",
        category: "security",
        level: "warning",
        title: "数据库监听地址绑定到全部网卡",
        desc: "数据库监听 0.0.0.0/*/:: 等全部网卡地址，暴露在非可信网络中，扩大被扫描与爆破面。",
        command: "检查服务端监听/绑定配置：MySQL/MariaDB @@global.bind_address、PostgreSQL pg_settings.listen_addresses（SQLite 无网络监听、MSSQL 监听配置不在 SQL 可查范围，均跳过；Redis 由 db_redis_protected_mode 覆盖）。",
        heavy: false,
        probe: RuleProbe::Sql,
        platform: RulePlatform::Any,
    },
    ScanRule {
        id: "db_sec_large_table",
        category: "security",
        level: "warning",
        title: "存在单表数据量过大的表",
        desc: "单表行数超过 1000 万后，DDL/备份/大查询的锁表与回放风险显著上升，应及时归档或分区。",
        command: "检查单表行数（阈值 1000 万）：MySQL/MariaDB information_schema.tables、PostgreSQL pg_stat_user_tables.n_live_tup、MSSQL sys.dm_db_partition_stats（SQLite 无全局表统计入口、Redis 非关系型，均跳过）。",
        heavy: false,
        probe: RuleProbe::Sql,
        platform: RulePlatform::Any,
    },
    ScanRule {
        id: "db_redis_no_auth",
        category: "security",
        level: "critical",
        title: "Redis 未设置访问密码",
        desc: "requirepass 为空且 default 用户开启 nopass，任何客户端无需认证即可读写全部数据并执行高危命令。",
        command: "检查 Redis 认证配置：CONFIG GET requirepass 为空，或 ACL GETUSER default 的 flags 含 nopass。",
        heavy: false,
        probe: RuleProbe::Sql,
        platform: RulePlatform::Any,
    },
    ScanRule {
        id: "db_redis_protected_mode",
        category: "security",
        level: "critical",
        title: "Redis protected-mode 关闭或绑定全部网卡",
        desc: "protected-mode no 且 bind 覆盖全部网卡时，未授权访问的最后一道防线被移除，公网/内网暴露即可被直接接管。",
        command: "检查 Redis 网络暴露配置：CONFIG GET protected-mode 为 no，或 CONFIG GET bind 为空/含 0.0.0.0/*（监听全部网卡）。",
        heavy: false,
        probe: RuleProbe::Sql,
        platform: RulePlatform::Any,
    },
    ScanRule {
        id: "db_redis_dangerous_cmd",
        category: "security",
        level: "warning",
        title: "Redis 高危命令未禁用",
        desc: "FLUSHALL/FLUSHDB/CONFIG/EVAL/SHUTDOWN/KEYS/DEBUG 等高危命令未通过 rename-command 禁用或改名，一旦被未授权访问即可清库、改配置或写文件。",
        command: "检查 CONFIG GET rename-command：高危命令（FLUSHALL/FLUSHDB/CONFIG/EVAL/EVALSHA/SHUTDOWN/KEYS/DEBUG）未 rename 为空串禁用。",
        heavy: false,
        probe: RuleProbe::Sql,
        platform: RulePlatform::Any,
    },
    // ─── Windows 服务器规则（platform = Windows，cmd.exe /C 下发单行 PowerShell）───
    //
    // 编写约束（照 `os_probe::powershell` 的约定，缺失的键/命令一律用
    // `-ErrorAction SilentlyContinue` / `Test-Path` 兜底，报错文本会污染 stdout 被判成命中）：
    // - 命令内不得出现 `%`（cmd 会先做 `%VAR%` 展开），环境变量用 `$env:XXX`；
    // - 命令内不得出现双引号（会提前闭合 `-Command "..."` 的引号），需要引号用 `[char]34`；
    // - 字符串一律单引号，输出为空或 "0" 视为通过，否则输出即证据。
    // ── security ──────────────────────────────────────────────
    ScanRule {
        id: "win_sec_empty_password",
        category: "security",
        level: "critical",
        title: "存在允许空密码或口令永不过期的账户",
        desc: "本地账户被标记为「不要求口令」（SAM 标志 UF_PASSWD_NOTREQD，空口令即可登录），或口令永不过期（一旦泄露长期有效）。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $u=Get-CimInstance Win32_UserAccount -Filter 'LocalAccount=True' -ErrorAction SilentlyContinue | Where-Object { -not $_.Disabled }; foreach($a in $u){ if(-not $a.PasswordRequired){ '允许空密码(未强制口令): ' + $a.Name }; if(-not $a.PasswordExpires){ '密码永不过期: ' + $a.Name } }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_guest_enabled",
        category: "security",
        level: "critical",
        title: "Guest 内置账户已启用",
        desc: "Guest 账户被启用后可匿名/来宾登录本机，共享与远程访问的入口被打开。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-LocalUser -Name 'Guest' -ErrorAction SilentlyContinue | Where-Object { $_.Enabled } | ForEach-Object { 'Guest 内置账户已启用' }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_builtin_admin",
        category: "security",
        level: "warning",
        title: "内置 Administrator 账户被启用或改名",
        desc: "内置管理员账户（RID 500）处于启用状态，或有启用迹象的改名——该账户无法被锁定策略约束，是暴破与提权的首选目标。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-LocalUser -ErrorAction SilentlyContinue | Where-Object { $_.SID.Value -like '*-500' } | ForEach-Object { if($_.Enabled){ '内置 Administrator 账户已启用' }; if($_.Name -ne 'Administrator'){ '内置管理员账户已改名: ' + $_.Name } }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_lockout_threshold",
        category: "security",
        level: "warning",
        title: "未配置账户锁定阈值",
        desc: "本地安全策略的账户锁定阈值为 0（或从未），口令暴破没有锁定保护，攻击者可无限次尝试。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $l=@(net accounts 2>$null | Where-Object { $_ -match ':' }); if($l.Count -ge 8){ $v=($l[5] -split ':')[-1].Trim(); if($v -notmatch '^\\d+$' -or [int]$v -eq 0){ '账户锁定阈值未设置(当前值: ' + $v + ')，口令暴破无锁定保护' } }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_password_min_length",
        category: "security",
        level: "warning",
        title: "密码最小长度过小",
        desc: "本地安全策略的密码最小长度小于 8 位，弱口令空间急剧缩小，易被字典暴破。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $l=@(net accounts 2>$null | Where-Object { $_ -match ':' }); if($l.Count -ge 8){ $v=($l[3] -split ':')[-1].Trim(); if($v -match '^\\d+$' -and [int]$v -lt 8){ '密码最小长度不足: ' + $v + ' 位' } }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_password_history",
        category: "security",
        level: "warning",
        title: "密码历史记录不足",
        desc: "本地安全策略不记录（或记录少于 5 个）历史口令，用户可在新旧口令间来回切换，弱口令无法被策略排除。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $l=@(net accounts 2>$null | Where-Object { $_ -match ':' }); if($l.Count -ge 8){ $v=($l[4] -split ':')[-1].Trim(); if($v -notmatch '^\\d+$' -or [int]$v -lt 5){ '密码历史记录不足: ' + $v } }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_password_complexity",
        category: "security",
        level: "warning",
        title: "口令复杂度过滤组件缺失",
        desc: "LSA 的 Notification Packages 未加载 scecli，口令复杂度策略（大写/小写/数字/符号四选三）无法生效——该项策略本身的开关位存于 SAM，非 SYSTEM 权限不可读，故以过滤组件是否在册判定。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $p=Get-ItemProperty 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Lsa' -Name 'Notification Packages' -ErrorAction SilentlyContinue; if($null -ne $p -and (@($p.'Notification Packages') -notcontains 'scecli')){ '口令复杂度过滤组件 scecli 未加载' }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_autologon",
        category: "security",
        level: "critical",
        title: "自动登录已启用或存有明文密码",
        desc: "Winlogon 的 AutoAdminLogon=1，或 DefaultPassword 中存有明文口令——任何能读取注册表的进程都能拿到该口令，物理接触即可登录。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $p=Get-ItemProperty 'HKLM:\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Winlogon' -ErrorAction SilentlyContinue; if($p.AutoAdminLogon -eq '1'){ '自动登录已启用(AutoAdminLogon)' }; if(-not [string]::IsNullOrEmpty($p.DefaultPassword)){ 'Winlogon 中存有明文默认密码' }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_winrm_unencrypted",
        category: "security",
        level: "warning",
        title: "WinRM 允许未加密传输或明文认证",
        desc: "WinRM 服务端允许未加密（AllowUnencrypted）或 Basic 明文认证，远程管理流量可被嗅探并重放。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; foreach($k in @('HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\WSMAN\\Service','HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\WinRM\\Service')){ $p=Get-ItemProperty $k -ErrorAction SilentlyContinue; if($null -ne $p){ if($p.allowunencrypted -eq 1 -or $p.AllowUnencrypted -eq 1){ 'WinRM 允许未加密传输: ' + $k }; if($p.auth_basic -eq 1 -or $p.AllowBasic -eq 1){ 'WinRM 允许 Basic 明文认证: ' + $k } } }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_rdp_nla_disabled",
        category: "security",
        level: "critical",
        title: "RDP 已启用且网络级认证关闭",
        desc: "远程桌面开启且 NLA（UserAuthentication=0）关闭，登录界面在认证前即暴露，口令暴破与 RDP 漏洞利用面显著放大。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $t=Get-ItemProperty 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Terminal Server' -ErrorAction SilentlyContinue; $w=Get-ItemProperty 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Terminal Server\\WinStations\\RDP-Tcp' -ErrorAction SilentlyContinue; if($t.fDenyTSConnections -eq 0 -and $w.UserAuthentication -eq 0){ 'RDP 已启用且网络级认证(NLA)已关闭' }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_rdp_exposed",
        category: "security",
        level: "warning",
        title: "RDP 已启用且 3389 端口监听",
        desc: "远程桌面已启用且 3389 处于监听状态，暴露在网络上即为暴破与 BlueKeep 类漏洞的入口，建议改端口并限制来源 IP。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $t=Get-ItemProperty 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Terminal Server' -ErrorAction SilentlyContinue; if($t.fDenyTSConnections -eq 0){ $n=@(Get-NetTCPConnection -State Listen -LocalPort 3389 -ErrorAction SilentlyContinue).Count; if($n -gt 0){ 'RDP 已启用且 3389 端口处于监听' } }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_rdp_saved_creds",
        category: "security",
        level: "warning",
        title: "存在 RDP 保存的凭据",
        desc: "凭据管理器中存有 TERMSRV 目标，或 Documents 下的 .rdp 文件保存了口令（password 51 字段）——本机被控后可直接横向登录目标机。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $k=@(cmdkey /list 2>$null | Select-String 'TERMSRV' -SimpleMatch); if($k.Count -gt 0){ '存在 RDP 保存的凭据: ' + $k[0].Line.Trim() }; $d=$env:USERPROFILE + '\\Documents'; Get-ChildItem -LiteralPath $d -Filter '*.rdp' -ErrorAction SilentlyContinue | Where-Object { Select-String -LiteralPath $_.FullName -Pattern 'password 51:' -Quiet -ErrorAction SilentlyContinue } | ForEach-Object { 'RDP 连接文件保存了密码: ' + $_.Name }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_telnet_snmp_service",
        category: "security",
        level: "warning",
        title: "明文/管理服务正在运行",
        desc: "Telnet（TlntSvr）或 SNMP 服务处于运行状态，前者的口令与数据全程明文，后者的团体串即口令且常为默认值。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-Service -Name 'TlntSvr','SNMP','SNMPTRAP' -ErrorAction SilentlyContinue | Where-Object { $_.Status -eq 'Running' } | ForEach-Object { '明文/管理服务正在运行: ' + $_.Name }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_snmp_default_community",
        category: "security",
        level: "warning",
        title: "SNMP 使用默认团体串",
        desc: "SNMP 团体串仍为 public/private，等于公开了设备信息读取（甚至写入）权限。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $p=Get-ItemProperty 'HKLM:\\SYSTEM\\CurrentControlSet\\Services\\SNMP\\Parameters\\ValidCommunities' -ErrorAction SilentlyContinue; if($null -ne $p){ $c=@($p.PSObject.Properties | Where-Object { $_.Name -notlike 'PS*' -and $_.Name -match '(?i)^(public|private)$' }); if($c.Count -gt 0){ 'SNMP 使用默认团体串: ' + (($c | ForEach-Object { $_.Name }) -join ',') } }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_smb1_enabled",
        category: "security",
        level: "critical",
        title: "SMBv1 协议已启用",
        desc: "SMBv1 存在 EternalBlue（MS17-010）等远程代码执行漏洞，且早已被弃用，服务端不应启用。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $c=Get-SmbServerConfiguration -ErrorAction SilentlyContinue; if($c.EnableSMB1Protocol -eq $true){ 'SMBv1 协议已启用' }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_smb_insecure_guest",
        category: "security",
        level: "warning",
        title: "SMB 允许不安全来宾登录或匿名空会话",
        desc: "客户端允许不安全的来宾身份登录（AllowInsecureGuestAuth），或服务端未限制匿名空会话访问（RestrictNullSessAccess=0），攻击者无需凭据即可枚举共享与账户。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $w=Get-ItemProperty 'HKLM:\\SYSTEM\\CurrentControlSet\\Services\\LanmanWorkstation\\Parameters' -ErrorAction SilentlyContinue; if($w.AllowInsecureGuestAuth -eq 1){ '允许不安全的来宾身份登录(AllowInsecureGuestAuth)' }; $s=Get-ItemProperty 'HKLM:\\SYSTEM\\CurrentControlSet\\Services\\LanmanServer\\Parameters' -ErrorAction SilentlyContinue; if($s.RestrictNullSessAccess -eq 0){ 'SMB 服务端未限制匿名(空会话)访问' }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_smb_share_everyone",
        category: "security",
        level: "warning",
        title: "共享对 Everyone 开放写权限",
        desc: "SMB 共享对 Everyone（所有人）授予写权限，任何能访问该主机的账户都可投放文件（含可执行文件），常被用作横向移动的落地点。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-SmbShare -ErrorAction SilentlyContinue | ForEach-Object { $n=$_.Name; Get-SmbShareAccess -Name $n -ErrorAction SilentlyContinue | Where-Object { $_.AccountName -match '(?i)^(Everyone|所有人)$' -and $_.AccessRight -ne 'Read' } | ForEach-Object { '共享对 Everyone 开放写权限: ' + $n + '(' + $_.AccessRight + ')' } }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_smb_signing_off",
        category: "security",
        level: "warning",
        title: "SMB 服务端未强制消息签名",
        desc: "SMB 签名未强制（RequireSecuritySignature/EnableSecuritySignature 均未开启），中间人可篡改 SMB 会话并实施 NTLM 中继。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $c=Get-SmbServerConfiguration -ErrorAction SilentlyContinue; if($c.RequireSecuritySignature -ne $true -and $c.EnableSecuritySignature -ne $true){ 'SMB 服务端未强制/未启用消息签名' }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_ntlm_level_weak",
        category: "security",
        level: "warning",
        title: "NTLM 最低级别过松",
        desc: "LmCompatibilityLevel 被显式设为 0/1/2，允许发送 LM 或 NTLMv1 响应，响应可被离线破解或用于 NTLM 中继。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $p=Get-ItemProperty 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Lsa' -ErrorAction SilentlyContinue; if($null -ne $p.LmCompatibilityLevel -and $p.LmCompatibilityLevel -lt 3){ 'NTLM 最低级别过松(LmCompatibilityLevel=' + $p.LmCompatibilityLevel + ')' }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_defender_off",
        category: "security",
        level: "critical",
        title: "未检测到已启用的防病毒产品",
        desc: "Defender 防病毒未启用，且安全中心没有处于启用状态的第三方防病毒产品（SecurityCenter2 的 productState 0x1000 位；无该命名空间的系统回退到安全中心注册表），本机实际处于无实时防护状态。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $a=@(Get-CimInstance -Namespace root\\SecurityCenter2 -ClassName AntiVirusProduct -ErrorAction SilentlyContinue); $d=$false; if($a.Count -gt 0){ $d=@($a | Where-Object { $_.displayName -notmatch 'Defender' -and (([int]$_.productState) -band 4096) }).Count -gt 0 } else { $d=@(Get-ChildItem 'HKLM:\\SOFTWARE\\Microsoft\\Security Center\\Provider\\Av' -ErrorAction SilentlyContinue | Where-Object { $_.PSChildName -notmatch 'Defender' }).Count -gt 0 }; if(-not $d){ $s=Get-MpComputerStatus -ErrorAction SilentlyContinue; if($null -ne $s -and $s.AntivirusEnabled -eq $false){ '未检测到已启用的防病毒产品，Defender 亦未启用' } }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_defender_rtp_off",
        category: "security",
        level: "critical",
        title: "Defender 实时保护未启用",
        desc: "Defender 防病毒在启用状态（即本机以 Defender 为防护主体）但实时保护被关闭，落地即免杀的窗口完全打开。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $s=Get-MpComputerStatus -ErrorAction SilentlyContinue; if($null -ne $s -and $s.AntivirusEnabled -eq $true -and $s.RealTimeProtectionEnabled -eq $false){ 'Defender 实时保护未启用' }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_defender_signature_outdated",
        category: "security",
        level: "warning",
        title: "Defender 病毒库已过期",
        desc: "Defender 病毒库超过 3 天未更新（本机以 Defender 为防护主体），新出现的样本无法被识别。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $s=Get-MpComputerStatus -ErrorAction SilentlyContinue; if($null -ne $s -and $s.AntivirusEnabled -eq $true -and $s.AntivirusSignatureAge -gt 3){ 'Defender 病毒库已过期: ' + $s.AntivirusSignatureAge + ' 天' }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_defender_suspicious_exclusion",
        category: "security",
        level: "critical",
        title: "Defender 排除项覆盖用户可写目录",
        desc: "Defender 的排除路径包含 Temp/Downloads/AppData/Users 等用户可写目录或整个盘符，攻击者只需把载荷放进排除目录即可绕过全部查杀。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $p=Get-MpPreference -ErrorAction SilentlyContinue; if($null -ne $p -and $p.ExclusionPath){ @($p.ExclusionPath) | Where-Object { $_.Contains('\\Temp\\') -or $_.Contains('\\Downloads\\') -or $_.Contains('\\AppData\\') -or $_.Contains('\\Users\\') -or $_.Length -le 3 } | ForEach-Object { 'Defender 排除项覆盖用户可写目录: ' + $_ } }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_firewall_off",
        category: "security",
        level: "critical",
        title: "防火墙配置文件已关闭",
        desc: "域/专用/公用防火墙配置文件存在被关闭项，主机端口对网络完全暴露。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-NetFirewallProfile -ErrorAction SilentlyContinue | Where-Object { $_.Enabled -eq $false } | ForEach-Object { '防火墙配置文件已关闭: ' + $_.Name }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_updates_stale",
        category: "security",
        level: "warning",
        title: "长期未安装安全更新",
        desc: "最近一次补丁安装距今超过 45 天（取 Win32_QuickFixEngineering 中最新一条），系统长期停留在已知漏洞状态；取不到安装记录时不判定，避免误报。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $q=Get-CimInstance Win32_QuickFixEngineering -ErrorAction SilentlyContinue | Where-Object { $_.InstalledOn } | Sort-Object InstalledOn -Descending | Select-Object -First 1; if($null -ne $q -and ((Get-Date) - $q.InstalledOn).TotalDays -gt 45){ '超过 45 天未安装安全更新，最近一次: ' + $q.HotFixID + ' ' + $q.InstalledOn.ToString('yyyy-MM-dd') }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_os_eol",
        category: "security",
        level: "warning",
        title: "系统版本已停止支持",
        desc: "工作站低于 Windows 11（build 22000）或服务器早于 Server 2016（build 14393），已脱离安全更新支持，漏洞不再修复。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $o=Get-CimInstance Win32_OperatingSystem -ErrorAction SilentlyContinue; if($null -ne $o){ $b=[int]$o.BuildNumber; if(($o.ProductType -eq 1 -and $b -lt 22000) -or ($o.ProductType -ne 1 -and $b -lt 14393)){ '系统版本已停止支持: ' + $o.Caption + ' (build ' + $b + ')' } }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_insecure_tls",
        category: "security",
        level: "warning",
        title: "不安全 TLS/SSL 协议被显式启用",
        desc: "SCHANNEL 服务端显式开启了 SSL 2.0/3.0 或 TLS 1.0/1.1（Enabled=1 且未 DisabledByDefault），协议降级后流量可被解密；未配置的协议按系统默认处理，不在此判定。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; foreach($k in @('SSL 2.0','SSL 3.0','TLS 1.0','TLS 1.1')){ $p=Get-ItemProperty ('HKLM:\\SYSTEM\\CurrentControlSet\\Control\\SecurityProviders\\SCHANNEL\\Protocols\\' + $k + '\\Server') -ErrorAction SilentlyContinue; if($null -ne $p -and $p.Enabled -eq 1 -and $p.DisabledByDefault -ne 1){ '不安全协议已显式启用: ' + $k } }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_legacy_name_resolution",
        category: "security",
        level: "warning",
        title: "LLMNR/NetBIOS/WPAD 未禁用",
        desc: "LLMNR 未通过策略禁用、NetBIOS over TCP/IP 未在网卡上禁用、或 WPAD 自动代理发现服务未禁用，三者都是内网中间人窃取 NTLM 哈希的经典入口。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $p=Get-ItemProperty 'HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows NT\\DNSClient' -ErrorAction SilentlyContinue; if($null -eq $p -or $null -eq $p.EnableMulticast -or $p.EnableMulticast -ne 0){ 'LLMNR 未通过策略禁用' }; $n=0; Get-ChildItem 'HKLM:\\SYSTEM\\CurrentControlSet\\Services\\NetBT\\Parameters\\Interfaces' -ErrorAction SilentlyContinue | ForEach-Object { if((Get-ItemProperty $_.PSPath -Name 'NetbiosOptions' -ErrorAction SilentlyContinue).NetbiosOptions -ne 2){ $n=$n+1 } }; if($n -gt 0){ 'NetBIOS over TCP/IP 未禁用: ' + $n + ' 个网卡' }; $w=Get-ItemProperty 'HKLM:\\SYSTEM\\CurrentControlSet\\Services\\WinHttpAutoProxySvc' -ErrorAction SilentlyContinue; if($null -ne $w -and $w.Start -ne 4){ 'WPAD 自动代理发现未禁用' }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_remote_registry_auto",
        category: "security",
        level: "warning",
        title: "远程注册表服务已启用",
        desc: "RemoteRegistry 处于运行或自动启动状态，远程可读写注册表（含 SAM 相关配置），是横向移动与凭据窃取的便利通道。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-Service -Name 'RemoteRegistry' -ErrorAction SilentlyContinue | Where-Object { $_.Status -eq 'Running' -or $_.StartType -eq 'Automatic' } | ForEach-Object { '远程注册表服务已启用: ' + $_.Status + '/' + $_.StartType }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_suspicious_autostart",
        category: "security",
        level: "critical",
        title: "自动启动项/服务命令行可疑",
        desc: "Run/RunOnce 注册表项或服务命令行中出现 base64 编码命令、下载执行、隐藏窗口等免杀特征，是持久化的典型形态。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $ks=@('HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run','HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\RunOnce','HKLM:\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Run','HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run','HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\RunOnce'); foreach($k in $ks){ $p=Get-ItemProperty $k -ErrorAction SilentlyContinue; if($null -ne $p){ $p.PSObject.Properties | Where-Object { $_.Name -notlike 'PS*' -and $_.Value -match '(?i)(-enc |encodedcommand|FromBase64String|DownloadString|Invoke-Expression| -w hidden|mshta|URLDownloadToFile)' } | ForEach-Object { '自动启动项命令行可疑: ' + $k + ' :: ' + $_.Name } } }; Get-CimInstance Win32_Service -ErrorAction SilentlyContinue | Where-Object { $null -ne $_.PathName -and $_.PathName -match '(?i)(-enc |encodedcommand|FromBase64String|DownloadString|mshta )' } | ForEach-Object { '服务命令行可疑: ' + $_.Name }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_audit_logging_off",
        category: "security",
        level: "warning",
        title: "脚本块日志与审计策略关闭",
        desc: "PowerShell 脚本块日志未开启、进程创建命令行审计未开启，或登录审核策略未启用（登录项经 auditpol 查询，缺少 SeSecurityPrivilege 时该项不判定），攻击行为无法留痕。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $s=Get-ItemProperty 'HKLM:\\SOFTWARE\\Policies\\Microsoft\\Windows\\PowerShell\\ScriptBlockLogging' -ErrorAction SilentlyContinue; if($null -eq $s -or $s.EnableScriptBlockLogging -ne 1){ 'PowerShell 脚本块日志未开启' }; $a=Get-ItemProperty 'HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Policies\\System\\Audit' -ErrorAction SilentlyContinue; if($null -eq $a -or $a.ProcessCreationIncludeCmdLine_Enabled -ne 1){ '进程创建命令行审计未开启' }; $g='{0CCE9215-69AE-11D9-BED3-505054503030}'; $o=(auditpol /get /subcategory:$g 2>$null | Out-String); if($o -and $o -notmatch '(?i)usage:|AuditPol command|Error 0x' -and $o -notmatch 'Success|Failure|成功|失败'){ '登录审核策略未启用' }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_log_cleared",
        category: "security",
        level: "critical",
        title: "系统/应用/安全日志被清空",
        desc: "事件日志中出现「日志已清除」记录（System 104 / Security 1102），是攻击者擦除痕迹或系统异常的直接证据。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-WinEvent -FilterHashtable @{LogName='System','Application','Security'; Id=104,1102} -MaxEvents 5 -ErrorAction SilentlyContinue | ForEach-Object { '事件日志被清空: ' + $_.LogName + ' ' + $_.TimeCreated.ToString() }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_log_size_small",
        category: "security",
        level: "warning",
        title: "事件日志上限过小",
        desc: "System/Application/Security 日志的最大体积小于 10MB，日志很快回卷覆盖，入侵痕迹可能在本轮取证前就已丢失（不可读的安全日志跳过）。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; foreach($n in @('System','Application','Security')){ try { $l=Get-WinEvent -ListLog $n -ErrorAction Stop; if($l.MaximumSizeInBytes -gt 0 -and $l.MaximumSizeInBytes -lt 10485760){ '事件日志上限过小: ' + $n + ' ' + [math]::Round($l.MaximumSizeInBytes/1MB,1) + ' MB' } } catch { } }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_testsigning",
        category: "security",
        level: "critical",
        title: "测试签名模式已开启",
        desc: "BCD 中存在 testsigning 启动项（内核允许加载测试签名/自签名驱动），等于为内核级 rootkit 打开了门；读取 BCD 需要管理员权限，非管理员运行时该项不判定。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $b=(bcdedit /enum 2>$null | Out-String); if($b -match 'testsigning\\s+(\\S+)'){ if($Matches[1] -notmatch '^(No|no|否)'){ '测试签名模式已开启(testsigning)' } }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_sec_null_session_access",
        category: "security",
        level: "warning",
        title: "允许匿名访问命名管道或共享",
        desc: "Server 服务的 NullSessionPipes/NullSessionShares 非空或未限制空会话访问，未认证用户即可枚举系统信息。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $p=Get-ItemProperty 'HKLM:\\SYSTEM\\CurrentControlSet\\Services\\LanmanServer\\Parameters' -ErrorAction SilentlyContinue; if($null -ne $p){ if($p.NullSessionPipes){ '允许匿名访问命名管道: ' + ($p.NullSessionPipes -join ',') }; if($p.NullSessionShares){ '允许匿名访问共享: ' + ($p.NullSessionShares -join ',') }; if($p.RestrictNullSessAccess -eq 0){ '未限制匿名(空会话)访问' } }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    // ── fault ─────────────────────────────────────────────────
    ScanRule {
        id: "win_fault_disk_space_low",
        category: "fault",
        level: "warning",
        title: "磁盘可用空间不足",
        desc: "固定磁盘可用空间低于 10 百分比，写满后应用与日志一起失败；系统盘写满还会导致更新失败与蓝屏。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-CimInstance Win32_LogicalDisk -Filter 'DriveType=3' -ErrorAction SilentlyContinue | ForEach-Object { if($_.Size -gt 0){ $pct=[math]::Round(100*$_.FreeSpace/$_.Size,1); if($pct -lt 10){ '磁盘可用空间不足: ' + $_.DeviceID + ' 剩余 ' + $pct + ' 百分比' } } }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_fault_service_stopped",
        category: "fault",
        level: "warning",
        title: "自动启动服务已停止",
        desc: "启动类型为自动且当前已停止的服务（触发启动 TriggerInfo、延迟启动 DelayedAutoStart 的服务按设计允许停止，已排除），对应的业务或防护能力实际上没有在运行。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-CimInstance Win32_Service -ErrorAction SilentlyContinue | Where-Object { $_.StartMode -eq 'Auto' -and $_.State -eq 'Stopped' } | ForEach-Object { $n=$_.Name; if(-not (Test-Path ('HKLM:\\SYSTEM\\CurrentControlSet\\Services\\' + $n + '\\TriggerInfo'))){ $d=(Get-ItemProperty ('HKLM:\\SYSTEM\\CurrentControlSet\\Services\\' + $n) -Name 'DelayedAutoStart' -ErrorAction SilentlyContinue).DelayedAutoStart; if($d -ne 1){ '自动启动服务已停止: ' + $_.DisplayName } } }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_fault_event_errors",
        category: "fault",
        level: "warning",
        title: "近 24 小时严重错误事件过多",
        desc: "System/Application 日志近 24 小时的严重（Level 1/2）事件超过 200 条，通常意味着业务反复失败或存在硬件/驱动故障。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $n=(Get-WinEvent -FilterHashtable @{LogName='System','Application'; Level=1,2; StartTime=(Get-Date).AddHours(-24)} -ErrorAction SilentlyContinue | Measure-Object).Count; if($n -gt 200){ '近 24 小时严重错误事件过多: ' + $n + ' 条' }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_fault_pending_reboot",
        category: "fault",
        level: "info",
        title: "存在待重启标志",
        desc: "PendingFileRenameOperations、CBS RebootPending 或 Windows 更新 RebootRequired 存在，补丁/驱动尚未真正生效，部分加固项当前不生效。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $a=Get-ItemProperty 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Session Manager' -Name 'PendingFileRenameOperations' -ErrorAction SilentlyContinue; if($null -ne $a -and $null -ne $a.PendingFileRenameOperations){ '存在待重启的文件重命名操作: ' + @($a.PendingFileRenameOperations).Count + ' 项' }; if(Test-Path 'HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Component Based Servicing\\RebootPending'){ '组件安装等待重启' }; if(Test-Path 'HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\WindowsUpdate\\Auto Update\\RebootRequired'){ 'Windows 更新等待重启' }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_fault_time_sync_off",
        category: "fault",
        level: "warning",
        title: "系统时间同步被关闭或未配置",
        desc: "W32Time 被禁用、类型为 NoSync，或 NTP 类型的服务器地址为空，主机时间会持续漂移，导致日志时序错乱与证书/Kerberos 校验失败。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $p=Get-ItemProperty 'HKLM:\\SYSTEM\\CurrentControlSet\\Services\\W32Time\\Parameters' -ErrorAction SilentlyContinue; $s=Get-ItemProperty 'HKLM:\\SYSTEM\\CurrentControlSet\\Services\\W32Time' -ErrorAction SilentlyContinue; if($null -ne $s -and $s.Start -eq 4){ 'W32Time 时间同步服务被禁用' } elseif($null -ne $p -and $p.Type -eq 'NoSync'){ 'W32Time 时间同步已关闭(NoSync)' } elseif($null -ne $p -and $p.Type -eq 'NTP' -and [string]::IsNullOrWhiteSpace($p.NtpServer)){ 'W32Time 未配置 NTP 时间源' }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_fault_crash_dumps",
        category: "fault",
        level: "warning",
        title: "崩溃转储文件堆积",
        desc: "C:\\Windows\\Minidump 下堆积 3 个以上转储或存在完整内存转储，说明近期反复蓝屏或内核崩溃。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $n=@(Get-ChildItem -LiteralPath 'C:\\Windows\\Minidump' -Filter '*.dmp' -ErrorAction SilentlyContinue).Count; if($n -ge 3){ '崩溃转储堆积: ' + $n + ' 个 minidump' }; if(Test-Path 'C:\\Windows\\MEMORY.DMP'){ '存在内存转储文件 MEMORY.DMP' }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    // ── anomaly ───────────────────────────────────────────────
    ScanRule {
        id: "win_anomaly_high_cpu_process",
        category: "anomaly",
        level: "warning",
        title: "进程 CPU 占用异常",
        desc: "单次采样中有进程 CPU 占用不低于 95 百分比（采样瞬时值），持续占用往往对应死循环、挖矿或异常重试。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -ErrorAction SilentlyContinue | Where-Object { $_.Name -ne '_Total' -and $_.Name -ne 'Idle' -and $_.PercentProcessorTime -ge 95 } | ForEach-Object { 'CPU 占用异常: ' + $_.Name + ' ' + $_.PercentProcessorTime + ' 百分比' }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_anomaly_high_memory_process",
        category: "anomaly",
        level: "warning",
        title: "进程内存占用异常",
        desc: "单进程物理内存占用超过 4GB 或超过总物理内存的 60 百分比，存在内存泄漏或异常驻留。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $t=(Get-CimInstance Win32_OperatingSystem -ErrorAction SilentlyContinue).TotalVisibleMemorySize * 1KB; Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.WorkingSet64 -gt 4GB -or ($t -gt 0 -and $_.WorkingSet64 / $t -gt 0.6) } | ForEach-Object { '内存占用异常: ' + $_.Name + ' ' + [math]::Round($_.WorkingSet64/1GB,1) + ' GB' }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_anomaly_tcp_accumulation",
        category: "anomaly",
        level: "warning",
        title: "TCP 连接状态异常堆积",
        desc: "TIME_WAIT 超过 5000、ESTABLISHED 超过 10000 或 SYN_SENT 超过 500，通常对应端口耗尽、连接泄漏或对外扫描。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $g=Get-NetTCPConnection -ErrorAction SilentlyContinue | Group-Object State; foreach($x in $g){ if(($x.Name -eq 'TimeWait' -and $x.Count -gt 5000) -or ($x.Name -eq 'Established' -and $x.Count -gt 10000) -or ($x.Name -eq 'SynSent' -and $x.Count -gt 500)){ 'TCP 连接堆积: ' + $x.Name + ' = ' + $x.Count } }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_anomaly_high_risk_listen",
        category: "anomaly",
        level: "warning",
        title: "高危端口对所有地址监听",
        desc: "数据库（1433/3306/6379/27017）、远程桌面与远程管理（3389/5900/5985/5986）、后门常用端口（4444/5555）在 0.0.0.0/:: 上监听；135/139/445 为 Windows 系统服务默认端口，不在此列。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-NetTCPConnection -State Listen -ErrorAction SilentlyContinue | Where-Object { $_.LocalPort -in 1433,3306,3389,5900,6379,27017,5985,5986,4444,5555 -and $_.LocalAddress -in '0.0.0.0','::' } | ForEach-Object { '高危端口对所有地址监听: ' + $_.LocalAddress + ':' + $_.LocalPort }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_anomaly_process_count",
        category: "anomaly",
        level: "warning",
        title: "进程数异常增多",
        desc: "进程总数超过 600，可能是进程泄漏（僵尸子进程堆积）或fork 型恶意程序批量拉起。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $n=(Get-Process -ErrorAction SilentlyContinue | Measure-Object).Count; if($n -gt 600){ '进程数异常: ' + $n }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_anomaly_event_flood",
        category: "anomaly",
        level: "warning",
        title: "事件日志洪泛",
        desc: "System/Application 近 1 小时写入超过 1000 条事件，日志高速回卷会掩盖入侵痕迹，同时往往伴随服务异常重试。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $n=(Get-WinEvent -FilterHashtable @{LogName='System','Application'; StartTime=(Get-Date).AddHours(-1)} -ErrorAction SilentlyContinue | Measure-Object).Count; if($n -gt 1000){ '事件日志洪泛: 近 1 小时 ' + $n + ' 条' }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_anomaly_handle_leak",
        category: "anomaly",
        level: "warning",
        title: "进程句柄数异常",
        desc: "单进程句柄数超过 30000（远高于正常上限），存在句柄泄漏，最终会因句柄耗尽而无法打开文件/网络连接。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.HandleCount -gt 30000 } | ForEach-Object { '句柄数异常: ' + $_.Name + '(' + $_.Id + ') ' + $_.HandleCount }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    // ── virus ─────────────────────────────────────────────────
    ScanRule {
        id: "win_virus_defender_threat_history",
        category: "virus",
        level: "warning",
        title: "Defender 存在历史检出记录",
        desc: "Defender 查杀历史中存在威胁检出记录，需确认处置结果与是否存在残留。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $t=@(Get-MpThreatDetection -ErrorAction SilentlyContinue); if($t.Count -gt 0){ 'Defender 历史检出记录: ' + $t.Count + ' 条' }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_virus_startup_user_path",
        category: "virus",
        level: "critical",
        title: "自启动项位于用户可写目录且无有效签名",
        desc: "自动启动项指向 Temp/Downloads/AppData 等用户可写目录，且落地文件没有有效数字签名——非管理员即可替换触发，是恶意程序持久化最常见的形态。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-CimInstance Win32_StartupCommand -ErrorAction SilentlyContinue | Where-Object { $null -ne $_.Command -and ($_.Command.Contains('\\Temp\\') -or $_.Command.Contains('\\Downloads\\') -or $_.Command.Contains('\\AppData\\')) } | ForEach-Object { $c=$_.Command.Trim(); $q=[char]34; if($c.StartsWith($q)){ $p=$c.Substring(1, $c.IndexOf($q,1) - 1) } else { $p=($c -split ' ')[0] }; if($p -and (Get-AuthenticodeSignature -LiteralPath $p -ErrorAction SilentlyContinue).Status -ne 'Valid'){ '自启动项位于用户可写目录且无有效签名: ' + $_.Name + ' ' + $p } }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_virus_suspicious_schtask",
        category: "virus",
        level: "critical",
        title: "可疑计划任务",
        desc: "计划任务以 PowerShell/cmd/mshta/rundll32 等解释器执行，且参数含 base64 编码命令、下载执行、隐藏窗口或免执行策略特征。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-ScheduledTask -ErrorAction SilentlyContinue | ForEach-Object { $t=$_; $t.Actions | Where-Object { $_.Execute -match '(?i)(powershell|cmd|mshta|wscript|cscript|rundll32|regsvr32)\\.exe' -and $_.Arguments -match '(?i)(-enc |encodedcommand|FromBase64String|DownloadString|Invoke-Expression|hidden|bypass)' } | ForEach-Object { '可疑计划任务: ' + $t.TaskName + ' 执行 ' + $_.Execute } }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_virus_service_user_path",
        category: "virus",
        level: "warning",
        title: "服务程序位于用户可写目录",
        desc: "服务（通常以 LocalSystem 身份运行）的可执行文件位于 Users/Temp/Downloads/AppData 等用户可写目录，普通用户即可替换该文件从而以 SYSTEM 权限执行任意代码。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-CimInstance Win32_Service -ErrorAction SilentlyContinue | ForEach-Object { $c=$_.PathName; if(-not $c){ return }; $c=$c.Trim(); $q=[char]34; if($c.StartsWith($q)){ $e=$c.Substring(1, $c.IndexOf($q,1) - 1) } else { $m=[regex]::Match($c,'(?i)^(.*?\\.exe)'); $e=if($m.Success){$m.Groups[1].Value}else{$c} }; if($e.Contains('\\Users\\') -or $e.Contains('\\Temp\\') -or $e.Contains('\\Downloads\\') -or $e.Contains('\\AppData\\')){ if(-not $e.Contains('\\Windows\\')){ '服务程序位于用户可写目录: ' + $_.Name + ' ' + $e } } }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_virus_wmi_event_subscription",
        category: "virus",
        level: "critical",
        title: "WMI 永久事件消费者",
        desc: "root\\subscription 中存在 CommandLineEventConsumer 或 ActiveScriptEventConsumer，WMI 事件订阅可在不落地文件的情况下实现持久化与无文件执行，正常业务极少使用。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $c=@(Get-CimInstance -Namespace root\\subscription -ClassName CommandLineEventConsumer -ErrorAction SilentlyContinue).Count; $s=@(Get-CimInstance -Namespace root\\subscription -ClassName ActiveScriptEventConsumer -ErrorAction SilentlyContinue).Count; if($c -gt 0 -or $s -gt 0){ 'WMI 永久事件消费者: 命令行=' + $c + ' 脚本=' + $s }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_virus_startup_folder_file",
        category: "virus",
        level: "warning",
        title: "启动目录存在可执行/脚本文件",
        desc: "用户或公共启动目录中直接放置了 exe/bat/vbs/ps1/hta 等可执行文件（正常软件一般放 .lnk 快捷方式），是常见的手工植入点。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $d=@(); $d+=$env:APPDATA + '\\Microsoft\\Windows\\Start Menu\\Programs\\Startup'; $d+='C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\Startup'; foreach($x in $d){ Get-ChildItem -LiteralPath $x -File -ErrorAction SilentlyContinue | Where-Object { $_.Extension -match '(?i)^\\.(exe|bat|cmd|vbs|vbe|js|jse|ps1|wsf|hta|dll)$' } | ForEach-Object { '启动目录存在可执行/脚本文件: ' + $_.FullName } }\"",
        heavy: false,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
    ScanRule {
        id: "win_heavy_virus_defender_scan",
        category: "virus",
        level: "warning",
        title: "Defender 全盘扫描长期未执行",
        desc: "以 Defender 为防护主体的主机超过 30 天未完成全盘扫描（FullScanAge），仅在内存中驻留或注册表/启动项之外落地的样本无法被发现；全盘扫描本身开销大，故列为重规则默认禁用。",
        command: "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; $s=Get-MpComputerStatus -ErrorAction SilentlyContinue; if($null -ne $s -and $s.AntivirusEnabled -eq $true -and $s.FullScanAge -gt 30){ 'Defender 全盘扫描已过期: ' + $s.FullScanAge + ' 天' }\"",
        heavy: true,
        probe: RuleProbe::Shell,
        platform: RulePlatform::Windows,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_builtin_rules_basic() {
        let rules = builtin_rules();
        // 存量 Linux 规则 150 条 + 数据库巡检 8 条（Any）+ Windows 规则 55 条
        assert_eq!(rules.len(), 213);
        assert_eq!(
            rules
                .iter()
                .filter(|r| r.platform == RulePlatform::Linux)
                .count(),
            150
        );
        assert_eq!(
            rules
                .iter()
                .filter(|r| r.platform == RulePlatform::Windows)
                .count(),
            55
        );
        assert_eq!(
            rules
                .iter()
                .filter(|r| r.platform == RulePlatform::Any)
                .count(),
            8
        );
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
            assert!(["security", "fault", "anomaly", "virus"].contains(&rule.category));
            assert!(["info", "warning", "critical"].contains(&rule.level));
            assert!(!rule.command.is_empty());
            // 平台与 id / 通道的一致性：Windows 规则一律 win_ 前缀 + Shell 探测
            match rule.platform {
                RulePlatform::Windows => {
                    assert!(rule.id.starts_with("win_"), "Windows 规则 id 前缀: {}", rule.id);
                    assert_eq!(rule.probe, RuleProbe::Shell);
                }
                RulePlatform::Any => {
                    assert_eq!(rule.probe, RuleProbe::Sql);
                    assert!(rule.id.starts_with("db_"), "Any 规则应为数据库巡检: {}", rule.id);
                }
                RulePlatform::Linux => assert_eq!(rule.probe, RuleProbe::Shell),
            }
        }
        // 四类均有覆盖
        for category in ["security", "fault", "anomaly", "virus"] {
            assert!(rules.iter().any(|r| r.category == category));
        }
    }

    #[test]
    fn test_windows_rules_shape() {
        // Windows 规则集非空，且每条都有 title / desc / command
        let win_rules: Vec<&ScanRule> = builtin_rules()
            .iter()
            .filter(|r| r.platform == RulePlatform::Windows)
            .collect();
        assert!(!win_rules.is_empty());
        for rule in &win_rules {
            assert!(!rule.title.is_empty(), "{} 缺 title", rule.id);
            assert!(!rule.desc.is_empty(), "{} 缺 desc", rule.id);
            assert!(!rule.command.is_empty(), "{} 缺 command", rule.id);
        }
        // 四类都有 Windows 规则
        for category in ["security", "fault", "anomaly", "virus"] {
            assert!(
                win_rules.iter().any(|r| r.category == category),
                "Windows 规则缺 {category} 类"
            );
        }
        // 命令形态：以 powershell 开头、cmd 下发的硬约束 —— 不得含 %（cmd 会做 %VAR% 展开）、
        // 不得含双引号（会闭合 -Command 的引号）
        for rule in &win_rules {
            assert!(
                rule.command.starts_with("powershell "),
                "{} 命令须以 powershell 开头: {}",
                rule.id,
                rule.command
            );
            assert!(
                !rule.command.contains('%'),
                "{} 命令不得含百分号（cmd 会展开）: {}",
                rule.id,
                rule.command
            );
            assert!(
                !rule.command[rule.command.find("-Command \"").unwrap() + 10..]
                    .trim_end_matches('"')
                    .contains('"'),
                "{} 脚本内不得出现双引号（用 [char]34）",
                rule.id
            );
            assert!(rule.command.ends_with('"'), "{} 命令须以引号收尾", rule.id);
        }
    }

    #[test]
    fn test_rule_platform_matches() {
        use RulePlatform::{Any, Linux, Windows};
        assert!(Any.matches(Linux) && Any.matches(Windows));
        assert!(Linux.matches(Linux) && !Linux.matches(Windows));
        assert!(Windows.matches(Windows) && !Windows.matches(Linux));
        // 默认值 = Linux（存量持久化数据无 platform 字段时按 Linux 处理）
        assert_eq!(RulePlatform::default(), Linux);
        assert_eq!(RulePlatform::as_str(Linux), "linux");
        assert_eq!(RulePlatform::as_str(Windows), "windows");
        assert_eq!(RulePlatform::as_str(Any), "any");
    }

    #[test]
    fn test_rules_for_platform_filter() {
        let rules = builtin_rules();
        // Windows 目标只返回 windows / any 规则
        let win = rules_for_platform(rules, RulePlatform::Windows);
        assert!(!win.is_empty());
        assert!(win
            .iter()
            .all(|r| r.platform == RulePlatform::Windows || r.platform == RulePlatform::Any));
        // Linux 目标只返回 linux / any 规则
        let linux = rules_for_platform(rules, RulePlatform::Linux);
        assert!(linux
            .iter()
            .all(|r| r.platform == RulePlatform::Linux || r.platform == RulePlatform::Any));
        assert!(linux.iter().all(|r| r.platform != RulePlatform::Windows));
        // 两个平台互斥且并集 = 全量 - Any 规则数
        assert_eq!(win.len() + linux.len() - 8, rules.len());
    }

    #[test]
    fn test_db_scan_rules() {
        // §8.1 改造点 4：数据库巡检规则统一 db_ 前缀、probe=Sql、category='security'、heavy=false
        let rules = builtin_rules();
        let db_rules: Vec<_> = rules.iter().filter(|r| r.probe == RuleProbe::Sql).collect();
        assert_eq!(db_rules.len(), 8);
        for rule in &db_rules {
            assert!(
                rule.id.starts_with("db_"),
                "Sql 规则 id 须 db_ 前缀: {}",
                rule.id
            );
            assert_eq!(rule.category, "security");
            assert!(!rule.heavy);
            assert!(["info", "warning", "critical"].contains(&rule.level));
            // 数据库巡检经数据源连接执行，与目标操作系统无关 → platform = Any
            assert_eq!(rule.platform, RulePlatform::Any);
        }
        // 存量服务器规则全部为默认 Shell 通道
        assert!(rules
            .iter()
            .filter(|r| !r.id.starts_with("db_"))
            .all(|r| r.probe == RuleProbe::Shell));
        // 八条规则清单固定
        let mut ids: Vec<&str> = db_rules.iter().map(|r| r.id).collect();
        ids.sort_unstable();
        assert_eq!(
            ids,
            [
                "db_redis_dangerous_cmd",
                "db_redis_no_auth",
                "db_redis_protected_mode",
                "db_sec_empty_pw",
                "db_sec_large_table",
                "db_sec_listen_addr",
                "db_sec_priv_wide",
                "db_sec_root_remote",
            ]
        );
    }

    #[test]
    fn test_heavy_rules() {
        let rules = builtin_rules();
        let heavy: Vec<&str> = rules.iter().filter(|r| r.heavy).map(|r| r.id).collect();
        assert_eq!(
            heavy,
            [
                "heavy_virus_suid_new",
                "heavy_virus_fingerprint_scan",
                "heavy_virus_elf_suspect",
                "heavy_large_files",
                "heavy_docker_image_cve",
                "heavy_rootkit_scan",
                "heavy_world_writable",
                "heavy_suid_world_writable",
                "heavy_orphan_files",
                "win_heavy_virus_defender_scan"
            ]
        );
        // 轻规则远多于重规则
        assert!(rules.iter().filter(|r| !r.heavy).count() >= 30);
        // Windows 侧的重规则只有 Defender 全盘扫描状态查询
        assert!(rules
            .iter()
            .filter(|r| r.heavy && r.platform == RulePlatform::Windows)
            .all(|r| r.id == "win_heavy_virus_defender_scan"));
    }

    #[test]
    fn test_parse_rule_states() {
        let states =
            parse_rule_states("sec_uid0=0, heavy_large_files=1 ,bad,foo=2,=1,sec_telnet_listen=0");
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

    #[test]
    fn test_virus_fingerprints_default_fallback() {
        // 旧库无配置键（None）或用户清空（空白）→ 内置默认兜底
        let fps = VirusFingerprints::from_config(None, None, None);
        assert_eq!(fps.proc_fp, DEFAULT_VIRUS_PROC_FP);
        assert_eq!(fps.lkm_fp, DEFAULT_VIRUS_LKM_FP);
        assert_eq!(fps.file_pattern, DEFAULT_VIRUS_FILE_PATTERN);
        let fps = VirusFingerprints::from_config(Some("   "), Some(""), None);
        assert_eq!(fps.proc_fp, DEFAULT_VIRUS_PROC_FP);
        assert_eq!(fps.lkm_fp, DEFAULT_VIRUS_LKM_FP);
    }

    #[test]
    fn test_virus_fingerprints_sanitize_and_custom() {
        // 单引号与换行被剔除（防止破坏 shell 单引号闭合），自定义值生效
        let fps = VirusFingerprints::from_config(
            Some("bad'proc\n|evil"),
            Some("rootkit1|rootkit2"),
            Some("webshell\\.php"),
        );
        assert_eq!(fps.proc_fp, "badproc|evil");
        assert_eq!(fps.lkm_fp, "rootkit1|rootkit2");
        assert_eq!(fps.file_pattern, "webshell\\.php");
    }

    #[test]
    fn test_virus_fingerprints_substitute() {
        let fps = VirusFingerprints::from_config(Some("p1|p2"), Some("m1"), Some("f1"));
        let rule = builtin_rules()
            .iter()
            .find(|r| r.id == "virus_known_process_fp")
            .unwrap();
        let cmd = fps.substitute(rule.command);
        assert!(cmd.contains("grep -iE 'p1|p2'"));
        assert!(!cmd.contains("@@VIRUS_PROC@@"));
        // 三个占位符均能替换；无占位符的命令原样返回
        let cmd = fps.substitute("a @@VIRUS_LKM@@ b @@VIRUS_FILE_PATTERN@@ c");
        assert_eq!(cmd, "a m1 b f1 c");
        let plain = builtin_rules().iter().find(|r| r.id == "sec_uid0").unwrap();
        assert_eq!(fps.substitute(plain.command), plain.command);
    }
}
