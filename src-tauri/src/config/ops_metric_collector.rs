//! 运维指标采集定时任务（服务器运维模式 §4.2）
//!
//! 周期采集（默认 60s，`system_config` 的 `opsCollectIntervalSec` 可配，每轮循环重读、
//! 修改后即时生效无需重启），
//! 对 `status != 'offline'` 的服务器并发采样（信号量上限 8），一次 SSH exec 顺序执行
//! 全部只读采样命令（`@@XXX@@` 标记分段），解析文本后写入 `ops_server_metric`。
//! 采集维度：CPU/内存/磁盘使用率、内存总量与磁盘总量（根分区）、网络入出速率（/proc/net/dev 差值）、磁盘读写速率
//! （/proc/diskstats 扇区差值）、网络延迟与丢包（ping `opsNetPingTarget`，默认 223.5.5.5）、
//! loadavg、TCP 连接总数与 TIME_WAIT 数（ss -s）、服务器配置的最大连接数（`ulimit -n`）、
//! 系统线程总数（/proc/PID/task 目录计数）与内核线程上限（/proc/sys/kernel/threads-max）、
//! 网络最大带宽（up 状态物理网卡速率之和）。
//!
//! Windows 目标（连接测试回写含 windows 的 `distro`，或为空时由
//! `SshConnectionPool::server_is_windows` 现场探测）改用 [`WINDOWS_COLLECT_SCRIPT`]：
//! 插件端在目标机以 `cmd.exe /C` 执行，脚本由 `powershell -Command` 包装（见 `os_probe::powershell`），
//! 数据全部取自 CIM / cmdlet（不使用 `wmic`、`dmidecode`、`/proc`、`/sys`），
//! 分段名与解析出口与 Linux 版一致，解析走 [`parse_collect_output_windows`]。
//! Windows 上取不到的维度：loadavg（无对应概念，置空）、文件描述符上限与内核线程上限
//! （无对应限制，置 0，连接数/线程数占比告警自动跳过）、systemd 的 failed 服务状态
//! （Win32_Service 无该状态，只区分 running/stopped）。
//!
//! 使用等级：指标采集全等级运行（服务器管理页水位/趋势数据的来源）；采集器内的
//! 告警链路（阈值/突增/服务监控/失联告警）仅高级等级运行，低等级只采集指标与状态
//! 供页面展示，不产生告警与通知（每轮循环重读等级，切换后下一轮生效）。
//!
//! 阈值告警（§4.2 表）：CPU ≥90 critical、内存 ≥85 critical、磁盘 ≥85 warning；
//! 连接数占比（实际连接数/最大连接数）≥85 warning；线程数占比（系统线程总数/内核线程上限）
//! ≥85 warning（上限不可用时跳过判定）；带宽占比（入/出速率/最大带宽）≥85 warning；
//! 突增告警：网络入/出速率、磁盘读/写速率相对滑动窗口基线（最近 10 次采样均值，
//! 样本 ≥3 才判定）上涨超过 `opsAlertSpikePercent`（默认 300%）且当前值不低于
//! 下限（网络 `opsAlertNetSpikeFloorKbps` 默认 1024 KB/s、磁盘 IO
//! `opsAlertDiskSpikeFloorKbps` 默认 5120 KB/s，防低基线噪音）→ warning；
//! 同服务器同指标已有未恢复告警时只 touch 刷 `update_time`，指标回落自动 resolve。
//! 连续 3 次采样失败 → `status = 'offline'` + critical「主机失联」告警；恢复连通自动恢复。
//! 新插入告警 analyze_status=pending，由 OpsAlertAnalyzer 每 5 分钟轮询触发自动排查（§4.3）。
//!
//! 服务/容器监控：同次 SSH exec 附带采集 systemd 服务（running/failed）与
//! docker / podman 容器（`ps -a`），与 `ops_server_service` 基线对比（install_type 区分
//! direct/docker/podman）——此前 running 的对象停止或消失 → critical「已停止」；
//! 状态变为 failed → critical「状态异常」；窗口内状态频繁翻转 → warning「状态频繁变更」；
//! 恢复 running 自动 resolve 该对象的全部未恢复告警。无 systemd/容器运行时分别跳过。
//!
//! URL 可访问性探测：服务/容器可绑定探测地址（`ops_server_service.probe_url`），
//! 采集时对其发起 GET 探测（开关 `opsUrlProbeEnabled`，超时 `opsUrlProbeTimeoutSec` 秒）——
//! 连接错误 / 超时 / 状态码 >= 500 → critical「URL 探测 {服务名}」告警，恢复可达自动 resolve。
//!
//! TODO(阶段 4)：采集脚本执行前需过 OpsCommandRiskJudge 风险判定（§4.2 末尾），
//! 待阶段 4 风险判定器就绪后接入，预期评级为「无风险」。

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crab_storage::{
    OpsAlertMapper, OpsAlertPo, OpsServerMapper, OpsServerMetricMapper, OpsServerMetricPo,
    OpsServerPo, OpsServerServiceMapper, OpsServerServicePo, SystemConfigMapper,
};
use tokio::sync::{Mutex, Semaphore};

use crate::config::credential_crypto;
use crate::config::http_egress;
use crate::config::metric_provider::{MetricProvider, MetricSample};

/// 外部 Prometheus 指标源配置（采集器每轮对比，变更时重建 Provider）
#[derive(Debug, Clone, PartialEq)]
struct PrometheusConfig {
    base_url: String,
    token: String,
    allowlist: Vec<String>,
    allow_intranet: bool,
    /// 查询 API 形态：prometheus（原生）/ custom（业务封装自定义端点，历史值 poseidon 已归一）
    api_type: String,
    /// 业务封装鉴权方式：none / bearer（历史值 token 已并入 bearer）
    auth_scheme: String,
    /// 业务封装映射路径（序列数组点路径；空 = 缺省 data）
    series_path: String,
}

/// 单台服务器一轮采集的「有效来源」（需求 8：配置外部指标源后资源指标改由外部源提供）
///
/// - `Ssh`：仅 SSH 采集（未配置外部源、非高级等级，或服务器级显式 `ssh`）
/// - `Mixed`：SSH 全量采样 + 外部资源字段级 merge —— SSH 仍运行以保留服务/进程/端口
///   探测与相关告警，仅资源类字段（CPU/内存/磁盘/网络/磁盘 IO 等）以外部源为准
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Ssh,
    Mixed,
}

impl SourceKind {
    /// 有效来源标识（调试日志用）。注意落库 `ops_server_metric.source` 由 Provider 填充：
    /// SSH 采到 `ssh`、外部采到 `prometheus`（`mixed` 双源 merge 后取外部来源，见
    /// [`merge_with_external`]），因此不能用本函数的结果直接写死落库列。
    pub fn as_str(self) -> &'static str {
        match self {
            SourceKind::Ssh => "ssh",
            SourceKind::Mixed => "mixed",
        }
    }

    /// 是否需要外部指标源采集（SSH 两种来源下均运行，故无 `needs_ssh`）
    pub fn needs_external(self) -> bool {
        !matches!(self, SourceKind::Ssh)
    }
}

/// 解析本轮采集的有效来源（需求 2 / 需求 8，用户决策：mixed 语义）。
///
/// 语义真值表：
///
/// | 高级等级 | 全局指标源地址非空 | server.metric_source | 有效来源 |
/// |---------|------------------|----------------------|---------|
/// | 否      | —                | 任意                  | ssh     |
/// | 是      | 否                | 任意                  | ssh     |
/// | 是      | 是                | 显式 `ssh`           | ssh（尊重显式选择）|
/// | 是      | 是                | 空 / `prometheus` / `mixed` / 未知 | mixed |
///
/// 即：其他使用等级与未配置外部源时一律纯 SSH；一旦高级模式下配置了全局指标源地址，
/// 资源指标改由外部指标源提供，**SSH 仍运行**（mixed：服务/进程/端口探测与告警依赖 SSH）。
/// 服务器级显式 `ssh` 被尊重（覆盖回纯 SSH）；取消全局指标源配置即整体回到纯 SSH（可逆）。
pub fn resolve_effective_source(
    server_metric_source: &str,
    usage_level: crab_chatagent::UsageLevel,
    global_url_configured: bool,
) -> SourceKind {
    if !usage_level.at_least(crab_chatagent::UsageLevel::Advanced) {
        return SourceKind::Ssh;
    }
    if !global_url_configured {
        return SourceKind::Ssh;
    }
    // 服务器级显式 ssh：尊重显式选择，不启用外部源
    if server_metric_source.trim().eq_ignore_ascii_case("ssh") {
        return SourceKind::Ssh;
    }
    // 空 / prometheus / mixed / 未知值 → 双源（外部提供资源指标，SSH 保留探测）
    SourceKind::Mixed
}

use super::notify::NotifyDispatcher;
use super::ssh_connection_pool::SshConnectionPool;

/// 默认采集间隔（秒）
const DEFAULT_INTERVAL_SECS: u64 = 60;
/// 并发采样上限
const MAX_CONCURRENT: usize = 8;
/// 单台服务器一轮采样的硬超时（秒）
///
/// 采样命令是一次性只读脚本，正常几十秒内完成；底层 SSH/gRPC exec 无超时，
/// 连接半开（丢包不重置）时会无限挂起并卡死整轮采集（所有服务器都不再采样、
/// 且无任何报错日志）。这里按台设上限：超时按一次采样失败处理（连续超限仍走
/// 失联判定），并重建连接避免下轮复用半开会话继续超时。
const SAMPLE_TIMEOUT_SECS: u64 = 120;
/// 连续失败多少次置离线
const MAX_FAIL_COUNT: u32 = 3;

/// CPU 告警阈值 %
const CPU_THRESHOLD: f64 = 90.0;
/// 内存告警阈值 %
const MEMORY_THRESHOLD: f64 = 85.0;
/// 磁盘告警阈值 %
const DISK_THRESHOLD: f64 = 85.0;
/// 连接数占比告警阈值 %（实际连接数 / 最大连接数，最大连接数不可用时不判定）
const CONN_THRESHOLD: f64 = 85.0;
/// 带宽占比告警阈值 %（网络入/出速率 / 最大带宽，最大带宽不可用时不判定）
const BANDWIDTH_THRESHOLD: f64 = 85.0;
/// 线程数占比告警阈值 %（系统线程总数 / 内核线程上限 threads-max，上限不可用时不判定）
const THREAD_THRESHOLD: f64 = 85.0;
/// 网络延迟告警阈值 ms
const NET_LATENCY_THRESHOLD: f64 = 200.0;
/// 网络丢包率告警阈值 %
const NET_LOSS_THRESHOLD: f64 = 5.0;

/// 速率突增默认百分比阈值（当前速率相对基线上涨超过该百分比即告警）
const SPIKE_PERCENT_DEFAULT: f64 = 300.0;
/// 网络速率突增默认绝对下限 KB/s（低于该值不参与突增判定，防低基线噪音）
const NET_SPIKE_FLOOR_DEFAULT: f64 = 1024.0;
/// 磁盘 IO 速率突增默认绝对下限 KB/s
const DISK_SPIKE_FLOOR_DEFAULT: f64 = 5120.0;
/// 突增基线滑动窗口样本数
const SPIKE_WINDOW_SIZE: usize = 10;
/// 判定突增所需的最少基线样本数（窗口未满不判定）
const SPIKE_MIN_SAMPLES: usize = 3;

/// 服务状态频繁变更默认窗口（分钟）
const FLAP_WINDOW_MIN: i64 = 10;
/// 服务状态频繁变更默认次数阈值（窗口内变更次数达到即告警）
const FLAP_COUNT: u32 = 4;

/// 采样命令（Linux 目标；Windows 目标见 [`WINDOWS_COLLECT_SCRIPT`]）：一次 exec 顺序执行，@@标记@@ 分段
/// SVC/DOCKER/PODMAN/PING 段放在 LOAD 前：无 systemd/docker/podman/ping 的主机对应命令失败
/// 也不影响整体 exit_code（由最后的 cat /proc/loadavg 决定）
/// PING 目标由 `system_config` 的 `opsNetPingTarget` 配置（默认 223.5.5.5），
/// 由 `build_collect_command` 在运行时拼接（目标仅允许字母数字与 `.-:` 字符，防注入）
const COLLECT_COMMAND: &str = concat!(
    "echo '@@CPU@@'; top -bn1 | grep 'Cpu(s)'; ",
    "echo '@@MEM@@'; free -m; ",
    "echo '@@DISK@@'; df -m /; ",
    "echo '@@DISKS@@'; LC_ALL=C df -Pm -l -x tmpfs -x devtmpfs -x overlay -x squashfs; ",
    "echo '@@PHYSMEM@@'; (LC_ALL=C dmidecode -t 17 2>/dev/null || LC_ALL=C sudo -n dmidecode -t 17 2>/dev/null || true); ",
    // 无 dmidecode 时直接读取 SMBIOS 表，od 属于系统基础工具；非 root 尝试免密 sudo。
    "echo '@@DMIRAW@@'; (LC_ALL=C od -An -v -t u1 /sys/firmware/dmi/tables/DMI 2>/dev/null || LC_ALL=C sudo -n od -An -v -t u1 /sys/firmware/dmi/tables/DMI 2>/dev/null || true); ",
    "echo '@@NET@@'; cat /proc/net/dev; ",
    "echo '@@DISKIO@@'; cat /proc/diskstats; ",
    "echo '@@UPTIME@@'; cat /proc/uptime; ",
    "echo '@@CPUINFO@@'; nproc; ",
    "echo '@@CONN@@'; (ss -s 2>/dev/null || netstat -s 2>/dev/null || echo '__NO_SS__'); ",
    "echo '@@PORTS@@'; (command -v ss >/dev/null 2>&1 && ss -lnt 2>/dev/null | awk 'NR>1{print $4}' | sed 's/.*://' | sort -u || echo '__NO_SS__'); ",
    "echo '@@PROCS@@'; (command -v ps >/dev/null 2>&1 && ps -e -o comm= 2>/dev/null | sort -u || echo '__NO_PS__'); ",
    "echo '@@MAXCONN@@'; (ulimit -n 2>/dev/null || echo 0); ",
    // 系统线程总数：/proc/[pid]/task 下每个子目录即一个线程（不依赖 ps 线程选项，busybox 也可用）
    "echo '@@THREADS@@'; ls -d /proc/[0-9]*/task/* 2>/dev/null | wc -l; ",
    // 内核线程上限（老内核无该文件时置 0，不参与占比告警）
    "echo '@@MAXTHREADS@@'; (cat /proc/sys/kernel/threads-max 2>/dev/null || echo 0); ",
    // 最大带宽：遍历 /sys/class/net/*/speed，仅汇总 up 状态物理网卡的速率（Mb/s，虚拟/未知速率的跳过）
    "echo '@@BW@@'; for i in /sys/class/net/*/speed; do s=$(cat \"$i\" 2>/dev/null); [ \"$s\" = \"unknown\" ] && continue; n=${i#/sys/class/net/}; n=${n%/speed}; [ \"$n\" = \"lo\" ] && continue; [ \"$(cat \"/sys/class/net/$n/operstate\" 2>/dev/null)\" = \"up\" ] || continue; echo \"$n $s\"; done; ",
    "echo '@@SVC@@'; (systemctl list-units --type=service --state=running,failed --no-legend --no-pager --plain 2>/dev/null || echo '__NO_SYSTEMD__'); ",
    "echo '@@DOCKER@@'; (docker ps -a --format '{{.Names}}|{{.Status}}' 2>/dev/null || echo '__NO_DOCKER__'); ",
    "echo '@@PODMAN@@'; (podman ps -a --format '{{.Names}}|{{.Status}}' 2>/dev/null || echo '__NO_PODMAN__'); ",
);

/// 默认 ping 目标（阿里 DNS，国内可达性好）
const DEFAULT_PING_TARGET: &str = "223.5.5.5";

/// 拼接完整采样命令：固定段 + ping 段 + 末尾 loadavg（决定 exit_code）
///
/// 开头统一 `export LC_ALL=C`：SSH exec 经 pam_env 注入目标机 /etc/default/locale，
/// 非英文 locale（如 zh_CN.UTF-8）下 top/free/df/ping/systemctl 输出会本地化
/// （`Mem:` 变「内存：」、failed 列变「失败」、丢包行变中文），解析按英文形状匹配
/// 取不到 CPU/MEM/DISK 必填段 → 判采样失败 → 连续 3 次误置离线。
/// DISKS/PHYSMEM/DMIRAW 段自带的 LC_ALL=C 由此变为冗余，保留无害。
fn build_collect_command(ping_target: &str) -> String {
    format!(
        "export LC_ALL=C; \
         {COLLECT_COMMAND}\
         echo '@@PING@@'; (ping -c 3 -W 2 {ping_target} 2>/dev/null | tail -n 2 || echo '__NO_PING__'); \
         echo '@@LOAD@@'; cat /proc/loadavg"
    )
}

