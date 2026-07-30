//! 代码知识图谱关系边 Mapper
//!
//! id 为确定性哈希（见 docs/代码知识图谱实施计划.md 4.0：
//! sha256(workspace_id:source_symbol_id:ref_type:target_name:line) 前 32 位 hex），
//! 由调用方（crab-codegraph）生成后随 PO 传入，本层不负责 id 生成。

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::CodeGraphRefPo;
use crate::error::{Result, StorageError};

const COLUMNS: &str = "id, workspace_id, source_symbol_id, target_symbol_id, target_name, \
     ref_type, file_path, line, col, updated_at";

/// 代码知识图谱关系边 Mapper trait
#[async_trait]
pub trait CodeGraphRefsMapper: Send + Sync {
    async fn upsert(&self, po: &CodeGraphRefPo) -> Result<()>;
    async fn delete_by_source_file(&self, workspace_id: &str, file_path: &str) -> Result<()>;
    async fn find_callers(&self, symbol_id: &str) -> Result<Vec<CodeGraphRefPo>>;
    async fn find_callees(&self, symbol_id: &str) -> Result<Vec<CodeGraphRefPo>>;
    async fn find_references(&self, symbol_id: &str) -> Result<Vec<CodeGraphRefPo>>;
    async fn find_unresolved(&self, workspace_id: &str, limit: i64)
        -> Result<Vec<CodeGraphRefPo>>;
}

/// 代码知识图谱关系边 Mapper 实现
pub struct CodeGraphRefsMapperImpl {
    db: Arc<DbPool>,
}

impl CodeGraphRefsMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

fn map_row(row: &rusqlite::Row) -> rusqlite::Result<CodeGraphRefPo> {
    Ok(CodeGraphRefPo {
        id: row.get(0)?,
        workspace_id: row.get(1)?,
        source_symbol_id: row.get(2)?,
        target_symbol_id: row.get(3)?,
        target_name: row.get(4)?,
        ref_type: row.get(5)?,
        file_path: row.get(6)?,
        line: row.get(7)?,
        col: row.get(8)?,
        updated_at: row.get(9)?,
    })
}

