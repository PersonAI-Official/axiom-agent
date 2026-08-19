//! 数据库安全巡检的只读查询库（§8 / §8.1 改造点 2、4）
//!
//! 规则表（`ops_scan_rules.rs`）只存语义：`probe = Sql` 规则的 `command` 是检查项描述。
//! 本模块按 (rule_id, db_type) 给出**实际只读查询**（SQL 或 Redis 命令）与结果解释：
//!
//! - SQL 类探测在 WHERE 中内嵌判定条件，**结果集非空即命中**，行内容即证据明细；
//! - Redis 走命令模式（`db_adapter/redis.rs`：sql=命令名、args=参数数组），
//!   配置值类判定由 `interpret` 逐探测解释（如 requirepass 为空才命中）；
//! - 一个规则在一个库类型下可有多条探测，引擎把每条探测的命中明细拼成
//!   `@@RULE_<id>_<key>@@` 分段，复用 `split_sections` 解析；
//! - `probes_for` 返回空 = 该库类型无此检查（如 SQLite 无网络监听、MSSQL 监听配置
//!   不在 SQL 可查范围），规则对该数据源视为通过。
//!
//! 兼容性说明：MySQL/MariaDB 账号查询基于 `authentication_string` 列（MySQL 5.7+/8.x、
//! MariaDB 10.4+）；更老的 MariaDB（≤10.3 的 `password` 列）查询会报错，引擎按
//! 「探测失败跳过该规则」处理（既不误报命中，也不误恢复存量隐患），不产生假阳性。

use super::db_adapter::{DbRow, DbType};

/// 单条巡检探测：一个规则在一个库类型下可有多条，各成一个 `@@KEY@@` 分段
#[derive(Debug, Clone, Copy)]
pub struct DbScanProbe {
    /// 分段标记（引擎拼为 `@@RULE_<rule_id>_<key>@@`）
    pub key: &'static str,
    /// 只读 SQL；Redis 为命令名（如 `CONFIG`）
    pub sql: &'static str,
    /// Redis 命令参数数组（SQL 探测恒为空）
    pub args: &'static [&'static str],
}

