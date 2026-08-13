//! 脚本执行记录 Mapper

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::ScriptExecRecordPo;
use crate::error::{Result, StorageError};

/// 脚本执行记录 Mapper trait
#[async_trait]
pub trait ScriptExecRecordMapper: Send + Sync {
    async fn insert(&self, po: &ScriptExecRecordPo) -> Result<()>;
    async fn update_terminal(
        &self,
        id: &str,
        exec_status: &str,
        error_content: &str,
        cancel_reason: &str,
    ) -> Result<()>;
    async fn list_by_quest(&self, quest_id: &str) -> Result<Vec<ScriptExecRecordPo>>;
}

/// 脚本执行记录 Mapper 实现
pub struct ScriptExecRecordMapperImpl {
    db: Arc<DbPool>,
}

impl ScriptExecRecordMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl ScriptExecRecordMapper for ScriptExecRecordMapperImpl {
    async fn insert(&self, po: &ScriptExecRecordPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO script_exec_record (id, quest_id, \
                     script_content, script_desc, risk_level, exec_status, exec_permission, \
                     error_content, cancel_reason) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    rusqlite::params![
                        po.id,
                        po.quest_id,
                        po.script_content,
                        po.script_desc,
                        po.risk_level,
                        po.exec_status,
                        po.exec_permission,
                        po.error_content,
                        po.cancel_reason,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn update_terminal(
        &self,
        id: &str,
        exec_status: &str,
        error_content: &str,
        cancel_reason: &str,
    ) -> Result<()> {
        let id = id.to_string();
        let exec_status = exec_status.to_string();
        let error_content = error_content.to_string();
        let cancel_reason = cancel_reason.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "UPDATE script_exec_record SET exec_status = ?, error_content = ?, \
                     cancel_reason = ? WHERE id = ?",
                    rusqlite::params![exec_status, error_content, cancel_reason, id],
                )?;
                Ok(())
            })
            .await
    }

    async fn list_by_quest(&self, quest_id: &str) -> Result<Vec<ScriptExecRecordPo>> {
        let quest_id = quest_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, quest_id, script_content, script_desc, \
                     risk_level, exec_status, exec_permission, error_content, cancel_reason, \
                     create_time FROM script_exec_record \
                     WHERE quest_id = ? \
                     ORDER BY create_time DESC",
                )?;
                let rows = stmt.query_map(rusqlite::params![quest_id], |row| {
                    Ok(ScriptExecRecordPo {
                        id: row.get(0)?,
                        quest_id: row.get(1)?,
                        script_content: row.get(2)?,
                        script_desc: row.get(3)?,
                        risk_level: row.get(4)?,
                        exec_status: row.get(5)?,
                        exec_permission: row.get(6)?,
                        error_content: row.get(7)?,
                        cancel_reason: row.get(8)?,
                        create_time: row.get(9)?,
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }
}