/// Windows 采样脚本（PowerShell 单行，由 [`build_collect_command_windows`] 经
/// `os_probe::powershell` 包装后下发，插件端在目标机以 `cmd.exe /C` 执行）
///
/// 分段名与 Linux 版一一对应，数据形状尽量对齐既有解析器：MEM（`Mem: 总量 已用 可用`，MB）、
/// DISK（df 风格一行，末列 `/` 代表系统盘）、PHYSMEM（每条内存一行 `Size: N MB`）、
/// UPTIME/CPUINFO/MAXCONN/THREADS/MAXTHREADS/BW/PORTS/PROCS/DOCKER/PODMAN 直接复用既有解析器；
/// 形状无法对齐的 CPU/DISKS/NET/DISKIO/CONN/PING/SVC 段由 `parse_windows_*` / `sum_windows_*` 解析。
///
/// 约束（见 `os_probe::powershell` 的说明）：脚本内不得出现 `%`（cmd 会做 `%VAR%` 展开），
/// 故 df 表头的 `Use%` 写作 `Use`、数据行的百分号用 `[char]37` 拼接；字符串一律用单引号。
/// 脚本内的 `|` / `&` / `{` 等 cmd 特殊字符都位于外层双引号内，cmd 不做解析。
/// `@@LOAD@@` 为最后一段（Windows 无 loadavg，留空）：整条命令的 exit_code 由它决定（恒为 0），
/// 单段失败只丢该段内容，不影响其余段与整体成败。
const WINDOWS_COLLECT_SCRIPT: &str = concat!(
    // 分段包装：先输出段标记再执行段体；段体异常被 try/catch 吞掉（该段为空，其余段继续）
    "function Sec($n,$b){ '@@'+$n+'@@'; try { & $b } catch { } }; ",
    // CPU 使用率：PerfOS 的 _Total 处理器时间（单次查询约 0.3s）；取不到时回退各插槽 LoadPercentage 均值
    "Sec 'CPU' { $v=(Get-CimInstance Win32_PerfFormattedData_PerfOS_Processor -ErrorAction SilentlyContinue | Where-Object { $_.Name -eq '_Total' }).PercentProcessorTime; if ($v -eq $null) { $v=(Get-CimInstance Win32_Processor | Measure-Object -Property LoadPercentage -Average).Average }; [math]::Round($v,1) }; ",
    // 内存：free -m 的 Mem 行形状（总量/已用/可用 MB）；可用内存优先取 AvailableMBytes（含待机缓存，与任务管理器口径一致）
    "Sec 'MEM' { $os=Get-CimInstance Win32_OperatingSystem; $t=[math]::Round($os.TotalVisibleMemorySize/1024); $a=[math]::Round($os.FreePhysicalMemory/1024); $m=Get-CimInstance Win32_PerfFormattedData_PerfOS_Memory -ErrorAction SilentlyContinue; if ($m -and $m.AvailableMBytes -gt 0) { $a=$m.AvailableMBytes }; 'Mem: ' + $t + ' ' + ($t-$a) + ' ' + $a + ' 0 0 0' }; ",
    // 系统盘（$env:SystemDrive）：df -m / 的形状；末列 / 是 parse_disk 选择根分区的哨兵，Windows 下代表系统盘
    "Sec 'DISK' { $sd=$env:SystemDrive; $d=Get-CimInstance Win32_LogicalDisk | Where-Object { $_.DeviceID -eq $sd }; 'Filesystem 1M-blocks Used Available Use Mounted on'; $sd + ' ' + [math]::Round($d.Size/1MB) + ' ' + [math]::Round(($d.Size-$d.FreeSpace)/1MB) + ' ' + [math]::Round($d.FreeSpace/1MB) + ' ' + [math]::Round(100*($d.Size-$d.FreeSpace)/$d.Size) + [char]37 + ' /' }; ",
    // 固定磁盘清单：设备|挂载点|总量MB|使用率（对应 df 的多分区列表）
    "Sec 'DISKS' { Get-CimInstance Win32_LogicalDisk | Where-Object { $_.DriveType -eq 3 } | ForEach-Object { $_.DeviceID + '|' + $_.DeviceID + '\\|' + [math]::Round($_.Size/1MB) + '|' + [math]::Round(100*($_.Size-$_.FreeSpace)/$_.Size,1) } }; ",
    // 物理内存条：dmidecode 的 Size 行形状（每条内存一行）
    "Sec 'PHYSMEM' { Get-CimInstance Win32_PhysicalMemory | ForEach-Object { 'Size: ' + [math]::Round($_.Capacity/1MB) + ' MB' } }; ",
    // 无 dmidecode / SMBIOS 表可读，保留空段（解析为 0，物理内存总量已由 PHYSMEM 给出）
    "Sec 'DMIRAW' { }; ",
    // 网络累计字节：网卡名（可能含空格与中文）|收字节|发字节（RawData 类的 *Persec 列即累计计数）
    "Sec 'NET' { Get-CimInstance Win32_PerfRawData_Tcpip_NetworkInterface | ForEach-Object { $_.Name + '|' + $_.BytesReceivedPersec + '|' + $_.BytesSentPersec } }; ",
    // 物理磁盘累计字节：磁盘实例名|读字节|写字节（_Total 实例由解析侧排除，避免翻倍）
    "Sec 'DISKIO' { Get-CimInstance Win32_PerfRawData_PerfDisk_PhysicalDisk | ForEach-Object { $_.Name + '|' + $_.DiskReadBytesPersec + '|' + $_.DiskWriteBytesPersec } }; ",
    // 运行时间：LastBootUpTime 至今秒数（与 /proc/uptime 首列同量纲）
    "Sec 'UPTIME' { $os=Get-CimInstance Win32_OperatingSystem; [int]((Get-Date)-$os.LastBootUpTime).TotalSeconds }; ",
    // CPU 核数：逻辑处理器数（与 nproc 同口径）
    "Sec 'CPUINFO' { (Get-CimInstance Win32_ComputerSystem).NumberOfLogicalProcessors }; ",
    // TCP 连接总数与 TIME_WAIT：MSFT_NetTCPConnection 的 State 枚举（11 = TimeWait，枚举值不受系统语言影响）
    "Sec 'CONN' { try { $c=@(Get-CimInstance -Namespace root/StandardCimv2 -ClassName MSFT_NetTCPConnection -ErrorAction Stop); 'Total: ' + $c.Count; 'TimeWait: ' + @($c | Where-Object { $_.State -eq 11 }).Count } catch { '__NO_SS__' } }; ",
    // 监听 TCP 端口（State 2 = Listen）；不可用时打 __NO_SS__ 标记，关键端口存活判定跳过
    "Sec 'PORTS' { try { @(Get-CimInstance -Namespace root/StandardCimv2 -ClassName MSFT_NetTCPConnection -ErrorAction Stop) | Where-Object { $_.State -eq 2 } | ForEach-Object { $_.LocalPort } | Sort-Object -Unique } catch { '__NO_SS__' } }; ",
    // 进程名（不含 .exe，与 ps -o comm= 同口径）；不可用时打 __NO_PS__ 标记
    "Sec 'PROCS' { $p=@(Get-Process -ErrorAction SilentlyContinue); if ($p.Count -eq 0) { '__NO_PS__' } else { $p.ProcessName | Sort-Object -Unique } }; ",
    // Windows 无 ulimit -n（句柄上限不是文件描述符概念），置 0 → 连接数占比告警跳过
    "Sec 'MAXCONN' { 0 }; ",
    // 系统线程总数：各进程线程数之和（与 /proc/PID/task 计数同口径）
    "Sec 'THREADS' { (Get-Process -ErrorAction SilentlyContinue | ForEach-Object { $_.Threads.Count } | Measure-Object -Sum).Sum }; ",
    // Windows 无内核线程上限（threads-max），置 0 → 线程数占比告警跳过
    "Sec 'MAXTHREADS' { 0 }; ",
    // 最大带宽：已连接（MediaConnectState 1）物理网卡（HardwareInterface）的速率，每行「接口索引 Mb/s」；
    // 接口名随系统语言本地化（如「以太网」），故用与语言无关的接口索引，凑成 parse_max_bandwidth 的两列形状
    "Sec 'BW' { Get-CimInstance -Namespace root/StandardCimv2 -ClassName MSFT_NetAdapter | Where-Object { $_.MediaConnectState -eq 1 -and $_.HardwareInterface -and $_.Speed -gt 0 } | ForEach-Object { $_.InterfaceIndex.ToString() + ' ' + [math]::Round($_.Speed/1000000) } }; ",
    // 服务：全部 Running + 自动启动但未运行（异常信号）；按会话创建的用户服务（名字带 `_<会话十六进制>`
    // 后缀，每次登录换名）排除，否则会话轮换会被误判为「服务已消失」而永久告警；
    // 枚举失败打 __NO_SYSTEMD__ 标记并跳过基线对比，防误报
    "Sec 'SVC' { $s=@(Get-CimInstance Win32_Service -ErrorAction SilentlyContinue); if ($s.Count -eq 0) { '__NO_SYSTEMD__' } else { $s | Where-Object { ($_.State -eq 'Running' -or ($_.StartMode -eq 'Auto' -and $_.State -ne 'Running')) -and $_.Name -notmatch '_[0-9a-f]{5,}$' } | ForEach-Object { $_.Name + '|' + $_.State + '|' + $_.StartMode } } }; ",
    // 容器：Windows 上 docker/podman 通常不存在（存在时同样用 --format 输出，形状与 Linux 版一致）；
    // 命令不存在或执行失败（服务未启动，$LASTEXITCODE != 0）都打 __NO_XXX__ 占位跳过监控，
    // 避免把「来源不可用」误判为「基线容器全部消失」（与 Linux 版 `|| echo __NO_DOCKER__` 同义）
    "Sec 'DOCKER' { if (Get-Command docker -ErrorAction SilentlyContinue) { $o=docker ps -a --format '{{.Names}}|{{.Status}}'; if ($LASTEXITCODE -eq 0) { $o } else { '__NO_DOCKER__' } } else { '__NO_DOCKER__' } }; ",
    "Sec 'PODMAN' { if (Get-Command podman -ErrorAction SilentlyContinue) { $o=podman ps -a --format '{{.Names}}|{{.Status}}'; if ($LASTEXITCODE -eq 0) { $o } else { '__NO_PODMAN__' } } else { '__NO_PODMAN__' } }; ",
    // 网络质量：.NET Ping（不解析随系统语言本地化的 ping 文本），3 次取平均延迟与丢包率；整体异常打 __NO_PING__ 标记
    "Sec 'PING' { try { $p=New-Object System.Net.NetworkInformation.Ping; $ok=0; $sum=0.0; 1..3 | ForEach-Object { $r=$p.Send('__PING_TARGET__',2000); if ($r.Status -eq 'Success') { $ok=$ok+1; $sum=$sum+$r.RoundtripTime } }; $avg=0; if ($ok -gt 0) { $avg=[math]::Round($sum/$ok) }; 'Latency: ' + $avg; 'Loss: ' + [math]::Round(100*(3-$ok)/3) } catch { '__NO_PING__' } }; ",
    // 末段（决定整条命令 exit_code，恒为 0）：Windows 无 loadavg，留空段（解析为空字符串）
    "Sec 'LOAD' { }",
);

/// 拼接 Windows 采样命令：PowerShell 单行脚本（填入 ping 目标后包装）
/// ping 目标仅允许字母数字与 `.-:` 字符（见 `read_ping_target`），插入单引号字符串内不构成注入
fn build_collect_command_windows(ping_target: &str) -> String {
    let script = WINDOWS_COLLECT_SCRIPT.replace("__PING_TARGET__", ping_target);
    crate::config::os_probe::powershell(&script)
}

/// 突增判定线 KB/s：基线 × (1 + 涨幅百分比/100) 与绝对下限取大者；≤0 视为不判定
fn spike_threshold(baseline: f64, percent: f64, floor: f64) -> f64 {
    (baseline * (1.0 + percent / 100.0)).max(floor)
}

/// 手动刷新单台/全部的结果
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsRefreshResult {
    pub server_id: String,
    pub ok: bool,
    pub error: Option<String>,
}

/// 基于 SSH 的指标采集 Provider
pub struct SshMetricProvider {
    pool: Arc<SshConnectionPool>,
    /// 上次网络计数（server_id -> (rx_bytes, tx_bytes, 采样时刻)），用于差值算速率
    prev_net: Mutex<HashMap<String, (u64, u64, Instant)>>,
    /// 上次磁盘计数（server_id -> (读扇区数, 写扇区数, 采样时刻)），用于差值算读写速率
    /// （Windows 的磁盘字节计数已折算为 512B 扇区，与 Linux 同量纲）
    prev_disk: Mutex<HashMap<String, (u64, u64, Instant)>>,
}

impl SshMetricProvider {
    pub fn new(pool: Arc<SshConnectionPool>) -> Self {
        Self {
            pool,
            prev_net: Mutex::new(HashMap::new()),
            prev_disk: Mutex::new(HashMap::new()),
        }
    }
}

#[async_trait::async_trait]
impl MetricProvider for SshMetricProvider {
    async fn collect(&self, server: &OpsServerPo, ping_target: &str) -> Result<MetricSample, String> {
        let is_windows = self
            .pool
            .server_is_windows(&server.id, &server.distro)
            .await;
        let command = if is_windows {
            build_collect_command_windows(ping_target)
        } else {
            build_collect_command(ping_target)
        };
        let result = self
            .pool
            .exec(&server.id, &command, None)
            .await
            .map_err(|e| format!("SSH exec 失败: {e}"))?;
        if result.exit_code != 0 {
            return Err(format!(
                "采样命令执行失败 (exit={}): {}",
                result.exit_code, result.stderr
            ));
        }
        let mut sample = if is_windows {
            parse_collect_output_windows(&result.stdout)
        } else {
            parse_collect_output(&result.stdout)
        }
        .ok_or_else(|| "采样输出解析失败".to_string())?;

        // 网络速率：与上次计数差值 / 距上次采样的实际秒数（首次采样记 0）
        let (rx_bytes, tx_bytes) = if is_windows {
            sum_windows_net(&result.stdout)
        } else {
            sum_net_dev(&result.stdout)
        };
        {
            let mut prev = self.prev_net.lock().await;
            let now = Instant::now();
            if let Some((prev_rx, prev_tx, prev_at)) =
                prev.insert(server.id.clone(), (rx_bytes, tx_bytes, now))
            {
                let elapsed = prev_at.elapsed().as_secs_f64().max(1.0);
                sample.net_in = rx_bytes.saturating_sub(prev_rx) as f64 / 1024.0 / elapsed;
                sample.net_out = tx_bytes.saturating_sub(prev_tx) as f64 / 1024.0 / elapsed;
            }
        }

        // 磁盘读写速率：扇区计数差值 * 512 / 距上次采样的实际秒数（首次记 0）
        let (read_sectors, write_sectors) = if is_windows {
            let (read_bytes, write_bytes) = sum_windows_diskio(&result.stdout);
            (read_bytes / 512, write_bytes / 512)
        } else {
            sum_diskstats(&result.stdout)
        };
        {
            let mut prev = self.prev_disk.lock().await;
            let now = Instant::now();
            if let Some((prev_read, prev_write, prev_at)) =
                prev.insert(server.id.clone(), (read_sectors, write_sectors, now))
            {
                let elapsed = prev_at.elapsed().as_secs_f64().max(1.0);
                sample.disk_read =
                    read_sectors.saturating_sub(prev_read) as f64 * 512.0 / 1024.0 / elapsed;
                sample.disk_write =
                    write_sectors.saturating_sub(prev_write) as f64 * 512.0 / 1024.0 / elapsed;
            }
        }

        sample.is_windows = is_windows;
        sample.raw_output = result.stdout;
        sample.command = command;
        sample.source = "ssh".to_string();
        Ok(sample)
    }
}

/// 运维指标采集器
pub struct OpsMetricCollector {
    ssh_connection_pool: Arc<SshConnectionPool>,
    ops_server_mapper: Arc<dyn OpsServerMapper>,
    ops_server_metric_mapper: Arc<dyn OpsServerMetricMapper>,
    ops_alert_mapper: Arc<dyn OpsAlertMapper>,
    ops_server_service_mapper: Arc<dyn OpsServerServiceMapper>,
    system_config_mapper: Arc<dyn SystemConfigMapper>,
    /// 单台连续采样失败计数
    fail_counts: Mutex<HashMap<String, u32>>,
    /// SSH 指标 Provider（含 SSH 连接池、网络/磁盘计数状态）
    ssh_provider: SshMetricProvider,
    /// 外部 Prometheus 指标 Provider（None 表示未启用）
    prom_provider: std::sync::Mutex<Option<Arc<super::prometheus_metric_provider::PrometheusMetricProvider>>>,
    /// 当前 Prometheus 配置（用于检测配置变更并重建 Provider）
    prom_config: std::sync::Mutex<Option<PrometheusConfig>>,
    /// 速率滑动窗口（server_id -> 最近 N 次 [net_in, net_out, disk_read, disk_write] KB/s），
    /// 窗口均值作为突增判定的基线
    rate_history: Mutex<HashMap<String, VecDeque<[f64; 4]>>>,
    /// 服务状态变更时间戳（"serverId:service" -> 窗口内变更时刻），用于频繁变更（flapping）判定
    service_transitions: Mutex<HashMap<String, Vec<Instant>>>,
    /// 通知调度器（延迟注入：app_state 构造 notify_dispatcher 后回填）
    notify_dispatcher: std::sync::Mutex<Option<Arc<NotifyDispatcher>>>,
    /// 数据更新事件发射器（延迟注入：采样轮次结束后广播 ops-widget-data，供看板组件推送刷新）
    event_emitter: std::sync::Mutex<Option<tauri::AppHandle>>,
    /// 应用数据目录（用于解密外部指标源 Token）
    data_dir: std::path::PathBuf,
}

impl OpsMetricCollector {
    pub fn new(
        ssh_connection_pool: Arc<SshConnectionPool>,
        ops_server_mapper: Arc<dyn OpsServerMapper>,
        ops_server_metric_mapper: Arc<dyn OpsServerMetricMapper>,
        ops_alert_mapper: Arc<dyn OpsAlertMapper>,
        ops_server_service_mapper: Arc<dyn OpsServerServiceMapper>,
        system_config_mapper: Arc<dyn SystemConfigMapper>,
        data_dir: std::path::PathBuf,
    ) -> Self {
        Self {
            ssh_provider: SshMetricProvider::new(ssh_connection_pool.clone()),
            prom_provider: std::sync::Mutex::new(None),
            prom_config: std::sync::Mutex::new(None),
            ssh_connection_pool,
            data_dir,
            ops_server_mapper,
            ops_server_metric_mapper,
            ops_alert_mapper,
            ops_server_service_mapper,
            system_config_mapper,
            fail_counts: Mutex::new(HashMap::new()),
            rate_history: Mutex::new(HashMap::new()),
            service_transitions: Mutex::new(HashMap::new()),
            notify_dispatcher: std::sync::Mutex::new(None),
            event_emitter: std::sync::Mutex::new(None),
        }
    }

    /// 注入通知调度器（app_state 构造 notify_dispatcher 后回填）
    pub fn set_notify_dispatcher(&self, dispatcher: Arc<NotifyDispatcher>) {
        let mut guard = self.notify_dispatcher.lock().unwrap();
        *guard = Some(dispatcher);
    }

    /// 注入数据更新事件发射器（lib.rs setup 中注入 AppHandle）
    pub fn set_event_emitter(&self, app: tauri::AppHandle) {
        let mut guard = self.event_emitter.lock().unwrap();
        *guard = Some(app);
    }

    /// 广播一轮数据更新（kind: collect 周期采样 / refresh 手动刷新）；
    /// 看板组件经 widgetBridge 订阅 ops-widget-data 实现推送刷新
    fn emit_data_updated(&self, kind: &str) {
        if let Some(app) = self.event_emitter.lock().unwrap().as_ref() {
            use tauri::Emitter;
            let _ = app.emit("ops-widget-data", serde_json::json!({ "kind": kind }));
        }
    }

    /// 尝试分发告警通知（如果已注入调度器）
    fn try_dispatch_alert(
        &self,
        alert_id: &str,
        server_id: &str,
        level: &str,
        title: &str,
        message: &str,
    ) {
        let dispatcher = {
            let guard = self.notify_dispatcher.lock().unwrap();
            guard.clone()
        };
        if let Some(dispatcher) = dispatcher {
            let alert_id = alert_id.to_string();
            let server_id = server_id.to_string();
            let level = level.to_string();
            let title = title.to_string();
            let message = message.to_string();
            let triggered_at = chrono::Local::now()
                .format("%Y-%m-%d %H:%M:%S")
                .to_string();
            tokio::spawn(async move {
                dispatcher
                    .dispatch_alert(&alert_id, &server_id, &level, &title, &message, &triggered_at)
                    .await;
            });
        }
    }

    /// 后台运行：每轮先重读采集周期 sleep，再采集全部非离线服务器（周期修改即时生效）
    pub async fn run(self: &Arc<Self>) {
        tracing::info!("[ops] 指标采集器已启动");
        super::ops_log_bridge::emit_collect_log(
            "INFO",
            "指标采集",
            "服务器指标采集器",
            "定时任务",
            "已启动",
        );
        loop {
            // tokio::time::interval 创建后周期不可变，改用 sleep 循环以便每轮重读配置
            let interval_secs = self.read_interval_secs().await;
            tokio::time::sleep(Duration::from_secs(interval_secs)).await;
            // 指标采集全等级运行（服务器管理页指标数据来源）；
            // 采集器内告警链路仅高级（collect_targets 每轮重读等级，切换后下一轮生效）
            match self.collect_all().await {
                Ok(()) => {
                    tracing::info!("[ops] 周期采集完成");
                    super::ops_log_bridge::emit_collect_log(
                        "INFO",
                        "指标采集",
                        "服务器周期采集",
                        "定时任务",
                        "采集完成",
                    );
                }
                Err(e) => {
                    tracing::warn!(error = %e, "[ops] 周期采集失败");
                    super::ops_log_bridge::emit_collect_log(
                        "WARN",
                        "指标采集",
                        "服务器周期采集",
                        "定时任务",
                        &format!("采集失败：{e}"),
                    );
                }
            }
        }
    }

    async fn read_interval_secs(&self) -> u64 {
        self.read_u64_config("opsCollectIntervalSec", 10, 3600, DEFAULT_INTERVAL_SECS)
            .await
    }