#[async_trait]
impl CodeGraphRefsMapper for CodeGraphRefsMapperImpl {
    async fn upsert(&self, po: &CodeGraphRefPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO code_graph_refs (id, workspace_id, source_symbol_id, \
                     target_symbol_id, target_name, ref_type, file_path, line, col, updated_at) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
                     ON CONFLICT(id) DO UPDATE SET \
                     target_symbol_id = excluded.target_symbol_id, \
                     col = excluded.col, updated_at = excluded.updated_at",
                    rusqlite::params![
                        po.id,
                        po.workspace_id,
                        po.source_symbol_id,
                        po.target_symbol_id,
                        po.target_name,
                        po.ref_type,
                        po.file_path,
                        po.line,
                        po.col,
                        po.updated_at,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn delete_by_source_file(&self, workspace_id: &str, file_path: &str) -> Result<()> {
        let workspace_id = workspace_id.to_string();
        let file_path = file_path.to_string();
        self.db
            .query(move |conn| {
                conn.execute(
                    "DELETE FROM code_graph_refs WHERE workspace_id = ? AND file_path = ?",
                    rusqlite::params![workspace_id, file_path],
                )?;
                Ok(())
            })
            .await
    }

    async fn find_callers(&self, symbol_id: &str) -> Result<Vec<CodeGraphRefPo>> {
        let symbol_id = symbol_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {COLUMNS} FROM code_graph_refs \
                     WHERE target_symbol_id = ? AND ref_type = 'call' ORDER BY line ASC"
                ))?;
                let rows = stmt.query_map(rusqlite::params![symbol_id], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn find_callees(&self, symbol_id: &str) -> Result<Vec<CodeGraphRefPo>> {
        let symbol_id = symbol_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {COLUMNS} FROM code_graph_refs \
                     WHERE source_symbol_id = ? AND ref_type = 'call' ORDER BY line ASC"
                ))?;
                let rows = stmt.query_map(rusqlite::params![symbol_id], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn find_references(&self, symbol_id: &str) -> Result<Vec<CodeGraphRefPo>> {
        let symbol_id = symbol_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {COLUMNS} FROM code_graph_refs \
                     WHERE target_symbol_id = ? ORDER BY file_path ASC, line ASC"
                ))?;
                let rows = stmt.query_map(rusqlite::params![symbol_id], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn find_unresolved(
        &self,
        workspace_id: &str,
        limit: i64,
    ) -> Result<Vec<CodeGraphRefPo>> {
        let workspace_id = workspace_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {COLUMNS} FROM code_graph_refs \
                     WHERE workspace_id = ? AND target_symbol_id IS NULL \
                     ORDER BY file_path ASC, line ASC LIMIT ?"
                ))?;
                let rows = stmt.query_map(rusqlite::params![workspace_id, limit], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::super::code_graph_files::code_graph_test_util::*;
    use super::*;
    use crate::entity::CodeGraphSymbolPo;
    use crate::mapper::code_graph_files::{CodeGraphFilesMapper, CodeGraphFilesMapperImpl};
    use crate::mapper::code_graph_symbols::{CodeGraphSymbolsMapper, CodeGraphSymbolsMapperImpl};

    struct Fixture {
        refs: CodeGraphRefsMapperImpl,
        caller: CodeGraphSymbolPo,
        callee: CodeGraphSymbolPo,
    }

    async fn fixture() -> Fixture {
        let db = test_db().await;
        let files = CodeGraphFilesMapperImpl::new(db.clone());
        let symbols = CodeGraphSymbolsMapperImpl::new(db.clone());
        let refs = CodeGraphRefsMapperImpl::new(db.clone());

        let file_a = file_po("ws1", "src/a.rs", "indexed");
        let file_b = file_po("ws1", "src/b.rs", "indexed");
        files.upsert(&file_a).await.unwrap();
        files.upsert(&file_b).await.unwrap();

        let caller = symbol_po("ws1", &file_a.id, "src/a.rs", "a::main");
        let callee = symbol_po("ws1", &file_b.id, "src/b.rs", "b::helper");
        symbols.upsert(&caller).await.unwrap();
        symbols.upsert(&callee).await.unwrap();

        Fixture { refs, caller, callee }
    }

    #[tokio::test]
    async fn test_upsert_idempotent_and_backfill() {
        let f = fixture().await;

        let edge = ref_po("ws1", &f.caller.id, "helper", "call", "src/a.rs", 3);
        f.refs.upsert(&edge).await.unwrap();
        // 重解析同一文件：同 id 边再次 upsert 不产生重复行
        f.refs.upsert(&edge).await.unwrap();
        assert_eq!(f.refs.find_callees(&f.caller.id).await.unwrap().len(), 1);

        // 未解析边可被查出来回填
        let unresolved = f.refs.find_unresolved("ws1", 100).await.unwrap();
        assert_eq!(unresolved.len(), 1);
        assert_eq!(unresolved[0].target_name, "helper");

        // 回填 target_symbol_id 后不再属于未解析，且 callers/callees 生效
        let mut resolved = edge.clone();
        resolved.target_symbol_id = Some(f.callee.id.clone());
        f.refs.upsert(&resolved).await.unwrap();
        assert!(f.refs.find_unresolved("ws1", 100).await.unwrap().is_empty());

        let callees = f.refs.find_callees(&f.caller.id).await.unwrap();
        assert_eq!(callees.len(), 1);
        assert_eq!(callees[0].target_symbol_id.as_deref(), Some(f.callee.id.as_str()));

        let callers = f.refs.find_callers(&f.callee.id).await.unwrap();
        assert_eq!(callers.len(), 1);
        assert_eq!(callers[0].source_symbol_id, f.caller.id);

        let references = f.refs.find_references(&f.callee.id).await.unwrap();
        assert_eq!(references.len(), 1);
        assert!(f.refs.find_callers(&f.caller.id).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn test_delete_by_source_file() {
        let f = fixture().await;

        let mut edge_a = ref_po("ws1", &f.caller.id, "helper", "call", "src/a.rs", 3);
        edge_a.target_symbol_id = Some(f.callee.id.clone());
        let mut edge_b = ref_po("ws1", &f.callee.id, "main", "call", "src/b.rs", 7);
        edge_b.target_symbol_id = Some(f.caller.id.clone());
        f.refs.upsert(&edge_a).await.unwrap();
        f.refs.upsert(&edge_b).await.unwrap();

        // 重解析 src/a.rs 前清理旧边：只清该文件的边
        f.refs.delete_by_source_file("ws1", "src/a.rs").await.unwrap();

        assert!(f.refs.find_callees(&f.caller.id).await.unwrap().is_empty());
        assert_eq!(f.refs.find_callees(&f.callee.id).await.unwrap().len(), 1);
        // 其他 workspace 同名文件不受影响
        assert!(f.refs.find_references(&f.callee.id).await.unwrap().is_empty());
        assert_eq!(f.refs.find_references(&f.caller.id).await.unwrap().len(), 1);
    }
}
