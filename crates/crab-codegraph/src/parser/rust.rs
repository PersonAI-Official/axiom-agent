use tree_sitter::{Language, Node, Parser as TsParser};

use crate::dto::{ParsedFile, RefDto, RefType, SymbolDto, SymbolType};
use crate::error::CodeGraphError;
use crate::id::{content_hash, ref_id, symbol_id};
use crate::parser::LanguageParser;

pub struct RustParser {
    language: Language,
}

impl Default for RustParser {
    fn default() -> Self {
        Self::new()
    }
}

impl RustParser {
    pub fn new() -> Self {
        Self {
            language: tree_sitter_rust::LANGUAGE.into(),
        }
    }
}

impl LanguageParser for RustParser {
    fn language(&self) -> &'static str {
        "rust"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["rs"]
    }

    fn parse(&self, workspace_id: &str, file_path: &str, source: &str) -> Result<ParsedFile, CodeGraphError> {
        let mut ts_parser = TsParser::new();
        ts_parser
            .set_language(&self.language)
            .map_err(|e| CodeGraphError::Parse(e.to_string()))?;
        let tree = ts_parser
            .parse(source, None)
            .ok_or_else(|| CodeGraphError::Parse("tree-sitter returned no tree".to_string()))?;

        let mut ctx = Ctx {
            source: source.as_bytes(),
            workspace_id,
            file_path,
            symbols: Vec::new(),
            refs: Vec::new(),
            scope: Vec::new(),
            containers: Vec::new(),
            symbol_stack: Vec::new(),
        };

        let file_name = file_path.rsplit('/').next().unwrap_or(file_path);
        let file_id = symbol_id(workspace_id, file_path, file_path, SymbolType::File.as_str());
        let end_line = source.lines().count().max(1) as u32;
        ctx.symbols.push(SymbolDto {
            id: file_id.clone(),
            symbol_type: SymbolType::File,
            name: file_name.to_string(),
            qualified_name: file_path.to_string(),
            start_line: 1,
            end_line,
            start_col: 0,
            end_col: 0,
            signature: None,
            doc: None,
        });
        ctx.symbol_stack.push(file_id);

        ctx.visit(tree.root_node());

        let mut seen = std::collections::HashSet::new();
        ctx.refs.retain(|r| seen.insert(r.id.clone()));

        Ok(ParsedFile {
            path: file_path.to_string(),
            language: self.language().to_string(),
            content_hash: content_hash(source.as_bytes()),
            symbols: ctx.symbols,
            refs: ctx.refs,
        })
    }
}

struct Ctx<'a> {
    source: &'a [u8],
    workspace_id: &'a str,
    file_path: &'a str,
    symbols: Vec<SymbolDto>,
    refs: Vec<RefDto>,
    scope: Vec<String>,
    containers: Vec<&'static str>,
    symbol_stack: Vec<String>,
}

impl<'a> Ctx<'a> {
    fn text(&self, node: Node) -> String {
        node.utf8_text(self.source).unwrap_or("").to_string()
    }

    fn visit(&mut self, node: Node) {
        match node.kind() {
            "mod_item" => self.visit_named_container(node, SymbolType::Module),
            "struct_item" | "enum_item" | "trait_item" => self.visit_named_container(node, SymbolType::Class),
            "impl_item" => {
                let scope_name = node
                    .child_by_field_name("type")
                    .map(|n| self.text(n))
                    .unwrap_or_else(|| "impl".to_string());
                self.scope.push(scope_name);
                self.containers.push("impl_item");
                if let Some(body) = node.child_by_field_name("body") {
                    self.visit(body);
                }
                self.containers.pop();
                self.scope.pop();
            }
            "function_item" => {
                let symbol_type = if matches!(
                    self.containers.last().copied(),
                    Some("impl_item") | Some("trait_item")
                ) {
                    SymbolType::Method
                } else {
                    SymbolType::Function
                };
                self.visit_named_container(node, symbol_type);
            }
            "function_signature_item" => {
                if let Some(name_node) = node.child_by_field_name("name") {
                    let name = self.text(name_node);
                    self.push_symbol(node, SymbolType::Method, &name);
                }
            }
            "field_declaration" | "enum_variant" | "const_item" | "static_item" => {
                if let Some(name_node) = node.child_by_field_name("name") {
                    let name = self.text(name_node);
                    self.push_symbol(node, SymbolType::Field, &name);
                }
            }
            "use_declaration" => {
                if let Some(arg) = node.child_by_field_name("argument") {
                    let target = self.text(arg);
                    self.add_ref(node, RefType::Import, &target);
                }
            }
            "call_expression" => {
                if let Some(func) = node.child_by_field_name("function") {
                    if let Some(target) = self.call_target_name(func) {
                        self.add_ref(node, RefType::Call, &target);
                    }
                }
                self.visit_children(node);
            }
            _ => self.visit_children(node),
        }
    }

