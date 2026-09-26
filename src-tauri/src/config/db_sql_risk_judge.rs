//! 数据库 SQL 风险判定器（五级风险分级，纯本地关键字 + 首语句解析）
//!
//! 对应设计文档: `docs/服务器运维智能体设计文档/02-数据库设计.md` §3.6.3 / `03-后端模块设计.md` §4.12 / §4.12b
//!
//! 与 `OpsCommandRiskJudge`（依赖 low 档模型）不同，SQL 风险判定走纯本地规则，
//! 不引入 sqlparser crate：
//! - 关系型 SQL：关键字 + 首语句解析，输出 `sql_type` 与五级风险等级
//! - Redis：命令关键字分级（`sql_type = redis_command`），
//!   FLUSHALL/FLUSHDB/CONFIG SET/SHUTDOWN/SLAVEOF/REPLICAOF/EVAL 等按 critical
//! - 多语句（`;` 分隔多条）识别并整体提升风险（设计 §7.3 禁止多语句串行执行）
//!
//! 词法层面跳过引号字符串与注释，避免把字符串内容误判为危险关键字。
//!
//! 「是否需确认」判定结合两个 system_config 键（§3.5）：
//! - `opsDbConfirmLevel`：确认等级阈值（auto/safe/low/medium/high/critical），
//!   作用于 LLM 工具路径（`db_needs_confirm`）与 SQL 控制台手动执行
//! - `opsDbReadOnlyEnabled`：SQL 控制台只读模式，开启后控制台手动执行的非 select 一律需确认；
//!   只管 `commands/datasource.rs` 手动执行路径，不参与 LLM 工具路径的确认判定

use crate::config::ops_command_risk_judge::{
    self, LEVEL_CRITICAL, LEVEL_HIGH, LEVEL_LOW, LEVEL_MEDIUM, LEVEL_SAFE,
};

// ─── SQL 类型 ────────────────────────────────────────────────

pub const SQL_TYPE_SELECT: &str = "select";
pub const SQL_TYPE_INSERT: &str = "insert";
pub const SQL_TYPE_UPDATE: &str = "update";
pub const SQL_TYPE_DELETE: &str = "delete";
pub const SQL_TYPE_DDL: &str = "ddl";
pub const SQL_TYPE_OTHER: &str = "other";
/// Redis 走命令模式而非 SQL（§4.2），执行记录统一记为该类型
pub const SQL_TYPE_REDIS_COMMAND: &str = "redis_command";

// ─── system_config 键与默认值（§3.5） ────────────────────────

/// SQL 执行确认等级阈值配置键
pub const CONFIRM_LEVEL_CONFIG_KEY: &str = "opsDbConfirmLevel";
/// 只读模式开关配置键
pub const READ_ONLY_CONFIG_KEY: &str = "opsDbReadOnlyEnabled";
/// 确认等级阈值默认值
pub const DEFAULT_CONFIRM_LEVEL: &str = LEVEL_MEDIUM;
/// 只读模式默认值
pub const DEFAULT_READ_ONLY_ENABLED: bool = true;

/// 危险关键字：出现于语句任意位置（引号/注释之外）即整体提升为 critical
const CRITICAL_KEYWORDS: &[&str] = &["LOAD_FILE", "OUTFILE", "DUMPFILE", "XP_CMDSHELL"];

/// Redis 高危命令：清空 / 关闭 / 主从变更 / 任意脚本执行，一律 critical（§4.2）
const REDIS_CRITICAL_COMMANDS: &[&str] = &[
    "FLUSHALL",
    "FLUSHDB",
    "SHUTDOWN",
    "SLAVEOF",
    "REPLICAOF",
    "EVAL",
    "EVALSHA",
    "DEBUG",
    "FAILOVER",
    "RESET",
    "MIGRATE",
    "SWAPDB",
];

/// Redis 只读命令：safe
const REDIS_READONLY_COMMANDS: &[&str] = &[
    "GET",
    "MGET",
    "GETRANGE",
    "STRLEN",
    "EXISTS",
    "TTL",
    "PTTL",
    "TYPE",
    "SCAN",
    "SSCAN",
    "HSCAN",
    "ZSCAN",
    "HGET",
    "HMGET",
    "HGETALL",
    "HKEYS",
    "HVALS",
    "HLEN",
    "HSTRLEN",
    "HRANDFIELD",
    "LRANGE",
    "LINDEX",
    "LLEN",
    "LPOS",
    "SMEMBERS",
    "SISMEMBER",
    "SMISMEMBER",
    "SCARD",
    "SRANDMEMBER",
    "ZRANGE",
    "ZRANGEBYSCORE",
    "ZRANGEBYLEX",
    "ZREVRANGE",
    "ZCARD",
    "ZSCORE",
    "ZMSCORE",
    "ZCOUNT",
    "ZLEXCOUNT",
    "ZRANK",
    "ZREVRANK",
    "GETBIT",
    "BITCOUNT",
    "BITPOS",
    "BITFIELD_RO",
    "GEOHASH",
    "GEOPOS",
    "GEODIST",
    "GEOSEARCH",
    "DBSIZE",
    "INFO",
    "PING",
    "ECHO",
    "TIME",
    "LASTSAVE",
    "RANDOMKEY",
    "OBJECT",
    "COMMAND",
    "TOUCH",
    "PFCOUNT",
    "XRANGE",
    "XREVRANGE",
    "XLEN",
    "XINFO",
    "XPENDING",
];

