//! Doris FE 的 MySQL 协议适配器。指标查询使用 Doris 自身的 SHOW STATUS，
//! 不复用 MySQL 的 innodb / mysql.user 等查询。
use super::mysql::MysqlConnection;
use super::{
    DatabaseAdapter, DatasourceConfig, DbCapability, DbConnection, DbType, MetricCapability,
    PlaceholderStyle, SessionCapability,
};
use std::sync::Arc;

pub struct DorisAdapter {
    capability: DbCapability,
}
impl DorisAdapter {
    pub fn new() -> Self {
        Self {
            capability: DbCapability {
                metric: true,
                session: false,
                slow_sql: false,
                deadlock: false,
                sql_console: true,
                list_table: true,
            },
        }
    }
}
impl DatabaseAdapter for DorisAdapter {
    fn db_type(&self) -> DbType {
        DbType::Doris
    }
    fn default_port(&self) -> u16 {
        9030
    }
    fn placeholder(&self) -> PlaceholderStyle {
        PlaceholderStyle::QuestionMark
    }
    fn capability(&self) -> &DbCapability {
        &self.capability
    }
    fn build_conn(&self, cfg: &DatasourceConfig) -> Result<Arc<dyn DbConnection>, String> {
        Ok(Arc::new(MysqlConnection::connect(cfg, 9030)?))
    }
    fn metric_collect(&self) -> Option<Arc<dyn MetricCapability>> {
        Some(Arc::new(DorisMetrics))
    }
    fn session_ops(&self) -> Option<Arc<dyn SessionCapability>> {
        None
    }
}

struct DorisMetrics;
impl MetricCapability for DorisMetrics {
    fn collect(&self, conn: &Arc<dyn DbConnection>) -> Result<Vec<(String, String)>, String> {
        let mut pairs = Vec::new();
        // 仅采集 Doris FE 实际暴露的状态项；权限不足保留连通状态。
        if let Ok(rows) = conn.query_rows("SHOW GLOBAL STATUS", &[], 1000) {
            for row in rows {
                if row.values.len() < 2 {
                    continue;
                }
                let key = row.values[0].to_display_string().to_ascii_lowercase();
                let value = row.values[1].to_display_string();
                let output = match key.as_str() {
                    "questions" => Some("questions_total"),
                    "threads_connected" => Some("active_conns"),
                    "threads_running" => Some("threads_running"),
                    "slow_queries" => Some("slow_queries_total"),
                    _ => None,
                };
                if let Some(name) = output {
                    pairs.push((name.into(), value));
                }
            }
        }
        if let Ok(rows) = conn.query_rows("SHOW PROC \"/current_queries\"", &[], 10000) {
            pairs.push(("threads_running".into(), rows.len().to_string()));
        }
        Ok(pairs)
    }
}
