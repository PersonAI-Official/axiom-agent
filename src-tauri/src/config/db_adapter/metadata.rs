use super::{DatasourceConfig, DbType, DbValue};

fn oceanbase_oracle(cfg: &DatasourceConfig) -> bool {
    cfg.db_type == DbType::Oceanbase
        && serde_json::from_str::<serde_json::Value>(&cfg.driver_params)
            .ok()
            .and_then(|v| {
                v.get("oceanbaseMode")
                    .and_then(|m| m.as_str())
                    .map(|m| m == "oracle")
            })
            .unwrap_or(false)
}

pub fn list_tables(cfg: &DatasourceConfig, max_rows: usize) -> (String, Vec<DbValue>) {
    match cfg.db_type {
        DbType::Redis => ("SCAN".into(), vec![DbValue::Text("0".into()), DbValue::Text("COUNT".into()), DbValue::Text(max_rows.to_string())]),
        DbType::Sqlite => ("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name".into(), vec![]),
        DbType::Mysql | DbType::Mariadb | DbType::Doris => ("SELECT TABLE_NAME, TABLE_COMMENT, TABLE_ROWS FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? ORDER BY TABLE_NAME".into(), vec![DbValue::Text(cfg.database.clone())]),
        DbType::Oceanbase if !oceanbase_oracle(cfg) => ("SELECT TABLE_NAME, TABLE_COMMENT, TABLE_ROWS FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? ORDER BY TABLE_NAME".into(), vec![DbValue::Text(cfg.database.clone())]),
        DbType::Postgresql => ("SELECT tablename FROM pg_tables WHERE schemaname NOT IN ('pg_catalog', 'information_schema') ORDER BY tablename".into(), vec![]),
        DbType::Mssql => ("SELECT TABLE_NAME FROM INFORMATION_SCHEMA.TABLES WHERE TABLE_TYPE = 'BASE TABLE' ORDER BY TABLE_NAME".into(), vec![]),
        DbType::Oceanbase | DbType::Dameng8 | DbType::Oracle => ("SELECT TABLE_NAME FROM USER_TABLES ORDER BY TABLE_NAME".into(), vec![]),
    }
}

pub fn columns(cfg: &DatasourceConfig, table: &str) -> (String, Vec<DbValue>) {
    match cfg.db_type {
        DbType::Sqlite => ("SELECT name, type, \"notnull\", dflt_value, pk FROM pragma_table_info(?)".into(), vec![DbValue::Text(table.into())]),
        DbType::Mysql | DbType::Mariadb | DbType::Doris => ("SELECT COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, COLUMN_KEY, COLUMN_DEFAULT, COLUMN_COMMENT FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? ORDER BY ORDINAL_POSITION".into(), vec![DbValue::Text(cfg.database.clone()), DbValue::Text(table.into())]),
        DbType::Oceanbase if !oceanbase_oracle(cfg) => ("SELECT COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, COLUMN_KEY, COLUMN_DEFAULT, COLUMN_COMMENT FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? ORDER BY ORDINAL_POSITION".into(), vec![DbValue::Text(cfg.database.clone()), DbValue::Text(table.into())]),
        DbType::Postgresql => ("SELECT column_name, data_type, is_nullable, column_default FROM information_schema.columns WHERE table_schema = current_schema() AND table_name = $1 ORDER BY ordinal_position".into(), vec![DbValue::Text(table.into())]),
        DbType::Mssql => ("SELECT COLUMN_NAME, DATA_TYPE, IS_NULLABLE, COLUMN_DEFAULT FROM INFORMATION_SCHEMA.COLUMNS WHERE TABLE_NAME = @p1 ORDER BY ORDINAL_POSITION".into(), vec![DbValue::Text(table.into())]),
        DbType::Oceanbase | DbType::Dameng8 | DbType::Oracle => ("SELECT COLUMN_NAME, DATA_TYPE, NULLABLE AS IS_NULLABLE, DATA_DEFAULT AS COLUMN_DEFAULT FROM USER_TAB_COLUMNS WHERE TABLE_NAME = ? ORDER BY COLUMN_ID".into(), vec![DbValue::Text(table.to_ascii_uppercase())]),
        DbType::Redis => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(db_type: DbType, params: &str) -> DatasourceConfig {
        DatasourceConfig {
            id: "test".into(),
            db_type,
            host: "localhost".into(),
            port: 0,
            database: "APP".into(),
            username: "user".into(),
            credential: String::new(),
            credential_encrypted: String::new(),
            ssl_mode: "disabled".into(),
            driver_params: params.into(),
        }
    }

    #[test]
    fn oceanbase_modes_use_their_own_catalogs() {
        let mysql = config(DbType::Oceanbase, r#"{"oceanbaseMode":"mysql"}"#);
        let oracle = config(DbType::Oceanbase, r#"{"oceanbaseMode":"oracle"}"#);
        assert!(list_tables(&mysql, 100).0.contains("information_schema"));
        assert!(list_tables(&oracle, 100).0.contains("USER_TABLES"));
        assert!(columns(&oracle, "orders").0.contains("USER_TAB_COLUMNS"));
    }

    #[test]
    fn doris_uses_mysql_protocol_catalog() {
        let doris = config(DbType::Doris, "");
        assert!(list_tables(&doris, 100).0.contains("information_schema"));
        assert_eq!(columns(&doris, "orders").1.len(), 2);
    }
}
