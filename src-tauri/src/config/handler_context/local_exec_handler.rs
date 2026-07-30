//! 本地工具执行处理器实现
//!
//! 本地文件/命令工具已随非运维功能整体移除，仅保留工作空间语义搜索
//! （`search_code`），供主智能体收到用户问题后的背景知识前置检索使用。

use crab_chatagent::handler::{CodeSearchResult, ToolLocalExecHandler};

// ==================== ToolLocalExecHandler ====================

pub(super) struct TauriToolLocalExecHandler {
    pub(super) workspace: String,
}

impl ToolLocalExecHandler for TauriToolLocalExecHandler {
    fn search_code(&self, query: &str, path: &str) -> Vec<CodeSearchResult> {
        let full_path = resolve_path(&self.workspace, path);
        let mut results = Vec::new();
        search_code_recursive(&full_path, query, &mut results);
        results
    }
}

// ==================== 辅助函数 ====================

fn resolve_path(workspace: &str, path: &str) -> std::path::PathBuf {
    let p = std::path::PathBuf::from(path);
    if p.is_absolute() {
        p
    } else {
        std::path::PathBuf::from(workspace).join(path)
    }
}

fn search_code_recursive(dir: &std::path::Path, query: &str, results: &mut Vec<CodeSearchResult>) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    if name.starts_with('.') || name == "node_modules" || name == "target" {
                        continue;
                    }
                }
                search_code_recursive(&path, query, results);
            } else if path.is_file() {
                if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                    if !["rs", "java", "py", "js", "ts", "go", "c", "cpp", "h", "vue", "jsx", "tsx"].contains(&ext) {
                        continue;
                    }
                    if let Ok(content) = std::fs::read_to_string(&path) {
                        let lines: Vec<&str> = content.lines().collect();
                        for (i, line) in lines.iter().enumerate() {
                            if line.to_lowercase().contains(&query.to_lowercase()) {
                                let start = i.saturating_sub(2);
                                let end = (i + 3).min(lines.len());
                                results.push(CodeSearchResult {
                                    file_path: path.to_string_lossy().to_string(),
                                    line_start: start + 1,
                                    line_end: end,
                                    score: 1.0,
                                    snippet: lines[start..end].join("\n"),
                                });
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_code_finds_matching_snippet() {
        let root = std::env::temp_dir().join(format!("ops-search-code-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/main.rs"), "fn main() {\n    println!(\"hello\");\n}\n").unwrap();
        std::fs::write(root.join("src/readme.md"), "fn main() {}\n").unwrap();

        let handler = TauriToolLocalExecHandler {
            workspace: root.to_string_lossy().to_string(),
        };
        let results = handler.search_code("println", "");
        assert_eq!(results.len(), 1);
        assert!(results[0].file_path.ends_with("main.rs"));
        assert!(results[0].snippet.contains("println!"));

        let _ = std::fs::remove_dir_all(&root);
    }
}
