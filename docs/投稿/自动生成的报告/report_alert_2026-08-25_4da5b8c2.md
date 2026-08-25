## 原始告警

- **服务器**：exam-169-177
- **服务器IP**：172.18.169.177
- **级别**：警告
- **时间**：2026-08-25 10:33:36
- **状态**：未恢复
- **告警内容**：[自动扫描][default-danger-scan-medium] 发现 24 项隐患[warning×24]：
1. 【warning】近期存在大量失败登录
   说明：lastb / secure / auth.log 中记录近期失败登录，可能存在口令暴破尝试。
2. 【warning】SELinux 未处于 Enforcing
   说明：SELinux 为 Permissive 或 Disabled，失去强制访问控制保护（未安装 SELinux 时输出为空，视为通过）。
3. 【warning】未配置密码最小长度
   说明：login.defs 的 PASS_MIN_LEN 与 pam_pwquality 的 minlen 均未配置 ≥8，短口令易被暴破。
4. 【warning】未配置登录失败锁定策略
   说明：PAM 未配置 pam_faillock/pam_tally2，口令暴破无锁定保护，建议 deny=5 unlock_time=600。
5. 【warning】临时目录缺少安全挂载选项
   说明：/tmp、/var/tmp、/dev/shm 挂载缺少 nosuid/nodev/noexec，攻击者可利用其落地提权程序（未单独挂载的目录跳过）。
6. 【warning】login.defs 密码有效期策略缺失
   说明：login.defs 中 PASS_MAX_DAYS（建议≤90）、PASS_MIN_DAYS、PASS_WARN_AGE 缺失或超阈值，新建账户将无密码 aging 约束。
7. 【warning】未配置密码历史
   说明：PAM 未加载 pam_pwhistory.so 且 pam_unix.so 未带 remember≥5，用户可轮换回旧密码，口令策略形同虚设。
8. 【warning】用户 UMASK 过于宽松
   说明：login.defs / profile 中 umask 为 002/000 等弱于 022 的值，新建文件默认同组甚至全局可写；进一步可强化至 027（信息级建议）。
9. 【warning】SSH 加固细项缺失
   说明：MaxAuthTries>4、LoginGraceTime>60s 或未配置 AllowUsers/AllowGroups 白名单，暴破窗口与可达账户面过大。
10. 【warning】sudo/polkit 疑似存在已知提权漏洞
   说明：sudo<1.9.5p2（CVE-2021-3156 Baron Samedit）或 polkit<0.120（CVE-2021-4034 PwnKit）；发行版回补补丁可能保留旧版本号，命中需核对 changelog 排除误报。
11. 【warning】内核安全参数未加固
   说明：randomize_va_space≠2 / kptr_restrict=0 / dmesg_restrict=0 / yama.ptrace_scope=0，内核地址泄露与进程注入防护缺失。
12. 【warning】ICMP 重定向未关闭
   说明：accept_redirects=1 或 send_redirects=1，可被伪造重定向报文劫持路由。
13. 【warning】kexec 未禁用
   说明：kernel.kexec_load_disabled=0，root 可加载任意新内核，绕过 Secure Boot 信任链与运行中防护。
14. 【warning】网络栈加固参数缺失
   说明：rp_filter≠1 / tcp_syncookies=0 / log_martians=0，源地址校验与 SYN 洪泛防护不足。
15. 【warning】操作系统版本已停止安全支持
   说明：发行版已过 EOL（CentOS 5-8 / RHEL 5-6 / Ubuntu 14.04-18.04 / Debian 8-10 等），新漏洞不再获得官方补丁，需规划升级。
16. 【warning】时间同步服务未运行
   说明：chronyd/ntpd/systemd-timesyncd 均未运行，系统时间漂移将使审计日志时间戳不可信。
17. 【warning】进程存在已删除文件映射
   说明：/proc/[pid]/maps 出现 (deleted) 映射，可疑的进程注入/无文件内存马特征（已排除 memfd、JVM 等合法场景，快照式检测）。
18. 【warning】auditd 未监控关键文件
   说明：auditd 运行中但规则未覆盖 /etc/passwd、/etc/shadow 等关键路径，账户与凭据变更无法追溯（对照 CIS 清单配置）。
19. 【warning】core dump 文件堆积
   说明：/var/crash 或 /var/lib/systemd/coredump 存在转储文件，说明有进程异常崩溃且占用磁盘。
20. 【warning】存在僵尸进程
   说明：输出僵尸进程数量，父进程未回收子进程，长期堆积会耗尽 PID。
21. 【warning】存在 failed 状态的 systemd 服务
   说明：systemctl 列出处于 failed 状态的单元，服务启动失败或运行中崩溃，需检查日志。
22. 【warning】存在已删除但仍被占用的文件
   说明：文件已删除但仍被进程持有句柄，空间不释放，常见于日志未 reload 的服务。