/// Redis 写命令：medium（SET/DEL 等常规键值变更）
const REDIS_WRITE_COMMANDS: &[&str] = &[
    "SET",
    "SETNX",
    "SETEX",
    "PSETEX",
    "MSET",
    "MSETNX",
    "GETSET",
    "GETDEL",
    "GETEX",
    "APPEND",
    "SETRANGE",
    "INCR",
    "DECR",
    "INCRBY",
    "DECRBY",
    "INCRBYFLOAT",
    "HSET",
    "HSETNX",
    "HDEL",
    "HINCRBY",
    "HINCRBYFLOAT",
    "LPUSH",
    "RPUSH",
    "LPUSHX",
    "RPUSHX",
    "LPOP",
    "RPOP",
    "LSET",
    "LINSERT",
    "LREM",
    "LTRIM",
    "RPOPLPUSH",
    "LMOVE",
    "BLMOVE",
    "BLPOP",
    "BRPOP",
    "SADD",
    "SREM",
    "SPOP",
    "SMOVE",
    "SDIFFSTORE",
    "SINTERSTORE",
    "SUNIONSTORE",
    "ZADD",
    "ZREM",
    "ZINCRBY",
    "ZPOPMIN",
    "ZPOPMAX",
    "BZPOPMIN",
    "BZPOPMAX",
    "ZREMRANGEBYRANK",
    "ZREMRANGEBYSCORE",
    "ZREMRANGEBYLEX",
    "ZDIFFSTORE",
    "ZINTERSTORE",
    "ZUNIONSTORE",
    "DEL",
    "UNLINK",
    "EXPIRE",
    "PEXPIRE",
    "EXPIREAT",
    "PEXPIREAT",
    "PERSIST",
    "RENAME",
    "RENAMENX",
    "MOVE",
    "COPY",
    "SELECT",
    "SETBIT",
    "BITFIELD",
    "BITOP",
    "GEOADD",
    "PFADD",
    "PFMERGE",
    "XADD",
    "XDEL",
    "XTRIM",
    "XGROUP",
    "XSETID",
    "XACK",
    "PUBLISH",
    "SUBSCRIBE",
    "PSUBSCRIBE",
    "SSUBSCRIBE",
    "SAVE",
    "BGSAVE",
    "BGREWRITEAOF",
    "RESTORE",
];

/// SQL 风险判定结论（sql_type + 五级风险 + 多语句标记，供确认判定与审计记录使用）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DbSqlVerdict {
    /// select / insert / update / delete / ddl / other / redis_command
    pub sql_type: String,
    /// safe / low / medium / high / critical
    pub level: String,
    /// 是否为多语句（`;` 分隔多条）；多语句的 sql_type 取首语句类型
    pub multi_statement: bool,
    /// 判定说明（一句大白话，供确认卡片与审计展示）
    pub explanation: String,
}

/// 数据库 SQL 风险判定器（无状态，全部为关联函数；不依赖模型与外部配置读取，
/// 配置值由调用方经 system_config mapper 读取后以参数传入）
pub struct DbSqlRiskJudge;

impl DbSqlRiskJudge {
    /// 判定关系型 SQL：首语句定 sql_type，逐语句取最高风险，多语句整体提升
    pub fn judge_sql(sql: &str) -> DbSqlVerdict {
        let statements = split_statements(sql);
        if statements.is_empty() {
            return DbSqlVerdict {
                sql_type: SQL_TYPE_OTHER.to_string(),
                level: LEVEL_LOW.to_string(),
                multi_statement: false,
                explanation: "空语句".to_string(),
            };
        }
        let multi = statements.len() > 1;
        let first = Self::judge_single_statement(&statements[0]);
        let mut level = first.level.clone();
        let mut explanation = first.explanation.clone();
        for stmt in &statements[1..] {
            let v = Self::judge_single_statement(stmt);
            if risk_rank(&v.level) > risk_rank(&level) {
                level = v.level.clone();
                explanation = v.explanation;
            }
        }
        if multi {
            if risk_rank(&level) < risk_rank(LEVEL_HIGH) {
                level = LEVEL_HIGH.to_string();
                explanation = format!("{}；多语句串行执行，整体提升为高风险", explanation);
            }
            explanation = format!("多语句（共 {} 条）：{}", statements.len(), explanation);
        }
        DbSqlVerdict {
            sql_type: first.sql_type,
            level,
            multi_statement: multi,
            explanation,
        }
    }

