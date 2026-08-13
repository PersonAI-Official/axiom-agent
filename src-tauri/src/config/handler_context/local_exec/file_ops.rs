// ==================== 辅助函数 ====================

const EXCLUDED_DIRS: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    "__pycache__",
];

pub(super) fn is_excluded_dir(name: &str) -> bool {
    name.starts_with('.') || EXCLUDED_DIRS.contains(&name)
}

/// 将相对路径拼接工作空间，绝对路径直接返回
pub(super) fn resolve_path(workspace: &str, path: &str) -> std::path::PathBuf {
    let p = std::path::PathBuf::from(path);
    if p.is_absolute() {
        p
    } else {
        std::path::PathBuf::from(workspace).join(path)
    }
}

/// 按 1-based 行号（含首尾）截取文件内容，越界自动收敛，start > end 时返回空串而不 panic
pub(super) fn slice_lines(content: &str, start: usize, end: usize) -> String {
    let lines: Vec<&str> = content.lines().collect();
    let s = start.saturating_sub(1).min(lines.len());
    let e = end.min(lines.len()).max(s);
    let width = e.to_string().len();
    lines[s..e]
        .iter()
        .enumerate()
        .map(|(i, line)| format!("{:>width$} | {}", s + i + 1, line, width = width))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 递归收集目录下全部文件路径（跳过隐藏目录、打包/依赖目录）
pub(super) fn collect_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    if is_excluded_dir(name) {
                        continue;
                    }
                }
                collect_files(&p, out);
            } else {
                out.push(p);
            }
        }
    }
}