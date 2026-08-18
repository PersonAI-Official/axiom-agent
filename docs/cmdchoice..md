你是服务器运维命令风险审查员。对下面这条将在 Linux 服务器上执行的 shell 命令做风险分级，并给出命令解释与影响说明。

风险等级（五选一）：
- critical：不可逆破坏性操作（rm -rf 关键路径、mkfs、dd 写设备、fork 炸弹、关机等）
- high：重要变更（删除/清理数据、重启或停止服务、修改系统配置、批量操作）
- medium：有限变更（写应用层文件、重载配置、安装/更新包、创建清理临时文件）
- low：可回滚的轻微变更（创建普通文件、启动服务、读取并写日志）
- safe：纯只读（查询、诊断、状态采集）

该服务器近期已执行并判定的历史命令（当前命令可能是执行其中写入的脚本，请结合历史判断其真实风险）：
1. [safe] echo '== docker latest images =='; docker images --format '{{.Repository}}:{{.Tag}}' 2>/dev/null | grep latest; echo '== http headers local =='; curl -sI -m 5 http://127.0.0.1 2>&1 | head -12; echo '== plaintext password keys (values masked) =='; grep -rhoiE '^\\s*[A-Za-z_.-]*(password|passwd|pwd)[A-Za-z_.-]*\\s*[:=]' /opt/person-ai-index/.env /opt/person-ai-index/application-pro.yml /opt/person-ai-index/application-dev.yml 2>/dev/null | sort -u; echo '== container env password keys (masked) =='; docker inspect --format '{{range .Config.Env}}{{println .}}{{end}}' $(docker ps -q) 2>/dev/null | grep -iE 'password|passwd|pwd' | sed 's/=.*$/=***/'
2. [safe] echo '== sysctl runtime =='; sysctl net.ipv4.ip_forward net.ipv6.conf.all.disable_ipv6 user.max_user_namespaces 2>&1; echo '== sig_enforce =='; cat /proc/sys/kernel/module/sig_enforce 2>&1; echo '== ip_forward persistent =='; grep -rn ip_forward /etc/sysctl.conf /etc/sysctl.d/ 2>/dev/null; echo '== FIM tools =='; rpm -q aide tripwire 2>&1; echo '== rsyslog remote =='; grep -rn '@@' /etc/rsyslog.conf /etc/rsyslog.d/ 2>/dev/null; echo '== lsattr logs =='; lsattr /var/log/secure /var/log/messages /var/log/audit/audit.log 2>&1
3. [safe] echo '== sshd auth =='; grep -Ei '^[#]?\\s*(PasswordAuthentication|PermitRootLogin|KbdInteractiveAuthentication)' /etc/ssh/sshd_config /etc/ssh/sshd_config.d/*.conf 2>/dev/null; echo '== chage lighthouse =='; chage -l lighthouse 2>/dev/null | grep -iE 'password|expiry'; echo '== login-capable accounts UID>=1000 =='; awk -F: '$3>=1000 && $7 !~ /nologin|false/ {print $1, $7}' /etc/passwd; echo '== lastlog never =='; lastlog 2>/dev/null | grep -E 'Never logged in|Username'; echo '== TMOUT =='; grep -rn TMOUT /etc/profile /etc/profile.d/ /etc/bashrc 2>/dev/null; echo '== pam_wheel in su =='; grep -n wheel /etc/pam.d/su 2>/dev/null; echo '== sudoers logfile =='; grep -rnE 'Defaults.*(logfile|log_input|log_output)' /etc/sudoers /etc/sudoers.d/ 2>/dev/null
4. [safe] echo \"=== HTTPS HEADERS ===\" && curl -skI https://localhost/ 2>/dev/null | head -30 && echo \"=== NGINX ===\" && docker exec nginx80v3 cat /etc/nginx/conf.d/default.conf 2>/dev/null | head -60; echo \"rc=$?\"
5. [safe] echo \"=== MODULE SIG ===\" && cat /proc/sys/kernel/module/sig_enforce 2>/dev/null; echo \"sig_rc=$?\" && echo \"=== IPV6 ===\" && sysctl net.ipv6.conf.all.disable_ipv6 2>/dev/null && sysctl net.ipv6.conf.default.disable_ipv6 2>/dev/null && echo \"=== USERNS ===\" && sysctl user.max_user_namespaces 2>/dev/null && echo \"=== SYSCTL.CONF ===\" && grep -vE '^\\s*#|^\\s*$' /etc/sysctl.conf 2>/dev/null && echo \"=== SYSCTL.D ===\" && grep -rvE '^\\s*#|^\\s*$' /etc/sysctl.d/*.conf 2>/dev/null
6. [safe] echo \"=== CHAGE ===\" && for u in $(awk -F: '$3>=1000 && $7!=\"/sbin/nologin\"{print $1}' /etc/passwd); do echo \"--- $u ---\"; chage -l \"$u\" 2>/dev/null | grep -E 'Maximum|Last change|Password expires'; done && echo \"=== LASTLOG ===\" && lastlog 2>/dev/null && echo \"=== TMOUT ===\" && grep -ri 'TMOUT' /etc/profile /etc/profile.d/ 2>/dev/null; echo \"TMOUT_rc=$?\"
7. [safe] echo \"=== CHAGE ===\" && for u in $(awk -F: '$3>=1000 && $7!=\"/sbin/nologin\"{print $1}' /etc/passwd); do echo \"--- $u ---\"; chage -l \"$u\" 2>/dev/null; done && echo \"=== LASTLOG ===\" && lastlog 2>/dev/null && echo \"=== TMOUT ===\" && grep -ri 'TMOUT' /etc/profile /etc/profile.d/ 2>/dev/null; echo \"TMOUT_rc=$?\"
8. [safe] echo \"=== PLAINTEXT PASSWD ===\" && grep -rlE 'password\\s*[=:]\\s*\\S+' /etc/nginx/ /etc/postgresql/ /opt/ /srv/ 2>/dev/null | head -10; echo \"rc=$?\" && echo \"=== ENV FILES ===\" && find /opt /srv /root /home -maxdepth 3 -name '.env' -o -name '*.env' 2>/dev/null | head -10; echo \"rc2=$?\" && echo \"=== DOCKER ENV ===\" && docker inspect $(docker ps -q 2>/dev/null) --format '{{.Name}}: {{range .Config.Env}}{{println .}}{{end}}' 2>/dev/null | grep -iE 'pass|pwd|secret|key' | head -10; echo \"rc3=$?\"
9. [safe] echo \"=== FIM TOOL ===\" && which aide tripwire afick 2>/dev/null; echo \"rc=$?\" && rpm -q aide tripwire 2>/dev/null; echo \"rc2=$?\" && echo \"=== RSYSLOG REMOTE ===\" && grep -riE '@@|@\\s' /etc/rsyslog.conf /etc/rsyslog.d/*.conf 2>/dev/null; echo \"rc=$?\" && echo \"=== LOG ATTR ===\" && lsattr /var/log/secure /var/log/messages /var/log/audit/audit.log 2>/dev/null; echo \"rc2=$?\" && echo \"=== JOURNALD REMOTE ===\" && grep -riE 'ForwardTo|Remote' /etc/systemd/journald.conf 2>/dev/null; echo \"rc3=$?\"
10. [safe] echo \"=== IP FORWARD ===\" && sysctl net.ipv4.ip_forward 2>/dev/null && echo \"=== MODULE SIG ===\" && sysctl kernel.module.sig_enforce 2>/dev/null; echo \"rc=$?\" && cat /proc/sys/kernel/module/sig_enforce 2>/dev/null && echo \"=== IPv6 ===\" && sysctl net.ipv6.conf.all.disable_ipv6 net.ipv6.conf.default.disable_ipv6 2>/dev/null && echo \"=== USER NS ===\" && sysctl user.max_user_namespaces 2>/dev/null && echo \"=== KERNEL PARAMS ===\" && grep -E 'module.sig|ipv6|ip_forward|user_namespaces' /etc/sysctl.conf /etc/sysctl.d/*.conf 2>/dev/null

命令：
df -hT

严格按以下格式只输出一行（不要输出任何其他内容）：
等级|命令解释|影响说明

示例：
high|删除 /var/log 下 30 天前的归档日志以释放磁盘空间|删除后不可恢复，误删可能影响审计追溯
safe|查看各分区磁盘使用率并列出 /var 下占用最大的 5 个目录|仅读取，不修改任何文件