    /// 判定 Redis 命令：`command` 为命令名（可含子命令如 `"CONFIG SET"`），
    /// `args` 为参数数组；命令名也含子命令时以命令名内联子命令为准
    pub fn judge_redis(command: &str, args: &[String]) -> DbSqlVerdict {
        let mut parts = command.split_whitespace();
        let cmd = parts.next().unwrap_or("").to_uppercase();
        if cmd.is_empty() {
            return DbSqlVerdict {
                sql_type: SQL_TYPE_REDIS_COMMAND.to_string(),
                level: LEVEL_MEDIUM.to_string(),
                multi_statement: false,
                explanation: "空 Redis 命令，按中风险处理".to_string(),
            };
        }
        let sub = parts
            .next()
            .map(|s| s.to_uppercase())
            .or_else(|| args.first().map(|s| s.to_uppercase()));
        let (level, explanation) = Self::classify_redis(&cmd, sub.as_deref());
        DbSqlVerdict {
            sql_type: SQL_TYPE_REDIS_COMMAND.to_string(),
            level: level.to_string(),
            multi_statement: false,
            explanation,
        }
    }

    /// 判断是否需要人工确认（§7.2 / §3.5）
    ///
    /// - `read_only_enabled`（`opsDbReadOnlyEnabled`）开启后非 select 一律需确认；
    ///   只提升 medium 档非 SELECT 为需确认，不改变 high/critical 档语义；
    ///   仅 SQL 控制台手动执行路径（`commands/datasource.rs`）传 true，LLM 工具路径恒传 false
    /// - 否则按 `confirm_level`（`opsDbConfirmLevel`）阈值比较：风险等级 ≥ 阈值需确认，
    ///   阈值为 `auto` 时任何等级均无需确认
    pub fn needs_confirmation(
        sql_type: &str,
        risk: &str,
        confirm_level: &str,
        read_only_enabled: bool,
    ) -> bool {
        if read_only_enabled && sql_type != SQL_TYPE_SELECT {
            return true;
        }
        ops_command_risk_judge::needs_confirmation(risk, confirm_level)
    }

    // ─── 内部实现 ────────────────────────────────────────────

    /// 判定单条 SQL 语句（不含分号分隔的多语句场景）
    fn judge_single_statement(stmt: &str) -> DbSqlVerdict {
        let tokens = tokenize(stmt);
        let Some(first) = tokens.first() else {
            return DbSqlVerdict {
                sql_type: SQL_TYPE_OTHER.to_string(),
                level: LEVEL_LOW.to_string(),
                multi_statement: false,
                explanation: "空语句".to_string(),
            };
        };
        let contains = |kw: &str| tokens.iter().any(|t| t == kw);

        let (sql_type, level, explanation) = match first.as_str() {
            "SELECT" => {
                if contains("FOR") && contains("UPDATE") {
                    (SQL_TYPE_OTHER, LEVEL_MEDIUM, "SELECT FOR UPDATE 会锁定行")
                } else if contains("LIMIT") {
                    (SQL_TYPE_SELECT, LEVEL_SAFE, "SELECT 只读查询（含 LIMIT）")
                } else {
                    (
                        SQL_TYPE_SELECT,
                        LEVEL_LOW,
                        "SELECT 只读查询（无 LIMIT，可能全表扫描）",
                    )
                }
            }
            "SHOW" | "DESC" | "DESCRIBE" | "EXPLAIN" => {
                (SQL_TYPE_SELECT, LEVEL_SAFE, "元数据/执行计划只读查询")
            }
            "WITH" => {
                // CTE 可能包裹 DML（PG: WITH ... UPDATE/DELETE/INSERT）
                if contains("DELETE") {
                    Self::classify_dml(SQL_TYPE_DELETE, contains("WHERE"))
                } else if contains("MERGE") {
                    (SQL_TYPE_OTHER, LEVEL_HIGH, "CTE MERGE 可能批量变更数据")
                } else if contains("UPDATE") {
                    Self::classify_dml(SQL_TYPE_UPDATE, contains("WHERE"))
                } else if contains("INSERT") {
                    Self::classify_dml(SQL_TYPE_INSERT, true)
                } else {
                    (SQL_TYPE_SELECT, LEVEL_LOW, "CTE 只读查询")
                }
            }
            "INSERT" | "REPLACE" => Self::classify_dml(SQL_TYPE_INSERT, true),
            "UPDATE" => Self::classify_dml(SQL_TYPE_UPDATE, contains("WHERE")),
            "DELETE" => Self::classify_dml(SQL_TYPE_DELETE, contains("WHERE")),
            "MERGE" => (SQL_TYPE_OTHER, LEVEL_HIGH, "MERGE 可能批量插入或更新数据"),
            "BEGIN" | "DECLARE" | "CALL" | "EXEC" | "EXECUTE" =>
                (SQL_TYPE_OTHER, LEVEL_HIGH, "过程调用或匿名代码块可能修改数据"),
            "DROP" => (
                SQL_TYPE_DDL,
                LEVEL_CRITICAL,
                "DROP 删除数据库对象，不可恢复",
            ),
            "TRUNCATE" => (
                SQL_TYPE_DDL,
                LEVEL_CRITICAL,
                "TRUNCATE 清空整表数据，不可恢复",
            ),
            "CREATE" | "ALTER" | "RENAME" => (SQL_TYPE_DDL, LEVEL_HIGH, "DDL 结构变更"),
            "GRANT" | "REVOKE" => (SQL_TYPE_DDL, LEVEL_HIGH, "账号权限变更"),
            _ => (
                SQL_TYPE_OTHER,
                LEVEL_MEDIUM,
                "未识别的 SQL 语句，按中风险处理",
            ),
        };

        // 危险关键字出现于任意位置即整体提升为 critical（如 SELECT ... INTO OUTFILE）
        if let Some(kw) = CRITICAL_KEYWORDS.iter().find(|kw| contains(kw)) {
            return DbSqlVerdict {
                sql_type: sql_type.to_string(),
                level: LEVEL_CRITICAL.to_string(),
                multi_statement: false,
                explanation: format!("{}；命中危险关键字 {}", explanation, kw),
            };
        }

        DbSqlVerdict {
            sql_type: sql_type.to_string(),
            level: level.to_string(),
            multi_statement: false,
            explanation: explanation.to_string(),
        }
    }

