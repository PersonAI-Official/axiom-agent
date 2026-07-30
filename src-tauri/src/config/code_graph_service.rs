//! 代码知识图谱索引服务
//!
//! 桥接 `crab-codegraph`（解析层）与 `crab-storage`（持久化层），
//! 提供工作区级全量重建与符号检索能力，由 `TauriCodeGraphHandler` 注入到智能体工具。
//!
//! 解析为 CPU 密集同步代码，经 `tokio::task::spawn_blocking` 投递到阻塞线程池执行；
//! 同一 workspace 的并发索引用 per-workspace 互斥锁串行化，避免并发写图。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::Mutex;

use crab_codegraph::id::symbol_id as compute_symbol_id;
use crab_codegraph::{CodeGraphIndexer, ParsedFile, RefDto, SymbolDto};
use crab_storage::{
    CodeGraphFilePo, CodeGraphFilesMapper, CodeGraphRefPo, CodeGraphRefsMapper, CodeGraphSymbolPo,
    CodeGraphSymbolsMapper, WorkspaceInfoMapper,
};

/// 代码知识图谱索引服务
pub struct CodeGraphService {
    workspace_info_mapper: Arc<dyn WorkspaceInfoMapper>,
    files_mapper: Arc<dyn CodeGraphFilesMapper>,
    symbols_mapper: Arc<dyn CodeGraphSymbolsMapper>,
    refs_mapper: Arc<dyn CodeGraphRefsMapper>,
    /// per-workspace 互斥锁，避免并发写图
    locks: Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>,
}

