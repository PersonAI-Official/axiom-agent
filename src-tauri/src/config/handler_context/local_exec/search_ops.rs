use super::file_ops::is_excluded_dir;
use crab_chatagent::handler::{
    CodeSearchResult, GrepOptions, GrepResult, GREP_MAX_RESULTS, SEARCH_CODE_MAX_FILES,
};

// ==================== GrepMatcher ====================

/// grep 行匹配器：优先按正则匹配，正则编译失败时回退为子串匹配
pub(super) enum GrepMatcher {
    Regex(regex::Regex),
    Plain { pattern: String, case_insensitive: bool },
}

impl GrepMatcher {
    pub(super) fn new(pattern: &str, options: &GrepOptions) -> Self {
        match regex::RegexBuilder::new(pattern)
            .case_insensitive(options.case_insensitive)
            .multi_line(options.multiline)
            .build()
        {
            Ok(re) => GrepMatcher::Regex(re),
            Err(e) => {
                tracing::warn!("[local-tool] grep 正则编译失败，回退子串匹配: {}", e);
                GrepMatcher::Plain {
                    pattern: if options.case_insensitive {
                        pattern.to_lowercase()
                    } else {
                        pattern.to_string()
                    },
                    case_insensitive: options.case_insensitive,
                }
            }
        }
    }

    pub(super) fn is_match(&self, line: &str) -> bool {
        match self {
            GrepMatcher::Regex(re) => re.is_match(line),
            GrepMatcher::Plain { pattern, case_insensitive } => {
                if *case_insensitive {
                    line.to_lowercase().contains(pattern.as_str())
                } else {
                    line.contains(pattern.as_str())
                }
            }
        }
    }
}

// ==================== grep ====================

pub(super) fn grep_recursive(dir: &std::path::Path, matcher: &GrepMatcher, file_pattern: Option<&str>, results: &mut Vec<GrepResult>) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            if results.len() >= GREP_MAX_RESULTS {
                return;
            }
            let path = entry.path();
            if path.is_dir() {
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    if is_excluded_dir(name) {
                        continue;
                    }
                }
                grep_recursive(&path, matcher, file_pattern, results);
            } else if path.is_file() {
                if let Some(fp) = file_pattern {
                    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    if !matches_glob(fp, name) {
                        continue;
                    }
                }
                if let Ok(content) = std::fs::read_to_string(&path) {
                    for (i, line) in content.lines().enumerate() {
                        if results.len() >= GREP_MAX_RESULTS {
                            return;
                        }
                        if matcher.is_match(line) {
                            results.push(GrepResult {
                                file_path: path.to_string_lossy().to_string(),
                                line_number: i + 1,
                                line_content: line.to_string(),
                            });
                        }
                    }
                }
            }
        }
    }
}

// ==================== glob ====================

pub(super) fn glob_recursive(dir: &std::path::Path, root: &std::path::Path, pattern: &str, results: &mut Vec<String>, depth: usize) {
    if depth > 5 {
        return;
    }
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if path.is_dir() {
                if is_excluded_dir(name) {
                    continue;
                }
                glob_recursive(&path, root, pattern, results, depth + 1);
            } else {
                let rel = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                if matches_glob(pattern, &rel) {
                    results.push(path.to_string_lossy().to_string());
                }
            }
        }
    }
}

// ==================== glob 匹配 ====================

/// Glob 匹配：`*`/`?` 在路径段内生效且锚定首尾，`**` 段匹配任意层级目录；
/// 不含 `/` 的模式按文件名（路径最后一段）匹配
pub(super) fn matches_glob(pattern: &str, rel_path: &str) -> bool {
    let pattern = pattern.replace('\\', "/");
    if pattern == "*" || pattern == "**" || pattern == "**/*" {
        return true;
    }
    if !pattern.contains('/') {
        let name = rel_path.rsplit('/').next().unwrap_or(rel_path);
        return match_glob_segment(&pattern, name);
    }
    let pat_segs: Vec<&str> = pattern.split('/').collect();
    let path_segs: Vec<&str> = rel_path.split('/').collect();
    match_glob_segments(&pat_segs, &path_segs)
}

fn match_glob_segments(pat: &[&str], path: &[&str]) -> bool {
    if pat.is_empty() {
        return path.is_empty();
    }
    if pat[0] == "**" {
        for skip in 0..=path.len() {
            if match_glob_segments(&pat[1..], &path[skip..]) {
                return true;
            }
        }
        return false;
    }
    if path.is_empty() {
        return false;
    }
    match_glob_segment(pat[0], path[0]) && match_glob_segments(&pat[1..], &path[1..])
}

/// 单个路径段内的通配匹配：`*` 匹配任意字符序列，`?` 匹配单个字符，整体锚定
fn match_glob_segment(pat: &str, name: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    let n: Vec<char> = name.chars().collect();
    let (mut i, mut j) = (0usize, 0usize);
    let (mut star, mut mark) = (usize::MAX, 0usize);
    while j < n.len() {
        if i < p.len() && (p[i] == '?' || p[i] == n[j]) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = i;
            mark = j;
            i += 1;
        } else if star != usize::MAX {
            i = star + 1;
            mark += 1;
            j = mark;
        } else {
            return false;
        }
    }
    while i < p.len() && p[i] == '*' {
        i += 1;
    }
    i == p.len()
}

// ==================== search_code ====================

pub(super) fn search_code_recursive(dir: &std::path::Path, query: &str, results: &mut Vec<CodeSearchResult>) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            if results.len() >= SEARCH_CODE_MAX_FILES {
                return;
            }
            let path = entry.path();
            if path.is_dir() {
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    if is_excluded_dir(name) {
                        continue;
                    }
                }
                search_code_recursive(&path, query, results);
            } else if path.is_file() {
                search_code_in_file(&path, query, results);
            }
        }
    }
}

/// 在单个代码文件中按大小写不敏感子串匹配，返回首条命中及其上下文片段；非代码扩展名跳过
pub(super) fn search_code_in_file(path: &std::path::Path, query: &str, results: &mut Vec<CodeSearchResult>) {
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        if !["rs", "java", "py", "js", "ts", "go", "c", "cpp", "h", "vue", "jsx", "tsx"].contains(&ext) {
            return;
        }
        if let Ok(content) = std::fs::read_to_string(path) {
            // 查询串的大小写归一化只做一次：逐行 `to_lowercase()` 本身已是一次分配，
            // 再把 query 放进循环里重复归一化，等于每行多一次分配（大工作空间下可观）
            let needle = query.to_lowercase();
            let lines: Vec<&str> = content.lines().collect();
            for (i, line) in lines.iter().enumerate() {
                if line.to_lowercase().contains(&needle) {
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