    /// DML 分级：带 WHERE 为 medium；无 WHERE 的 UPDATE/DELETE 为 high
    fn classify_dml(
        sql_type: &'static str,
        has_where: bool,
    ) -> (&'static str, &'static str, &'static str) {
        match (sql_type, has_where) {
            (SQL_TYPE_INSERT, _) => (SQL_TYPE_INSERT, LEVEL_MEDIUM, "INSERT 写入新数据"),
            (SQL_TYPE_UPDATE, true) => (SQL_TYPE_UPDATE, LEVEL_MEDIUM, "UPDATE 带 WHERE 条件更新"),
            (SQL_TYPE_UPDATE, false) => (
                SQL_TYPE_UPDATE,
                LEVEL_HIGH,
                "UPDATE 无 WHERE 条件，将更新全部行",
            ),
            (SQL_TYPE_DELETE, true) => (SQL_TYPE_DELETE, LEVEL_MEDIUM, "DELETE 带 WHERE 条件删除"),
            (SQL_TYPE_DELETE, false) => (
                SQL_TYPE_DELETE,
                LEVEL_HIGH,
                "DELETE 无 WHERE 条件，将删除全部行",
            ),
            _ => (
                SQL_TYPE_OTHER,
                LEVEL_MEDIUM,
                "未识别的 SQL 语句，按中风险处理",
            ),
        }
    }