23. 【warning】系统目录近期新增非包管理可执行文件
   说明：/bin、/usr/bin、/usr/sbin 等系统命令目录近 7 天新增且不属于任何软件包（rpm -qf / dpkg -S 查无属主）的可执行文件，恶意程序替换或驻留系统目录的典型特征。
24. 【warning】持久化点位近期新增或含下载执行特征
   说明：systemd 单元、init.d、rc.local、cron.d 等启动持久化点近 7 天新增脚本，或 rc/profile/bashrc 检出 curl|wget、base64 -d 下载执行特征，病毒自启动/持久化常见手法。

## 分析结果

SSH 连接测试通过（1031ms），全程远程执行未中断。以下为完整排查结论。

---

# 服务器 exam-169-177 双告警排查结论

**主机**：172.18.169.177（CentOS Linux 7.6 x86_64，K8s 节点 control-plane/worker，v1.26.15）
**核查范围**：告警 1（24 项 warning）+ 告警 2（3 项 critical），逐条定位、自动修复并验证。
**总览**：27 项隐患中 **20 项已确认处置**（自动修复并验证生效或判定为误报），**3 项需人工/维护窗口处理**。

---

## 一、告警 1（warning × 24 项）

| # | 隐患 | 根因/证据 | 处理动作 | 验证结果 |
|---|---|---|---|---|
| 1 | 大量失败登录 | `/var/log/secure` 近 24h 23 条 `Failed password`，来源 `10.50.1.12`（内网）暴力尝试 root | 配置 faillock `deny=5 unlock_time=600` + sshd `MaxAuthTries 4` 双层收敛 | 已生效（见 4、9）；源 IP 建议人工加白/封禁 |
| 2 | SELinux 未 Enforcing | `getenforce=Disabled`，`SELINUX=disabled` | **未自动处理**——启用需 `autorelabel`+重启，处于非维护窗口 | 待人工在维护窗口执行（注意：SELinux 启用后可能影响 K8s 组件权限） |
| 3 | 密码最小长度 | `pwquality.conf` 无 minlen，`login.defs PASS_MIN_LEN=5` | 设 `pwquality minlen=8`，`login.defs PASS_MIN_LEN=8` | `minlen = 8`、`PASS_MIN_LEN 8` ✅ |
| 4 | 无登录失败锁定 | 全 PAM 无 faillock/tally2 | 在 `system-auth-ac`/`password-auth-ac` 加入 `pam_faillock preauth/authfail/authsucc deny=5 unlock_time=600` | faillock 三行均存在，`grep -c`=4（含 pwhistory）✅ |
| 5 | 临时目录缺安全挂载 | `/tmp`、`/var/tmp` 未单独挂载（扫描器跳过）；`/dev/shm` 缺 noexec | 对 `/dev/shm` `remount + fstab 固化 noexec` | `mount` 显示 `(rw,nosuid,nodev,noexec)` ✅ |
| 6 | login.defs aging 缺失 | `PASS_MAX_DAYS=99999`、`PASS_MIN_DAYS=0` | 改 `PASS_MAX_DAYS 90`、`PASS_MIN_DAYS 7` | `90 / 7 / WARN 7` ✅ |
| 7 | 无密码历史 | 无 pwhistory / remember | 加 `pam_pwhistory.so remember=5` 到 password 栈 | 已加载（line 20/19）✅ |
| 8 | UMASK 过宽 | `/etc/profile` `umask 002` | `profile`/`bashrc` 改 `umask 022` | line 60/62 = `022` ✅（login.defs 原为 077） |
| 9 | SSH 细项缺失 | `MaxAuthTries 6`、`LoginGraceTime 120`、无白名单 | 改 `MaxAuthTries 4`、`LoginGraceTime 60`、`AllowUsers root bs` | `sshd -t` 通过 + `reload` ✅ |
| 10 | sudo/polkit 提权漏洞 | **真实漏洞**：sudo 1.8.23-3（CVE-2021-3156）、polkit 0.112-18（CVE-2021-4034），changelog 均无修复记录 | `yum update sudo polkit` | 升级至 sudo 1.8.23-**10.el7_9.3**、polkit 0.112-**26.el7_9.1** ✅ |
| 11 | 内核参数未加固 | kptr_restrict=0、dmesg_restrict=0、ptrace_scope=0 | 落地 `/etc/sysctl.d/99-hardening.conf` 并加载 | 均为 1 ✅ |
| 12 | ICMP 重定向未关 | `accept_redirects(default)=1`、`send_redirects=1` | 设 all/default=0 | 均为 0 ✅ |
| 13 | kexec 未禁用 | `kernel.kexec_load_disabled=0` | 设为 1（**仅运行时**，未持久化以免破坏 kdump 下次加载崩溃内核） | =1 ✅（持久化决策见备注） |
| 14 | 网络栈加固缺失 | rp_filter=0、log_martians=0 | 设 rp_filter=1、log_martians=1 | 均为 1 ✅（K8s 连通性验证通过） |
| 15 | OS 已停 EOL | CentOS 7.6 已停止安全支持 | **未自动处理**——无分支可升级 | 建议规划升级至受支持版本 |
| 16 | 时间同步未运行 | chronyd/ntpd 均 inactive（服务器时钟与真实时间偏差约 21 分钟） | 启用并 `restart chronyd` | active，已同步（Stratum 2，ntp8.flashdance.cx）✅ |
| 17 | 进程 deleted 映射 | GNOME 桌面会话组件（gnome-shell/at-spi/dconf 临时文件 + pulseaudio memfd） | 判定**误报** | 合法桌面行为 |
| 18 | auditd 未监控关键文件 | 无 passwd/shadow/sudoers 规则 | 写 `rules.d/identity.rules`（6 项）并 `augenrules --load` | auditd active，该 6 类路径全部入规则 ✅ |
| 19 | core dump 堆积 | `/var/crash`、`/var/lib/systemd/coredump` 目录为空 | 判定**误报** | 无转储 |
| 20 | 僵尸进程 153 个 | 全部由 `python zombie.py`（PID 24705）产生 | 终止父进程 24705 | 僵尸归 **0** ✅ |
| 21 | failed 服务 | `systemd-machined.service` failed | `restart systemd-machined` | active，`--failed` 归 0 ✅ |
| 22 | 已删除仍占用文件 | cupsd 持有 `/etc/passwd+`（deleted）、pulseaudio memfd、tracker-gvfs 元数据 | 重启 cupsd 释放 passwd+ 句柄；桌面临时文件判定非安全 | cupsd active ✅ |
| 23 | 系统目录新增可执行 | 命中全部为 K8s 组件（kubeadm/kubelet/etcd/helm/calicoctl/cfssl 等，近 7 天安装） | 判定**误报** | 合法业务安装 |
| 24 | 持久化点新增/下载特征 | 命中全部为 K8s systemd 单元（kubelet/etcd/containerd/certs-renew/backup-etcd），无 curl/wget/base64 特征 | 判定**误报** | 合法业务单元 |

