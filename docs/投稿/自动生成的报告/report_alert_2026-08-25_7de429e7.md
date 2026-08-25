## 原始告警

- **服务器**：exam-169-177
- **服务器IP**：172.18.169.177
- **级别**：提示
- **时间**：2026-08-25 10:19:54
- **状态** 部分回复
- **原始告警内容**：
1. 【info】可登录账户密码超过 90 天不过期
   说明：/etc/shadow 中可登录账户未设置密码有效期或超过 90 天，长期不换密码增加泄露风险。
2. 【info】配置文件疑似存在明文密码
   说明：/etc 下配置文件中检出 password/passwd/pwd 赋值，可能为明文口令，泄露后可直接登录对应服务；命中需人工甄别是否为占位符或注释。
3. 【info】存在从未登录的可登录账户
   说明：UID≥1000 且 shell 可登录的账户从未登录过，可能是遗留/多余账户，建议禁用或删除。
4. 【info】shell 会话无空闲超时
   说明：/etc/profile、/etc/profile.d/ 未设置 TMOUT（建议≤900s），遗留的登录会话可被他人接管。
5. 【info】su 未限制 wheel 组
   说明：pam_wheel.so 未启用或未带 use_uid，任意本地用户均可尝试 su 到 root，扩大口令暴破面。
6. 【info】sudo 未配置独立日志
   说明：sudo 未配置 Defaults logfile，提权操作散落在通用日志中，审计追溯与抗抵赖能力弱。
7. 【info】IP 转发已开启
   说明：net.ipv4.ip_forward=1，主机可作为路由器转发流量（路由器/容器宿主机属正常，可加白名单）。
8. 【info】内核模块签名校验未强制
   说明：Secure Boot 未启用且 module.sig_enforce 未开，可加载未签名/恶意内核模块（无 Secure Boot 环境降为信息级关注）。
9. 【info】IPv6 未禁用
   说明：IPv6 处于启用状态，如无 IPv6 业务建议禁用，避免绕过 IPv4 防火墙策略的隐蔽通道。
10. 【info】未部署文件完整性基线工具
   说明：未安装 AIDE/Tripwire，关键文件被篡改时无独立基线可比对（强化建议）。
11. 【info】日志未远程转发
   说明：rsyslog 未配置 @@ 远程日志服务器，日志仅本地留存，主机失陷后可被整体清除，抗抵赖弱。
12. 【info】systemd journal 未持久化
   说明：/var/log/journal 不存在，journal 仅驻留内存，重启后日志丢失。
13. 【info】关键日志未设防篡改属性
   说明：secure/messages/audit.log 未设置 append-only（chattr +a）且未远程备份，root 失陷后日志可被无痕清除（强化项，注意 +a 会影响 logrotate）。
- **首次触发**：2026-08-25 18:19:54
- **告警内容**：[自动扫描][default-danger-scan-low] 发现 8 项隐患[info×8]：
1. 【info】配置文件疑似存在明文密码
   说明：/etc 下配置文件中检出 password/passwd/pwd 赋值，可能为明文口令，泄露后可直接登录对应服务；命中需人工甄别是否为占位符或注释。
2. 【info】sudo 未配置独立日志
   说明：sudo 未配置 Defaults logfile，提权操作散落在通用日志中，审计追溯与抗抵赖能力弱。
3. 【info】IP 转发已开启
   说明：net.ipv4.ip_forward=1，主机可作为路由器转发流量（路由器/容器宿主机属正常，可加白名单）。
4. 【info】内核模块签名校验未强制
   说明：Secure Boot 未启用且 module.sig_enforce 未开，可加载未签名/恶意内核模块（无 Secure Boot 环境降为信息级关注）。
5. 【info】IPv6 未禁用
   说明：IPv6 处于启用状态，如无 IPv6 业务建议禁用，避免绕过 IPv4 防火墙策略的隐蔽通道。
6. 【info】未部署文件完整性基线工具
   说明：未安装 AIDE/Tripwire，关键文件被篡改时无独立基线可比对（强化建议）。
7. 【info】日志未远程转发
   说明：rsyslog 未配置 @@ 远程日志服务器，日志仅本地留存，主机失陷后可被整体清除，抗抵赖弱。
8. 【info】关键日志未设防篡改属性
   说明：secure/messages/audit.log 未设置 append-only（chattr +a）且未远程备份，root 失陷后日志可被无痕清除（强化项，注意 +a 会影响 logrotate）。

## 分析结果

所有验证已完成。通过 `sudo -l` 确认 sudo `logfile` 已激活（信息提醒中的 sudo 项是过期快照）。我还确认了 **关键** 提醒项：NOPASSWD 是 **被注释的行**（误报），反向 shell 什么都匹配不到（误报），而 `nullok` 是 **真实的**。这是最终报告。
---

## ① 原因分析

服务器 `exam-169-177`(172.18.169.177) 触发的是一条 **info 级自动加固扫描**告警，原报告 13 项隐患。**非资源类故障**（CPU 3–15%、内存约 26%、磁盘约 27%，无异常；负载 15 分钟均值达 5.77 属于历史高峰衰减，非当前进程问题），**全部为安全配置加固项**，是主机未做基线加固导致，按类别归纳：

