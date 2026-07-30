//! 代码知识图谱文件索引 Mapper
//!
//! id 由调用方生成（建议 sha256(workspace_id:file_path) 保持稳定），
//! 本层不负责 id 生成，仅按传入 PO 落库。

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::CodeGraphFilePo;
use crate::error::{Result, StorageError};

const COLUMNS: &str = "id, workspace_id, file_path, language, content_hash, mtime, \
     symbol_count, status, error_msg, indexed_at, updated_at";

/// 代码知识图谱文件索引 Mapper trait
#[async_trait]
pub trait CodeGraphFilesMapper: Send + Sync {
    async fn upsert(&self, po: &CodeGraphFilePo) -> Result<()>;
    async fn delete_by_workspace(&self, workspace_id: &str) -> Result<()>;
    async fn select_dirty(&self, workspace_id: &str) -> Result<Vec<CodeGraphFilePo>>;
    async fn get_by_path(
        &self,
        workspace_id: &str,
        file_path: &str,
    ) -> Result<Option<CodeGraphFilePo>>;
    async fn select_all_paths(&self, workspace_id: &str) -> Result<Vec<String>>;
}

/// 代码知识图谱文件索引 Mapper 实现
pub struct CodeGraphFilesMapperImpl {
    db: Arc<DbPool>,
}

impl CodeGraphFilesMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