    fn visit_children(&mut self, node: Node) {
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            self.visit(child);
        }
    }

    fn visit_named_container(&mut self, node: Node, symbol_type: SymbolType) {
        let Some(name_node) = node.child_by_field_name("name") else {
            self.visit_children(node);
            return;
        };
        let name = self.text(name_node);
        let id = self.push_symbol(node, symbol_type, &name);
        self.scope.push(name);
        self.containers.push(node.kind());
        self.symbol_stack.push(id);
        if let Some(body) = node.child_by_field_name("body") {
            self.visit(body);
        }
        self.symbol_stack.pop();
        self.containers.pop();
        self.scope.pop();
    }

    fn push_symbol(&mut self, node: Node, symbol_type: SymbolType, name: &str) -> String {
        let qualified_name = if self.scope.is_empty() {
            name.to_string()
        } else {
            format!("{}::{}", self.scope.join("::"), name)
        };
        let id = symbol_id(
            self.workspace_id,
            self.file_path,
            &qualified_name,
            symbol_type.as_str(),
        );
        self.symbols.push(SymbolDto {
            id: id.clone(),
            symbol_type,
            name: name.to_string(),
            qualified_name,
            start_line: node.start_position().row as u32 + 1,
            end_line: node.end_position().row as u32 + 1,
            start_col: node.start_position().column as u32,
            end_col: node.end_position().column as u32,
            signature: self.signature_of(node),
            doc: self.doc_of(node),
        });
        id
    }

    fn add_ref(&mut self, node: Node, ref_type: RefType, target_name: &str) {
        let Some(source_id) = self.symbol_stack.last().cloned() else {
            return;
        };
        let line = node.start_position().row as u32 + 1;
        let col = node.start_position().column as u32;
        let id = ref_id(
            self.workspace_id,
            &source_id,
            ref_type.as_str(),
            target_name,
            line,
        );
        self.refs.push(RefDto {
            id,
            source_symbol_id: source_id,
            target_name: target_name.to_string(),
            ref_type,
            line,
            col,
        });
    }

    fn call_target_name(&self, func: Node) -> Option<String> {
        match func.kind() {
            "identifier" | "scoped_identifier" => Some(self.text(func)),
            "field_expression" => func.child_by_field_name("field").map(|f| self.text(f)),
            "generic_function" => func
                .child_by_field_name("function")
                .and_then(|f| self.call_target_name(f)),
            _ => None,
        }
    }

    fn signature_of(&self, node: Node) -> Option<String> {
        let sig = if let Some(body) = node.child_by_field_name("body") {
            String::from_utf8_lossy(&self.source[node.start_byte()..body.start_byte()])
                .trim()
                .to_string()
        } else {
            let text = self.text(node);
            let text = text.trim();
            text.strip_suffix(';').map(|s| s.trim()).unwrap_or(text).to_string()
        };
        if sig.is_empty() {
            None
        } else {
            Some(sig)
        }
    }

    fn doc_of(&self, node: Node) -> Option<String> {
        let mut lines = Vec::new();
        let mut current = node.prev_named_sibling();
        while let Some(sibling) = current {
            match sibling.kind() {
                "attribute_item" => {
                    current = sibling.prev_named_sibling();
                }
                "line_comment" => {
                    let text = sibling.utf8_text(self.source).unwrap_or("");
                    if let Some(doc) = text.strip_prefix("///") {
                        lines.push(doc.trim().to_string());
                        current = sibling.prev_named_sibling();
                    } else {
                        break;
                    }
                }
                "block_comment" => {
                    let text = sibling.utf8_text(self.source).unwrap_or("");
                    if text.starts_with("/**") {
                        let doc = text
                            .trim_start_matches("/**")
                            .trim_end_matches("*/")
                            .trim()
                            .to_string();
                        lines.push(doc);
                        current = sibling.prev_named_sibling();
                    } else {
                        break;
                    }
                }
                _ => break,
            }
        }
        lines.reverse();
        if lines.is_empty() {
            None
        } else {
            Some(lines.join("\n"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"//! inner doc should not attach
use std::collections::HashMap;

/// Doc line one
/// Doc line two
#[derive(Debug)]
pub struct Foo {
    /// name field doc
    pub name: String,
    count: u32,
}

pub mod inner {
    pub enum Color {
        Red,
        Blue,
    }

    /// Greet trait doc
    pub trait Greet {
        fn greet(&self) -> String;
    }
}

impl Foo {
    /// Creates a new Foo
    pub fn new(name: String) -> Self {
        Self { name, count: 0 }
    }

    pub fn rename(&mut self, n: &str) {
        self.name = n.to_string();
        self.helper();
    }

    fn helper(&self) {}
}

fn free_fn(a: u32, b: u32) -> u32 {
    a + b
}

fn main() {
    let f = Foo::new("x".to_string());
    f.rename("y");
    let _ = free_fn(1, 2);
}
"#;

    fn parse_sample() -> ParsedFile {
        RustParser::new().parse("ws1", "src/lib.rs", SAMPLE).unwrap()
    }

    fn symbol<'a>(parsed: &'a ParsedFile, qualified: &str) -> &'a SymbolDto {
        parsed
            .symbols
            .iter()
            .find(|s| s.qualified_name == qualified)
            .unwrap_or_else(|| panic!("symbol {} not found", qualified))
    }

    #[test]
    fn extracts_file_symbol() {
        let parsed = parse_sample();
        let file = symbol(&parsed, "src/lib.rs");
        assert_eq!(file.symbol_type, SymbolType::File);
        assert_eq!(file.name, "lib.rs");
    }

    #[test]
    fn extracts_struct_fields_with_doc() {
        let parsed = parse_sample();
        let foo = symbol(&parsed, "Foo");
        assert_eq!(foo.symbol_type, SymbolType::Class);
        assert_eq!(foo.doc.as_deref(), Some("Doc line one\nDoc line two"));
        assert_eq!(foo.signature.as_deref(), Some("pub struct Foo"));

        let name = symbol(&parsed, "Foo::name");
        assert_eq!(name.symbol_type, SymbolType::Field);
        assert_eq!(name.doc.as_deref(), Some("name field doc"));
        assert_eq!(name.signature.as_deref(), Some("pub name: String"));

        let count = symbol(&parsed, "Foo::count");
        assert_eq!(count.symbol_type, SymbolType::Field);
        assert!(count.doc.is_none());
    }

    #[test]
    fn extracts_mod_enum_trait_with_qualified_names() {
        let parsed = parse_sample();
        assert_eq!(symbol(&parsed, "inner").symbol_type, SymbolType::Module);
        assert_eq!(symbol(&parsed, "inner::Color").symbol_type, SymbolType::Class);
        assert_eq!(symbol(&parsed, "inner::Color::Red").symbol_type, SymbolType::Field);
        assert_eq!(symbol(&parsed, "inner::Color::Blue").symbol_type, SymbolType::Field);

        let greet = symbol(&parsed, "inner::Greet");
        assert_eq!(greet.symbol_type, SymbolType::Class);
        assert_eq!(greet.doc.as_deref(), Some("Greet trait doc"));

        let method = symbol(&parsed, "inner::Greet::greet");
        assert_eq!(method.symbol_type, SymbolType::Method);
        assert_eq!(method.signature.as_deref(), Some("fn greet(&self) -> String"));
    }

    #[test]
    fn extracts_impl_methods_and_functions() {
        let parsed = parse_sample();
        let new = symbol(&parsed, "Foo::new");
        assert_eq!(new.symbol_type, SymbolType::Method);
        assert_eq!(new.doc.as_deref(), Some("Creates a new Foo"));
        assert_eq!(new.signature.as_deref(), Some("pub fn new(name: String) -> Self"));

        assert_eq!(symbol(&parsed, "Foo::rename").symbol_type, SymbolType::Method);
        assert_eq!(symbol(&parsed, "Foo::helper").symbol_type, SymbolType::Method);
        assert_eq!(symbol(&parsed, "free_fn").symbol_type, SymbolType::Function);
        assert_eq!(symbol(&parsed, "main").symbol_type, SymbolType::Function);
    }

    #[test]
    fn line_numbers_are_one_based() {
        let parsed = parse_sample();
        let foo = symbol(&parsed, "Foo");
        assert_eq!(foo.start_line, 7);
        let main = symbol(&parsed, "main");
        assert_eq!(main.start_line, 43);
    }

    #[test]
    fn extracts_import_refs() {
        let parsed = parse_sample();
        let file_id = symbol(&parsed, "src/lib.rs").id.clone();
        let import = parsed
            .refs
            .iter()
            .find(|r| r.ref_type == RefType::Import)
            .expect("import ref not found");
        assert_eq!(import.target_name, "std::collections::HashMap");
        assert_eq!(import.source_symbol_id, file_id);
        assert_eq!(import.line, 2);
    }

    #[test]
    fn extracts_call_refs_with_source() {
        let parsed = parse_sample();
        let main_id = symbol(&parsed, "main").id.clone();
        let rename_id = symbol(&parsed, "Foo::rename").id.clone();

        let new_call = parsed
            .refs
            .iter()
            .find(|r| r.ref_type == RefType::Call && r.target_name == "Foo::new")
            .expect("Foo::new call not found");
        assert_eq!(new_call.source_symbol_id, main_id);

        let method_call = parsed
            .refs
            .iter()
            .find(|r| r.ref_type == RefType::Call && r.target_name == "rename")
            .expect("rename call not found");
        assert_eq!(method_call.source_symbol_id, main_id);

        let helper_call = parsed
            .refs
            .iter()
            .find(|r| r.ref_type == RefType::Call && r.target_name == "helper")
            .expect("helper call not found");
        assert_eq!(helper_call.source_symbol_id, rename_id);

        assert!(parsed
            .refs
            .iter()
            .any(|r| r.ref_type == RefType::Call && r.target_name == "to_string"));
        assert!(parsed
            .refs
            .iter()
            .any(|r| r.ref_type == RefType::Call && r.target_name == "free_fn"));
    }

    #[test]
    fn symbol_ids_deterministic_across_parses() {
        let a = parse_sample();
        let b = parse_sample();
        for (sa, sb) in a.symbols.iter().zip(b.symbols.iter()) {
            assert_eq!(sa.id, sb.id);
        }
        let other = RustParser::new().parse("ws2", "src/lib.rs", SAMPLE).unwrap();
        assert_ne!(a.symbols[0].id, other.symbols[0].id);
    }

    #[test]
    fn output_is_serde_serializable() {
        let parsed = parse_sample();
        let json = serde_json::to_string(&parsed).unwrap();
        let back: ParsedFile = serde_json::from_str(&json).unwrap();
        assert_eq!(back.symbols.len(), parsed.symbols.len());
        assert_eq!(back.refs.len(), parsed.refs.len());
    }
}
