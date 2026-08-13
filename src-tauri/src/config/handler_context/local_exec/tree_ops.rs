// ==================== 目录树 ====================

use super::file_ops::is_excluded_dir;

pub(super) fn build_directory_tree(path: &std::path::Path, current_depth: usize, max_depth: usize) -> String {
    if current_depth >= max_depth {
        return String::new();
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or(".");
    let mut result = format!("{}{}/\n", "  ".repeat(current_depth), name);
    if let Ok(entries) = std::fs::read_dir(path) {
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let entry_path = entry.path();
            if entry_path.is_dir() {
                if let Some(dir_name) = entry_path.file_name().and_then(|n| n.to_str()) {
                    if is_excluded_dir(dir_name) {
                        continue;
                    }
                }
                result.push_str(&build_directory_tree(&entry_path, current_depth + 1, max_depth));
            } else {
                let file_name = entry_path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                result.push_str(&format!("{}{}\n", "  ".repeat(current_depth + 1), file_name));
            }
        }
    }
    result
}

// ==================== 内容树 ====================

pub(super) fn build_content_tree(path: &std::path::Path, extractor: &crab_chatagent::ContentTreeExtractor, current_depth: usize, max_depth: usize) -> String {
    if current_depth >= max_depth {
        return String::new();
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or(".");
    let mut result = format!("{}{}/\n", "  ".repeat(current_depth), name);
    if let Ok(entries) = std::fs::read_dir(path) {
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let entry_path = entry.path();
            if entry_path.is_dir() {
                if let Some(dir_name) = entry_path.file_name().and_then(|n| n.to_str()) {
                    if is_excluded_dir(dir_name) {
                        continue;
                    }
                }
                result.push_str(&build_content_tree(&entry_path, extractor, current_depth + 1, max_depth));
            } else {
                let file_name = entry_path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                result.push_str(&format!("{}{}\n", "  ".repeat(current_depth + 1), file_name));
                if let Ok(content) = std::fs::read_to_string(&entry_path) {
                    let ext = entry_path.extension().and_then(|e| e.to_str()).unwrap_or("");
                    let tree = extractor.extract_tree_and_render_by_extension(&content, ext);
                    for line in tree.lines() {
                        result.push_str(&format!("{}  {}\n", "  ".repeat(current_depth + 1), line));
                    }
                }
            }
        }
    }
    result
}