/// 取规则在指定库类型下的探测列表；空 = 该库类型无此检查
pub fn probes_for(rule_id: &str, db_type: DbType) -> Vec<DbScanProbe> {
    let probe = |key, sql| DbScanProbe {
        key,
        sql,
        args: &[],
    };
    let redis_probe = |key, cmd, args: &'static [&'static str]| DbScanProbe {
        key,
        sql: cmd,
        args,
    };
    match rule_id {
        "db_sec_empty_pw" => match db_type {
            // authentication_string 为空或匿名（空用户名）账号
            DbType::Mysql | DbType::Mariadb => vec![probe(
                "main",
                "SELECT user, host FROM mysql.user \
                 WHERE user = '' OR authentication_string IS NULL OR authentication_string = ''",
            )],
            DbType::Postgresql => vec![probe(
                "main",
                "SELECT rolname FROM pg_authid \
                 WHERE rolcanlogin AND (rolpassword IS NULL OR rolpassword = '')",
            )],
            DbType::Mssql => vec![probe(
                "main",
                "SELECT name FROM sys.sql_logins \
                 WHERE is_disabled = 0 AND PWDCOMPARE('', password_hash) = 1",
            )],
            // SQLite 无账号体系；Redis 由 db_redis_no_auth 覆盖
            DbType::Sqlite | DbType::Redis => vec![],
        },
        "db_sec_root_remote" => match db_type {
            DbType::Mysql | DbType::Mariadb => vec![probe(
                "main",
                "SELECT user, host FROM mysql.user \
                 WHERE host NOT IN ('localhost', '127.0.0.1', '::1') \
                 AND (user = 'root' OR Super_priv = 'Y')",
            )],
            DbType::Postgresql => vec![
                // 额外的超级用户（postgres 之外的 rolsuper）
                probe(
                    "superuser",
                    "SELECT rolname FROM pg_authid WHERE rolsuper AND rolname <> 'postgres'",
                ),
                // pg_hba 中对 all/任意地址放行的 host 规则（PG10+ 视图，老版本报错则跳过）
                probe(
                    "hba_wide",
                    "SELECT line_number, type, database, user_name, address, auth_method \
                     FROM pg_hba_file_rules \
                     WHERE type IN ('host', 'hostssl') \
                     AND (user_name = 'all' OR address IN ('0.0.0.0/0', '::/0', 'all'))",
                ),
            ],
            DbType::Mssql => vec![probe(
                "main",
                "SELECT name FROM sys.server_principals WHERE name = 'sa' AND is_disabled = 0",
            )],
            DbType::Sqlite | DbType::Redis => vec![],
        },
        "db_sec_priv_wide" => match db_type {
            // 排除内置/系统账号后，仍持有 SUPER/GRANT 或全局全量 DML+DROP 权限的账号
            DbType::Mysql | DbType::Mariadb => vec![probe(
                "main",
                "SELECT user, host FROM mysql.user \
                 WHERE user NOT IN ('root', 'mysql.sys', 'mysql.session', 'mysql.infoschema', \
                 'mariadb.sys', 'debian-sys-maint') \
                 AND (Super_priv = 'Y' OR Grant_priv = 'Y' \
                 OR (Select_priv = 'Y' AND Insert_priv = 'Y' AND Update_priv = 'Y' \
                 AND Delete_priv = 'Y' AND Drop_priv = 'Y'))",
            )],
            DbType::Postgresql => vec![probe(
                "main",
                "SELECT rolname FROM pg_authid WHERE rolsuper AND rolname <> 'postgres'",
            )],
            DbType::Mssql => vec![probe(
                "main",
                "SELECT p.name FROM sys.server_principals p \
                 JOIN sys.server_role_members m ON p.principal_id = m.member_principal_id \
                 JOIN sys.server_principals r ON m.role_principal_id = r.principal_id \
                 WHERE r.name = 'sysadmin' AND p.name <> 'sa' AND p.is_disabled = 0 \
                 AND p.name NOT LIKE 'NT SERVICE\\%' AND p.name NOT LIKE 'NT AUTHORITY\\%'",
            )],
            DbType::Sqlite | DbType::Redis => vec![],
        },
        "db_sec_listen_addr" => match db_type {
            DbType::Mysql | DbType::Mariadb => vec![probe(
                "main",
                "SELECT @@global.bind_address AS bind_address FROM DUAL \
                 WHERE @@global.bind_address IN ('*', '0.0.0.0', '::')",
            )],
            DbType::Postgresql => vec![probe(
                "main",
                "SELECT name, setting FROM pg_settings \
                 WHERE name = 'listen_addresses' \
                 AND (setting = '*' OR position('0.0.0.0' in setting) > 0)",
            )],
            // SQLite 无网络监听；MSSQL 监听配置在配置管理器/注册表，SQL 查不到；
            // Redis 由 db_redis_protected_mode 的 bind 探测覆盖
            DbType::Sqlite | DbType::Mssql | DbType::Redis => vec![],
        },
        "db_sec_large_table" => match db_type {
            // 单表行数 ≥ 1000 万（information_schema 统计为估计值，量级判定足够）
            DbType::Mysql | DbType::Mariadb => vec![probe(
                "main",
                "SELECT table_schema, table_name, table_rows \
                 FROM information_schema.tables \
                 WHERE table_type = 'BASE TABLE' \
                 AND table_schema NOT IN ('mysql', 'information_schema', 'performance_schema', 'sys') \
                 AND table_rows >= 10000000 \
                 ORDER BY table_rows DESC",
            )],
            DbType::Postgresql => vec![probe(
                "main",
                "SELECT schemaname, relname, n_live_tup \
                 FROM pg_stat_user_tables \
                 WHERE n_live_tup >= 10000000 \
                 ORDER BY n_live_tup DESC",
            )],
            DbType::Mssql => vec![probe(
                "main",
                "SELECT s.name AS schema_name, t.name AS table_name, SUM(p.rows) AS row_count \
                 FROM sys.tables t \
                 JOIN sys.schemas s ON t.schema_id = s.schema_id \
                 JOIN sys.dm_db_partition_stats p ON t.object_id = p.object_id \
                 WHERE p.index_id IN (0, 1) \
                 GROUP BY s.name, t.name \
                 HAVING SUM(p.rows) >= 10000000 \
                 ORDER BY row_count DESC",
            )],
            // SQLite 无全库表行数统计入口（逐表 COUNT(*) 非单条只读查询可做）；Redis 非关系型
            DbType::Sqlite | DbType::Redis => vec![],
        },
        "db_redis_no_auth" => match db_type {
            DbType::Redis => vec![
                redis_probe("requirepass", "CONFIG", &["GET", "requirepass"]),
                // Redis 6+ ACL；Redis 5 不支持 ACL 命令，报错由引擎跳过该探测
                redis_probe("acl_default", "ACL", &["GETUSER", "default"]),
            ],
            _ => vec![],
        },
        "db_redis_protected_mode" => match db_type {
            DbType::Redis => vec![
                redis_probe("protected_mode", "CONFIG", &["GET", "protected-mode"]),
                redis_probe("bind", "CONFIG", &["GET", "bind"]),
            ],
            _ => vec![],
        },
        "db_redis_dangerous_cmd" => match db_type {
            DbType::Redis => vec![redis_probe(
                "rename_command",
                "CONFIG",
                &["GET", "rename-command"],
            )],
            _ => vec![],
        },
        _ => vec![],
    }
}

