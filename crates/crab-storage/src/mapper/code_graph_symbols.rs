//! 代码知识图谱符号节点 Mapper
//!
//! id 为确定性哈希（见 docs/代码知识图谱实施计划.md 4.0），由调用方（crab-codegraph）
//! 生成后随 PO 传入，本层不负责 id 生成。FTS / vec 同步由表触发器完成。

use std::sync::Arc;

use async_trait::async_trait;

use crate::db::DbPool;
use crate::entity::CodeGraphSymbolPo;
use crate::error::{Result, StorageError};

const COLUMNS: &str = "id, workspace_id, file_id, file_path, symbol_type, name, \
     qualified_name, start_line, end_line, start_col, end_col, signature, doc, \
     fts_content, embedding, updated_at";

/// 代码知识图谱符号节点 Mapper trait
#[async_trait]
pub trait CodeGraphSymbolsMapper: Send + Sync {
    async fn upsert(&self, po: &CodeGraphSymbolPo) -> Result<()>;
    async fn delete_by_file(&self, file_id: &str) -> Result<()>;
    async fn select_by_file(&self, file_id: &str) -> Result<Vec<CodeGraphSymbolPo>>;
    async fn select_by_id(
        &self,
        workspace_id: &str,
        symbol_id: &str,
    ) -> Result<Option<CodeGraphSymbolPo>>;
    async fn search_fts(
        &self,
        workspace_id: &str,
        query: &str,
        limit: i64,
    ) -> Result<Vec<CodeGraphSymbolPo>>;
    async fn find_by_qualified_name(
        &self,
        workspace_id: &str,
        qualified_name: &str,
    ) -> Result<Vec<CodeGraphSymbolPo>>;
}

/// 代码知识图谱符号节点 Mapper 实现
pub struct CodeGraphSymbolsMapperImpl {
    db: Arc<DbPool>,
}

impl CodeGraphSymbolsMapperImpl {
    pub fn new(db: Arc<DbPool>) -> Self {
        Self { db }
    }
}

fn map_row(row: &rusqlite::Row) -> rusqlite::Result<CodeGraphSymbolPo> {
    Ok(CodeGraphSymbolPo {
        id: row.get(0)?,
        workspace_id: row.get(1)?,
        file_id: row.get(2)?,
        file_path: row.get(3)?,
        symbol_type: row.get(4)?,
        name: row.get(5)?,
        qualified_name: row.get(6)?,
        start_line: row.get(7)?,
        end_line: row.get(8)?,
        start_col: row.get(9)?,
        end_col: row.get(10)?,
        signature: row.get(11)?,
        doc: row.get(12)?,
        fts_content: row.get(13)?,
        embedding: row.get(14)?,
        updated_at: row.get(15)?,
    })
}