    async fn read_thresholds(&self) -> (f64, f64, f64, f64, f64, f64, u32, i64) {
        let cpu = self.read_f64_config("opsAlertCpuThreshold", 0.0, 100.0, CPU_THRESHOLD).await;
        let memory = self.read_f64_config("opsAlertMemoryThreshold", 0.0, 100.0, MEMORY_THRESHOLD).await;
        let disk = self.read_f64_config("opsAlertDiskThreshold", 0.0, 100.0, DISK_THRESHOLD).await;
        let conn = self.read_f64_config("opsAlertConnThreshold", 0.0, 100.0, CONN_THRESHOLD).await;
        let thread = self.read_f64_config("opsAlertThreadThreshold", 0.0, 100.0, THREAD_THRESHOLD).await;
        let bandwidth = self.read_f64_config("opsAlertBandwidthThreshold", 0.0, 100.0, BANDWIDTH_THRESHOLD).await;
        let fail_count = self.read_u32_config("opsAlertOfflineFailCount", 1, 100, MAX_FAIL_COUNT).await;
        let retention_hours = self.read_i64_config("opsMetricRetentionHours", 1, 8760, 24).await;
        (cpu, memory, disk, conn, thread, bandwidth, fail_count, retention_hours)
    }

    /// 服务状态频繁变更判定配置（窗口分钟数, 窗口内变更次数阈值）
    async fn read_flap_config(&self) -> (i64, u32) {
        let window_min = self
            .read_i64_config("opsServiceFlapWindowMin", 1, 1440, FLAP_WINDOW_MIN)
            .await;
        let count = self
            .read_u32_config("opsServiceFlapCount", 2, 100, FLAP_COUNT)
            .await;
        (window_min, count)
    }

    /// 突增告警配置（突增百分比 %, 网络速率下限 KB/s, 磁盘 IO 速率下限 KB/s）
    async fn read_spike_config(&self) -> (f64, f64, f64) {
        let percent = self
            .read_f64_config("opsAlertSpikePercent", 10.0, 10000.0, SPIKE_PERCENT_DEFAULT)
            .await;
        let net_floor = self
            .read_f64_config(
                "opsAlertNetSpikeFloorKbps",
                0.0,
                10_000_000.0,
                NET_SPIKE_FLOOR_DEFAULT,
            )
            .await;
        let disk_floor = self
            .read_f64_config(
                "opsAlertDiskSpikeFloorKbps",
                0.0,
                10_000_000.0,
                DISK_SPIKE_FLOOR_DEFAULT,
            )
            .await;
        (percent, net_floor, disk_floor)
    }

    async fn read_u64_config(&self, key: &str, min: u64, max: u64, default: u64) -> u64 {
        self.system_config_mapper
            .select_by_key(key)
            .await
            .ok()
            .flatten()
            .and_then(|po| po.config_value)
            .and_then(|v| v.trim().parse::<u64>().ok())
            .filter(|&v| (min..=max).contains(&v))
            .unwrap_or(default)
    }

    async fn read_u32_config(&self, key: &str, min: u32, max: u32, default: u32) -> u32 {
        self.system_config_mapper
            .select_by_key(key)
            .await
            .ok()
            .flatten()
            .and_then(|po| po.config_value)
            .and_then(|v| v.trim().parse::<u32>().ok())
            .filter(|&v| (min..=max).contains(&v))
            .unwrap_or(default)
    }

    async fn read_i64_config(&self, key: &str, min: i64, max: i64, default: i64) -> i64 {
        self.system_config_mapper
            .select_by_key(key)
            .await
            .ok()
            .flatten()
            .and_then(|po| po.config_value)
            .and_then(|v| v.trim().parse::<i64>().ok())
            .filter(|&v| (min..=max).contains(&v))
            .unwrap_or(default)
    }