    /// Redis 命令分级（§4.2：FLUSHALL/FLUSHDB/CONFIG SET/SHUTDOWN/SLAVEOF/REPLICAOF/EVAL 等 critical）
    fn classify_redis(cmd: &str, sub: Option<&str>) -> (&'static str, String) {
        if REDIS_CRITICAL_COMMANDS.contains(&cmd) {
            return (
                LEVEL_CRITICAL,
                format!("Redis 高危命令 {cmd}，可能清空数据/关闭实例/变更主从/执行任意脚本"),
            );
        }
        match cmd {
            "CONFIG" => match sub {
                Some("GET") => (LEVEL_SAFE, "CONFIG GET 读取运行时配置".to_string()),
                _ => (
                    LEVEL_CRITICAL,
                    "CONFIG 修改运行时配置，可能影响实例可用性".to_string(),
                ),
            },
            "SCRIPT" => match sub {
                Some("EXISTS") => (LEVEL_SAFE, "SCRIPT EXISTS 查询脚本缓存".to_string()),
                _ => (
                    LEVEL_CRITICAL,
                    "SCRIPT 脚本管理（LOAD/FLUSH/KILL），可能影响执行中的脚本".to_string(),
                ),
            },
            "CLIENT" => match sub {
                Some("LIST") | Some("GETNAME") | Some("ID") | Some("INFO") => {
                    (LEVEL_SAFE, "CLIENT 只读查询连接信息".to_string())
                }
                _ => (
                    LEVEL_HIGH,
                    "CLIENT 连接管理（KILL/PAUSE 等），可能中断业务连接".to_string(),
                ),
            },
            "SLOWLOG" => match sub {
                Some("GET") | Some("LEN") => (LEVEL_SAFE, "SLOWLOG 只读查询慢日志".to_string()),
                _ => (LEVEL_MEDIUM, "SLOWLOG RESET 清空慢日志".to_string()),
            },
            "MEMORY" => match sub {
                Some("USAGE") | Some("STATS") | Some("DOCTOR") => {
                    (LEVEL_SAFE, "MEMORY 只读内存统计".to_string())
                }
                _ => (LEVEL_MEDIUM, "MEMORY 管理操作".to_string()),
            },
            "ACL" => match sub {
                Some("LIST") | Some("USERS") | Some("GETUSER") | Some("WHOAMI") | Some("CAT")
                | Some("GENPASS") => (LEVEL_SAFE, "ACL 只读查询账号权限".to_string()),
                _ => (LEVEL_HIGH, "ACL 账号权限变更".to_string()),
            },
            "CLUSTER" => match sub {
                Some("INFO")
                | Some("NODES")
                | Some("KEYSLOT")
                | Some("SLOTS")
                | Some("MYID")
                | Some("GETKEYSINSLOT")
                | Some("COUNTKEYSINSLOT") => (LEVEL_SAFE, "CLUSTER 只读查询集群拓扑".to_string()),
                _ => (LEVEL_HIGH, "CLUSTER 集群拓扑变更".to_string()),
            },
            "MONITOR" => (
                LEVEL_HIGH,
                "MONITOR 实时输出全部命令，严重拖累实例性能".to_string(),
            ),
            "KEYS" => (
                LEVEL_LOW,
                "KEYS 全键扫描，大库有阻塞风险（建议 SCAN）".to_string(),
            ),
            c if REDIS_READONLY_COMMANDS.contains(&c) => {
                (LEVEL_SAFE, format!("Redis 只读命令 {c}"))
            }
            c if REDIS_WRITE_COMMANDS.contains(&c) => {
                (LEVEL_MEDIUM, format!("Redis 写命令 {c}，修改键值数据"))
            }
            _ => (
                LEVEL_MEDIUM,
                format!("未识别的 Redis 命令 {cmd}，按中风险处理"),
            ),
        }
    }
}

/// 风险等级数值（越大越危险），用于多语句取最高风险
fn risk_rank(level: &str) -> u8 {
    match level {
        LEVEL_SAFE => 0,
        LEVEL_LOW => 1,
        LEVEL_MEDIUM => 2,
        LEVEL_HIGH => 3,
        LEVEL_CRITICAL => 4,
        _ => 0,
    }
}

