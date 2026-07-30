use std::path::{Path, PathBuf};

use ignore::WalkBuilder;

use crate::error::CodeGraphError;

pub const DEFAULT_MAX_FILE_SIZE: u64 = 1024 * 1024;
pub const DEFAULT_MAX_FILES: usize = 20_000;

const BUILTIN_BLACKLIST: [&str; 8] = [
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    "__pycache__",
    ".idea",
    ".vscode",
];

#[derive(Debug, Clone)]
pub struct WalkerConfig {
    pub max_file_size: u64,
    pub max_files: usize,
    pub extra_blacklist: Vec<String>,
}

impl Default for WalkerConfig {
    fn default() -> Self {
        Self {
            max_file_size: DEFAULT_MAX_FILE_SIZE,
            max_files: DEFAULT_MAX_FILES,
            extra_blacklist: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct WalkEntry {
    pub abs_path: PathBuf,
    pub rel_path: String,
    pub size: u64,
    pub extension: String,
}

pub fn walk_workspace(
    root: &Path,
    config: &WalkerConfig,
    extensions: &[&str],
) -> Result<Vec<WalkEntry>, CodeGraphError> {
    let mut blacklist: Vec<String> = BUILTIN_BLACKLIST.iter().map(|s| s.to_string()).collect();
    blacklist.extend(config.extra_blacklist.iter().cloned());

    let mut builder = WalkBuilder::new(root);
    builder
        .standard_filters(true)
        .require_git(false)
        .filter_entry(move |entry| {
            let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            !is_dir || !blacklist.iter().any(|b| b.as_str() == entry.file_name())
        });

    let mut entries = Vec::new();
    for result in builder.build() {
        let entry = result.map_err(|e| CodeGraphError::Walk(e.to_string()))?;
        if entry.path() == root {
            continue;
        }
        let is_file = entry.file_type().map(|t| t.is_file()).unwrap_or(false);
        if !is_file {
            continue;
        }
        let extension = entry
            .path()
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_string();
        if !extensions.iter().any(|e| *e == extension) {
            continue;
        }
        let metadata = entry
            .metadata()
            .map_err(|e| CodeGraphError::Walk(e.to_string()))?;
        let size = metadata.len();
        if size > config.max_file_size {
            tracing::warn!(
                path = %entry.path().display(),
                size,
                "codegraph: skip file exceeding max_file_size"
            );
            continue;
        }
        let rel_path = entry
            .path()
            .strip_prefix(root)
            .map_err(|e| CodeGraphError::Walk(e.to_string()))?
            .to_string_lossy()
            .replace('\\', "/");
        entries.push(WalkEntry {
            abs_path: entry.path().to_path_buf(),
            rel_path,
            size,
            extension,
        });
    }

    entries.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    if entries.len() > config.max_files {
        tracing::warn!(
            total = entries.len(),
            max_files = config.max_files,
            "codegraph: workspace file count exceeds limit, truncating by path order"
        );
        entries.truncate(config.max_files);
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn rel_paths(entries: &[WalkEntry]) -> Vec<&str> {
        entries.iter().map(|e| e.rel_path.as_str()).collect()
    }

    fn build_fixture() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/lib.rs"), "pub fn a() {}").unwrap();
        fs::write(root.join("src/main.rs"), "fn main() {}").unwrap();
        fs::write(root.join("README.txt"), "not rust").unwrap();
        fs::write(root.join(".gitignore"), "ignored.rs\n").unwrap();
        fs::write(root.join("ignored.rs"), "fn x() {}").unwrap();
        for black in BUILTIN_BLACKLIST {
            fs::create_dir_all(root.join(black)).unwrap();
            fs::write(root.join(black).join("skip.rs"), "fn y() {}").unwrap();
        }
        fs::write(root.join("big.rs"), "x".repeat(2048)).unwrap();
        dir
    }

    #[test]
    fn respects_blacklist_gitignore_and_extension() {
        let dir = build_fixture();
        let config = WalkerConfig {
            max_file_size: 1024,
            ..Default::default()
        };
        let entries = walk_workspace(dir.path(), &config, &["rs"]).unwrap();
        assert_eq!(rel_paths(&entries), vec!["src/lib.rs", "src/main.rs"]);
    }

    #[test]
    fn enforces_max_files_sorted_truncation() {
        let dir = build_fixture();
        let config = WalkerConfig {
            max_file_size: 4096,
            max_files: 1,
            ..Default::default()
        };
        let entries = walk_workspace(dir.path(), &config, &["rs"]).unwrap();
        assert_eq!(rel_paths(&entries), vec!["big.rs"]);
    }

    #[test]
    fn skips_files_over_size_limit() {
        let dir = build_fixture();
        let config = WalkerConfig {
            max_file_size: 1024,
            ..Default::default()
        };
        let entries = walk_workspace(dir.path(), &config, &["rs"]).unwrap();
        assert!(!entries.iter().any(|e| e.rel_path == "big.rs"));
    }

    #[test]
    fn extension_filter_is_required() {
        let dir = build_fixture();
        let entries = walk_workspace(dir.path(), &WalkerConfig::default(), &["txt"]).unwrap();
        assert_eq!(rel_paths(&entries), vec!["README.txt"]);
    }
}