impl CodeGraphService {
    pub fn new(
        workspace_info_mapper: Arc<dyn WorkspaceInfoMapper>,
        files_mapper: Arc<dyn CodeGraphFilesMapper>,
        symbols_mapper: Arc<dyn CodeGraphSymbolsMapper>,
        refs_mapper: Arc<dyn CodeGraphRefsMapper>,
    ) -> Self {
        Self {
            workspace_info_mapper,
            files_mapper,
            symbols_mapper,
            refs_mapper,
            locks: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// 获取（或创建）workspace 级互斥锁
    async fn workspace_lock(&self, workspace_id: &str) -> Arc<Mutex<()>> {
        let mut locks = self.locks.lock().await;
        locks
            .entry(workspace_id.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    /// 全量重建指定 workspace 的代码图谱
    ///
    /// 清空已有数据 -> 遍历 + 解析 -> 入库。同一 workspace 串行执行。
    pub async fn rebuild_workspace(&self, workspace_id: &str) -> Result<(), String> {
        let lock = self.workspace_lock(workspace_id).await;
        let _guard = lock.lock().await;

        // 1. 解析 workspace 路径
        let ws = self
            .workspace_info_mapper
            .get_by_id(workspace_id)
            .await
            .map_err(|e| format!("查询工作空间失败: {}", e))?
            .ok_or_else(|| format!("工作空间不存在: {}", workspace_id))?;
        let abs_path = ws
            .absolute_path
            .ok_or_else(|| "工作空间未配置绝对路径".to_string())?;
        let root = PathBuf::from(&abs_path);
        if !root.is_dir() {
            return Err(format!("工作空间目录不存在: {}", abs_path));
        }

        // 2. 清空旧索引（含 symbols/refs/files，mapper 内部已显式级联清理）
        self.files_mapper
            .delete_by_workspace(workspace_id)
            .await
            .map_err(|e| format!("清空旧索引失败: {}", e))?;

        // 3. 遍历 + 解析（CPU 密集，spawn_blocking）
        let indexer = CodeGraphIndexer::new(workspace_id);
        let parsed_files = tokio::task::spawn_blocking(move || indexer.index_workspace(&root))
            .await
            .map_err(|e| format!("解析任务调度失败: {}", e))?
            .map_err(|e| format!("解析失败: {}", e))?;

        // 4. 持久化
        let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
        let total = parsed_files.len();
        let mut symbols_count = 0usize;
        for pf in &parsed_files {
            match self.persist_parsed_file(workspace_id, pf, &now).await {
                Ok(n) => symbols_count += n,
                Err(e) => {
                    tracing::warn!(path = %pf.path, error = %e, "codegraph: 持久化文件失败，跳过");
                }
            }
        }
        tracing::info!(
            workspace_id,
            files = total,
            symbols = symbols_count,
            "codegraph: 工作区全量重建完成"
        );
        Ok(())
    }

    /// 持久化单个解析文件：upsert file -> 清旧 refs -> upsert symbols + refs
    ///
    /// 返回该文件的符号数量。
    async fn persist_parsed_file(
        &self,
        workspace_id: &str,
        pf: &ParsedFile,
        now: &str,
    ) -> Result<usize, String> {
        let file_id = compute_symbol_id(workspace_id, &pf.path, &pf.path, "file");

        // file 索引记录
        let file_po = CodeGraphFilePo {
            id: file_id.clone(),
            workspace_id: workspace_id.to_string(),
            file_path: pf.path.clone(),
            language: Some(pf.language.clone()),
            content_hash: Some(pf.content_hash.clone()),
            mtime: None,
            symbol_count: Some(pf.symbols.len() as i64),
            status: Some("indexed".to_string()),
            error_msg: None,
            indexed_at: Some(now.to_string()),
            updated_at: Some(now.to_string()),
        };
        self.files_mapper
            .upsert(&file_po)
            .await
            .map_err(|e| e.to_string())?;

        // 重解析前清掉该文件旧 refs（同 id 符号走 upsert UPDATE，无需清 symbols）
        self.refs_mapper
            .delete_by_source_file(workspace_id, &pf.path)
            .await
            .map_err(|e| e.to_string())?;

        // symbols
        for sym in &pf.symbols {
            let po = symbol_dto_to_po(workspace_id, &file_id, &pf.path, sym, now);
            self.symbols_mapper
                .upsert(&po)
                .await
                .map_err(|e| e.to_string())?;
        }

        // refs（target_symbol_id 留空，回填在 Phase 2）
        for rf in &pf.refs {
            let po = ref_dto_to_po(workspace_id, &pf.path, rf, now);
            self.refs_mapper
                .upsert(&po)
                .await
                .map_err(|e| e.to_string())?;
        }

        Ok(pf.symbols.len())
    }

    /// FTS 符号检索（Phase 1 仅 FTS；vec/RRF 融合为 Phase 2）
    pub async fn search_symbols_fts(
        &self,
        workspace_id: &str,
        query: &str,
        symbol_type: Option<&str>,
        limit: usize,
    ) -> Vec<CodeGraphSymbolPo> {
        let mut hits = self
            .symbols_mapper
            .search_fts(workspace_id, query, limit as i64)
            .await
            .unwrap_or_default();
        if let Some(st) = symbol_type {
            hits.retain(|s| s.symbol_type == st);
        }
        hits
    }

    /// 按 ID 获取符号
    pub async fn get_symbol(
        &self,
        workspace_id: &str,
        symbol_id: &str,
    ) -> Option<CodeGraphSymbolPo> {
        self.symbols_mapper
            .select_by_id(workspace_id, symbol_id)
            .await
            .ok()
            .flatten()
    }

    /// 获取文件内全部符号
    pub async fn get_file_symbols(
        &self,
        workspace_id: &str,
        file_path: &str,
    ) -> Vec<CodeGraphSymbolPo> {
        match self
            .files_mapper
            .get_by_path(workspace_id, file_path)
            .await
            .ok()
            .flatten()
        {
            Some(file_po) => self
                .symbols_mapper
                .select_by_file(&file_po.id)
                .await
                .unwrap_or_default(),
            None => Vec::new(),
        }
    }

    /// 获取 workspace 索引状态摘要
    pub async fn workspace_status(&self, workspace_id: &str) -> CodeGraphStatus {
        let paths = self
            .files_mapper
            .select_all_paths(workspace_id)
            .await
            .unwrap_or_default();
        let dirty = self
            .files_mapper
            .select_dirty(workspace_id)
            .await
            .unwrap_or_default();
        CodeGraphStatus {
            indexed_files: paths.len(),
            dirty_files: dirty.len(),
        }
    }
}

/// workspace 代码图谱索引状态摘要
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeGraphStatus {
    /// 已索引文件数
    pub indexed_files: usize,
    /// 待重建/失败的文件数
    pub dirty_files: usize,
}

fn symbol_dto_to_po(
    workspace_id: &str,
    file_id: &str,
    file_path: &str,
    sym: &SymbolDto,
    now: &str,
) -> CodeGraphSymbolPo {
    CodeGraphSymbolPo {
        id: sym.id.clone(),
        workspace_id: workspace_id.to_string(),
        file_id: file_id.to_string(),
        file_path: file_path.to_string(),
        symbol_type: sym.symbol_type.as_str().to_string(),
        name: sym.name.clone(),
        qualified_name: sym.qualified_name.clone(),
        start_line: sym.start_line as i64,
        end_line: sym.end_line as i64,
        start_col: Some(sym.start_col as i64),
        end_col: Some(sym.end_col as i64),
        signature: sym.signature.clone(),
        doc: sym.doc.clone(),
        fts_content: Some(build_fts_content(sym)),
        embedding: None,
        updated_at: Some(now.to_string()),
    }
}

fn build_fts_content(sym: &SymbolDto) -> String {
    let mut parts: Vec<String> = vec![sym.qualified_name.clone(), sym.name.clone()];
    if let Some(sig) = &sym.signature {
        parts.push(sig.clone());
    }
    if let Some(doc) = &sym.doc {
        parts.push(doc.clone());
    }
    parts.join(" ")
}

fn ref_dto_to_po(workspace_id: &str, file_path: &str, rf: &RefDto, now: &str) -> CodeGraphRefPo {
    CodeGraphRefPo {
        id: rf.id.clone(),
        workspace_id: workspace_id.to_string(),
        source_symbol_id: rf.source_symbol_id.clone(),
        target_symbol_id: None,
        target_name: rf.target_name.clone(),
        ref_type: rf.ref_type.as_str().to_string(),
        file_path: file_path.to_string(),
        line: rf.line as i64,
        col: Some(rf.col as i64),
        updated_at: Some(now.to_string()),
    }
}