    async fn read_f64_config(&self, key: &str, min: f64, max: f64, default: f64) -> f64 {
        self.system_config_mapper
            .select_by_key(key)
            .await
            .ok()
            .flatten()
            .and_then(|po| po.config_value)
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|&v| v >= min && v <= max)
            .unwrap_or(default)
    }

    async fn read_string_config(&self, key: &str, default: &str) -> String {
        self.system_config_mapper
            .select_by_key(key)
            .await
            .ok()
            .flatten()
            .and_then(|po| po.config_value)
            .map(|v| v.trim().to_string())
            .unwrap_or_else(|| default.to_string())
    }

    /// 外部 Prometheus 指标源配置
    async fn read_prometheus_config(&self) -> PrometheusConfig {
        let encrypted_token = self.read_string_config("opsMetricSourceToken", "").await;
        let token = if encrypted_token.is_empty() {
            String::new()
        } else {
            credential_crypto::decrypt(&self.data_dir, &encrypted_token).unwrap_or_default()
        };
        PrometheusConfig {
            base_url: self.read_string_config("opsMetricSourceUrl", "").await,
            token,
            allowlist: http_egress::parse_allowlist(
                &self.read_string_config("opsMetricSourceAllowlist", "").await,
            ),
            // 内网访问为默认行为（不再提供配置项）
            allow_intranet: true,
            api_type: {
                let v = self.read_string_config("opsMetricSourceApiType", "prometheus").await;
                let lower = v.trim().to_ascii_lowercase();
                if lower == "custom" || lower == "poseidon" {
                    "custom".to_string()
                } else {
                    "prometheus".to_string()
                }
            },
            auth_scheme: {
                let v = self
                    .read_string_config("opsMetricSourceAuthScheme", "bearer")
                    .await;
                match v.trim().to_ascii_lowercase().as_str() {
                    "none" | "no" => "none".to_string(),
                    _ => "bearer".to_string(),
                }
            },
            series_path: self
                .read_string_config("opsMetricSourceSeriesPath", "")
                .await
                .trim()
                .to_string(),
        }
    }

    /// 网络质量告警配置（延迟阈值 ms, 丢包率阈值 %）
    async fn read_net_config(&self) -> (f64, f64) {
        let latency = self
            .read_f64_config("opsAlertNetLatencyMs", 0.0, 60000.0, NET_LATENCY_THRESHOLD)
            .await;
        let loss = self
            .read_f64_config("opsAlertNetLossPct", 0.0, 100.0, NET_LOSS_THRESHOLD)
            .await;
        (latency, loss)
    }

    /// 关键端口/进程存活告警配置（关键 TCP 监听端口列表, 关键进程名列表）
    async fn read_critical_lists(&self) -> (Vec<String>, Vec<String>) {
        let ports = self
            .read_csv_config("opsAlertCriticalPorts")
            .await
            .into_iter()
            .filter(|p| {
                p.chars().all(|c| c.is_ascii_digit())
                    && (1..=65535).contains(&(p.parse::<u32>().unwrap_or(0)))
            })
            .collect();
        let procs = self.read_csv_config("opsAlertCriticalProcesses").await;
        (ports, procs)
    }

    /// 读取逗号分隔的配置值列表：去空白、去重、单项长度上限
    async fn read_csv_config(&self, key: &str) -> Vec<String> {
        let raw = self
            .system_config_mapper
            .select_by_key(key)
            .await
            .ok()
            .flatten()
            .and_then(|po| po.config_value)
            .unwrap_or_default();
        let mut seen = HashSet::new();
        let mut items = Vec::new();
        for part in raw.split([',', '，', ' ', '\t', '\n']).map(str::trim) {
            if part.is_empty() || part.len() > 64 || !seen.insert(part.to_string()) {
                continue;
            }
            items.push(part.to_string());
        }
        items
    }

    /// 读取 ping 目标配置（`opsNetPingTarget`），仅允许字母数字与 `.-:` 字符，防命令注入
    async fn read_ping_target(&self) -> String {
        self.system_config_mapper
            .select_by_key("opsNetPingTarget")
            .await
            .ok()
            .flatten()
            .and_then(|po| po.config_value)
            .map(|v| v.trim().to_string())
            .filter(|v| {
                !v.is_empty()
                    && v.len() <= 64
                    && v.chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'))
            })
            .unwrap_or_else(|| DEFAULT_PING_TARGET.to_string())
    }

    /// 采集全部非离线服务器（信号量限流 8 并发）；
    /// 有未恢复「主机失联」告警的离线服务器也一并探测，恢复连通即可自动转 online
    pub async fn collect_all(self: &Arc<Self>) -> Result<(), String> {
        // 使用等级每轮重读：告警链路与外部指标源切换均仅高级运行（切换后下一轮生效，无需重启）
        let usage_level = super::usage_level::read_usage_level(&self.system_config_mapper).await;
        let alerts_enabled = usage_level.at_least(crab_chatagent::UsageLevel::Advanced);
        let servers = self
            .ops_server_mapper
            .select_all()
            .await
            .map_err(|e| format!("查询服务器列表失败: {e}"))?;
        let targets: Vec<OpsServerPo> = if alerts_enabled {
            let lost_server_ids: Vec<String> = self
                .ops_alert_mapper
                .select_unresolved(None)
                .await
                .unwrap_or_default()
                .into_iter()
                .filter(|a| a.message.contains("主机失联"))
                .map(|a| a.server_id)
                .collect();
            servers
                .into_iter()
                .filter(|s| s.status != "offline" || lost_server_ids.contains(&s.id))
                .collect()
        } else {
            // 低等级无「主机失联」告警标记：离线服务器也纳入采集，
            // 恢复连通后由状态流转自动转回 online
            servers
        };
        self.collect_targets(targets, usage_level).await;
        self.emit_data_updated("collect");
        Ok(())
    }

    /// 手动刷新：指定服务器或全部（含 offline，用于人工触发重连）
    pub async fn refresh(self: &Arc<Self>, id: Option<String>) -> Result<Vec<OpsRefreshResult>, String> {
        let targets = match id {
            Some(sid) => vec![self
                .ops_server_mapper
                .get_by_id(&sid)
                .await
                .map_err(|e| format!("查询服务器失败: {e}"))?
                .ok_or_else(|| "服务器不存在".to_string())?],
            None => self
                .ops_server_mapper
                .select_all()
                .await
                .map_err(|e| format!("查询服务器列表失败: {e}"))?,
        };
        let ids: Vec<String> = targets.iter().map(|s| s.id.clone()).collect();
        // 手动刷新强制清理旧 SSH 会话及插件连接，采集时重新建立连接。
        for sid in &ids {
            self.ssh_connection_pool.disconnect(sid).await;
        }
        let usage_level = super::usage_level::read_usage_level(&self.system_config_mapper).await;
        self.collect_targets(targets, usage_level).await;
        self.emit_data_updated("refresh");

        let fail_counts = self.fail_counts.lock().await;
        let results = ids
            .into_iter()
            .map(|sid| {
                let fails = fail_counts.get(&sid).copied().unwrap_or(0);
                OpsRefreshResult {
                    ok: fails == 0,
                    server_id: sid,
                    error: if fails == 0 {
                        None
                    } else {
                        Some(format!("采样失败（连续 {fails} 次）"))
                    },
                }
            })
            .collect();
        Ok(results)
    }

    async fn collect_targets(
        self: &Arc<Self>,
        targets: Vec<OpsServerPo>,
        usage_level: crab_chatagent::UsageLevel,
    ) {
        let alerts_enabled = usage_level.at_least(crab_chatagent::UsageLevel::Advanced);
        let (cpu_threshold, memory_threshold, disk_threshold, conn_threshold, thread_threshold, bandwidth_threshold, max_fail_count, retention_hours) =
            self.read_thresholds().await;
        let net_config = self.read_net_config().await;
        let (critical_ports, critical_procs) = self.read_critical_lists().await;
        let flap_config = self.read_flap_config().await;
        let spike_config = self.read_spike_config().await;

        // 外部 Prometheus 指标源：配置变更时重建 Provider，保持网络/磁盘 prev 计数状态
        let prom_config = self.read_prometheus_config().await;
        // 需求 8：全局指标源地址非空 + 高级 → 资源指标改由外部来源提供（见 resolve_effective_source）
        let global_url_configured = !prom_config.base_url.trim().is_empty();
        {
            let mut current = self.prom_config.lock().unwrap();
            let changed = current.as_ref() != Some(&prom_config);
            if changed {
                use super::prometheus_metric_provider::{AuthScheme, QueryApi};
                let api = QueryApi::from_config(&prom_config.api_type);
                let auth_scheme = AuthScheme::from_config(&prom_config.auth_scheme);
                let provider = super::prometheus_metric_provider::PrometheusMetricProvider::new(
                    prom_config.base_url.clone(),
                    if prom_config.token.is_empty() {
                        None
                    } else {
                        Some(prom_config.token.clone())
                    },
                    prom_config.allowlist.clone(),
                    prom_config.allow_intranet,
                    api,
                    auth_scheme,
                    Some(prom_config.series_path.clone()),
                );
                *self.prom_provider.lock().unwrap() = Some(Arc::new(provider));
                *current = Some(prom_config);
            }
        }
        let semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT));
        let mut handles = Vec::with_capacity(targets.len());
        for server in targets {
            let collector = self.clone();
            let permit = semaphore.clone().acquire_owned().await.unwrap();
            let critical_ports = critical_ports.clone();
            let critical_procs = critical_procs.clone();
            // 每台解析本轮有效来源（高级 + 全局指标源地址非空 → mixed：外部给资源指标，SSH 仍跑探测）
            let effective_source =
                resolve_effective_source(&server.metric_source, usage_level, global_url_configured);
            tracing::debug!(
                server_id = %server.id,
                configured = %server.metric_source,
                effective = effective_source.as_str(),
                "[ops] 本轮指标采集来源"
            );
            handles.push(tokio::spawn(async move {
                let _permit = permit;
                // 按台硬超时：底层 SSH/gRPC exec 无超时，连接半开时会无限挂起并
                // 卡死整轮采集（handle.await 永不返回），超时按采样失败处理
                let outcome = match tokio::time::timeout(
                    Duration::from_secs(SAMPLE_TIMEOUT_SECS),
                    collector.collect_server(
                        &server,
                        cpu_threshold,
                        memory_threshold,
                        disk_threshold,
                        conn_threshold,
                        thread_threshold,
                        bandwidth_threshold,
                        net_config,
                        critical_ports,
                        critical_procs,
                        retention_hours,
                        flap_config,
                        spike_config,
                        alerts_enabled,
                        effective_source,
                    ),
                )
                .await
                {
                    Ok(outcome) => outcome,
                    Err(_) => {
                        // 中止挂起的采样后重建连接，避免下轮复用半开会话继续超时
                        collector.ssh_connection_pool.disconnect(&server.id).await;
                        Err(format!("采样超时（超过 {SAMPLE_TIMEOUT_SECS} 秒）"))
                    }
                };
                match outcome {
                    // 成功行的明细（命令 + 指标值）由 collect_server 内部推送
                    Ok(()) => {}
                    Err(e) => {
                        tracing::warn!(server_id = %server.id, error = %e, "[ops] 采样失败");
                        super::ops_log_bridge::emit_collect_log(
                            "WARN",
                            "指标采集",
                            &server.name,
                            "SSH 命令",
                            &format!("采样失败：{e}"),
                        );
                        collector
                            .on_collect_failure(&server.id, max_fail_count, alerts_enabled)
                            .await;
                    }
                }
            }));
        }
        for handle in handles {
            let _ = handle.await;
        }
    }

    /// 采集单台服务器：SSH exec → 解析 → 落库 → 告警判定（仅高级）→ 状态流转
    async fn collect_server(
        self: &Arc<Self>,
        server: &OpsServerPo,
        cpu_threshold: f64,
        memory_threshold: f64,
        disk_threshold: f64,
        conn_threshold: f64,
        thread_threshold: f64,
        bandwidth_threshold: f64,
        net_config: (f64, f64),
        critical_ports: Vec<String>,
        critical_procs: Vec<String>,
        retention_hours: i64,
        flap_config: (i64, u32),
        spike_config: (f64, f64, f64),
        alerts_enabled: bool,
        effective_source: SourceKind,
    ) -> Result<(), String> {
        let ping_target = self.read_ping_target().await;
        let prom_provider = self.prom_provider.lock().unwrap().clone();

        // SSH 恒运行：mixed 语义下资源指标由外部源覆盖，但服务/容器/URL 探测与
        // 关键端口/进程存活告警仍依赖 SSH 全量采样
        let mut sample = self.ssh_provider.collect(server, &ping_target).await?;

        // 需求 8（用户决策：mixed 语义）：高级 + 已配置全局指标源 → 资源类字段以外部源为准，
        // 与 SSH 采样做字段级 merge
        if effective_source.needs_external() {
            match prom_provider {
                Some(provider) => match provider.collect(server, &ping_target).await {
                    Ok(external) => {
                        sample = merge_with_external(sample, external);
                    }
                    // blocker：外部源（Prometheus）抖动/失败绝不能算作本机采样失败 ——
                    // 保留 SSH 采样，不判失联、不触发「主机失联」critical
                    Err(e) => {
                        tracing::warn!(
                            server_id = %server.id,
                            error = %e,
                            "[ops] 外部指标源采集失败，保留 SSH 采样（不计采样失败）"
                        );
                    }
                },
                None => {
                    tracing::warn!(
                        server_id = %server.id,
                        "[ops] 已配置全局指标源但 Provider 未就绪，本轮仅 SSH 采样"
                    );
                }
            }
        }
        let is_windows = sample.is_windows;
        let command = sample.command.clone();

        // 突增基线：当前样本入窗前的窗口均值（样本不足 SPIKE_MIN_SAMPLES 时为 None，不判定）
        let rate_baseline = {
            let mut history = self.rate_history.lock().await;
            let window = history.entry(server.id.clone()).or_default();
            let baseline = if window.len() >= SPIKE_MIN_SAMPLES {
                let n = window.len() as f64;
                let mut sums = [0.0f64; 4];
                for rates in window.iter() {
                    for (i, rate) in rates.iter().enumerate() {
                        sums[i] += rate;
                    }
                }
                Some(sums.map(|sum| sum / n))
            } else {
                None
            };
            window.push_back([
                sample.net_in,
                sample.net_out,
                sample.disk_read,
                sample.disk_write,
            ]);
            while window.len() > SPIKE_WINDOW_SIZE {
                window.pop_front();
            }
            baseline
        };

        // 落库 + 过期清理
        let po = OpsServerMetricPo {
            id: uuid::Uuid::new_v4().to_string(),
            server_id: server.id.clone(),
            cpu: sample.cpu,
            memory: sample.memory,
            disk: sample.disk,
            net_in: sample.net_in,
            net_out: sample.net_out,
            disk_read: sample.disk_read,
            disk_write: sample.disk_write,
            net_latency: sample.net_latency,
            net_loss: sample.net_loss,
            // clone：sample 后续仍以整体借用传入 evaluate_alerts（部分移动会阻断借用）
            load_avg: sample.load_avg.clone(),
            uptime_seconds: sample.uptime_seconds,
            cpu_cores: sample.cpu_cores,
            memory_total_mb: sample.memory_total_mb,
            disk_total_mb: sample.disk_total_mb,
            physical_memory_mb: sample.physical_memory_mb,
            disks_json: sample.disks_json.clone(),
            connections: sample.connections,
            tcp_time_wait: sample.tcp_time_wait,
            max_conns: sample.max_conns,
            thread_count: sample.thread_count,
            max_threads: sample.max_threads,
            max_bandwidth: sample.max_bandwidth,
            // 落库保留真实来源：merge 后 sample.source 已标为 prometheus（merge_with_external），
            // 不得写死 "ssh"，否则 source 列永不为 prometheus（评审 A[1]/B[1]/C[F08]）
            source: sample.source.clone(),
            create_time: None,
        };
        self.ops_server_metric_mapper
            .insert(&po)
            .await
            .map_err(|e| format!("写入指标失败: {e}"))?;
        let _ = self
            .ops_server_metric_mapper
            .delete_expired(retention_hours)
            .await;

        // 采集日志：方式列放实际采样命令（完整，截断上限取大于命令全长：Linux 约 1.7KB、Windows 脚本约 4KB），
        // 结果列放本轮采集到的指标值 + 服务/容器状态段的原始输出（与危险扫描日志同风格）
        let sections = split_sections(&sample.raw_output);
        let mut detail = format!(
            "CPU {:.1}% · 内存 {:.1}% · 磁盘 {:.1}% · 网络入 {:.0}KB/s · 网络出 {:.0}KB/s · 磁盘读 {:.0}KB/s · 磁盘写 {:.0}KB/s · 连接数 {} · 线程数 {}",
            sample.cpu,
            sample.memory,
            sample.disk,
            sample.net_in,
            sample.net_out,
            sample.disk_read,
            sample.disk_write,
            sample.connections,
            sample.thread_count,
        );
        for (key, label) in [
            ("SVC", "服务"),
            ("DOCKER", "容器(docker)"),
            ("PODMAN", "容器(podman)"),
        ] {
            let raw = sections.get(key).map(|s| s.trim()).unwrap_or("");
            // 空段与 __NO_XXX__ 占位（主机无 systemd/docker/podman）不展示
            if !raw.is_empty() && !raw.starts_with("__NO_") {
                detail.push_str(&format!(
                    "\n{label}:\n{}",
                    super::ops_log_bridge::truncate(raw, 500)
                ));
            }
        }
        super::ops_log_bridge::emit_collect_log(
            "INFO",
            "指标采集",
            &server.name,
            &super::ops_log_bridge::truncate(&command, if is_windows { 6000 } else { 2000 }),
            &detail,
        );

        // 连通恢复：清失败计数
        {
            let mut fail_counts = self.fail_counts.lock().await;
            fail_counts.remove(&server.id);
        }

        // 告警链路（失联恢复/阈值/突增/服务监控/URL 探测/关键端口进程存活）仅高级运行；
        // 低等级只采集指标与状态供页面展示，不产生告警与通知
        if alerts_enabled {
            self.evaluate_alerts(
                server,
                &sample.raw_output,
                &sample,
                rate_baseline,
                cpu_threshold,
                memory_threshold,
                disk_threshold,
                conn_threshold,
                thread_threshold,
                bandwidth_threshold,
                net_config,
                &critical_ports,
                &critical_procs,
                flap_config,
                spike_config,
                is_windows,
            )
            .await;
        }

        // 状态流转：有未恢复告警 → warning，无 → online
        let has_unresolved = self
            .ops_alert_mapper
            .select_unresolved(Some(&server.id))
            .await
            .map(|alerts| !alerts.is_empty())
            .unwrap_or(false);
        let status = if has_unresolved { "warning" } else { "online" };
        if server.status != status {
            let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
            if let Err(e) = self
                .ops_server_mapper
                .update_status(&server.id, status, Some(now))
                .await
            {
                tracing::warn!(server_id = %server.id, error = %e, "[ops] 更新服务器状态失败");
            }
        }
        Ok(())
    }

    /// 告警链路判定（仅高级等级调用）：失联恢复 → 阈值/线程/带宽/网络质量/突增告警 →
    /// 服务状态监控 → URL 探测 → 关键端口/进程存活
    async fn evaluate_alerts(
        &self,
        server: &OpsServerPo,
        stdout: &str,
        sample: &MetricSample,
        rate_baseline: Option<[f64; 4]>,
        cpu_threshold: f64,
        memory_threshold: f64,
        disk_threshold: f64,
        conn_threshold: f64,
        thread_threshold: f64,
        bandwidth_threshold: f64,
        net_config: (f64, f64),
        critical_ports: &[String],
        critical_procs: &[String],
        flap_config: (i64, u32),
        spike_config: (f64, f64, f64),
        is_windows: bool,
    ) {
        // 连通恢复：恢复失联告警
        let _ = self
            .ops_alert_mapper
            .resolve_by_server_message(&server.id, "主机失联")
            .await;

        // 阈值告警
        self.check_threshold(
            &server.id,
            "CPU 使用率",
            sample.cpu,
            cpu_threshold,
            "%",
            "critical",
        )
        .await;
        self.check_threshold(
            &server.id,
            "内存使用率",
            sample.memory,
            memory_threshold,
            "%",
            "critical",
        )
        .await;
        self.check_threshold(
            &server.id,
            "磁盘使用率",
            sample.disk,
            disk_threshold,
            "%",
            "warning",
        )
        .await;

        // 连接数占比告警：实际连接数 / 最大连接数 ≥ 阈值 → warning（最大连接数不可用时不判定）
        if sample.max_conns > 0 {
            let conn_used_pct = sample.connections as f64 / sample.max_conns as f64 * 100.0;
            self.check_threshold(
                &server.id,
                "连接数占比",
                conn_used_pct,
                conn_threshold,
                "%",
                "warning",
            )
            .await;
        } else {
            let _ = self
                .ops_alert_mapper
                .resolve_by_server_message(&server.id, "连接数占比")
                .await;
        }

        // 线程数占比告警：系统线程总数 / 内核线程上限 ≥ 阈值 → warning（上限不可用时不判定）；
        // 消息携带当前线程数与内核上限，便于排查定位线程泄漏
        if sample.max_threads > 0 {
            let thread_used_pct = sample.thread_count as f64 / sample.max_threads as f64 * 100.0;
            if thread_used_pct >= thread_threshold {
                self.raise_alert(
                    &server.id,
                    "线程数占比",
                    "warning",
                    format!(
                        "线程数占比 {}% 超过阈值 {}%（当前线程总数 {}，内核线程上限 {}）",
                        thread_used_pct.round() as i64,
                        thread_threshold as i64,
                        sample.thread_count,
                        sample.max_threads
                    ),
                )
                .await;
            } else if let Err(e) = self
                .ops_alert_mapper
                .resolve_by_server_message(&server.id, "线程数占比")
                .await
            {
                tracing::warn!(server_id = %server.id, error = %e, "[ops] 恢复告警失败");
            }
        } else {
            let _ = self
                .ops_alert_mapper
                .resolve_by_server_message(&server.id, "线程数占比")
                .await;
        }

        // 带宽占比告警：网络入/出速率 / 最大带宽 ≥ 阈值 → warning（最大带宽不可用时不判定）
        if sample.max_bandwidth > 0.0 {
            let used_pct = (sample.net_in / sample.max_bandwidth * 100.0)
                .max(sample.net_out / sample.max_bandwidth * 100.0);
            self.check_threshold(
                &server.id,
                "带宽占比",
                used_pct,
                bandwidth_threshold,
                "%",
                "warning",
            )
            .await;
        } else {
            let _ = self
                .ops_alert_mapper
                .resolve_by_server_message(&server.id, "带宽占比")
                .await;
        }

        // 网络质量告警：延迟/丢包超阈值 → warning；ping 不可用时跳过判定并恢复既有告警
        let (net_latency_threshold, net_loss_threshold) = net_config;
        if stdout.contains("__NO_PING__") {
            let _ = self
                .ops_alert_mapper
                .resolve_by_server_message(&server.id, "网络延迟")
                .await;
            let _ = self
                .ops_alert_mapper
                .resolve_by_server_message(&server.id, "网络丢包率")
                .await;
        } else {
            self.check_threshold(
                &server.id,
                "网络延迟",
                sample.net_latency,
                net_latency_threshold,
                "ms",
                "warning",
            )
            .await;
            self.check_threshold(
                &server.id,
                "网络丢包率",
                sample.net_loss,
                net_loss_threshold,
                "%",
                "warning",
            )
            .await;
        }

        // 速率突增告警：相对基线涨幅超配置百分比且当前值不低于下限 → warning
        if let Some(baseline) = rate_baseline {
            let (spike_percent, net_floor, disk_floor) = spike_config;
            self.check_spike(
                &server.id,
                "网络下载速率",
                sample.net_in,
                baseline[0],
                spike_percent,
                net_floor,
            )
            .await;
            self.check_spike(
                &server.id,
                "网络上传速率",
                sample.net_out,
                baseline[1],
                spike_percent,
                net_floor,
            )
            .await;
            self.check_spike(
                &server.id,
                "磁盘读取速率",
                sample.disk_read,
                baseline[2],
                spike_percent,
                disk_floor,
            )
            .await;
            self.check_spike(
                &server.id,
                "磁盘写入速率",
                sample.disk_write,
                baseline[3],
                spike_percent,
                disk_floor,
            )
            .await;
        }

        // 服务状态监控：与基线对比，挂掉/异常/频繁变更触发告警（解析按目标平台选择）
        self.check_services(&server.id, stdout, flap_config, is_windows)
            .await;

        // URL 可访问性探测：对绑定了 probe_url 的服务/容器发起 GET 探测，不可达 → critical 告警
        self.check_url_probes(&server.id).await;

        // 关键端口/进程存活：配置的端口未监听 / 进程消失 → 告警；恢复监听/出现 → 自动恢复
        self.check_critical_liveness(&server.id, stdout, critical_ports, critical_procs)
            .await;
    }

    /// 阈值检查：超阈值 → 未恢复告警已存在只 touch，否则插入（analyze_status=pending）；
    /// 回落至阈值以下 → 自动恢复
    async fn check_threshold(
        &self,
        server_id: &str,
        keyword: &str,
        value: f64,
        threshold: f64,
        unit: &str,
        level: &str,
    ) {
        if value >= threshold {
            let touched = self
                .ops_alert_mapper
                .touch_unresolved(server_id, keyword)
                .await
                .unwrap_or(0);
            if touched == 0 {
                let alert = OpsAlertPo {
                    id: uuid::Uuid::new_v4().to_string(),
                    server_id: server_id.to_string(),
                    level: level.to_string(),
                    message: format!(
                        "{keyword} {}{} 超过阈值 {}{}",
                        value.round() as i64,
                        unit,
                        threshold as i64,
                        unit
                    ),
                    resolved: 0,
                    analyze_status: "pending".to_string(),
                    analysis: None,
                    analyze_quest_id: None,
                    create_time: None,
                    update_time: None,
                    resolved_at: None,
                };
                if let Err(e) = self.ops_alert_mapper.insert(&alert).await {
                    tracing::warn!(server_id, error = %e, "[ops] 插入告警失败");
                } else {
                    self.try_dispatch_alert(&alert.id, server_id, level, keyword, &alert.message);
                }
            }
        } else if let Err(e) = self
            .ops_alert_mapper
            .resolve_by_server_message(server_id, keyword)
            .await
        {
            tracing::warn!(server_id, error = %e, "[ops] 恢复告警失败");
        }
    }

    /// 突增检查：当前速率 ≥ 突增判定线（基线 × (1 + 百分比/100) 与绝对下限取大者）→
    /// 未恢复告警已存在只 touch，否则插入 warning 告警（analyze_status=pending）；
    /// 回落至判定线以下 → 自动恢复
    async fn check_spike(
        &self,
        server_id: &str,
        keyword: &str,
        value: f64,
        baseline: f64,
        percent: f64,
        floor: f64,
    ) {
        let threshold = spike_threshold(baseline, percent, floor);
        if threshold > 0.0 && value >= threshold {
            let touched = self
                .ops_alert_mapper
                .touch_unresolved(server_id, keyword)
                .await
                .unwrap_or(0);
            if touched == 0 {
                let alert = OpsAlertPo {
                    id: uuid::Uuid::new_v4().to_string(),
                    server_id: server_id.to_string(),
                    level: "warning".to_string(),
                    message: format!(
                        "{keyword} {} KB/s 突增（基线 {} KB/s，涨幅阈值 {}%）",
                        value.round() as i64,
                        baseline.round() as i64,
                        percent as i64
                    ),
                    resolved: 0,
                    analyze_status: "pending".to_string(),
                    analysis: None,
                    analyze_quest_id: None,
                    create_time: None,
                    update_time: None,
                    resolved_at: None,
                };
                if let Err(e) = self.ops_alert_mapper.insert(&alert).await {
                    tracing::warn!(server_id, error = %e, "[ops] 插入告警失败");
                } else {
                    self.try_dispatch_alert(&alert.id, server_id, "warning", keyword, &alert.message);
                }
            }
        } else if let Err(e) = self
            .ops_alert_mapper
            .resolve_by_server_message(server_id, keyword)
            .await
        {
            tracing::warn!(server_id, error = %e, "[ops] 恢复告警失败");
        }
    }

    /// 关键端口/进程存活：配置的端口未监听 / 进程消失 → 插入或 touch 告警；恢复监听/出现 → 自动恢复。
    /// 采集来源不可用（无 ss / 无 ps）时跳过判定并恢复既有告警，避免误报
    async fn check_critical_liveness(
        &self,
        server_id: &str,
        output: &str,
        critical_ports: &[String],
        critical_procs: &[String],
    ) {
        let observed_ports = parse_ports_section(output);
        let observed_procs = parse_procs_section(output);
        for port in critical_ports {
            let keyword = format!("关键端口 {port}");
            match observed_ports.as_ref() {
                Some(ports) if ports.contains(port) => {
                    let _ = self
                        .ops_alert_mapper
                        .resolve_by_server_message(server_id, &keyword)
                        .await;
                }
                Some(_) => {
                    self.raise_alert(
                        server_id,
                        &keyword,
                        "critical",
                        format!("关键端口 {port} 未监听"),
                    )
                    .await;
                }
                None => {
                    let _ = self
                        .ops_alert_mapper
                        .resolve_by_server_message(server_id, &keyword)
                        .await;
                }
            }
        }
        for proc in critical_procs {
            let keyword = format!("关键进程 {proc}");
            match observed_procs.as_ref() {
                Some(procs) if procs.contains(proc) => {
                    let _ = self
                        .ops_alert_mapper
                        .resolve_by_server_message(server_id, &keyword)
                        .await;
                }
                Some(_) => {
                    self.raise_alert(
                        server_id,
                        &keyword,
                        "critical",
                        format!("关键进程 {proc} 消失"),
                    )
                    .await;
                }
                None => {
                    let _ = self
                        .ops_alert_mapper
                        .resolve_by_server_message(server_id, &keyword)
                        .await;
                }
            }
        }
    }

    /// 服务/容器状态监控：本次采样与 `ops_server_service` 基线对比
    /// - 此前 running 的服务/容器停止或消失 → critical「已停止」告警
    /// - 状态变为 failed（systemd failed / 容器 Restarting、Dead、Paused）→ critical「状态异常」告警
    /// - 窗口内状态变更次数达阈值 → warning「状态频繁变更」告警
    /// - 恢复 running 自动 resolve 该服务/容器的全部未恢复告警
    /// 来源不可用时（无 systemd / 无 docker / 无 podman）跳过对应 install_type 的基线对比；
    /// 新发现的服务/容器只入基线不告警
    /// `is_windows` 决定服务段用 systemctl 格式还是 Win32_Service 格式解析（Windows 无 failed 状态）
    async fn check_services(
        &self,
        server_id: &str,
        output: &str,
        flap_config: (i64, u32),
        is_windows: bool,
    ) {
        // 三类来源分别解析；某来源不可用时对应 install_type 的基线行不参与本轮对比
        let mut current: Vec<ObservedService> = Vec::new();
        let mut observed_types: std::collections::HashSet<&str> = std::collections::HashSet::new();
        let direct_services = if is_windows {
            parse_windows_service_section(output)
        } else {
            parse_service_section(output)
        };
        if let Some(mut items) = direct_services {
            observed_types.insert("direct");
            current.append(&mut items);
        }
        if let Some(mut items) = parse_container_section(output, "DOCKER", "__NO_DOCKER__", "docker") {
            observed_types.insert("docker");
            current.append(&mut items);
        }
        if let Some(mut items) = parse_container_section(output, "PODMAN", "__NO_PODMAN__", "podman") {
            observed_types.insert("podman");
            current.append(&mut items);
        }
        if observed_types.is_empty() {
            return;
        }
        let baseline = match self
            .ops_server_service_mapper
            .select_by_server(server_id)
            .await
        {
            Ok(rows) => rows,
            Err(e) => {
                tracing::warn!(server_id, error = %e, "[ops] 查询服务基线失败");
                return;
            }
        };
        let current_map: HashMap<(&str, &str), &ObservedService> = current
            .iter()
            .map(|item| ((item.install_type.as_str(), item.name.as_str()), item))
            .collect();

        // 1. 基线逐个对比（仅本轮观测到的 install_type）
        for svc in &baseline {
            if !observed_types.contains(svc.install_type.as_str()) {
                continue;
            }
            let keyword = baseline_keyword(&svc.install_type, &svc.name);
            match current_map.get(&(svc.install_type.as_str(), svc.name.as_str())) {
                Some(item) if item.status != svc.status => {
                    if let Err(e) = self
                        .ops_server_service_mapper
                        .update_status(&svc.id, &item.status, &item.status_text)
                        .await
                    {
                        tracing::warn!(server_id, error = %e, "[ops] 更新服务状态失败");
                    }
                    self.record_transition(server_id, &keyword, flap_config)
                        .await;
                    match item.status.as_str() {
                        "failed" => {
                            self.raise_alert(
                                server_id,
                                &keyword,
                                "critical",
                                format!("{keyword} 状态异常：failed（此前为 {}）", svc.status),
                            )
                            .await;
                        }
                        "stopped" if svc.status == "running" => {
                            self.raise_alert(
                                server_id,
                                &keyword,
                                "critical",
                                format!("{keyword} 已停止（{}）", item.status_text),
                            )
                            .await;
                        }
                        "stopped" => {
                            // failed → stopped（单元 reset / 容器删除前退出）：视为恢复
                            let _ = self
                                .ops_alert_mapper
                                .resolve_by_server_message(server_id, &keyword)
                                .await;
                        }
                        // running：恢复，解除该服务/容器的停止/异常/频繁变更告警
                        _ => {
                            let _ = self
                                .ops_alert_mapper
                                .resolve_by_server_message(server_id, &keyword)
                                .await;
                        }
                    }
                }
                Some(item) => {
                    let _ = self
                        .ops_server_service_mapper
                        .touch_seen(&svc.id, &item.status_text)
                        .await;
                }
                None => match svc.status.as_str() {
                    // 此前 running，本次未观测到 → 挂掉（服务 unloaded / 容器被删除）
                    "running" => {
                        if let Err(e) = self
                            .ops_server_service_mapper
                            .update_status(&svc.id, "stopped", "已消失")
                            .await
                        {
                            tracing::warn!(server_id, error = %e, "[ops] 更新服务状态失败");
                        }
                        self.record_transition(server_id, &keyword, flap_config)
                            .await;
                        self.raise_alert(
                            server_id,
                            &keyword,
                            "critical",
                            format!("{keyword} 已停止（此前为 running，当前已消失）"),
                        )
                        .await;
                    }
                    // failed 单元被卸载/reset → 视为恢复
                    "failed" => {
                        let _ = self
                            .ops_server_service_mapper
                            .update_status(&svc.id, "stopped", "已消失")
                            .await;
                        let _ = self
                            .ops_alert_mapper
                            .resolve_by_server_message(server_id, &keyword)
                            .await;
                    }
                    // stopped 保持 stopped
                    _ => {}
                },
            }
        }

        // 2. 新发现的服务/容器入基线（不告警）
        let known: std::collections::HashSet<(&str, &str)> = baseline
            .iter()
            .map(|s| (s.install_type.as_str(), s.name.as_str()))
            .collect();
        for item in &current {
            if known.contains(&(item.install_type.as_str(), item.name.as_str())) {
                continue;
            }
            let po = OpsServerServicePo {
                id: uuid::Uuid::new_v4().to_string(),
                server_id: server_id.to_string(),
                name: item.name.clone(),
                install_type: item.install_type.clone(),
                status: item.status.clone(),
                status_text: item.status_text.clone(),
                probe_url: None,
                first_seen_at: None,
                last_seen_at: None,
                last_change_at: None,
                create_time: None,
                update_time: None,
            };
            if let Err(e) = self.ops_server_service_mapper.insert(&po).await {
                tracing::warn!(server_id, service = %item.name, error = %e, "[ops] 写入服务基线失败");
            }
        }
    }

    /// URL 可访问性探测：对绑定了 probe_url 的服务/容器发起 GET 探测（开关 `opsUrlProbeEnabled`，
    /// 超时 `opsUrlProbeTimeoutSec` 秒）——拿到响应且状态码 < 500 → 成功（自动恢复告警）；
    /// 连接错误 / 超时 / 状态码 >= 500 → critical 告警（同关键字去重）
    async fn check_url_probes(&self, server_id: &str) {
        if self.read_u64_config("opsUrlProbeEnabled", 0, 1, 1).await == 0 {
            return;
        }
        let timeout_secs = self.read_u64_config("opsUrlProbeTimeoutSec", 1, 60, 5).await;
        let baseline = match self
            .ops_server_service_mapper
            .select_by_server(server_id)
            .await
        {
            Ok(rows) => rows,
            Err(e) => {
                tracing::warn!(server_id, error = %e, "[ops] 查询服务基线失败");
                return;
            }
        };
        let probes: Vec<(String, String)> = baseline
            .into_iter()
            .filter_map(|svc| match svc.probe_url {
                Some(url) if !url.is_empty() => Some((svc.name, url)),
                _ => None,
            })
            .collect();
        if probes.is_empty() {
            return;
        }
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(timeout_secs))
            .redirect(reqwest::redirect::Policy::limited(5))
            .build()
            .unwrap_or_else(|e| {
                tracing::warn!(server_id, error = %e, "[ops] 构建 URL 探测 HTTP 客户端失败，使用默认客户端");
                reqwest::Client::new()
            });
        for (name, url) in probes {
            let keyword = format!("URL 探测 {name}");
            match client.get(&url).send().await {
                Ok(resp) if resp.status().as_u16() < 500 => {
                    let _ = self
                        .ops_alert_mapper
                        .resolve_by_server_message(server_id, &keyword)
                        .await;
                }
                Ok(resp) => {
                    let reason = format!("返回 HTTP {}", resp.status().as_u16());
                    self.raise_alert(
                        server_id,
                        &keyword,
                        "critical",
                        format!(
                            "{keyword} 不可达：GET {url} {reason}（服务名 {name}，可尝试 systemctl restart {name} 或 docker restart {name}）"
                        ),
                    )
                    .await;
                }
                Err(e) => {
                    let reason = if e.is_timeout() {
                        format!("请求超时（超过 {timeout_secs} 秒）")
                    } else {
                        format!("连接失败：{e}")
                    };
                    tracing::warn!(server_id, service = %name, url = %url, "[ops] URL 探测失败");
                    self.raise_alert(
                        server_id,
                        &keyword,
                        "critical",
                        format!(
                            "{keyword} 不可达：GET {url} {reason}（服务名 {name}，可尝试 systemctl restart {name} 或 docker restart {name}）"
                        ),
                    )
                    .await;
                }
            }
        }
    }

    /// 记录一次服务/容器状态变更；窗口内变更次数达阈值时触发 warning「状态频繁变更」告警
    async fn record_transition(
        &self,
        server_id: &str,
        keyword: &str,
        flap_config: (i64, u32),
    ) {
        let (window_min, flap_count) = flap_config;
        let key = format!("{server_id}:{keyword}");
        let now = Instant::now();
        let count = {
            let mut map = self.service_transitions.lock().await;
            let entries = map.entry(key).or_default();
            entries.retain(|t| now.duration_since(*t) < Duration::from_secs(window_min as u64 * 60));
            entries.push(now);
            entries.len()
        };
        if (count as u32) >= flap_count {
            self.raise_alert(
                server_id,
                keyword,
                "warning",
                format!("{keyword} 状态频繁变更（{window_min} 分钟内变更 {count} 次）"),
            )
            .await;
        }
    }

    /// 通用告警写入：同关键字已有未恢复告警只 touch，否则插入（analyze_status=pending）
    /// 并触发通知；§4.3 联动排查由 OpsAlertAnalyzer 轮询拾取
    async fn raise_alert(
        &self,
        server_id: &str,
        keyword: &str,
        level: &str,
        message: String,
    ) {
        let touched = self
            .ops_alert_mapper
            .touch_unresolved(server_id, keyword)
            .await
            .unwrap_or(0);
        if touched > 0 {
            return;
        }
        let alert = OpsAlertPo {
            id: uuid::Uuid::new_v4().to_string(),
            server_id: server_id.to_string(),
            level: level.to_string(),
            message,
            resolved: 0,
            analyze_status: "pending".to_string(),
            analysis: None,
            analyze_quest_id: None,
            create_time: None,
            update_time: None,
            resolved_at: None,
        };
        if let Err(e) = self.ops_alert_mapper.insert(&alert).await {
            tracing::warn!(server_id, keyword, error = %e, "[ops] 插入告警失败");
        } else {
            self.try_dispatch_alert(&alert.id, server_id, level, keyword, &alert.message);
        }
    }

    /// 采样失败：连续 max_fail_count 次 → 置离线（+ critical 失联告警，仅高级等级）
    async fn on_collect_failure(
        self: &Arc<Self>,
        server_id: &str,
        max_fail_count: u32,
        alerts_enabled: bool,
    ) {
        let count = {
            let mut fail_counts = self.fail_counts.lock().await;
            let count = fail_counts.entry(server_id.to_string()).or_insert(0);
            *count += 1;
            *count
        };
        if count < max_fail_count {
            return;
        }
        if let Err(e) = self
            .ops_server_mapper
            .update_status(server_id, "offline", None)
            .await
        {
            tracing::warn!(server_id, error = %e, "[ops] 置服务器离线失败");
        }
        // 告警链路仅高级运行：低等级只置离线状态，不产生告警与通知
        if !alerts_enabled {
            return;
        }
        let touched = self
            .ops_alert_mapper
            .touch_unresolved(server_id, "主机失联")
            .await
            .unwrap_or(0);
        if touched == 0 {
            let alert = OpsAlertPo {
                id: uuid::Uuid::new_v4().to_string(),
                server_id: server_id.to_string(),
                level: "critical".to_string(),
                message: format!("主机失联，健康检查连续失败 {} 次", max_fail_count),
                resolved: 0,
                analyze_status: "pending".to_string(),
                analysis: None,
                analyze_quest_id: None,
                create_time: None,
                update_time: None,
                resolved_at: None,
            };
            if let Err(e) = self.ops_alert_mapper.insert(&alert).await {
                tracing::warn!(server_id, error = %e, "[ops] 插入失联告警失败");
            } else {
                self.try_dispatch_alert(&alert.id, server_id, "critical", "主机失联", &alert.message);
            }
        }
    }
}