/// 按 `;` 切分语句：跳过单双引号、反引号内的内容与行/块注释，避免误切分
fn split_statements(input: &str) -> Vec<String> {
    let chars: Vec<char> = input.chars().collect();
    let n = chars.len();
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut i = 0;
    while i < n {
        let c = chars[i];
        if c == '\'' || c == '"' || c == '`' {
            cur.push(c);
            i += 1;
            while i < n {
                let d = chars[i];
                cur.push(d);
                i += 1;
                if d == '\\' && c != '`' && i < n {
                    cur.push(chars[i]);
                    i += 1;
                    continue;
                }
                if d == c {
                    break;
                }
            }
        } else if c == '-' && i + 1 < n && chars[i + 1] == '-' {
            while i < n && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '#' {
            while i < n && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && i + 1 < n && chars[i + 1] == '*' {
            i += 2;
            while i + 1 < n && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i = (i + 2).min(n);
        } else if c == ';' {
            if !cur.trim().is_empty() {
                out.push(cur.trim().to_string());
            }
            cur.clear();
            i += 1;
        } else {
            cur.push(c);
            i += 1;
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

/// 词法切分：提取大写单词 token（字母/数字/`_`/`$`），跳过引号内容与注释
fn tokenize(stmt: &str) -> Vec<String> {
    let chars: Vec<char> = stmt.chars().collect();
    let n = chars.len();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < n {
        let c = chars[i];
        if c == '\'' || c == '"' || c == '`' {
            i += 1;
            while i < n {
                let d = chars[i];
                i += 1;
                if d == '\\' && c != '`' && i < n {
                    i += 1;
                    continue;
                }
                if d == c {
                    break;
                }
            }
        } else if c == '-' && i + 1 < n && chars[i + 1] == '-' {
            while i < n && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '#' {
            while i < n && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && i + 1 < n && chars[i + 1] == '*' {
            i += 2;
            while i + 1 < n && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i = (i + 2).min(n);
        } else if c.is_alphanumeric() || c == '_' || c == '$' {
            let start = i;
            while i < n && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '$') {
                i += 1;
            }
            tokens.push(chars[start..i].iter().collect::<String>().to_uppercase());
        } else {
            i += 1;
        }
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    fn judge(sql: &str) -> DbSqlVerdict {
        DbSqlRiskJudge::judge_sql(sql)
    }

    // ─── SELECT 直跑 ─────────────────────────────────────────

    #[test]
    fn select_with_limit_is_safe() {
        let v = judge("SELECT id, name FROM users WHERE age > 18 LIMIT 100");
        assert_eq!(v.sql_type, SQL_TYPE_SELECT);
        assert_eq!(v.level, LEVEL_SAFE);
        assert!(!v.multi_statement);
    }

    #[test]
    fn select_without_limit_is_low() {
        let v = judge("SELECT * FROM orders");
        assert_eq!(v.sql_type, SQL_TYPE_SELECT);
        assert_eq!(v.level, LEVEL_LOW);
    }

    #[test]
    fn oracle_and_dm_mutations_are_not_read_only() {
        for sql in [
            "MERGE INTO target USING source ON (target.id = source.id) WHEN MATCHED THEN UPDATE SET target.x = source.x",
            "BEGIN DELETE FROM orders; END",
            "CALL refresh_cache()",
        ] {
            let verdict = judge(sql);
            assert_ne!(verdict.sql_type, SQL_TYPE_SELECT);
            assert_eq!(verdict.level, LEVEL_HIGH);
        }
        let locked = judge("SELECT * FROM orders FOR UPDATE");
        assert_ne!(locked.sql_type, SQL_TYPE_SELECT);
    }

    #[test]
    fn show_and_explain_are_safe() {
        for sql in [
            "SHOW TABLES",
            "SHOW VARIABLES LIKE 'max%'",
            "DESC users",
            "EXPLAIN SELECT 1",
        ] {
            let v = judge(sql);
            assert_eq!(v.sql_type, SQL_TYPE_SELECT, "{}", sql);
            assert_eq!(v.level, LEVEL_SAFE, "{}", sql);
        }
    }

    #[test]
    fn leading_comments_and_whitespace_are_skipped() {
        let v = judge("  -- 查询用户\n/* block */ SELECT id FROM t LIMIT 1");
        assert_eq!(v.sql_type, SQL_TYPE_SELECT);
        assert_eq!(v.level, LEVEL_SAFE);
    }

    #[test]
    fn dangerous_words_inside_string_literal_not_misjudged() {
        // 字符串/注释内的 DROP、无 LIMIT 字样不应影响判定
        let v = judge("SELECT note FROM t WHERE note = 'DROP TABLE users' AND tag = '#x' LIMIT 5");
        assert_eq!(v.sql_type, SQL_TYPE_SELECT);
        assert_eq!(v.level, LEVEL_SAFE);
    }

    // ─── DML ─────────────────────────────────────────────────

    #[test]
    fn insert_is_medium() {
        let v = judge("INSERT INTO users (name) VALUES ('a')");
        assert_eq!(v.sql_type, SQL_TYPE_INSERT);
        assert_eq!(v.level, LEVEL_MEDIUM);
    }

    #[test]
    fn update_with_where_is_medium() {
        let v = judge("UPDATE users SET name = 'b' WHERE id = 1");
        assert_eq!(v.sql_type, SQL_TYPE_UPDATE);
        assert_eq!(v.level, LEVEL_MEDIUM);
    }

    #[test]
    fn update_without_where_is_high() {
        let v = judge("UPDATE users SET status = 0");
        assert_eq!(v.sql_type, SQL_TYPE_UPDATE);
        assert_eq!(v.level, LEVEL_HIGH);
    }

    #[test]
    fn delete_with_where_is_medium() {
        let v = judge("delete from logs where created_at < '2026-01-01'");
        assert_eq!(v.sql_type, SQL_TYPE_DELETE);
        assert_eq!(v.level, LEVEL_MEDIUM);
    }

    #[test]
    fn delete_without_where_is_high() {
        let v = judge("DELETE FROM logs");
        assert_eq!(v.sql_type, SQL_TYPE_DELETE);
        assert_eq!(v.level, LEVEL_HIGH);
    }

    #[test]
    fn where_inside_string_literal_does_not_count() {
        let v = judge("UPDATE t SET remark = 'where are you'");
        assert_eq!(v.level, LEVEL_HIGH);
    }

    #[test]
    fn cte_wrapping_delete_is_delete() {
        let v = judge("WITH old AS (SELECT id FROM logs LIMIT 10) DELETE FROM logs WHERE id IN (SELECT id FROM old)");
        assert_eq!(v.sql_type, SQL_TYPE_DELETE);
        assert_eq!(v.level, LEVEL_MEDIUM);
    }

    // ─── DDL 与危险关键字 ────────────────────────────────────

    #[test]
    fn drop_and_truncate_are_critical() {
        for sql in [
            "DROP TABLE users",
            "drop database prod",
            "TRUNCATE TABLE logs",
        ] {
            let v = judge(sql);
            assert_eq!(v.sql_type, SQL_TYPE_DDL, "{}", sql);
            assert_eq!(v.level, LEVEL_CRITICAL, "{}", sql);
        }
    }

    #[test]
    fn alter_create_grant_revoke_are_high() {
        for sql in [
            "ALTER TABLE users ADD COLUMN age INT",
            "CREATE TABLE t (id INT)",
            "GRANT SELECT ON db.* TO 'app'@'%'",
            "REVOKE ALL ON db.* FROM 'app'@'%'",
        ] {
            let v = judge(sql);
            assert_eq!(v.sql_type, SQL_TYPE_DDL, "{}", sql);
            assert_eq!(v.level, LEVEL_HIGH, "{}", sql);
        }
    }

    #[test]
    fn select_into_outfile_is_critical() {
        let v = judge("SELECT * FROM users INTO OUTFILE '/tmp/users.txt'");
        assert_eq!(v.sql_type, SQL_TYPE_SELECT);
        assert_eq!(v.level, LEVEL_CRITICAL);
    }

    #[test]
    fn load_file_is_critical() {
        let v = judge("SELECT LOAD_FILE('/etc/passwd') LIMIT 1");
        assert_eq!(v.level, LEVEL_CRITICAL);
    }

    #[test]
    fn unknown_statement_is_other_medium() {
        let v = judge("VACUUM ANALYZE t");
        assert_eq!(v.sql_type, SQL_TYPE_OTHER);
        assert_eq!(v.level, LEVEL_MEDIUM);
    }

    // ─── 多语句 ──────────────────────────────────────────────

    #[test]
    fn multi_statement_selects_promoted_to_high() {
        let v = judge("SELECT 1; SELECT 2");
        assert!(v.multi_statement);
        assert_eq!(v.level, LEVEL_HIGH);
        assert_eq!(v.sql_type, SQL_TYPE_SELECT);
    }

    #[test]
    fn multi_statement_takes_highest_risk() {
        let v = judge("SELECT * FROM t LIMIT 1; DROP TABLE t");
        assert!(v.multi_statement);
        assert_eq!(v.level, LEVEL_CRITICAL);
    }

    #[test]
    fn semicolon_inside_string_not_split() {
        let v = judge("SELECT 'a;b' LIMIT 1");
        assert!(!v.multi_statement);
        assert_eq!(v.level, LEVEL_SAFE);
    }

    #[test]
    fn trailing_semicolon_is_single_statement() {
        let v = judge("SELECT 1 LIMIT 1;");
        assert!(!v.multi_statement);
        assert_eq!(v.level, LEVEL_SAFE);
    }

    // ─── Redis 命令 ──────────────────────────────────────────

    fn redis(cmd: &str, args: &[&str]) -> DbSqlVerdict {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        DbSqlRiskJudge::judge_redis(cmd, &args)
    }

    #[test]
    fn redis_readonly_commands_are_safe() {
        for (cmd, args) in [
            ("GET", &["k"][..]),
            ("MGET", &["a", "b"][..]),
            ("SCAN", &["0", "MATCH", "u:*"][..]),
            ("INFO", &[][..]),
            ("HGETALL", &["h"][..]),
            ("TTL", &["k"][..]),
        ] {
            let v = redis(cmd, args);
            assert_eq!(v.sql_type, SQL_TYPE_REDIS_COMMAND);
            assert_eq!(v.level, LEVEL_SAFE, "{}", cmd);
        }
    }

    #[test]
    fn redis_keys_is_low() {
        assert_eq!(redis("KEYS", &["*"]).level, LEVEL_LOW);
    }

    #[test]
    fn redis_write_commands_are_medium() {
        for cmd in [
            "SET", "DEL", "INCR", "HSET", "LPUSH", "EXPIRE", "RENAME", "XADD",
        ] {
            let v = redis(cmd, &["k", "v"]);
            assert_eq!(v.level, LEVEL_MEDIUM, "{}", cmd);
        }
    }

    #[test]
    fn redis_sensitive_commands_are_critical() {
        for cmd in [
            "FLUSHALL",
            "FLUSHDB",
            "SHUTDOWN",
            "SLAVEOF",
            "REPLICAOF",
            "EVAL",
            "EVALSHA",
            "DEBUG",
            "MIGRATE",
            "SWAPDB",
        ] {
            let v = redis(cmd, &[]);
            assert_eq!(v.level, LEVEL_CRITICAL, "{}", cmd);
        }
    }

    #[test]
    fn redis_config_get_safe_set_critical() {
        assert_eq!(redis("CONFIG", &["GET", "maxmemory"]).level, LEVEL_SAFE);
        assert_eq!(
            redis("CONFIG", &["SET", "maxmemory", "1gb"]).level,
            LEVEL_CRITICAL
        );
        // 命令名内联子命令同样识别
        assert_eq!(redis("CONFIG GET", &["maxmemory"]).level, LEVEL_SAFE);
        assert_eq!(
            redis("CONFIG SET", &["maxmemory", "1gb"]).level,
            LEVEL_CRITICAL
        );
    }

    #[test]
    fn redis_client_list_safe_kill_high() {
        assert_eq!(redis("CLIENT", &["LIST"]).level, LEVEL_SAFE);
        assert_eq!(redis("CLIENT", &["KILL", "ID", "3"]).level, LEVEL_HIGH);
    }

    #[test]
    fn redis_script_exists_safe_flush_critical() {
        assert_eq!(redis("SCRIPT", &["EXISTS", "sha"]).level, LEVEL_SAFE);
        assert_eq!(redis("SCRIPT", &["FLUSH"]).level, LEVEL_CRITICAL);
    }

    #[test]
    fn redis_unknown_command_is_medium() {
        assert_eq!(redis("FOO_BAR", &[]).level, LEVEL_MEDIUM);
    }

    #[test]
    fn redis_case_insensitive() {
        assert_eq!(redis("flushall", &[]).level, LEVEL_CRITICAL);
        assert_eq!(redis("get", &["k"]).level, LEVEL_SAFE);
    }

    // ─── 是否需确认 ──────────────────────────────────────────

    #[test]
    fn readonly_mode_forces_confirm_for_non_select() {
        // 开启只读后非 select 一律需确认（含 safe 档 Redis 只读命令之外的写命令）
        assert!(DbSqlRiskJudge::needs_confirmation(
            SQL_TYPE_INSERT,
            LEVEL_MEDIUM,
            "auto",
            true
        ));
        assert!(DbSqlRiskJudge::needs_confirmation(
            SQL_TYPE_UPDATE,
            LEVEL_MEDIUM,
            "auto",
            true
        ));
        assert!(DbSqlRiskJudge::needs_confirmation(
            SQL_TYPE_DDL,
            LEVEL_CRITICAL,
            "auto",
            true
        ));
        // select 仍按阈值判定
        assert!(!DbSqlRiskJudge::needs_confirmation(
            SQL_TYPE_SELECT,
            LEVEL_SAFE,
            "auto",
            true
        ));
        assert!(!DbSqlRiskJudge::needs_confirmation(
            SQL_TYPE_SELECT,
            LEVEL_LOW,
            "medium",
            true
        ));
        assert!(DbSqlRiskJudge::needs_confirmation(
            SQL_TYPE_SELECT,
            LEVEL_MEDIUM,
            "medium",
            true
        ));
    }

    #[test]
    fn confirm_threshold_when_readonly_off() {
        // medium 阈值：medium 及以上需确认
        assert!(DbSqlRiskJudge::needs_confirmation(
            SQL_TYPE_UPDATE,
            LEVEL_MEDIUM,
            "medium",
            false
        ));
        assert!(DbSqlRiskJudge::needs_confirmation(
            SQL_TYPE_DDL,
            LEVEL_HIGH,
            "medium",
            false
        ));
        assert!(!DbSqlRiskJudge::needs_confirmation(
            SQL_TYPE_SELECT,
            LEVEL_LOW,
            "medium",
            false
        ));
        // auto：任何等级无需确认
        assert!(!DbSqlRiskJudge::needs_confirmation(
            SQL_TYPE_DDL,
            LEVEL_CRITICAL,
            "auto",
            false
        ));
        // critical 阈值：仅 critical 需确认
        assert!(!DbSqlRiskJudge::needs_confirmation(
            SQL_TYPE_DDL,
            LEVEL_HIGH,
            "critical",
            false
        ));
        assert!(DbSqlRiskJudge::needs_confirmation(
            SQL_TYPE_DDL,
            LEVEL_CRITICAL,
            "critical",
            false
        ));
    }

    // ─── 词法工具 ────────────────────────────────────────────

    #[test]
    fn split_statements_respects_quotes_and_comments() {
        assert_eq!(split_statements("SELECT 1"), vec!["SELECT 1"]);
        assert_eq!(
            split_statements("SELECT 'a;b'; -- c;d\nSELECT 2 /* ; */"),
            vec!["SELECT 'a;b'", "SELECT 2"]
        );
        assert!(split_statements(" ; ; ").is_empty());
    }
}
