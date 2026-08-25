## 原始告警

- **服务器**：exam-169-177
- **服务器IP**：172.18.169.177
- **级别**：严重
- **时间**：2026-08-25 10:34:58
- **状态**：未恢复
- **告警内容**：[自动扫描][default-danger-scan-high] 发现 3 项隐患[critical×3]：
1. 【critical】sudoers 存在 NOPASSWD 配置
   说明：sudoers 或 sudoers.d 中配置了 NOPASSWD，对应账户可免密提权，易被利用横向移动。
2. 【critical】PAM 配置允许空密码
   说明：/etc/pam.d 中存在 nullok/nullok_secure，空密码账户可直接通过对应服务认证登录。
3. 【critical】检测到反弹 shell 特征
   说明：进程列表出现 bash -i、/dev/tcp/、nc -e、socat EXEC 等反弹 shell 命令特征；快照式检测，建议结合常态化监控。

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