/// 解析合并采样输出：按 `@@XXX@@` 标记分段，各段分别解析
fn parse_collect_output(output: &str) -> Option<MetricSample> {
    let sections = split_sections(output);
    let cpu = sections.get("CPU").and_then(|s| parse_cpu(s))?;
    let (memory, memory_total_mb) = sections
        .get("MEM")
        .and_then(|s| parse_memory(s))?;
    let (disk, disk_total_mb) = sections.get("DISK").and_then(|s| parse_disk(s))?;
    let (net_latency, net_loss) = sections
        .get("PING")
        .map(|s| parse_ping(s))
        .unwrap_or((0.0, 100.0));
    let load_avg = sections
        .get("LOAD")
        .map(|s| parse_loadavg(s))
        .unwrap_or_default();
    let uptime_seconds = sections
        .get("UPTIME")
        .and_then(|s| parse_uptime(s))
        .unwrap_or(0);
    let cpu_cores = sections
        .get("CPUINFO")
        .and_then(|s| parse_cpu_cores(s))
        .unwrap_or(0);
    let (connections, tcp_time_wait) = sections
        .get("CONN")
        .map(|s| parse_connections(s))
        .unwrap_or((0, 0));
    let max_conns = sections
        .get("MAXCONN")
        .and_then(|s| parse_max_conns(s))
        .unwrap_or(0);
    let thread_count = sections
        .get("THREADS")
        .and_then(|s| parse_thread_count(s))
        .unwrap_or(0);
    let max_threads = sections
        .get("MAXTHREADS")
        .and_then(|s| parse_thread_count(s))
        .unwrap_or(0);
    let max_bandwidth = sections
        .get("BW")
        .and_then(|s| parse_max_bandwidth(s))
        .unwrap_or(0.0);
    let mut physical_memory_mb = sections
        .get("PHYSMEM")
        .map(|s| parse_physical_memory(s))
        .unwrap_or(0.0);
    if physical_memory_mb <= 0.0 {
        physical_memory_mb = sections
            .get("DMIRAW")
            .map(|s| parse_dmi_memory(s))
            .unwrap_or(0.0);
    }
    Some(MetricSample {
        cpu,
        memory,
        disk,
        net_in: 0.0,
        net_out: 0.0,
        disk_read: 0.0,
        disk_write: 0.0,
        net_latency,
        net_loss,
        load_avg,
        uptime_seconds,
        cpu_cores,
        memory_total_mb,
        disk_total_mb,
        physical_memory_mb,
        disks_json: sections.get("DISKS").map(|s| parse_disks(s)).unwrap_or_else(|| "[]".into()),
        connections,
        tcp_time_wait,
        max_conns,
        thread_count,
        max_threads,
        max_bandwidth,
        is_windows: false,
        source: "ssh".to_string(),
        raw_output: String::new(),
        command: String::new(),
    })
}

/// 解析 Windows 采样输出（`WINDOWS_COLLECT_SCRIPT`）：分段方式与 [`parse_collect_output`] 相同，
/// 形状一致的段（MEM/DISK/PHYSMEM/UPTIME/CPUINFO/MAXCONN/THREADS/MAXTHREADS/BW/PORTS/PROCS 等）
/// 复用同一批解析函数，形状不同的段改用 Windows 专用解析：
/// CPU（单行百分比）、DISKS（`设备|挂载点|总量MB|使用率`）、CONN（`Total:` / `TimeWait:`）、
/// PING（`Latency:` / `Loss:`）、SVC（`服务名|状态|启动类型`，见 `parse_windows_service_section`）；
/// 网络与磁盘 IO 计数分别由 `sum_windows_net` / `sum_windows_diskio` 汇总。
/// Windows 无 loadavg：`load_avg` 恒为空字符串。
fn parse_collect_output_windows(output: &str) -> Option<MetricSample> {
    let sections = split_sections(output);
    let cpu = sections.get("CPU").and_then(|s| parse_windows_cpu(s))?;
    let (memory, memory_total_mb) = sections
        .get("MEM")
        .and_then(|s| parse_memory(s))?;
    let (disk, disk_total_mb) = sections.get("DISK").and_then(|s| parse_disk(s))?;
    let (net_latency, net_loss) = sections
        .get("PING")
        .map(|s| parse_windows_ping(s))
        .unwrap_or((0.0, 100.0));
    let uptime_seconds = sections
        .get("UPTIME")
        .and_then(|s| parse_uptime(s))
        .unwrap_or(0);
    let cpu_cores = sections
        .get("CPUINFO")
        .and_then(|s| parse_cpu_cores(s))
        .unwrap_or(0);
    let (connections, tcp_time_wait) = sections
        .get("CONN")
        .map(|s| parse_windows_connections(s))
        .unwrap_or((0, 0));
    let max_conns = sections
        .get("MAXCONN")
        .and_then(|s| parse_max_conns(s))
        .unwrap_or(0);
    let thread_count = sections
        .get("THREADS")
        .and_then(|s| parse_thread_count(s))
        .unwrap_or(0);
    let max_threads = sections
        .get("MAXTHREADS")
        .and_then(|s| parse_thread_count(s))
        .unwrap_or(0);
    let max_bandwidth = sections
        .get("BW")
        .and_then(|s| parse_max_bandwidth(s))
        .unwrap_or(0.0);
    // 物理内存条明细直接由 Win32_PhysicalMemory 给出（无 dmidecode，故无 DMIRAW 回退）
    let physical_memory_mb = sections
        .get("PHYSMEM")
        .map(|s| parse_physical_memory(s))
        .unwrap_or(0.0);
    Some(MetricSample {
        cpu,
        memory,
        disk,
        net_in: 0.0,
        net_out: 0.0,
        disk_read: 0.0,
        disk_write: 0.0,
        net_latency,
        net_loss,
        load_avg: String::new(),
        uptime_seconds,
        cpu_cores,
        memory_total_mb,
        disk_total_mb,
        physical_memory_mb,
        disks_json: sections
            .get("DISKS")
            .map(|s| parse_windows_disks(s))
            .unwrap_or_else(|| "[]".into()),
        connections,
        tcp_time_wait,
        max_conns,
        thread_count,
        max_threads,
        max_bandwidth,
        is_windows: true,
        source: "ssh".to_string(),
        raw_output: String::new(),
        command: String::new(),
    })
}

/// 按 `@@KEY@@` 标记把输出切分为段
fn split_sections(output: &str) -> HashMap<String, String> {
    let mut sections = HashMap::new();
    let mut current_key: Option<String> = None;
    let mut current_lines: Vec<&str> = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("@@") && trimmed.ends_with("@@") && trimmed.len() > 4 {
            if let Some(key) = current_key.take() {
                sections.insert(key, current_lines.join("\n"));
            }
            current_key = Some(trimmed.trim_matches('@').to_string());
            current_lines = Vec::new();
        } else if current_key.is_some() {
            current_lines.push(line);
        }
    }
    if let Some(key) = current_key {
        sections.insert(key, current_lines.join("\n"));
    }
    sections
}

/// 解析 `top -bn1 | grep "Cpu(s)"`：取 id（空闲）算使用率
/// 样例：`%Cpu(s):  3.2 us,  1.0 sy,  0.0 ni, 95.5 id,  0.3 wa,  0.0 hi,  0.0 si,  0.0 st`
fn parse_cpu(output: &str) -> Option<f64> {
    let line = output
        .lines()
        .find(|l| l.contains("Cpu(s)") || l.contains("Cpu:"))?;
    let idle = line
        .split(',')
        .map(str::trim)
        .find_map(|part| part.strip_suffix(" id").and_then(|v| v.trim().parse::<f64>().ok()))?;
    Some((100.0 - idle).clamp(0.0, 100.0))
}

/// 解析 Windows `@@CPU@@` 段：PowerShell 输出的单行使用率百分比（`Win32_PerfFormattedData_PerfOS_Processor`
/// 的 `_Total.PercentProcessorTime`，取不到时为 Win32_Processor 的 LoadPercentage 均值）
/// 样例：`7.5`
fn parse_windows_cpu(output: &str) -> Option<f64> {
    let value = output
        .lines()
        .find(|l| !l.trim().is_empty())?
        .trim()
        .parse::<f64>()
        .ok()?;
    Some(value.clamp(0.0, 100.0))
}

/// 解析 `free -m`：Mem 行 used/total，返回 (使用率 %, 总量 MB)
/// 样例：`Mem:           7839        4200        1500         300        2139        3000`
fn parse_memory(output: &str) -> Option<(f64, f64)> {
    let line = output.lines().find(|l| l.trim_start().starts_with("Mem:"))?;
    let cols: Vec<&str> = line.split_whitespace().collect();
    let total: f64 = cols.get(1)?.parse().ok()?;
    let used: f64 = cols.get(2)?.parse().ok()?;
    if total <= 0.0 {
        return None;
    }
    Some(((used / total * 100.0).clamp(0.0, 100.0), total))
}

/// 解析 `df -m /`：根分区 Use% 列与总量列（MB）
/// 样例：`/dev/sda1        51200   45056   3584  88% /`
fn parse_physical_memory(output: &str) -> f64 {
    output.lines().filter_map(|line| {
        let size = line.trim().strip_prefix("Size:")?.trim();
        let mut parts = size.split_whitespace();
        let value: f64 = parts.next()?.parse().ok()?;
        let multiplier = match parts.next()? {
            "MB" => 1.0,
            "GB" => 1024.0,
            "TB" => 1024.0 * 1024.0,
            "kB" => 1.0 / 1024.0,
            _ => return None,
        };
        Some(value * multiplier)
    }).sum()
}

/// SMBIOS Type 17 的 Size（0x0c）/ Extended Size（0x1c），单位 MB。
/// 按格式区长度及双零结尾的字符串区遍历；未知容量或不完整表返回 0，供展示层兜底。
/// 参考 DMTF DSP0134 的 Memory Device 定义，不使用 Type 16 的最大支持容量。
fn parse_dmi_memory(output: &str) -> f64 {
    let Ok(bytes) = output
        .split_whitespace()
        .map(str::parse::<u8>)
        .collect::<Result<Vec<_>, _>>()
    else {
        return 0.0;
    };
    let mut offset = 0;
    let mut total = 0.0;
    while offset < bytes.len() {
        let Some(header) = bytes.get(offset..offset + 4) else {
            return 0.0;
        };
        let kind = header[0];
        let length = header[1] as usize;
        if length < 4 {
            return 0.0;
        }
        let Some(record) = bytes.get(offset..offset + length) else {
            return 0.0;
        };
        let Some(strings_end) = bytes[offset + length..]
            .windows(2)
            .position(|w| w == [0, 0])
        else {
            return 0.0;
        };
        if kind == 17 {
            if length < 0x15 {
                return 0.0;
            }
            let size = u16::from_le_bytes([record[0x0c], record[0x0d]]);
            total += match size {
                0 => 0.0,             // 空插槽
                0xffff => return 0.0, // 未知，不能把已知插槽的小计当成总量
                0x7fff => {
                    let Some(extended) = record.get(0x1c..0x20) else {
                        return 0.0;
                    };
                    let mb = u32::from_le_bytes(extended.try_into().unwrap()) & 0x7fff_ffff;
                    if mb == 0 {
                        return 0.0;
                    }
                    mb as f64
                }
                value if value & 0x8000 != 0 => (value & 0x7fff) as f64 / 1024.0,
                value => value as f64,
            };
        }
        if kind == 127 {
            break;
        }
        offset += length + strings_end + 2;
    }
    total
}

fn parse_disks(output: &str) -> String {
    let mut disks = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for line in output.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 6 || !cols[0].starts_with("/dev/") || !seen.insert(cols[0]) {
            continue;
        }
        if let (Ok(total), Ok(usage)) = (cols[1].parse::<f64>(), cols[4].trim_end_matches('%').parse::<f64>()) {
            disks.push(serde_json::json!({
                "device": cols[0], "mount": cols[5..].join(" "),
                "totalMb": total, "usage": usage.clamp(0.0, 100.0),
            }));
        }
    }
    serde_json::to_string(&disks).unwrap_or_else(|_| "[]".into())
}