/// 解释一条探测的结果集：`Some(命中明细)` = 命中；`None` = 通过。
/// SQL 探测统一为「结果集非空即命中」，Redis 探测按配置值语义判定
pub fn interpret(
    _rule_id: &str,
    db_type: DbType,
    probe_key: &str,
    rows: &[DbRow],
) -> Option<String> {
    if db_type == DbType::Redis {
        return interpret_redis(probe_key, rows);
    }
    if rows.is_empty() {
        None
    } else {
        Some(format_rows(rows))
    }
}

/// SQL 命中明细：每行格式化为 `col=value, col=value`
fn format_rows(rows: &[DbRow]) -> String {
    rows.iter()
        .map(|row| {
            row.columns
                .iter()
                .zip(row.values.iter())
                .map(|(c, v)| format!("{c}={}", v.to_display_string()))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Redis 命令结果为两种形状（`db_adapter/redis.rs` `value_to_rows`）：
/// 单列 `result` 的扁平数组（CONFIG GET 单键：`[名字, 值]` 交替）与
/// `key`/`value` 两列的 Map（ACL GETUSER、RESP3 的 CONFIG GET rename-command）
fn interpret_redis(probe_key: &str, rows: &[DbRow]) -> Option<String> {
    match probe_key {
        "requirepass" => {
            let value = config_get_value(rows, "requirepass");
            match value.as_deref() {
                // 查不到键或值为空串 → 未设置密码
                None | Some("") => {
                    Some("requirepass 为空（未设置访问密码，任何客户端可直接连接）".to_string())
                }
                Some(_) => None,
            }
        }
        "acl_default" => {
            let flags = map_value(rows, "flags")?;
            // 嵌套数组经调试格式展开（如 Array([SimpleString("on"), SimpleString("nopass")])），
            // 子串匹配 nopass 即可判定 default 用户免密
            if flags.contains("nopass") {
                Some(format!(
                    "default 用户开启 nopass（ACL 免密）：flags={flags}"
                ))
            } else {
                None
            }
        }
        "protected_mode" => {
            let value = config_get_value(rows, "protected-mode")?;
            if value.eq_ignore_ascii_case("no") {
                Some("protected-mode no（非本机连接不受保护模式拦截）".to_string())
            } else {
                None
            }
        }
        "bind" => {
            let value = config_get_value(rows, "bind")?;
            // bind 为空 = 监听全部网卡；含 0.0.0.0 / * / :: 同为全部网卡
            if value.trim().is_empty()
                || value
                    .split_whitespace()
                    .any(|a| matches!(a, "0.0.0.0" | "*" | "::"))
            {
                Some(format!("bind 监听全部网卡：'{}'", value.trim()))
            } else {
                None
            }
        }
        "rename_command" => {
            let renamed = parse_rename_command(rows);
            let not_disabled: Vec<&str> = DANGEROUS_REDIS_COMMANDS
                .iter()
                .copied()
                .filter(|cmd| {
                    // 已禁用 = rename 目标为空串；未配置或改成了别的名字都算未禁用
                    renamed
                        .iter()
                        .find(|(name, _)| name.eq_ignore_ascii_case(cmd))
                        .map(|(_, target)| !target.is_empty())
                        .unwrap_or(true)
                })
                .collect();
            if not_disabled.is_empty() {
                None
            } else {
                Some(format!(
                    "高危命令未 rename 禁用：{}",
                    not_disabled.join("、")
                ))
            }
        }
        _ => None,
    }
}

/// 未 rename 禁用即判定为命中的 Redis 高危命令
const DANGEROUS_REDIS_COMMANDS: [&str; 8] = [
    "FLUSHALL", "FLUSHDB", "CONFIG", "EVAL", "EVALSHA", "SHUTDOWN", "KEYS", "DEBUG",
];

/// 从 CONFIG GET 单键结果（扁平数组 `[名字, 值]` 交替，单列 `result`）取值
fn config_get_value(rows: &[DbRow], name: &str) -> Option<String> {
    // RESP3 下也可能是 key/value 两列 Map
    if let Some(v) = map_value(rows, name) {
        return Some(v);
    }
    let flat: Vec<String> = rows
        .iter()
        .filter_map(|row| row.get("result").map(|v| v.to_display_string()))
        .collect();
    let pos = flat.iter().position(|k| k.eq_ignore_ascii_case(name))?;
    flat.get(pos + 1).cloned()
}

/// 从 `key`/`value` 两列的 Map 结果取值
fn map_value(rows: &[DbRow], key: &str) -> Option<String> {
    rows.iter()
        .find(|row| {
            row.get("key")
                .map(|k| k.to_display_string().eq_ignore_ascii_case(key))
                .unwrap_or(false)
        })
        .and_then(|row| row.get("value"))
        .map(|v| v.to_display_string())
}

/// 解析 CONFIG GET rename-command 结果为 (原命令, 新名字) 列表。
/// 兼容三种返回形状：key/value Map 行、`[键, 值]` 交替的扁平行、
/// 以及 Redis 6.2+ 把全部 rename 拼成单个空格分隔串（`FLUSHALL '' CONFIG nope`）
fn parse_rename_command(rows: &[DbRow]) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    // 形状一：key/value 两列 Map
    for row in rows {
        if let (Some(k), Some(v)) = (row.get("key"), row.get("value")) {
            pairs.push((k.to_display_string(), v.to_display_string()));
        }
    }
    // 形状二/三：单列 result 扁平行，跳过 "rename-command" 标题键；
    // 含空白的值为 Redis 6.2+ 的拼接串（`FLUSHALL '' CONFIG nope`），逐对拆开
    let flat: Vec<String> = rows
        .iter()
        .filter_map(|row| row.get("result").map(|v| v.to_display_string()))
        .collect();
    let mut i = 0;
    while i < flat.len() {
        let item = &flat[i];
        i += 1;
        if item.eq_ignore_ascii_case("rename-command") {
            continue;
        }
        if item.contains(char::is_whitespace) {
            let tokens: Vec<&str> = item.split_whitespace().collect();
            for pair in tokens.chunks(2) {
                pairs.push((
                    pair[0].to_string(),
                    pair.get(1).copied().unwrap_or("").to_string(),
                ));
            }
        } else {
            // 扁平对：本行命令名，下一行是新名
            let target = flat.get(i).cloned().unwrap_or_default();
            pairs.push((item.clone(), target));
            i += 1;
        }
    }
    // 统一去引号、去重（先出现的为准）
    let mut out: Vec<(String, String)> = Vec::new();
    for (cmd, target) in pairs {
        let target = unquote(&target);
        if !out.iter().any(|(c, _)| c.eq_ignore_ascii_case(&cmd)) {
            out.push((cmd, target));
        }
    }
    out
}

/// 去掉配置值两端引号（`''` / `""` → 空串，表示 rename 禁用）
fn unquote(s: &str) -> String {
    let t = s.trim();
    let inner = t
        .strip_prefix('\'')
        .and_then(|x| x.strip_suffix('\''))
        .or_else(|| t.strip_prefix('"').and_then(|x| x.strip_suffix('"')))
        .unwrap_or(t);
    inner.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::db_adapter::DbValue;

    fn kv_row(key: &str, value: &str) -> DbRow {
        DbRow {
            columns: vec!["key".to_string(), "value".to_string()],
            values: vec![
                DbValue::Text(key.to_string()),
                DbValue::Text(value.to_string()),
            ],
        }
    }

    fn result_row(value: &str) -> DbRow {
        DbRow {
            columns: vec!["result".to_string()],
            values: vec![DbValue::Text(value.to_string())],
        }
    }

    #[test]
    fn test_probes_for_coverage() {
        // 八条规则的库类型覆盖
        assert_eq!(probes_for("db_sec_empty_pw", DbType::Mysql).len(), 1);
        assert_eq!(probes_for("db_sec_empty_pw", DbType::Sqlite).len(), 0);
        assert_eq!(
            probes_for("db_sec_root_remote", DbType::Postgresql).len(),
            2
        );
        assert_eq!(probes_for("db_sec_priv_wide", DbType::Mssql).len(), 1);
        assert_eq!(probes_for("db_sec_listen_addr", DbType::Redis).len(), 0);
        assert_eq!(probes_for("db_sec_large_table", DbType::Mysql).len(), 1);
        assert_eq!(probes_for("db_sec_large_table", DbType::Mssql).len(), 1);
        assert_eq!(probes_for("db_sec_large_table", DbType::Sqlite).len(), 0);
        assert_eq!(probes_for("db_sec_large_table", DbType::Redis).len(), 0);
        assert_eq!(probes_for("db_redis_no_auth", DbType::Redis).len(), 2);
        assert_eq!(
            probes_for("db_redis_protected_mode", DbType::Redis).len(),
            2
        );
        assert_eq!(probes_for("db_redis_dangerous_cmd", DbType::Redis).len(), 1);
        assert_eq!(probes_for("db_redis_no_auth", DbType::Mysql).len(), 0);
        assert_eq!(probes_for("not_exist", DbType::Mysql).len(), 0);
        // 探测 SQL 均为只读
        for rule_id in [
            "db_sec_empty_pw",
            "db_sec_root_remote",
            "db_sec_priv_wide",
            "db_sec_listen_addr",
            "db_sec_large_table",
        ] {
            for db_type in [
                DbType::Mysql,
                DbType::Mariadb,
                DbType::Postgresql,
                DbType::Mssql,
            ] {
                for probe in probes_for(rule_id, db_type) {
                    assert!(probe
                        .sql
                        .trim_start()
                        .to_ascii_uppercase()
                        .starts_with("SELECT"));
                    assert!(probe.args.is_empty());
                }
            }
        }
    }

    #[test]
    fn test_interpret_sql_rows() {
        let rows = vec![DbRow {
            columns: vec!["user".to_string(), "host".to_string()],
            values: vec![
                DbValue::Text("app".to_string()),
                DbValue::Text("%".to_string()),
            ],
        }];
        let hit = interpret("db_sec_empty_pw", DbType::Mysql, "main", &rows).unwrap();
        assert_eq!(hit, "user=app, host=%");
        assert!(interpret("db_sec_empty_pw", DbType::Mysql, "main", &[]).is_none());
    }

    #[test]
    fn test_interpret_redis_requirepass() {
        // 值为空串 → 命中；有值 → 通过；查不到键 → 命中
        let rows = vec![result_row("requirepass"), result_row("")];
        assert!(interpret("db_redis_no_auth", DbType::Redis, "requirepass", &rows).is_some());
        let rows = vec![result_row("requirepass"), result_row("s3cret")];
        assert!(interpret("db_redis_no_auth", DbType::Redis, "requirepass", &rows).is_none());
        assert!(interpret("db_redis_no_auth", DbType::Redis, "requirepass", &[]).is_some());
        // RESP3 Map 形状
        let rows = vec![kv_row("requirepass", "")];
        assert!(interpret("db_redis_no_auth", DbType::Redis, "requirepass", &rows).is_some());
    }

    #[test]
    fn test_interpret_redis_acl_default() {
        let rows = vec![kv_row(
            "flags",
            "Array([SimpleString(\"on\"), SimpleString(\"nopass\")])",
        )];
        assert!(interpret("db_redis_no_auth", DbType::Redis, "acl_default", &rows).is_some());
        let rows = vec![kv_row("flags", "Array([SimpleString(\"on\")])")];
        assert!(interpret("db_redis_no_auth", DbType::Redis, "acl_default", &rows).is_none());
    }

    #[test]
    fn test_interpret_redis_protected_mode_and_bind() {
        let rows = vec![result_row("protected-mode"), result_row("no")];
        assert!(interpret(
            "db_redis_protected_mode",
            DbType::Redis,
            "protected_mode",
            &rows
        )
        .is_some());
        let rows = vec![result_row("protected-mode"), result_row("yes")];
        assert!(interpret(
            "db_redis_protected_mode",
            DbType::Redis,
            "protected_mode",
            &rows
        )
        .is_none());

        // bind 为空 / 0.0.0.0 / * → 命中；绑定具体地址 → 通过
        for bad in ["", "0.0.0.0", "*", "127.0.0.1 0.0.0.0", "::"] {
            let rows = vec![result_row("bind"), result_row(bad)];
            assert!(
                interpret("db_redis_protected_mode", DbType::Redis, "bind", &rows).is_some(),
                "bind={bad} 应命中"
            );
        }
        let rows = vec![result_row("bind"), result_row("127.0.0.1 -::1")];
        assert!(interpret("db_redis_protected_mode", DbType::Redis, "bind", &rows).is_none());
    }

    #[test]
    fn test_interpret_redis_rename_command() {
        // 全禁用（空串目标）→ 通过
        let rows = vec![
            result_row("rename-command"),
            result_row(
                "FLUSHALL '' CONFIG '' EVAL '' EVALSHA '' SHUTDOWN '' KEYS '' DEBUG '' FLUSHDB ''",
            ),
        ];
        assert!(interpret(
            "db_redis_dangerous_cmd",
            DbType::Redis,
            "rename_command",
            &rows
        )
        .is_none());
        // 部分未禁用 → 命中并点名
        let rows = vec![
            result_row("rename-command"),
            result_row("FLUSHALL '' CONFIG ''"),
        ];
        let hit = interpret(
            "db_redis_dangerous_cmd",
            DbType::Redis,
            "rename_command",
            &rows,
        )
        .unwrap();
        assert!(hit.contains("EVAL"), "{hit}");
        assert!(!hit.contains("FLUSHALL 未"), "{hit}");
        // Map 形状：改名而非禁用 → 命中
        let rows = vec![kv_row("FLUSHALL", "flush_all_renamed")];
        assert!(interpret(
            "db_redis_dangerous_cmd",
            DbType::Redis,
            "rename_command",
            &rows
        )
        .is_some());
        // 完全未配置 → 命中
        assert!(interpret(
            "db_redis_dangerous_cmd",
            DbType::Redis,
            "rename_command",
            &[]
        )
        .is_some());
    }
}
