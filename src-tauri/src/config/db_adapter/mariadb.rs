//! MariaDB 适配器
//!
//! 与 MySQL 共用 `mysql` 驱动（协议兼容），连接实现复用 `mysql.rs` 的
//! `MysqlConnection`；独立 `db_type` 便于后续按类型走独立分支（§4.2.2）。

use std::sync::Arc;

use super::mysql::MysqlConnection;
use super::{
    DatabaseAdapter, DatasourceConfig, DbCapability, DbConnection, DbType, MetricCapability,
    PlaceholderStyle, SessionCapability,
};

/// MariaDB 适配器
pub struct MariadbAdapter {
    capability: DbCapability,
}

impl MariadbAdapter {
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

impl Default for MariadbAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl DatabaseAdapter for MariadbAdapter {
    fn db_type(&self) -> DbType {
        DbType::Mariadb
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
        // 与 MySQL 同 SQL（协议兼容），复用 mysql_metrics 模块（§5.2）
        Some(Arc::new(super::mysql_metrics::MysqlMetricOps))
    }

    fn session_ops(&self) -> Option<Arc<dyn SessionCapability>> {
        Some(Arc::new(super::mysql_metrics::MysqlMetricOps))
    }
}