/// 解析 Windows `@@DISKS@@` 段（Win32_LogicalDisk 固定磁盘）：每行 `设备|挂载点|总量MB|使用率`，
/// 样例（Windows 11 zh-CN 实测）：
/// ```text
/// C:|C:\|476939|63.9
/// D:|D:\|114472|3.4
/// ```
/// 输出与 `parse_disks` 同一 JSON 形状（device / mount / totalMb / usage），前端无需区分平台
fn parse_windows_disks(output: &str) -> String {
    let mut disks = Vec::new();
    for line in output.lines() {
        let cols: Vec<&str> = line.split('|').collect();
        if cols.len() < 4 {
            continue;
        }
        let (Ok(total), Ok(usage)) = (
            cols[2].trim().parse::<f64>(),
            cols[3].trim().parse::<f64>(),
        ) else {
            continue;
        };
        let device = cols[0].trim();
        // 总量为 0（不可访问/未格式化卷）不展示，避免使用率除零
        if device.is_empty() || total <= 0.0 {
            continue;
        }
        disks.push(serde_json::json!({
            "device": device, "mount": cols[1].trim(),
            "totalMb": total, "usage": usage.clamp(0.0, 100.0),
        }));
    }
    serde_json::to_string(&disks).unwrap_or_else(|_| "[]".into())
}

fn parse_disk(output: &str) -> Option<(f64, f64)> {
    for line in output.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() >= 5 && cols.last() == Some(&"/") {
            let percent = cols[cols.len() - 2]
                .trim_end_matches('%')
                .parse::<f64>()
                .ok()?;
            // 常规行含设备名共 6 列（total 在第 2 列）；长设备名换行后仅 5 列（total 在第 1 列）
            let total_mb: f64 = cols[cols.len() - 5].parse().ok()?;
            return Some((percent, total_mb.max(0.0)));
        }
    }
    None
}

/// 解析 `cat /proc/uptime`：返回系统运行时间（秒）
/// 样例：`1234567.89 987654.32`
fn parse_uptime(output: &str) -> Option<i64> {
    let line = output.lines().find(|l| !l.trim().is_empty())?;
    let first = line.split_whitespace().next()?;
    let secs: f64 = first.parse().ok()?;
    Some(secs as i64)
}

/// 解析 `nproc` 输出：返回 CPU 核心数
/// 样例：`8`
fn parse_cpu_cores(output: &str) -> Option<i64> {
    let line = output.lines().find(|l| !l.trim().is_empty())?;
    line.trim().parse::<i64>().ok()
}

/// 解析 `ulimit -n` 输出：返回服务器配置的最大连接数（软限制文件描述符数）
/// 样例：`65535`
/// 非正数（命令不可用置 0）或解析失败返回 None（上层记 0，不参与占比告警）
fn parse_max_conns(output: &str) -> Option<i64> {
    parse_positive_i64(output)
}

/// 解析线程数 / 内核线程上限输出（`@@THREADS@@` / `@@MAXTHREADS@@` 段）
/// 样例：`4123`、`254936`
/// 非正数（不可用占位 0）或解析失败返回 None（上层记 0，不参与占比告警）
fn parse_thread_count(output: &str) -> Option<i64> {
    parse_positive_i64(output)
}

/// 取首个非空行的正整数；非正数或解析失败返回 None
fn parse_positive_i64(output: &str) -> Option<i64> {
    let line = output.lines().find(|l| !l.trim().is_empty())?;
    let v = line.trim().parse::<i64>().ok()?;
    (v > 0).then_some(v)
}

/// 解析最大带宽输出：up 状态物理网卡的速率（Mb/s），每行 `网卡名 速率`
/// 样例：
/// ```text
/// eth0 1000
/// eth1 10000
/// ```
/// 汇总为 KB/s（Mb/s × 125，即 × 1000 / 8）；无有效速率返回 None（上层记 0）
fn parse_max_bandwidth(output: &str) -> Option<f64> {
    let mut total_kb_s = 0.0f64;
    for line in output.lines() {
        let mut it = line.split_whitespace();
        let _iface = it.next();
        let speed_mbps = it.next().and_then(|s| s.parse::<f64>().ok());
        if let Some(s) = speed_mbps {
            if s > 0.0 {
                total_kb_s += s * 125.0;
            }
        }
    }
    (total_kb_s > 0.0).then_some(total_kb_s)
}

/// 解析 `ss -s` 输出，返回 (总连接数, TIME_WAIT 数)
/// 样例：
/// ```text
/// Total: 185
/// TCP:   120 (estab 50, closed 30, orphaned 0, synrecv 0, timewait 20/0), ports 0
/// ```
/// ss 不可用时返回 (0, 0)
fn parse_connections(output: &str) -> (i64, i64) {
    if output.contains("__NO_SS__") {
        return (0, 0);
    }
    let mut total = 0i64;
    let mut timewait = 0i64;
    // 总连接数：Total: N 行
    for line in output.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Total:") {
            if let Ok(v) = rest.trim().split_whitespace().next().unwrap_or("0").parse::<i64>() {
                total = v;
            }
        }
        // TIME_WAIT：匹配 timewait N 或 TIME-WAIT N
        if trimmed.starts_with("TCP:") || trimmed.contains("timewait") {
            if let Some(tw) = extract_timewait(trimmed) {
                timewait = tw;
            }
        }
    }
    (total, timewait)
}

/// 解析 Windows `@@CONN@@` 段（MSFT_NetTCPConnection 枚举）：返回 (TCP 连接总数, TIME_WAIT 数)
/// 样例（Windows 11 实测）：
/// ```text
/// Total: 196
/// TimeWait: 44
/// ```
/// 来源不可用（段内含 `__NO_SS__` 标记）返回 (0, 0)，与 `parse_connections` 约定一致
fn parse_windows_connections(output: &str) -> (i64, i64) {
    if output.contains("__NO_SS__") {
        return (0, 0);
    }
    let mut total = 0i64;
    let mut time_wait = 0i64;
    for line in output.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let Ok(value) = value.trim().parse::<i64>() else {
            continue;
        };
        match key.trim() {
            "Total" => total = value,
            "TimeWait" => time_wait = value,
            _ => {}
        }
    }
    (total, time_wait)
}

/// 从 ss -s 的 TCP 行中提取 timewait 数量
/// 支持格式：`timewait 20/0`、`TIME-WAIT 20`
fn extract_timewait(line: &str) -> Option<i64> {
    let lower = line.to_lowercase();
    let pos = lower.find("timewait").or_else(|| lower.find("time-wait"))?;
    let rest = &line[pos..];
    let num_str = rest
        .split_whitespace()
        .nth(1)?
        .split('/')
        .next()?;
    num_str.parse::<i64>().ok()
}

/// 解析 `@@PORTS@@` 段：监听中的 TCP 端口集合（`ss -lnt` 的 Local Address 取末段端口）。
/// ss 不可用（段内含 `__NO_SS__` 标记）或段缺失返回 None，上层跳过判定并恢复既有告警
fn parse_ports_section(output: &str) -> Option<HashSet<String>> {
    let sections = split_sections(output);
    let ports = sections.get("PORTS")?;
    if ports.contains("__NO_SS__") {
        return None;
    }
    let mut set = HashSet::new();
    for line in ports.lines() {
        let p = line.trim();
        if !p.is_empty() {
            set.insert(p.to_string());
        }
    }
    Some(set)
}

/// 解析 `@@PROCS@@` 段：运行中的进程名集合（`ps -e -o comm=` 的进程名）。
/// ps 不可用（段内含 `__NO_PS__` 标记）或段缺失返回 None，上层跳过判定并恢复既有告警
fn parse_procs_section(output: &str) -> Option<HashSet<String>> {
    let sections = split_sections(output);
    let procs = sections.get("PROCS")?;
    if procs.contains("__NO_PS__") {
        return None;
    }
    let mut set = HashSet::new();
    for line in procs.lines() {
        let p = line.trim();
        if !p.is_empty() {
            set.insert(p.to_string());
        }
    }
    Some(set)
}

/// 一次采样观测到的服务/容器
#[derive(Debug, Clone, PartialEq)]
struct ObservedService {
    /// 服务名/容器名
    name: String,
    /// 安装类型：direct 直接安装（systemd）/ docker / podman
    install_type: String,
    /// running / failed / stopped
    status: String,
    /// 原始状态文案（active running / Up 2 hours / Exited (0) ...）
    status_text: String,
}

/// 基线告警关键字：direct → 「服务 {name}」，docker/podman → 「容器 {name}」
/// 同一对象三类告警共用，touch/resolve 按 LIKE 匹配
fn baseline_keyword(install_type: &str, name: &str) -> String {
    let label = if install_type == "direct" { "服务" } else { "容器" };
    format!("{label} {name}")
}

/// 解析 `@@SVC@@` 段：`systemctl list-units --type=service --state=running,failed`
/// 每行格式：`unit load active sub description...`
/// 返回 `None` 表示主机无 systemd（段内含 `__NO_SYSTEMD__` 标记）或段缺失
fn parse_service_section(output: &str) -> Option<Vec<ObservedService>> {
    let sections = split_sections(output);
    let svc = sections.get("SVC")?;
    if svc.contains("__NO_SYSTEMD__") {
        return None;
    }
    let mut services = Vec::new();
    for line in svc.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        // unit load active sub [description...]
        if cols.len() < 4 || !cols[0].ends_with(".service") {
            continue;
        }
        let status = if cols[2] == "failed" { "failed" } else { "running" };
        services.push(ObservedService {
            name: cols[0].to_string(),
            install_type: "direct".to_string(),
            status: status.to_string(),
            status_text: format!("{} {}", cols[2], cols[3]),
        });
    }
    Some(services)
}

/// 解析容器段（`@@DOCKER@@` / `@@PODMAN@@`）：`docker|podman ps -a --format '{{.Names}}|{{.Status}}'`
/// 每行格式：`name|Status 文案`，如 `my-app|Up 2 hours`、`old-job|Exited (0) 3 days ago`
/// 返回 `None` 表示对应容器运行时不可用（段内含 `__NO_XXX__` 标记）或段缺失
fn parse_container_section(
    output: &str,
    section_key: &str,
    marker: &str,
    install_type: &str,
) -> Option<Vec<ObservedService>> {
    let sections = split_sections(output);
    let section = sections.get(section_key)?;
    if section.contains(marker) {
        return None;
    }
    let mut containers = Vec::new();
    for line in section.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (name, status_text) = line.split_once('|')?;
        let status_text = status_text.trim();
        // docker 状态文案：Up ... / Exited (...) / Created / Restarting / Paused / Dead
        let status = if status_text.starts_with("Up") {
            "running"
        } else if status_text.starts_with("Restarting")
            || status_text.starts_with("Dead")
            || status_text.starts_with("Paused")
        {
            "failed"
        } else {
            // Exited / Created / 其他未知状态
            "stopped"
        };
        containers.push(ObservedService {
            name: name.trim().to_string(),
            install_type: install_type.to_string(),
            status: status.to_string(),
            status_text: status_text.to_string(),
        });
    }
    Some(containers)
}

/// 解析 Windows `@@SVC@@` 段（`Win32_Service`，含全部 Running 与「自动启动但未运行」的服务）：
/// 每行 `服务名|状态|启动类型`，样例（Windows 11 实测）：
/// ```text
/// Spooler|Running|Auto
/// MapsBroker|Stopped|Auto
/// Intel(R) TPM Provisioning Service|Stopped|Auto
/// ```
/// 状态映射：`Running` 与启动中的 `Start Pending` → running，其余（Stopped/Paused/…）→ stopped；
/// Windows 无 systemd 的 failed 概念，故不产出 failed（自动启动却未运行只会显示 stopped，
/// 由基线的 running → stopped 流转触发「已停止」告警）。
/// 返回 None 表示服务枚举来源不可用（段内含 `__NO_SYSTEMD__` 标记）或段缺失，上层跳过基线对比
fn parse_windows_service_section(output: &str) -> Option<Vec<ObservedService>> {
    let sections = split_sections(output);
    let svc = sections.get("SVC")?;
    if svc.contains("__NO_SYSTEMD__") {
        return None;
    }
    let mut services = Vec::new();
    for line in svc.lines() {
        let cols: Vec<&str> = line.split('|').collect();
        if cols.len() < 2 {
            continue;
        }
        let name = cols[0].trim();
        if name.is_empty() {
            continue;
        }
        let state = cols[1].trim();
        let start_mode = cols.get(2).map(|s| s.trim()).unwrap_or("");
        let status = if state == "Running" || state == "Start Pending" {
            "running"
        } else {
            "stopped"
        };
        services.push(ObservedService {
            name: name.to_string(),
            install_type: "direct".to_string(),
            status: status.to_string(),
            // 原始状态文案与 Linux 版「active running」同列展示（状态 + 启动类型）
            status_text: format!("{state} {start_mode}").trim().to_string(),
        });
    }
    Some(services)
}

/// 汇总 `/proc/net/dev` 全部接口（排除 lo）的收/发字节数
fn sum_net_dev(output: &str) -> (u64, u64) {
    let sections = split_sections(output);
    let net = match sections.get("NET") {
        Some(s) => s.clone(),
        None => output.to_string(),
    };
    let mut rx_total = 0u64;
    let mut tx_total = 0u64;
    for line in net.lines() {
        let Some((iface, rest)) = line.split_once(':') else {
            continue;
        };
        if iface.trim() == "lo" {
            continue;
        }
        let cols: Vec<&str> = rest.split_whitespace().collect();
        if cols.len() >= 9 {
            rx_total += cols[0].parse::<u64>().unwrap_or(0);
            tx_total += cols[8].parse::<u64>().unwrap_or(0);
        }
    }
    (rx_total, tx_total)
}

/// 汇总 Windows `@@NET@@` 段的网卡累计收/发字节数：
/// 每行 `网卡名|收字节|发字节`（`Win32_PerfRawData_Tcpip_NetworkInterface` 的累计计数），
/// 网卡名可能含空格与中文（如 `以太网`、`Realtek PCIe GbE Family Controller`），故取每行最后两列。
/// 段缺失返回 (0, 0)（不回退整段输出：DISKIO/DISKS 段同样含 `|` 分隔数字，混入会串味）
fn sum_windows_net(output: &str) -> (u64, u64) {
    let sections = split_sections(output);
    let Some(net) = sections.get("NET") else {
        return (0, 0);
    };
    let mut rx_total = 0u64;
    let mut tx_total = 0u64;
    for line in net.lines() {
        let cols: Vec<&str> = line.split('|').collect();
        if cols.len() < 3 {
            continue;
        }
        let (Ok(rx), Ok(tx)) = (
            cols[cols.len() - 2].trim().parse::<u64>(),
            cols[cols.len() - 1].trim().parse::<u64>(),
        ) else {
            continue;
        };
        rx_total += rx;
        tx_total += tx;
    }
    (rx_total, tx_total)
}

/// 汇总 `/proc/diskstats` 整块磁盘（排除分区与 loop/ram/dm/sr 等虚拟设备）的读/写扇区数
/// 每行格式：`major minor name reads reads_merged sectors_read time_read writes writes_merged sectors_written ...`
fn sum_diskstats(output: &str) -> (u64, u64) {
    let sections = split_sections(output);
    let diskio = match sections.get("DISKIO") {
        Some(s) => s.clone(),
        None => output.to_string(),
    };
    let mut read_total = 0u64;
    let mut write_total = 0u64;
    for line in diskio.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() >= 10 && is_whole_disk(cols[2]) {
            read_total += cols[5].parse::<u64>().unwrap_or(0);
            write_total += cols[9].parse::<u64>().unwrap_or(0);
        }
    }
    (read_total, write_total)
}

/// 汇总 Windows `@@DISKIO@@` 段的物理磁盘累计读/写字节数：
/// 每行 `磁盘实例名|读字节|写字节`（`Win32_PerfRawData_PerfDisk_PhysicalDisk` 的累计计数），
/// 跳过 `_Total` 实例（其值等于各物理磁盘之和，计入会翻倍）。
/// 段缺失返回 (0, 0)（理由同 `sum_windows_net`）
fn sum_windows_diskio(output: &str) -> (u64, u64) {
    let sections = split_sections(output);
    let Some(diskio) = sections.get("DISKIO") else {
        return (0, 0);
    };
    let mut read_total = 0u64;
    let mut write_total = 0u64;
    for line in diskio.lines() {
        let cols: Vec<&str> = line.split('|').collect();
        if cols.len() < 3 || cols[0].trim().eq_ignore_ascii_case("_total") {
            continue;
        }
        let (Ok(read), Ok(write)) = (
            cols[cols.len() - 2].trim().parse::<u64>(),
            cols[cols.len() - 1].trim().parse::<u64>(),
        ) else {
            continue;
        };
        read_total += read;
        write_total += write;
    }
    (read_total, write_total)
}

/// 判断是否为整块磁盘设备（避免分区与虚拟设备重复计数）：
/// 含 sdX / hdX / vdX / xvdX / nvmeXnY / mmcblkN，排除分区（sda1、nvme0n1p1）与 loop/ram/dm-/sr/md
fn is_whole_disk(name: &str) -> bool {
    if name.starts_with("nvme") || name.starts_with("mmcblk") {
        // nvme0n1 整盘；nvme0n1p1 为分区
        return !name.contains('p')
            || !name[name.rfind('p').unwrap() + 1..]
                .chars()
                .all(|c| c.is_ascii_digit());
    }
    let prefixes = ["sd", "hd", "vd", "xvd"];
    prefixes.iter().any(|p| {
        name.starts_with(p)
            && name[p.len()..]
                .chars()
                .all(|c| c.is_ascii_lowercase())
            && !name[p.len()..].is_empty()
    })
}

/// 解析 `ping -c 3 -W 2 <target> | tail -n 2` 输出，返回 (平均延迟 ms, 丢包率 %)
/// 样例：
/// `3 packets transmitted, 3 received, 0% packet loss, time 2003ms`
/// `rtt min/avg/max/mdev = 0.412/0.487/0.530/0.042 ms`
/// ping 不可用（`__NO_PING__`）或全丢包（无 rtt 行）→ (0.0, 100.0)
fn parse_ping(output: &str) -> (f64, f64) {
    if output.contains("__NO_PING__") {
        return (0.0, 100.0);
    }
    let loss = output
        .lines()
        .find_map(|line| {
            line.split(',')
                .map(str::trim)
                .find(|part| part.ends_with("% packet loss"))
                .and_then(|part| {
                    part.trim_end_matches("% packet loss")
                        .trim()
                        .parse::<f64>()
                        .ok()
                })
        })
        .unwrap_or(100.0);
    let latency = output
        .lines()
        .find(|line| line.contains("rtt") || line.contains("round-trip"))
        .and_then(|line| line.split('=').nth(1))
        .and_then(|v| v.split('/').nth(1))
        .and_then(|avg| avg.trim().parse::<f64>().ok())
        .unwrap_or(0.0);
    (latency, loss)
}

/// 解析 Windows `@@PING@@` 段（`System.Net.NetworkInformation.Ping`，避免解析随系统语言本地化的 ping 文本），
/// 返回 (平均延迟 ms, 丢包率 %)：
/// ```text
/// Latency: 20
/// Loss: 0
/// ```
/// ping 不可用（`__NO_PING__`）或段缺失 → (0.0, 100.0)，与 `parse_ping` 约定一致
fn parse_windows_ping(output: &str) -> (f64, f64) {
    if output.contains("__NO_PING__") {
        return (0.0, 100.0);
    }
    let mut latency = 0.0f64;
    let mut loss = 100.0f64;
    for line in output.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        match key.trim() {
            "Latency" => latency = value.trim().parse().unwrap_or(0.0),
            "Loss" => loss = value.trim().parse().unwrap_or(100.0),
            _ => {}
        }
    }
    (latency.max(0.0), loss.clamp(0.0, 100.0))
}


/// 样例：`0.42 0.58 0.71 1/234 5678` → `0.42, 0.58, 0.71`
fn parse_loadavg(output: &str) -> String {
    let cols: Vec<&str> = output.split_whitespace().collect();
    cols.iter()
        .take(3)
        .copied()
        .collect::<Vec<_>>()
        .join(", ")
}