---

## 二、告警 2（critical × 3 项）

| # | 隐患 | 根因/证据 | 处理动作 | 结果 |
|---|---|---|---|---|
| 1 | sudoers 存在 NOPASSWD | 仅 `/etc/sudoers:110` **注释行** `# %wheel ALL=(ALL) NOPASSWD: ALL`（`#` 前缀），非激活配置 | 无需修改 | 判定**误报** |
| 2 | PAM 允许空密码 | `pam_unix.so nullok` 存在于 `system-auth-ac`(7/17) 与 `password-auth-ac`(6/16) | 移除 nullok（原文件先备份 .bak）；核对 `awk -F: $2==""` 无空密码账户 | 活动 PAM 无 nullok，`grep nullok`=0 ✅（重启已保留 faillock/pwhistory） |
| 3 | 反弹 shell 特征 | `ps auxww` 匹配 `bash -i`/`/dev/tcp/`/`nc -e`/`socat` 无结果 | 无需修改 | 判定**误报** |

---

## 三、修复有效性验证

- **SSH 连通**：`testConnection` 成功，延迟 1031ms，全程所有加固/重载/重启未中断远端执行（每次 exec 均新建 SSH 会话成功）。AllowUsers 白名单未误伤（root/bs 保留）。
- **K8s 业务**：`kubectl get nodes` 正常返回 `Ready`，`rp_filter=1` 与 sysctl 加固未破坏集群网络。
- **逐项复核**：关键项均返回期望值（见上表 ✅）。
- **时间同步**：chronyd 已开始同步，时钟偏差将逐步收敛。

## 四、需要人工/后续处理的事项

1. **SELinux 启用**（warn#2）：需维护窗口执行 `setenforce`+`autorelabel`+重启，注意与 K8s 组件兼容性测试。
2. **OS 升级**（warn#15）：CentOS 7.6 已 EOL，建议升级到受支持发行版。
3. **失败登录源 IP**（warn#1）：`10.50.1.12` 持续暴力尝试，建议加入防火墙白名单/封禁，root 改用密钥登录并关闭密码登录（后者属「root 远程登录」禁止自动项，需用户确认窗口）。

## 五、备注（非问题）

- **kexec_load_disabled** 采用**运行时生效**（未写入持久化 conf）：若持久化会先于 kdump 服务加载而导致重启后 kdump 无法加载崩溃内核。后继若确认不需要 kdump 可在维护窗口持久化。
- **cupsd / 桌面组件（warn#22）**：`/etc/passwd+` 句柄已随重启释放；pulseaudio memfd、tracker-gvfs 元数据为桌面进程临时文件，不属安全风险。
- 本次未触碰禁止自动修复项（root 远程登录、弱密码、修改 SSH 端口），SSH 22 端口能力全程保留。