#[async_trait]
impl CodeGraphSymbolsMapper for CodeGraphSymbolsMapperImpl {
    async fn upsert(&self, po: &CodeGraphSymbolPo) -> Result<()> {
        let po = po.clone();
        self.db
            .query(move |conn| {
                conn.execute(
                    "INSERT INTO code_graph_symbols (id, workspace_id, file_id, file_path, \
                     symbol_type, name, qualified_name, start_line, end_line, start_col, end_col, \
                     signature, doc, fts_content, embedding, updated_at) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
                     ON CONFLICT(id) DO UPDATE SET \
                     file_id = excluded.file_id, file_path = excluded.file_path, \
                     symbol_type = excluded.symbol_type, name = excluded.name, \
                     qualified_name = excluded.qualified_name, \
                     start_line = excluded.start_line, end_line = excluded.end_line, \
                     start_col = excluded.start_col, end_col = excluded.end_col, \
                     signature = excluded.signature, doc = excluded.doc, \
                     fts_content = excluded.fts_content, embedding = excluded.embedding, \
                     updated_at = excluded.updated_at",
                    rusqlite::params![
                        po.id,
                        po.workspace_id,
                        po.file_id,
                        po.file_path,
                        po.symbol_type,
                        po.name,
                        po.qualified_name,
                        po.start_line,
                        po.end_line,
                        po.start_col,
                        po.end_col,
                        po.signature,
                        po.doc,
                        po.fts_content,
                        po.embedding,
                        po.updated_at,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn delete_by_file(&self, file_id: &str) -> Result<()> {
        let file_id = file_id.to_string();
        self.db
            .query(move |conn| {
                // 外键级联未全局启用（SQLite 默认关闭），先显式清理以这些符号为 source 的边
                conn.execute(
                    "DELETE FROM code_graph_refs WHERE source_symbol_id IN \
                     (SELECT id FROM code_graph_symbols WHERE file_id = ?)",
                    rusqlite::params![file_id],
                )?;
                conn.execute(
                    "DELETE FROM code_graph_symbols WHERE file_id = ?",
                    rusqlite::params![file_id],
                )?;
                Ok(())
            })
            .await
    }

    async fn select_by_file(&self, file_id: &str) -> Result<Vec<CodeGraphSymbolPo>> {
        let file_id = file_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {COLUMNS} FROM code_graph_symbols \
                     WHERE file_id = ? ORDER BY start_line ASC"
                ))?;
                let rows = stmt.query_map(rusqlite::params![file_id], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn select_by_id(
        &self,
        workspace_id: &str,
        symbol_id: &str,
    ) -> Result<Option<CodeGraphSymbolPo>> {
        let workspace_id = workspace_id.to_string();
        let symbol_id = symbol_id.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {COLUMNS} FROM code_graph_symbols \
                     WHERE workspace_id = ? AND id = ?"
                ))?;
                let mut rows =
                    stmt.query_map(rusqlite::params![workspace_id, symbol_id], map_row)?;
                match rows.next() {
                    Some(row) => Ok(Some(row?)),
                    None => Ok(None),
                }
            })
            .await
    }

    async fn search_fts(
        &self,
        workspace_id: &str,
        query: &str,
        limit: i64,
    ) -> Result<Vec<CodeGraphSymbolPo>> {
        let workspace_id = workspace_id.to_string();
        let query = query.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {COLUMNS} FROM code_graph_symbols \
                     WHERE workspace_id = ? \
                     AND id IN (SELECT id FROM code_graph_symbols_fts WHERE workspace_id = ? \
                     AND fts_content MATCH jieba_query(?)) \
                     ORDER BY updated_at DESC LIMIT ?"
                ))?;
                let rows = stmt.query_map(
                    rusqlite::params![workspace_id, workspace_id, query, limit],
                    map_row,
                )?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }

    async fn find_by_qualified_name(
        &self,
        workspace_id: &str,
        qualified_name: &str,
    ) -> Result<Vec<CodeGraphSymbolPo>> {
        let workspace_id = workspace_id.to_string();
        let qualified_name = qualified_name.to_string();
        self.db
            .query(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {COLUMNS} FROM code_graph_symbols \
                     WHERE workspace_id = ? AND qualified_name = ?"
                ))?;
                let rows =
                    stmt.query_map(rusqlite::params![workspace_id, qualified_name], map_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>().map_err(StorageError::from)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::super::code_graph_files::code_graph_test_util::*;
    use super::*;
    use crate::mapper::code_graph_files::{CodeGraphFilesMapper, CodeGraphFilesMapperImpl};
    use crate::mapper::code_graph_refs::{CodeGraphRefsMapper, CodeGraphRefsMapperImpl};

    #[tokio::test]
    async fn test_upsert_idempotent_on_reparse() {
        let db = test_db().await;
        let files = CodeGraphFilesMapperImpl::new(db.clone());
        let mapper = CodeGraphSymbolsMapperImpl::new(db.clone());

        let file = file_po("ws1", "src/a.rs", "indexed");
        files.upsert(&file).await.unwrap();

        let symbol = symbol_po("ws1", &file.id, "src/a.rs", "a::main");
        mapper.upsert(&symbol).await.unwrap();

        // 重解析同一文件：同 id 符号再次 upsert，内容变化走 UPDATE，不产生重复行
        let mut reparsed = symbol.clone();
        reparsed.start_line = 2;
        reparsed.end_line = 20;
        reparsed.signature = Some("fn main(args: Args)".to_string());
        mapper.upsert(&reparsed).await.unwrap();

        let symbols = mapper.select_by_file(&file.id).await.unwrap();
        assert_eq!(symbols.len(), 1);
        assert_eq!(symbols[0].start_line, 2);
        assert_eq!(symbols[0].signature.as_deref(), Some("fn main(args: Args)"));
    }

    #[tokio::test]
    async fn test_delete_by_file_clears_symbols_and_refs() {
        let db = test_db().await;
        let files = CodeGraphFilesMapperImpl::new(db.clone());
        let mapper = CodeGraphSymbolsMapperImpl::new(db.clone());
        let refs = CodeGraphRefsMapperImpl::new(db.clone());

        let file = file_po("ws1", "src/a.rs", "indexed");
        files.upsert(&file).await.unwrap();
        let symbol = symbol_po("ws1", &file.id, "src/a.rs", "a::main");
        mapper.upsert(&symbol).await.unwrap();
        refs.upsert(&ref_po("ws1", &symbol.id, "helper", "call", "src/a.rs", 3))
            .await
            .unwrap();

        mapper.delete_by_file(&file.id).await.unwrap();

        assert!(mapper.select_by_file(&file.id).await.unwrap().is_empty());
        assert!(refs.find_callees(&symbol.id).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn test_search_fts_trigger_sync() {
        let db = test_db().await;
        let files = CodeGraphFilesMapperImpl::new(db.clone());
        let mapper = CodeGraphSymbolsMapperImpl::new(db.clone());

        let file = file_po("ws1", "src/a.rs", "indexed");
        files.upsert(&file).await.unwrap();

        let mut symbol = symbol_po("ws1", &file.id, "src/a.rs", "a::parse_config");
        symbol.fts_content = Some("parse_config 解析配置文件入口".to_string());
        mapper.upsert(&symbol).await.unwrap();

        let other = symbol_po("ws1", &file.id, "src/a.rs", "a::render_page");
        mapper.upsert(&other).await.unwrap();

        // INSERT 触发器已同步 FTS（"配置文件" 是 jieba 词典中的整词，trigram 需 ≥3 字符）
        let hits = mapper.search_fts("ws1", "配置文件", 10).await.unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].qualified_name, "a::parse_config");

        // UPDATE 触发器同步：内容改走后查不到旧词
        let mut updated = symbol.clone();
        updated.fts_content = Some("load_settings 加载设置".to_string());
        mapper.upsert(&updated).await.unwrap();
        assert!(mapper.search_fts("ws1", "配置文件", 10).await.unwrap().is_empty());
        let hits = mapper.search_fts("ws1", "settings", 10).await.unwrap();
        assert_eq!(hits.len(), 1);

        // DELETE 触发器同步
        mapper.delete_by_file(&file.id).await.unwrap();
        assert!(mapper.search_fts("ws1", "settings", 10).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn test_find_by_qualified_name() {
        let db = test_db().await;
        let files = CodeGraphFilesMapperImpl::new(db.clone());
        let mapper = CodeGraphSymbolsMapperImpl::new(db.clone());

        let file = file_po("ws1", "src/a.rs", "indexed");
        files.upsert(&file).await.unwrap();
        mapper
            .upsert(&symbol_po("ws1", &file.id, "src/a.rs", "a::main"))
            .await
            .unwrap();

        let found = mapper.find_by_qualified_name("ws1", "a::main").await.unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "main");
        assert!(mapper.find_by_qualified_name("ws1", "a::none").await.unwrap().is_empty());
        assert!(mapper.find_by_qualified_name("ws2", "a::main").await.unwrap().is_empty());
    }
}