/// 将 SSH 全量采样与外部资源采样按字段级混合：
/// 外部 Provider 仅覆盖资源类字段，SSH 保持服务/容器/URL 探测相关字段。
fn merge_with_external(ssh: MetricSample, external: MetricSample) -> MetricSample {
    MetricSample {
        // 资源类字段：以 Prometheus 为准
        cpu: external.cpu,
        memory: external.memory,
        disk: external.disk,
        net_in: external.net_in,
        net_out: external.net_out,
        disk_read: external.disk_read,
        disk_write: external.disk_write,
        net_latency: external.net_latency,
        net_loss: external.net_loss,
        load_avg: external.load_avg,
        uptime_seconds: external.uptime_seconds,
        cpu_cores: external.cpu_cores,
        memory_total_mb: external.memory_total_mb,
        disk_total_mb: external.disk_total_mb,
        physical_memory_mb: external.physical_memory_mb,
        disks_json: external.disks_json,
        max_bandwidth: external.max_bandwidth,
        // 服务/连接/线程类字段：SSH 不可替代
        connections: ssh.connections,
        tcp_time_wait: ssh.tcp_time_wait,
        max_conns: ssh.max_conns,
        thread_count: ssh.thread_count,
        max_threads: ssh.max_threads,
        // 元信息：来源标记为外部，原始输出保留 SSH 的用于服务解析
        source: external.source,
        is_windows: ssh.is_windows,
        raw_output: ssh.raw_output,
        command: format!("{} | {}", ssh.command, external.command),
    }
}

#[cfg(test)]
mod tests {
    fn dmi_device(size: u16, extended_mb: u32) -> Vec<u8> {
        let mut record = vec![0; 0x20];
        record[0] = 17;
        record[1] = 0x20;
        record[0x0c..0x0e].copy_from_slice(&size.to_le_bytes());
        record[0x1c..0x20].copy_from_slice(&extended_mb.to_le_bytes());
        record.extend_from_slice(b"DIMM 0\0Vendor\0\0");
        record
    }

