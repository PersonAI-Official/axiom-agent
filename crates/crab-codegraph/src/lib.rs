pub mod dto;
pub mod error;
pub mod id;
pub mod parser;
pub mod walker;

use std::path::Path;
use std::sync::Arc;

pub use dto::{ParsedFile, RefDto, RefType, SymbolDto, SymbolType};
pub use error::CodeGraphError;
pub use parser::{GoParser, JavaParser, JavaScriptParser, LanguageParser, RustParser, TypeScriptParser, VueParser};
pub use walker::{walk_workspace, WalkEntry, WalkerConfig};

pub struct CodeGraphIndexer {
    workspace_id: String,
    parsers: Vec<Arc<dyn LanguageParser>>,
    walker_config: WalkerConfig,
}

impl CodeGraphIndexer {
    pub fn new(workspace_id: impl Into<String>) -> Self {
        Self {
            workspace_id: workspace_id.into(),
            parsers: vec![
                Arc::new(RustParser::new()),
                Arc::new(JavaParser::new()),
                Arc::new(GoParser::new()),
                Arc::new(JavaScriptParser::new()),
                Arc::new(TypeScriptParser::new()),
                Arc::new(VueParser::new()),
            ],
            walker_config: WalkerConfig::default(),
        }
    }

    pub fn with_walker_config(mut self, config: WalkerConfig) -> Self {
        self.walker_config = config;
        self
    }

    pub fn register_parser(&mut self, parser: Arc<dyn LanguageParser>) {
        self.parsers.push(parser);
    }

    pub fn supported_extensions(&self) -> Vec<&'static str> {
        let mut exts: Vec<&'static str> = Vec::new();
        for parser in &self.parsers {
            for ext in parser.extensions() {
                if !exts.contains(ext) {
                    exts.push(ext);
                }
            }
        }
        exts
    }

    pub fn parser_for_extension(&self, extension: &str) -> Option<&Arc<dyn LanguageParser>> {
        self.parsers
            .iter()
            .find(|p| p.extensions().contains(&extension))
    }

    pub fn parse_file(&self, rel_path: &str, source: &str) -> Result<Option<ParsedFile>, CodeGraphError> {
        let extension = Path::new(rel_path)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("");
        let Some(parser) = self.parser_for_extension(extension) else {
            return Ok(None);
        };
        parser
            .parse(&self.workspace_id, rel_path, source)
            .map(Some)
    }

    pub fn index_workspace(&self, root: &Path) -> Result<Vec<ParsedFile>, CodeGraphError> {
        let extensions = self.supported_extensions();
        let entries = walk_workspace(root, &self.walker_config, &extensions)?;
        let mut parsed_files = Vec::with_capacity(entries.len());
        for entry in entries {
            let bytes = match std::fs::read(&entry.abs_path) {
                Ok(bytes) => bytes,
                Err(err) => {
                    tracing::warn!(path = %entry.rel_path, error = %err, "codegraph: read file failed, skipped");
                    continue;
                }
            };
            let source = match String::from_utf8(bytes) {
                Ok(source) => source,
                Err(_) => {
                    tracing::warn!(path = %entry.rel_path, "codegraph: file is not utf-8, skipped");
                    continue;
                }
            };
            match self.parse_file(&entry.rel_path, &source) {
                Ok(Some(parsed)) => parsed_files.push(parsed),
                Ok(None) => {}
                Err(err) => {
                    tracing::warn!(path = %entry.rel_path, error = %err, "codegraph: parse failed, skipped");
                }
            }
        }
        parsed_files.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(parsed_files)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn index_workspace_parses_rust_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("src/lib.rs"),
            "/// doc\npub struct Foo;\nimpl Foo { pub fn bar(&self) {} }\n",
        )
        .unwrap();
        fs::write(root.join("src/main.rs"), "fn main() { helper(); }\nfn helper() {}\n").unwrap();
        fs::write(root.join("notes.txt"), "ignored").unwrap();

        let indexer = CodeGraphIndexer::new("ws1");
        let parsed = indexer.index_workspace(root).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].path, "src/lib.rs");
        assert_eq!(parsed[0].language, "rust");
        assert!(parsed[0]
            .symbols
            .iter()
            .any(|s| s.qualified_name == "Foo::bar" && s.symbol_type == SymbolType::Method));
        assert!(parsed[1]
            .refs
            .iter()
            .any(|r| r.ref_type == RefType::Call && r.target_name == "helper"));

        let again = indexer.index_workspace(root).unwrap();
        for (a, b) in parsed.iter().zip(again.iter()) {
            assert_eq!(a.content_hash, b.content_hash);
            assert!(a.symbols.iter().zip(b.symbols.iter()).all(|(x, y)| x.id == y.id));
        }
    }

    #[test]
    fn index_workspace_parses_multiple_languages() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("lib.rs"), "fn main() { helper(); }\nfn helper() {}\n").unwrap();
        fs::write(root.join("App.java"), "class App { void run() {} }\n").unwrap();
        fs::write(root.join("main.go"), "package main\n\nfunc main() {}\n").unwrap();
        fs::write(root.join("app.ts"), "function run(): void {}\n").unwrap();
        fs::write(
            root.join("App.vue"),
            "<template><div/></template>\n<script>\nfunction boot() {}\n</script>\n",
        )
        .unwrap();
        fs::write(root.join("notes.txt"), "ignored").unwrap();

        let indexer = CodeGraphIndexer::new("ws1");
        let parsed = indexer.index_workspace(root).unwrap();
        assert_eq!(parsed.len(), 5);
        let language_of = |path: &str| {
            parsed
                .iter()
                .find(|p| p.path == path)
                .map(|p| p.language.as_str())
        };
        assert_eq!(language_of("lib.rs"), Some("rust"));
        assert_eq!(language_of("App.java"), Some("java"));
        assert_eq!(language_of("main.go"), Some("go"));
        assert_eq!(language_of("app.ts"), Some("typescript"));
        assert_eq!(language_of("App.vue"), Some("vue"));
        assert!(parsed
            .iter()
            .find(|p| p.path == "App.vue")
            .unwrap()
            .symbols
            .iter()
            .any(|s| s.qualified_name == "boot" && s.symbol_type == SymbolType::Function));
    }

    #[test]
    fn parse_file_returns_none_for_unknown_extension() {
        let indexer = CodeGraphIndexer::new("ws1");
        assert!(indexer.parse_file("a.txt", "hello").unwrap().is_none());
    }
}