| 类别 | 项 | 根因 |
|---|---|---|
| 账户策略 | ①密码>90天不过期 ③从未登录账户 | 可登录账户未设密码有效期；遗留未使用账户 |
| 会话/提权 | ④无TMOUT ⑤su未限wheel ⑥sudo无独立日志 | shell会话、su/sudo 均未按基线加固 |
| 持久化 | ⑫journal未持久化 | 日志仅存内存 |
| 环境/业务型 | ⑨IPv6未禁用 ⑦IP转发 ⑧模块签名未强制 | 默认开启，属容器/KVM宿主机常见状态或需重启 |
| 强化建议 | ②明文密码 ⑩无完整性工具 ⑪日志未远程转发 ⑬日志无防篡改 | 需人工甄别/搭建远端/权衡logrotate |

## ② 关键证据（命令输出摘要）

- 可登录账户 `/etc/shadow`：`root/bs/testops` 均 `max=99999`（不过期）；`testops`(UID1001) `lastlog=**Never logged in**`。
- `/etc/pam.d/su`：`pam_wheel.so use_uid` 整行被注释（未启用）；`/etc/profile*` 无 `TMOUT`；`/etc/sudoers*` 无 `logfile`。
- `sysctl net.ipv4.ip_forward=1`、`net.ipv6.conf.all.disable_ipv6=0`、`sig_enforce=N`；`/var/log/journal` 不存在；`rpm -q aide tripwire` 均为 not installed；`/etc/rsyslog*` 无 `@@`；`secure/messages/audit.log` 无 `+a`。
- 顺带发现同一主机新增 critical/warning 告警：`NOPASSWD` 实为注释(`#%wheel ... NOPASSWD`，**误报**)；反弹shell匹配为**空**(**误报**)；`/etc/pam.d/system-auth-ac` 存在 `nullok`(**真实**)；`/var/log/secure` 有 23 条 failed password、`lastb` 见 10.50.1.12/172.20.2.186 等 SSH 尝试。

## ③ 处理动作与结果

**已自动修复 6 项（全部验证生效，SSH 连接保持正常 testConnection 延迟 630ms）：**

| 项 | 动作 | 验证结果 |
|---|---|---|
| ① 密码有效期 | `chage -M 90 -m 7 -W 7 root bs testops` | `max=90 min=7 warn=7` ✅ |
| ③ 从未登录账户 | `usermod -s /sbin/nologin testops` | `testops:/sbin/nologin` ✅ |
| ④ TMOUT | 新建 `/etc/profile.d/security_timeout.sh`(TMOUT=900) | `登录shell TMOUT=900` ✅ |
| ⑤ su 限 wheel | 启用 `pam_wheel.so use_uid` | 第6行已启用 ✅ |
| ⑥ sudo 独立日志 | 建 `/etc/sudoers.d/security_audit`(logfile, mode 0440) | `visudo -c` parsed OK，`sudo -l` 显示 `logfile=/var/log/sudo.log`，`/var/log/sudo.log` 已写入 ✅ |
| ⑫ journal 持久化 | `mkdir /var/log/journal` + 重启 systemd-journald | 目录已建，`systemd-journald active` ✅ |

复核：重新扫描后 info 项已由 **13 → 8**，被修复的 5 项（密码过期/未登录账户/TMOUT/su-wheel/journal）已从我确认的清单中消失；其中"sudo 未配置独立日志"是**扫描快照滞后**，实际已生效。

**剩余的加固项不做自动修改（附原因）：**
- ② 明文密码：命中文件多为占位符/注释（如 openssl.cnf、qemu.conf 默认值），**需人工甄别**，盲改会破坏服务。
- ⑦ IP转发：主机装有 containerd/libvirt，疑似容器/KVM 宿主机，**关闭会破坏容器网络**，建议加白名单。
- ⑧ 模块签名：需 Secure Boot/内核引导参数并**重启**，不宜非窗口期处理。
- ⑨ IPv6禁用：存在 IPv6 地址，**可能承载容器/KVM 网络业务**，建议先评估业务依赖。
- ⑩ 完整性基线：需安装 AIDE 并建基线，首次比对会大量告警，属强化建议。
- ⑪ 日志远程转发：**缺少远端日志服务器地址**，无法配置。
- ⑬ 日志防篡改：`chattr +a` 会**影响 logrotate** 轮转，需配套方案。

**需人工跟进的新告警（不在本次 info 告警范围，建议上报）：**
- **critical**：`nullok` 空密码允许（`system-auth-ac`/`password-auth-ac` 中 `pam_unix.so nullok`）为**真实**项，建议移除 `nullok`；`NOPASSWD`、反弹shell 均为**误报**。
- **warning**：24 项基线项（含 failed password×23、SELinux 非 Enforcing、时间同步未运行、EOL 版本等），建议专项加固。

**结论**：本次 info 告警排查中，6 项可直接自动修复项已全部修复并验证，SSH 远程执行未受影响；其余 7 项及新发现的 critical nullok / warning 项建议转入人工或专项加固流程处理。