    fn dmi_output(bytes: &[u8]) -> String {
        bytes
            .iter()
            .map(u8::to_string)
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn physical_memory_reads_dmi_without_dmidecode() {
        let mut bytes = vec![0; 0x17];
        bytes[0] = 16;
        bytes[1] = 0x17;
        bytes[7..11].copy_from_slice(&u32::MAX.to_le_bytes()); // 最大支持容量不应计入
        bytes.extend_from_slice(&[0, 0]);
        bytes.extend(dmi_device(8192, 0));
        bytes.extend(dmi_device(8192, 0));
        bytes.extend(dmi_device(0, 0));
        bytes.extend_from_slice(&[127, 4, 0, 0, 0, 0]);
        assert_eq!(super::parse_dmi_memory(&dmi_output(&bytes)), 16384.0);
    }

    #[test]
    fn physical_memory_reads_extended_and_kilobyte_sizes() {
        assert_eq!(
            super::parse_dmi_memory(&dmi_output(&dmi_device(0x7fff, 65536))),
            65536.0
        );
        assert_eq!(
            super::parse_dmi_memory(&dmi_output(&dmi_device(0x8100, 0))),
            0.25
        );
    }

    #[test]
    fn physical_memory_rejects_unknown_or_incomplete_dmi() {
        let mut unknown = dmi_device(8192, 0);
        unknown.extend(dmi_device(0xffff, 0));
        assert_eq!(super::parse_dmi_memory(&dmi_output(&unknown)), 0.0);
        let mut truncated = dmi_device(8192, 0);
        truncated.pop();
        for output in [
            dmi_output(&truncated),
            "256".into(),
            "Permission denied".into(),
            String::new(),
        ] {
            assert_eq!(super::parse_dmi_memory(&output), 0.0);
        }
    }

    #[test]
    fn physical_memory_fallback_preserves_detected_memory_total() {
        let output = format!(
            "{}\n@@PHYSMEM@@\n\n@@DMIRAW@@\n{}",
            sample_full_output(),
            dmi_output(&dmi_device(8192, 0))
        );
        let sample = super::parse_collect_output(&output).unwrap();
        assert_eq!(sample.physical_memory_mb, 8192.0);
        assert_eq!(sample.memory_total_mb, 7839.0);
        let preferred = super::parse_collect_output(
            &output.replace("@@PHYSMEM@@\n\n", "@@PHYSMEM@@\nSize: 16 GB\n"),
        )
        .unwrap();
        assert_eq!(preferred.physical_memory_mb, 16384.0);
        let unavailable = super::parse_collect_output(&sample_full_output()).unwrap();
        assert_eq!(unavailable.physical_memory_mb, 0.0);
        assert_eq!(unavailable.memory_total_mb, 7839.0);
    }

    #[test]
    fn physical_memory_uses_installed_modules() {
        assert_eq!(super::parse_physical_memory("Size: 8 GB\nSize: No Module Installed\nSize: 8192 MB\n"), 16384.0);
        assert_eq!(super::parse_physical_memory("Permission denied"), 0.0);
    }

    #[test]
    fn disks_include_separate_mounts_and_exclude_duplicate_devices() {
        let output = "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/sda1 51200 1000 50200 2% /\n/dev/sdb1 102400 51200 51200 50% /data\n/dev/sdb1 102400 51200 51200 50% /duplicate\ntmpfs 1024 0 1024 0% /run\n";
        let disks: serde_json::Value = serde_json::from_str(&super::parse_disks(output)).unwrap();
        assert_eq!(disks.as_array().unwrap().len(), 2);
        assert_eq!(disks[0]["mount"], "/");
        assert_eq!(disks[1]["mount"], "/data");
        assert_eq!(disks[1]["usage"], 50.0);
        assert_eq!(disks[1]["totalMb"], 102400.0);
    }

    use super::*;

    const SAMPLE_TOP_UBUNTU: &str = "%Cpu(s):  4.5 us,  2.0 sy,  0.0 ni, 92.5 id,  0.8 wa,  0.0 hi,  0.2 si,  0.0 st\n";
    const SAMPLE_TOP_CENTOS7: &str = "%Cpu(s):  6.0 us,  3.0 sy,  0.0 ni, 89.0 id,  1.5 wa,  0.0 hi,  0.5 si,  0.0 st\n";

    const SAMPLE_FREE: &str = "              total        used        free      shared  buff/cache   available\n\
         Mem:           7839        6633         150         300        1055         700\n\
         Swap:          2047         100        1947\n";

    const SAMPLE_DF: &str = "Filesystem     1M-blocks   Used Available Use% Mounted on\n\
         /dev/sda1        51200  45056      3584  88% /\n";

    const SAMPLE_NET_DEV: &str = "Inter-|   Receive                                                |  Transmit\n \
         face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n\
         lo: 104857600   102400    0    0    0     0          0         0 104857600   102400    0    0    0     0       0          0\n\
         eth0: 2097152000   2048000    0    0    0     0          0         0 1048576000   1024000    0    0    0     0       0          0\n\
         eth1: 104857600   102400    0    0    0     0          0         0 52428800   51200    0    0    0     0       0          0\n";

    const SAMPLE_LOADAVG: &str = "0.42 0.58 0.71 1/234 5678\n";

    const SAMPLE_UPTIME: &str = "756123.45 654321.00\n";
    const SAMPLE_NPROC: &str = "8\n";
    const SAMPLE_SS: &str = "\
Total: 185 (kernel 0)
TCP:   120 (estab 50, closed 30, orphaned 0, synrecv 0, timewait 20/0), ports 0
\n";
    const SAMPLE_MAXCONN: &str = "65535\n";
    const SAMPLE_THREADS: &str = "4123\n";
    const SAMPLE_MAXTHREADS: &str = "254936\n";
    const SAMPLE_BW: &str = "eth0 1000\neth1 10000\n";

    fn sample_full_output() -> String {
        format!(
            "@@CPU@@\n{}\n@@MEM@@\n{}\n@@DISK@@\n{}\n@@NET@@\n{}\n\
             @@UPTIME@@\n{}\n@@CPUINFO@@\n{}\n@@CONN@@\n{}\n@@MAXCONN@@\n{}\n@@THREADS@@\n{}\n@@MAXTHREADS@@\n{}\n@@BW@@\n{}\n@@LOAD@@\n{}",
            SAMPLE_TOP_UBUNTU, SAMPLE_FREE, SAMPLE_DF, SAMPLE_NET_DEV,
            SAMPLE_UPTIME, SAMPLE_NPROC, SAMPLE_SS, SAMPLE_MAXCONN, SAMPLE_THREADS, SAMPLE_MAXTHREADS, SAMPLE_BW, SAMPLE_LOADAVG
        )
    }

    #[test]
    fn test_parse_cpu() {
        let cpu = parse_cpu(SAMPLE_TOP_UBUNTU).unwrap();
        assert!((cpu - 7.5).abs() < 0.01);
        let cpu = parse_cpu(SAMPLE_TOP_CENTOS7).unwrap();
        assert!((cpu - 11.0).abs() < 0.01);
        assert_eq!(parse_cpu("no cpu line"), None);
    }

    #[test]
    fn test_parse_memory() {
        let (mem, total) = parse_memory(SAMPLE_FREE).unwrap();
        let expected = 6633.0 / 7839.0 * 100.0;
        assert!((mem - expected).abs() < 0.01);
        assert_eq!(total, 7839.0);
        assert_eq!(parse_memory("Mem: 0 0 0"), None);
        assert_eq!(parse_memory("garbage"), None);
    }

    #[test]
    fn test_parse_disk() {
        let (percent, total_mb) = parse_disk(SAMPLE_DF).unwrap();
        assert_eq!(percent, 88.0);
        assert_eq!(total_mb, 51200.0);
        // 长设备名换行的 df 输出（首行无挂载点）不匹配，返回 None
        let wrapped = "Filesystem                       1M-blocks  Used Avail Use% Mounted on\n\
             /dev/mapper/ubuntu--vg-root\n\
                                     51200  45056  3584  88% /\n";
        let (percent, total_mb) = parse_disk(wrapped).unwrap();
        assert_eq!(percent, 88.0);
        assert_eq!(total_mb, 51200.0);
        assert_eq!(parse_disk("Filesystem 1M-blocks Used Avail Use% Mounted on\n"), None);
    }

    #[test]
    fn test_parse_loadavg() {
        assert_eq!(parse_loadavg(SAMPLE_LOADAVG), "0.42, 0.58, 0.71");
        assert_eq!(parse_loadavg(""), "");
    }

    #[test]
    fn test_parse_uptime() {
        assert_eq!(parse_uptime(SAMPLE_UPTIME), Some(756123));
        assert_eq!(parse_uptime(""), None);
        assert_eq!(parse_uptime("invalid"), None);
    }

    #[test]
    fn test_parse_cpu_cores() {
        assert_eq!(parse_cpu_cores(SAMPLE_NPROC), Some(8));
        assert_eq!(parse_cpu_cores("4\n"), Some(4));
        assert_eq!(parse_cpu_cores(""), None);
        assert_eq!(parse_cpu_cores("abc"), None);
    }

    #[test]
    fn test_parse_connections() {
        let (total, tw) = parse_connections(SAMPLE_SS);
        assert_eq!(total, 185);
        assert_eq!(tw, 20);
        // ss 不可用
        assert_eq!(parse_connections("__NO_SS__\n"), (0, 0));
        // 空输出
        assert_eq!(parse_connections(""), (0, 0));
    }

    #[test]
    fn test_parse_max_conns() {
        assert_eq!(parse_max_conns(SAMPLE_MAXCONN), Some(65535));
        assert_eq!(parse_max_conns("1024\n"), Some(1024));
        // 命令不可用占位 0 / 非法输入 → None
        assert_eq!(parse_max_conns("0\n"), None);
        assert_eq!(parse_max_conns(""), None);
        assert_eq!(parse_max_conns("abc"), None);
    }

    #[test]
    fn test_parse_max_bandwidth() {
        // eth0 1000Mb/s + eth1 10000Mb/s = 11000 × 125 = 1375000 KB/s
        assert_eq!(parse_max_bandwidth(SAMPLE_BW), Some(1_375_000.0));
        assert_eq!(parse_max_bandwidth("eth0 1000\n"), Some(125_000.0));
        // 空 / 无有效速率 / 单列行 / 非法 → None（跳过坏行）
        assert_eq!(parse_max_bandwidth(""), None);
        assert_eq!(parse_max_bandwidth("eth0 unknown\n"), None);
        assert_eq!(parse_max_bandwidth("eth0\n"), None);
        assert_eq!(parse_max_bandwidth("eth0 abc\neth1 1000\n"), Some(125_000.0));
        assert_eq!(parse_max_bandwidth("eth0 0\n"), None);
    }

    #[test]
    fn test_parse_thread_count() {
        assert_eq!(parse_thread_count(SAMPLE_THREADS), Some(4123));
        assert_eq!(parse_thread_count(SAMPLE_MAXTHREADS), Some(254936));
        // 不可用占位 0 / 非法输入 → None
        assert_eq!(parse_thread_count("0\n"), None);
        assert_eq!(parse_thread_count(""), None);
        assert_eq!(parse_thread_count("abc"), None);
    }

    #[test]
    fn test_parse_collect_output_new_fields() {
        let sample = parse_collect_output(&sample_full_output()).unwrap();
        assert_eq!(sample.uptime_seconds, 756123);
        assert_eq!(sample.cpu_cores, 8);
        assert_eq!(sample.memory_total_mb, 7839.0);
        assert_eq!(sample.disk_total_mb, 51200.0);
        assert_eq!(sample.connections, 185);
        assert_eq!(sample.tcp_time_wait, 20);
        assert_eq!(sample.max_conns, 65535);
        assert_eq!(sample.thread_count, 4123);
        assert_eq!(sample.max_threads, 254936);
        assert_eq!(sample.max_bandwidth, 1_375_000.0);
    }

    #[test]
    fn test_split_sections() {
        let sections = split_sections(&sample_full_output());
        assert!(sections.get("CPU").unwrap().contains("92.5 id"));
        assert!(sections.get("MEM").unwrap().contains("Mem:"));
        assert!(sections.get("DISK").unwrap().contains("/dev/sda1"));
        assert!(sections.get("NET").unwrap().contains("eth0"));
        assert!(sections.get("LOAD").unwrap().contains("0.42"));
    }

    #[test]
    fn test_parse_collect_output() {
        let sample = parse_collect_output(&sample_full_output()).unwrap();
        assert!((sample.cpu - 7.5).abs() < 0.01);
        assert!((sample.memory - 6633.0 / 7839.0 * 100.0).abs() < 0.01);
        assert_eq!(sample.disk, 88.0);
        assert_eq!(sample.load_avg, "0.42, 0.58, 0.71");
    }

    #[test]
    fn test_parse_collect_output_missing_section() {
        let output = "@@CPU@@\n%Cpu(s):  4.5 us, 92.5 id\n@@MEM@@\nMem: 100 50 50\n";
        assert_eq!(parse_collect_output(output), None);
    }

    #[test]
    fn test_sum_net_dev() {
        let (rx, tx) = sum_net_dev(SAMPLE_NET_DEV);
        // eth0 + eth1（lo 排除）
        assert_eq!(rx, 2097152000 + 104857600);
        assert_eq!(tx, 1048576000 + 52428800);
        // 空输出
        assert_eq!(sum_net_dev(""), (0, 0));
    }

    const SAMPLE_DISKSTATS: &str = "\
   8       0 sda 1000 0 20480 500 2000 0 40960 800 0 300 600 0 0 0 0\n\
   8       1 sda1 900 0 18432 450 1800 0 36864 720 0 250 550 0 0 0 0\n\
   7       0 loop0 100 0 200 10 0 0 0 0 0 10 10 0 0 0 0\n\
 259       0 nvme0n1 5000 0 102400 2000 8000 0 163840 3000 0 1000 1500 0 0 0 0\n\
 259       1 nvme0n1p1 4000 0 81920 1600 7000 0 143360 2500 0 900 1300 0 0 0 0\n";

    const SAMPLE_PING_OK: &str = "\
3 packets transmitted, 3 received, 0% packet loss, time 2003ms\n\
rtt min/avg/max/mdev = 0.412/0.487/0.530/0.042 ms\n";

    const SAMPLE_PING_LOSS: &str =
        "3 packets transmitted, 0 received, 100% packet loss, time 2049ms\n";

    #[test]
    fn test_sum_diskstats() {
        let output = format!("@@DISKIO@@\n{}\n@@LOAD@@\n0.42", SAMPLE_DISKSTATS);
        // 仅整盘 sda + nvme0n1（分区与 loop 排除）
        let (read, write) = sum_diskstats(&output);
        assert_eq!(read, 20480 + 102400);
        assert_eq!(write, 40960 + 163840);
        assert_eq!(sum_diskstats(""), (0, 0));
    }

    #[test]
    fn test_is_whole_disk() {
        assert!(is_whole_disk("sda"));
        assert!(is_whole_disk("vdb"));
        assert!(is_whole_disk("xvda"));
        assert!(is_whole_disk("nvme0n1"));
        assert!(is_whole_disk("mmcblk0"));
        assert!(!is_whole_disk("sda1"));
        assert!(!is_whole_disk("nvme0n1p1"));
        assert!(!is_whole_disk("mmcblk0p2"));
        assert!(!is_whole_disk("loop0"));
        assert!(!is_whole_disk("dm-0"));
        assert!(!is_whole_disk("sr0"));
    }

    #[test]
    fn test_parse_ping() {
        let (latency, loss) = parse_ping(SAMPLE_PING_OK);
        assert!((latency - 0.487).abs() < 0.001);
        assert_eq!(loss, 0.0);
        // 全丢包：无 rtt 行 → 延迟 0、丢包 100
        assert_eq!(parse_ping(SAMPLE_PING_LOSS), (0.0, 100.0));
        // ping 不可用
        assert_eq!(parse_ping("__NO_PING__"), (0.0, 100.0));
        // macOS/BSD 风格 round-trip 行
        let bsd = "3 packets transmitted, 3 packets received, 0.0% packet loss\n\
                   round-trip min/avg/max/stddev = 10.1/20.2/30.3/5.0 ms\n";
        assert_eq!(parse_ping(bsd), (20.2, 0.0));
    }

    #[test]
    fn test_parse_ports_section() {
        let output = "@@PORTS@@\n22\n80\n443\n\n@@LOAD@@\n0.42";
        let ports = parse_ports_section(&output).unwrap();
        assert_eq!(ports.len(), 3);
        assert!(ports.contains("22") && ports.contains("443"));
        assert!(!ports.contains("8080"));
        // ss 不可用 → None
        assert_eq!(parse_ports_section("@@PORTS@@\n__NO_SS__\n"), None);
        // 段缺失 → None
        assert_eq!(parse_ports_section("@@LOAD@@\n0.42"), None);
    }

    #[test]
    fn test_parse_procs_section() {
        let output = "@@PROCS@@\nnginx\nmysqld\nsshd\n\n@@LOAD@@\n0.42";
        let procs = parse_procs_section(&output).unwrap();
        assert_eq!(procs.len(), 3);
        assert!(procs.contains("nginx") && procs.contains("sshd"));
        assert!(!procs.contains("java"));
        // ps 不可用 → None
        assert_eq!(parse_procs_section("@@PROCS@@\n__NO_PS__\n"), None);
    }

    #[test]
    fn test_build_collect_command_sanitized_target() {
        let cmd = build_collect_command("223.5.5.5");
        // 非英文 locale 目标机的 top/free/ping/systemctl 输出会本地化，解析按英文形状匹配：
        // 整条命令必须开头强制 C locale，否则必填段解析失败、连续 3 次后误置离线
        assert!(cmd.starts_with("export LC_ALL=C; "));
        assert!(cmd.contains("@@PING@@"));
        assert!(cmd.contains("ping -c 3 -W 2 223.5.5.5"));
        // loadavg 仍由最后的 cat 决定 exit_code
        assert!(cmd.trim_end().ends_with("cat /proc/loadavg"));
    }

    const SAMPLE_SYSTEMCTL: &str = "\
nginx.service       loaded active running The NGINX HTTP and reverse proxy server\n\
redis-server.service loaded active running Advanced key-value store\n\
myapp.service       loaded failed failed  My application\n";

    fn observed(name: &str, install_type: &str, status: &str, status_text: &str) -> ObservedService {
        ObservedService {
            name: name.to_string(),
            install_type: install_type.to_string(),
            status: status.to_string(),
            status_text: status_text.to_string(),
        }
    }

    #[test]
    fn test_parse_service_section() {
        let output = format!("@@CPU@@\n{}\n@@SVC@@\n{}\n@@LOAD@@\n{}", SAMPLE_TOP_UBUNTU, SAMPLE_SYSTEMCTL, SAMPLE_LOADAVG);
        let services = parse_service_section(&output).unwrap();
        assert_eq!(services.len(), 3);
        assert_eq!(services[0], observed("nginx.service", "direct", "running", "active running"));
        assert_eq!(services[2], observed("myapp.service", "direct", "failed", "failed failed"));
    }

    #[test]
    fn test_parse_service_section_no_systemd() {
        let output = "@@SVC@@\n__NO_SYSTEMD__\n@@LOAD@@\n0.42";
        assert_eq!(parse_service_section(output), None);
        // 段缺失同样跳过
        assert_eq!(parse_service_section("@@CPU@@\nfoo"), None);
    }

    #[test]
    fn test_parse_service_section_empty_and_garbage() {
        // 空段（无匹配单元）→ 空列表而非 None
        let output = "@@SVC@@\n@@LOAD@@\n0.42";
        assert_eq!(parse_service_section(output), Some(vec![]));
        // 非 service 行（如 mount/socket 单元误入）被过滤
        let output = "@@SVC@@\nproc-sys-fs-binfmt_misc.automount loaded active waiting Arbitrary\n@@LOAD@@\n0.42";
        assert_eq!(parse_service_section(output), Some(vec![]));
    }

    const SAMPLE_DOCKER_PS: &str = "\
my-app|Up 2 hours\n\
old-job|Exited (0) 3 days ago\n\
flaky|Restarting (1) 5 seconds ago\n";

    #[test]
    fn test_parse_container_section() {
        let output = format!("@@DOCKER@@\n{}\n@@LOAD@@\n0.42", SAMPLE_DOCKER_PS);
        let containers =
            parse_container_section(&output, "DOCKER", "__NO_DOCKER__", "docker").unwrap();
        assert_eq!(containers.len(), 3);
        assert_eq!(containers[0], observed("my-app", "docker", "running", "Up 2 hours"));
        assert_eq!(containers[1], observed("old-job", "docker", "stopped", "Exited (0) 3 days ago"));
        assert_eq!(containers[2], observed("flaky", "docker", "failed", "Restarting (1) 5 seconds ago"));
    }

    #[test]
    fn test_parse_container_section_unavailable() {
        let output = "@@DOCKER@@\n__NO_DOCKER__\n@@PODMAN@@\n__NO_PODMAN__\n@@LOAD@@\n0.42";
        assert_eq!(parse_container_section(output, "DOCKER", "__NO_DOCKER__", "docker"), None);
        assert_eq!(parse_container_section(output, "PODMAN", "__NO_PODMAN__", "podman"), None);
        // 段缺失同样跳过
        assert_eq!(parse_container_section("@@CPU@@\nfoo", "DOCKER", "__NO_DOCKER__", "docker"), None);
    }

    #[test]
    fn test_baseline_keyword() {
        assert_eq!(baseline_keyword("direct", "nginx.service"), "服务 nginx.service");
        assert_eq!(baseline_keyword("docker", "my-app"), "容器 my-app");
        assert_eq!(baseline_keyword("podman", "my-app"), "容器 my-app");
    }

    #[test]
    fn test_spike_threshold() {
        // 基线 100 KB/s、涨幅 300% → 判定线 400 KB/s（高于下限 50）
        assert_eq!(spike_threshold(100.0, 300.0, 50.0), 400.0);
        // 低基线时绝对下限生效：基线 1 KB/s 也只按 1024 KB/s 判定
        assert_eq!(spike_threshold(1.0, 300.0, 1024.0), 1024.0);
        // 基线与下限均为 0 → 判定线 0，check_spike 中视为不判定
        assert_eq!(spike_threshold(0.0, 300.0, 0.0), 0.0);
    }

    // ================= Windows 指标采集 =================

    /// Windows 采样输出：2026-09-26 在本机（zh-CN Windows 11 企业版 10.0.26200 + PowerShell 5.1）
    /// 按插件同样的机制（`cmd.exe /C` + `raw_arg`）实测抓取，仅把 PORTS/PROCS/SVC 三个长列表截短。
    /// 保留中文网卡名（`以太网`）、含空格与括号的服务名，用于验证 UTF-8 输出与解析；
    /// 会话级用户服务（`*_<会话十六进制>`，如同批抓取到的 `WpnUserService_4fead`）已由采集脚本过滤，故不在固件中
    const SAMPLE_WINDOWS_FULL: &str = "@@CPU@@\n\
         100\n\
         @@MEM@@\n\
         Mem: 16347 12809 3538 0 0 0\n\
         @@DISK@@\n\
         Filesystem 1M-blocks Used Available Use Mounted on\n\
         C: 476939 304588 172351 64% /\n\
         @@DISKS@@\n\
         C:|C:\\|476939|63.9\n\
         D:|D:\\|114472|3.4\n\
         @@PHYSMEM@@\n\
         Size: 8192 MB\n\
         Size: 8192 MB\n\
         @@DMIRAW@@\n\
         @@NET@@\n\
         Realtek PCIe GbE Family Controller|6383595179|3345840859\n\
         @@DISKIO@@\n\
         0 D:|2131553280|944385024\n\
         1 C:|316292688384|324417778688\n\
         _Total|318424241664|325362163712\n\
         @@UPTIME@@\n\
         177484\n\
         @@CPUINFO@@\n\
         4\n\
         @@CONN@@\n\
         Total: 196\n\
         TimeWait: 44\n\
         @@PORTS@@\n\
         135\n\
         139\n\
         445\n\
         4709\n\
         5040\n\
         @@PROCS@@\n\
         AggregatorHost\n\
         chrome\n\
         explorer\n\
         svchost\n\
         @@MAXCONN@@\n\
         0\n\
         @@THREADS@@\n\
         4920\n\
         @@MAXTHREADS@@\n\
         0\n\
         @@BW@@\n\
         4 100\n\
         @@SVC@@\n\
         2285|Stopped|Auto\n\
         Appinfo|Running|Manual\n\
         Intel(R) TPM Provisioning Service|Stopped|Auto\n\
         Spooler|Running|Auto\n\
         Winmgmt|Running|Auto\n\
         @@DOCKER@@\n\
         __NO_DOCKER__\n\
         @@PODMAN@@\n\
         __NO_PODMAN__\n\
         @@PING@@\n\
         Latency: 20\n\
         Loss: 0\n\
         @@LOAD@@\n";

    /// 提取 Linux 命令中的 `@@X@@` 段标记（源码里的字面量形式）
    fn linux_command_markers(command: &str) -> Vec<String> {
        let mut markers = Vec::new();
        let mut rest = command;
        while let Some(start) = rest.find("@@") {
            let after = &rest[start + 2..];
            let Some(end) = after.find("@@") else {
                break;
            };
            markers.push(after[..end].to_string());
            rest = &after[end + 2..];
        }
        markers
    }

    /// 提取 Windows 脚本中的段标记（`Sec 'X' { ... }` 形式，运行时才拼出 `@@X@@`）
    fn windows_command_markers(command: &str) -> Vec<String> {
        let mut markers = Vec::new();
        let mut rest = command;
        while let Some(pos) = rest.find("Sec '") {
            let after = &rest[pos + 5..];
            let Some(end) = after.find('\'') else {
                break;
            };
            markers.push(after[..end].to_string());
            rest = &after[end..];
        }
        markers
    }

    #[test]
    fn test_build_collect_command_windows_shape() {
        let cmd = build_collect_command_windows("223.5.5.5");
        assert!(cmd.starts_with(
            "powershell -NoProfile -NonInteractive -Command \"[Console]::OutputEncoding=[Text.Encoding]::UTF8; "
        ));
        assert!(cmd.ends_with('"'));
        // cmd /C 会做 %VAR% 展开：整条 Windows 命令不得出现百分号（DISK 段的 % 由 [char]37 拼出）
        assert!(!cmd.contains('%'));
        // ping 目标插入单引号字符串内
        assert!(cmd.contains("$p.Send('223.5.5.5',2000)"));
        // 不使用 Windows 上已移除/不存在的工具与路径
        for banned in ["wmic", "dmidecode", "/proc/", "/sys/", "systemctl", "top -bn1", "ss -s"] {
            assert!(!cmd.contains(banned), "Windows 命令不应包含 {banned}");
        }
    }

    #[test]
    fn test_windows_command_sections_match_linux() {
        // 分段名与顺序必须与 Linux 版完全一致（解析器与告警链路按同一套段名工作）
        assert_eq!(
            linux_command_markers(&build_collect_command("223.5.5.5")),
            windows_command_markers(&build_collect_command_windows("223.5.5.5"))
        );
        assert_eq!(
            windows_command_markers(&build_collect_command_windows("223.5.5.5")).last().unwrap(),
            "LOAD"
        );
    }

    #[test]
    fn test_parse_collect_output_windows() {
        let sample = parse_collect_output_windows(SAMPLE_WINDOWS_FULL).unwrap();
        assert_eq!(sample.cpu, 100.0);
        assert!((sample.memory - 12809.0 / 16347.0 * 100.0).abs() < 0.01);
        assert_eq!(sample.memory_total_mb, 16347.0);
        assert_eq!(sample.disk, 64.0);
        assert_eq!(sample.disk_total_mb, 476939.0);
        assert_eq!(sample.net_latency, 20.0);
        assert_eq!(sample.net_loss, 0.0);
        // Windows 无 loadavg
        assert_eq!(sample.load_avg, "");
        assert_eq!(sample.uptime_seconds, 177484);
        assert_eq!(sample.cpu_cores, 4);
        assert_eq!(sample.connections, 196);
        assert_eq!(sample.tcp_time_wait, 44);
        assert_eq!(sample.thread_count, 4920);
        // 无 ulimit -n / threads-max 对应概念：置 0 → 占比告警跳过
        assert_eq!(sample.max_conns, 0);
        assert_eq!(sample.max_threads, 0);
        // 物理内存条：两条 8192 MB（dmidecode 明细由 Win32_PhysicalMemory 等效给出）
        assert_eq!(sample.physical_memory_mb, 16384.0);
        // 接口索引 4 速率 100 Mb/s → 100 × 125 KB/s
        assert_eq!(sample.max_bandwidth, 12500.0);
        // 网络/磁盘计数由独立函数汇总（此处仍为 0，落库前由 collect_server 计算速率）
        assert_eq!(sample.net_in, 0.0);
        assert_eq!(sample.disk_read, 0.0);
        let disks: serde_json::Value = serde_json::from_str(&sample.disks_json).unwrap();
        assert_eq!(disks.as_array().unwrap().len(), 2);
        assert_eq!(disks[0]["device"], "C:");
        assert_eq!(disks[0]["mount"], "C:\\");
        assert_eq!(disks[0]["totalMb"], 476939.0);
        assert_eq!(disks[0]["usage"], 63.9);
        assert_eq!(disks[1]["mount"], "D:\\");
    }

    #[test]
    fn test_parse_collect_output_windows_missing_mandatory_section() {
        // 与 Linux 版同样要求 CPU/MEM/DISK 三段齐全（缺一即判采样失败，不计入指标）
        let output = "@@CPU@@\n7.5\n@@MEM@@\nMem: 16347 12809 3538 0 0 0\n";
        assert_eq!(parse_collect_output_windows(output), None);
        // Linux 解析器放到 Windows 输出上取不到 `Cpu(s)` 行，必然失败（两个平台必须分开解析）
        assert_eq!(parse_collect_output(SAMPLE_WINDOWS_FULL), None);
    }

    #[test]
    fn test_parse_collect_output_windows_sections_unavailable() {
        // 可选段全缺失（服务/端口/进程/连接来源不可用）时仍能产出核心指标，不误报
        let output = "@@CPU@@\n7.5\n@@MEM@@\nMem: 1000 500 500 0 0 0\n\
             @@DISK@@\nFilesystem 1M-blocks Used Available Use Mounted on\nC: 1000 500 500 50% /\n\
             @@DMIRAW@@\n@@THREADS@@\n0\n@@MAXTHREADS@@\n0\n@@MAXCONN@@\n0\n\
             @@CONN@@\n__NO_SS__\n@@PING@@\n__NO_PING__\n@@LOAD@@\n";
        let sample = parse_collect_output_windows(output).unwrap();
        assert_eq!(sample.cpu, 7.5);
        assert_eq!(sample.connections, 0);
        assert_eq!(sample.tcp_time_wait, 0);
        assert_eq!(sample.net_loss, 100.0);
        assert_eq!(sample.physical_memory_mb, 0.0);
        assert_eq!(sample.disks_json, "[]");
        assert_eq!(sample.max_bandwidth, 0.0);
    }

    #[test]
    fn test_parse_windows_cpu() {
        assert_eq!(parse_windows_cpu("100\n"), Some(100.0));
        assert_eq!(parse_windows_cpu("7.5\n"), Some(7.5));
        // 越界值截断到 0..100
        assert_eq!(parse_windows_cpu("120"), Some(100.0));
        assert_eq!(parse_windows_cpu("\n  \n3\n"), Some(3.0));
        assert_eq!(parse_windows_cpu(""), None);
        assert_eq!(parse_windows_cpu("abc"), None);
    }

    #[test]
    fn test_parse_windows_ping() {
        assert_eq!(parse_windows_ping("Latency: 20\nLoss: 0\n"), (20.0, 0.0));
        // 全丢包：三次 Ping 都未 Success → 延迟 0、丢包 100
        assert_eq!(parse_windows_ping("Latency: 0\nLoss: 100\n"), (0.0, 100.0));
        // Ping 类不可用 / 段为空 → 视为不可用（evaluate_alerts 见 __NO_PING__ 跳过网络质量判定）
        assert_eq!(parse_windows_ping("__NO_PING__"), (0.0, 100.0));
        assert_eq!(parse_windows_ping(""), (0.0, 100.0));
        // 只有延迟行（丢包行缺失）时丢包按 100 处理，避免误判为链路正常
        assert_eq!(parse_windows_ping("Latency: 8\n"), (8.0, 100.0));
    }

    #[test]
    fn test_parse_windows_connections() {
        assert_eq!(parse_windows_connections("Total: 196\nTimeWait: 44\n"), (196, 44));
        assert_eq!(parse_windows_connections(""), (0, 0));
        assert_eq!(parse_windows_connections("__NO_SS__\n"), (0, 0));
        // 非数字行跳过
        assert_eq!(parse_windows_connections("Total: abc\nTimeWait: \n"), (0, 0));
    }

    #[test]
    fn test_sum_windows_net() {
        let (rx, tx) = sum_windows_net(SAMPLE_WINDOWS_FULL);
        assert_eq!(rx, 6_383_595_179);
        assert_eq!(tx, 3_345_840_859);
        // 多网卡相加；网卡名含空格与中文也不影响（取每行最后两列）
        let multi = "@@NET@@\n以太网|100|200\nRealtek PCIe GbE Family Controller|1|2\n@@LOAD@@\n";
        assert_eq!(sum_windows_net(multi), (101, 202));
        // 段缺失 / 坏行：返回 0，不回退整段输出（避免把 DISKIO/DISKS 的数字算成网络流量）
        assert_eq!(sum_windows_net("@@DISKIO@@\n0 D:|100|200\n@@LOAD@@\n"), (0, 0));
        assert_eq!(sum_windows_net("@@NET@@\n以太网|abc|def\n@@LOAD@@\n"), (0, 0));
    }

    #[test]
    fn test_sum_windows_diskio_excludes_total() {
        let (read, write) = sum_windows_diskio(SAMPLE_WINDOWS_FULL);
        // 两块物理盘之和正好等于 _Total（若把 _Total 计入则会翻倍）
        assert_eq!(read, 2_131_553_280 + 316_292_688_384);
        assert_eq!(write, 944_385_024 + 324_417_778_688);
        assert_eq!(read, 318_424_241_664);
        assert_eq!(write, 325_362_163_712);
        assert_eq!(sum_windows_diskio(""), (0, 0));
        // 仅 _Total 时不计入
        assert_eq!(sum_windows_diskio("@@DISKIO@@\n_Total|100|200\n@@LOAD@@\n"), (0, 0));
    }

    #[test]
    fn test_parse_windows_disks() {
        let disks: serde_json::Value =
            serde_json::from_str(&parse_windows_disks("@@DISKS@@\nC:|C:\\|476939|63.9\nD:|D:\\|114472|3.4\n")).unwrap();
        assert_eq!(disks.as_array().unwrap().len(), 2);
        assert_eq!(disks[1]["device"], "D:");
        assert_eq!(disks[1]["totalMb"], 114472.0);
        assert_eq!(disks[1]["usage"], 3.4);
        // 使用率越界截断；坏行与总量为 0 的卷跳过
        let disks: serde_json::Value =
            serde_json::from_str(&parse_windows_disks("E:|E:\\|1000|103\nbad-line\nF:|F:\\|0|0\n")).unwrap();
        assert_eq!(disks.as_array().unwrap().len(), 1);
        assert_eq!(disks[0]["usage"], 100.0);
    }

    #[test]
    fn test_parse_windows_service_section() {
        let output = "@@SVC@@\n@@LOAD@@\n";
        assert_eq!(parse_windows_service_section(output), Some(vec![]));
        let services = parse_windows_service_section(SAMPLE_WINDOWS_FULL).unwrap();
        assert_eq!(services.len(), 5);
        assert_eq!(services[0], observed("2285", "direct", "stopped", "Stopped Auto"));
        assert_eq!(services[1], observed("Appinfo", "direct", "running", "Running Manual"));
        // 含空格与括号的服务名原样保留
        assert_eq!(
            services[2],
            observed("Intel(R) TPM Provisioning Service", "direct", "stopped", "Stopped Auto")
        );
        assert_eq!(services[3], observed("Spooler", "direct", "running", "Running Auto"));
        assert_eq!(services[4], observed("Winmgmt", "direct", "running", "Running Auto"));
        // 启动中视为 running，避免重启瞬间误报「已停止」（Start Pending 为 Win32_Service 文档状态值）
        let starting = "@@SVC@@\nSpooler|Start Pending|Auto\n@@LOAD@@\n";
        assert_eq!(
            parse_windows_service_section(starting),
            Some(vec![observed("Spooler", "direct", "running", "Start Pending Auto")])
        );
        // 服务枚举来源不可用 / 段缺失 → None（跳过基线对比，不把基线服务判为消失）
        let unavailable = "@@SVC@@\n__NO_SYSTEMD__\n@@LOAD@@\n";
        assert_eq!(parse_windows_service_section(unavailable), None);
        assert_eq!(parse_windows_service_section("@@CPU@@\n7.5"), None);
    }
}
