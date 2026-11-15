//! 万里数据库（GreatDB）适配器
//!
//! GreatDB 走 MySQL 协议（内核基于 MySQL 5.7），连接实现复用 `mysql.rs` 的
//! `MysqlConnection`，指标与会话采集复用 `mysql_metrics` 的 `SHOW GLOBAL STATUS`
//! 等语句；独立 `db_type` 便于后续按类型走独立分支（§4.2.2）。

use std::sync::Arc;

use super::mysql::MysqlConnection;
use super::{
    DatabaseAdapter, DatasourceConfig, DbCapability, DbConnection, DbType, MetricCapability,
    PlaceholderStyle, SessionCapability,
};

/// GreatDB 适配器（默认端口与 MySQL 一致：3306）
pub struct GreatdbAdapter {
    capability: DbCapability,
}

impl GreatdbAdapter {
    pub fn new() -> Self {
        Self {
            capability: DbCapability {
                metric: true,
                session: true,
                slow_sql: true,
                deadlock: true,
                sql_console: true,
                list_table: true,
            },
        }
    }
}

impl Default for GreatdbAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl DatabaseAdapter for GreatdbAdapter {
    fn db_type(&self) -> DbType {
        DbType::Greatdb
    }

    fn default_port(&self) -> u16 {
        3306
    }

    fn placeholder(&self) -> PlaceholderStyle {
        PlaceholderStyle::QuestionMark
    }

    fn capability(&self) -> &DbCapability {
        &self.capability
    }

    fn build_conn(&self, cfg: &DatasourceConfig) -> Result<Arc<dyn DbConnection>, String> {
        Ok(Arc::new(MysqlConnection::connect(cfg, 3306)?))
    }

    fn metric_collect(&self) -> Option<Arc<dyn MetricCapability>> {
        // 协议兼容 MySQL，采集 SQL 复用 mysql_metrics（§5.2）
        Some(Arc::new(super::mysql_metrics::MysqlMetricOps))
    }

    fn session_ops(&self) -> Option<Arc<dyn SessionCapability>> {
        Some(Arc::new(super::mysql_metrics::MysqlMetricOps))
    }
}