fn map_row(row: &rusqlite::Row) -> rusqlite::Result<CodeGraphFilePo> {
    Ok(CodeGraphFilePo {
        id: row.get(0)?,
        workspace_id: row.get(1)?,
        file_path: row.get(2)?,
        language: row.get(3)?,
        content_hash: row.get(4)?,
        mtime: row.get(5)?,
        symbol_count: row.get(6)?,
        status: row.get(7)?,
        error_msg: row.get(8)?,
        indexed_at: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

#[async_trait]
impl CodeGraphFilesMapper for CodeGraphFilesMapperImpl {
    async fn upsert(&self, po: &CodeGraphFilePo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO code_graph_files (id, workspace_id, file_path, language, \
                     content_hash, mtime, symbol_count, status, error_msg, indexed_at, updated_at) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
                     ON CONFLICT(workspace_id, file_path) DO UPDATE SET \
                     language = excluded.language, content_hash = excluded.content_hash, \
                     mtime = excluded.mtime, symbol_count = excluded.symbol_count, \
                     status = excluded.status, error_msg = excluded.error_msg, \
                     indexed_at = excluded.indexed_at, updated_at = excluded.updated_at",
                    rusqlite::params![
                        po.id,
                        po.workspace_id,
                        po.file_path,
                        po.language,
                        po.content_hash,
                        po.mtime,
                        po.symbol_count,
                        po.status,
                        po.error_msg,
                        po.indexed_at,
                        po.updated_at,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn delete_by_workspace(&self, workspace_id: &str) -> Result<()> {
        let workspace_id = workspace_id.to_string();
        self.db
            .query(move |conn| {
                // 外键级联未全局启用（SQLite 默认关闭），显式清理 refs/symbols/files
                conn.execute(
                    "DELETE FROM code_graph_refs WHERE workspace_id = ?",
                    rusqlite::params![workspace_id],
                )?;
                conn.execute(
                    "DELETE FROM code_graph_symbols WHERE workspace_id = ?",
                    rusqlite::params![workspace_id],
                )?;
                conn.execute(
                    "DELETE FROM code_graph_files WHERE workspace_id = ?",
                    rusqlite::params![workspace_id],
                )?;
                Ok(())
            })
            .await
    }

    async fn select_dirty(&self, workspace_id: &str) -> Result<Vec<CodeGraphFilePo>> {
        let workspace_id = workspace_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {COLUMNS} FROM code_graph_files \
                     WHERE workspace_id = ? AND status IN ('dirty', 'stale', 'failed') \
                     ORDER BY file_path ASC"
                ))?;
                let rows = stmt.query_map(rusqlite::params![workspace_id], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn get_by_path(
        &self,
        workspace_id: &str,
        file_path: &str,
    ) -> Result<Option<CodeGraphFilePo>> {
        let workspace_id = workspace_id.to_string();
        let file_path = file_path.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {COLUMNS} FROM code_graph_files \
                     WHERE workspace_id = ? AND file_path = ?"
                ))?;
                let mut rows = stmt.query_map(rusqlite::params![workspace_id, file_path], map_row)?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn select_all_paths(&self, workspace_id: &str) -> Result<Vec<String>> {
        let workspace_id = workspace_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT file_path FROM code_graph_files \
                     WHERE workspace_id = ? ORDER BY file_path ASC",
                )?;
                let rows = stmt.query_map(rusqlite::params![workspace_id], |row| row.get(0))?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }
}

#[cfg(test)]
pub(crate) mod code_graph_test_util {
    use std::sync::Arc;

    use crate::db::DbPool;
    use crate::entity::{CodeGraphFilePo, CodeGraphRefPo, CodeGraphSymbolPo};
    use crate::ffi;

    const CODEGRAPH_DDL: &str =
        include_str!("../../../../migrations/V1_1_2_20260416__init.sql");

    /// 内存测试库：加载 sqlite-vec / libsimple 扩展后执行 CodeGraph 迁移 DDL
    pub(crate) async fn test_db() -> Arc<DbPool> {
        let db = Arc::new(DbPool::open_in_memory().unwrap());
        db.query(|conn| {
            ffi::sqlite_vec::load_sqlite_vec(conn)?;
            ffi::libsimple::load_libsimple(conn)?;
            conn.execute_batch(CODEGRAPH_DDL)?;
            Ok(())
        })
        .await
        .unwrap();
        db
    }

    pub(crate) fn file_po(workspace_id: &str, file_path: &str, status: &str) -> CodeGraphFilePo {
        CodeGraphFilePo {
            id: format!("file-{}-{}", workspace_id, file_path),
            workspace_id: workspace_id.to_string(),
            file_path: file_path.to_string(),
            language: Some("rust".to_string()),
            content_hash: Some("hash".to_string()),
            mtime: Some(1000),
            symbol_count: Some(0),
            status: Some(status.to_string()),
            error_msg: None,
            indexed_at: None,
            updated_at: None,
        }
    }

    pub(crate) fn symbol_po(
        workspace_id: &str,
        file_id: &str,
        file_path: &str,
        qualified_name: &str,
    ) -> CodeGraphSymbolPo {
        CodeGraphSymbolPo {
            id: format!("sym-{}-{}", workspace_id, qualified_name),
            workspace_id: workspace_id.to_string(),
            file_id: file_id.to_string(),
            file_path: file_path.to_string(),
            symbol_type: "function".to_string(),
            name: qualified_name.rsplit("::").next().unwrap().to_string(),
            qualified_name: qualified_name.to_string(),
            start_line: 1,
            end_line: 10,
            start_col: None,
            end_col: None,
            signature: Some(format!("fn {}()", qualified_name)),
            doc: None,
            fts_content: Some(format!("{} 函数签名", qualified_name)),
            embedding: None,
            updated_at: None,
        }
    }

    pub(crate) fn ref_po(
        workspace_id: &str,
        source_symbol_id: &str,
        target_name: &str,
        ref_type: &str,
        file_path: &str,
        line: i64,
    ) -> CodeGraphRefPo {
        CodeGraphRefPo {
            id: format!(
                "ref-{}-{}-{}-{}-{}",
                workspace_id, source_symbol_id, ref_type, target_name, line
            ),
            workspace_id: workspace_id.to_string(),
            source_symbol_id: source_symbol_id.to_string(),
            target_symbol_id: None,
            target_name: target_name.to_string(),
            ref_type: ref_type.to_string(),
            file_path: file_path.to_string(),
            line,
            col: None,
            updated_at: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::code_graph_test_util::*;
    use super::*;
    use crate::mapper::code_graph_refs::CodeGraphRefsMapper;
    use crate::mapper::code_graph_symbols::CodeGraphSymbolsMapper;

    #[tokio::test]
    async fn test_upsert_and_get_by_path() {
        let db = test_db().await;
        let mapper = CodeGraphFilesMapperImpl::new(db);

        mapper.upsert(&file_po("ws1", "src/a.rs", "indexed")).await.unwrap();
        mapper.upsert(&file_po("ws1", "src/b.rs", "dirty")).await.unwrap();

        let got = mapper.get_by_path("ws1", "src/a.rs").await.unwrap().unwrap();
        assert_eq!(got.file_path, "src/a.rs");
        assert_eq!(got.status.as_deref(), Some("indexed"));

        // 同一路径重复 upsert 更新而非新增
        let mut updated = file_po("ws1", "src/a.rs", "dirty");
        updated.content_hash = Some("hash2".to_string());
        mapper.upsert(&updated).await.unwrap();
        let got = mapper.get_by_path("ws1", "src/a.rs").await.unwrap().unwrap();
        assert_eq!(got.status.as_deref(), Some("dirty"));
        assert_eq!(got.content_hash.as_deref(), Some("hash2"));
        let paths = mapper.select_all_paths("ws1").await.unwrap();
        assert_eq!(paths, vec!["src/a.rs", "src/b.rs"]);

        assert!(mapper.get_by_path("ws1", "src/none.rs").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn test_select_dirty() {
        let db = test_db().await;
        let mapper = CodeGraphFilesMapperImpl::new(db);

        mapper.upsert(&file_po("ws1", "src/a.rs", "indexed")).await.unwrap();
        mapper.upsert(&file_po("ws1", "src/b.rs", "dirty")).await.unwrap();
        mapper.upsert(&file_po("ws1", "src/c.rs", "failed")).await.unwrap();
        mapper.upsert(&file_po("ws1", "src/d.rs", "stale")).await.unwrap();

        let dirty = mapper.select_dirty("ws1").await.unwrap();
        let paths: Vec<&str> = dirty.iter().map(|p| p.file_path.as_str()).collect();
        assert_eq!(paths, vec!["src/b.rs", "src/c.rs", "src/d.rs"]);
    }

    #[tokio::test]
    async fn test_delete_by_workspace_cascades() {
        let db = test_db().await;
        let files = CodeGraphFilesMapperImpl::new(db.clone());
        let symbols = crate::mapper::code_graph_symbols::CodeGraphSymbolsMapperImpl::new(db.clone());
        let refs = crate::mapper::code_graph_refs::CodeGraphRefsMapperImpl::new(db.clone());

        let file = file_po("ws1", "src/a.rs", "indexed");
        files.upsert(&file).await.unwrap();
        let symbol = symbol_po("ws1", &file.id, "src/a.rs", "a::main");
        symbols.upsert(&symbol).await.unwrap();
        refs.upsert(&ref_po("ws1", &symbol.id, "helper", "call", "src/a.rs", 3))
            .await
            .unwrap();

        files.delete_by_workspace("ws1").await.unwrap();

        assert!(mapper_paths(&files, "ws1").await.is_empty());
        assert!(symbols.select_by_file(&file.id).await.unwrap().is_empty());
        assert!(refs.find_callees(&symbol.id).await.unwrap().is_empty());
    }

    async fn mapper_paths(mapper: &CodeGraphFilesMapperImpl, workspace_id: &str) -> Vec<String> {
        mapper.select_all_paths(workspace_id).await.unwrap()
    }
}
