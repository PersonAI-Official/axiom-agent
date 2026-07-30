use tree_sitter::{Language, Node, Parser as TsParser};

use crate::dto::{ParsedFile, RefDto, RefType, SymbolDto, SymbolType};
use crate::error::CodeGraphError;
use crate::id::{content_hash, ref_id, symbol_id};
use crate::parser::LanguageParser;

pub struct GoParser {
    language: Language,
}

impl Default for GoParser {
    fn default() -> Self {
        Self::new()
    }
}

impl GoParser {
    pub fn new() -> Self {
        Self {
            language: tree_sitter_go::LANGUAGE.into(),
        }
    }
}

impl LanguageParser for GoParser {
    fn language(&self) -> &'static str {
        "go"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["go"]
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
            "package_clause" => {
                let name_node = node.child_by_field_name("name").or_else(|| {
                    let mut cursor = node.walk();
                    let found = node
                        .named_children(&mut cursor)
                        .find(|c| c.kind() == "package_identifier");
                    found
                });
                if let Some(name_node) = name_node {
                    let name = self.text(name_node);
                    self.push_symbol(node, SymbolType::Module, &name);
                }
            }
            "function_declaration" => self.visit_named_container(node, SymbolType::Function),
            "method_declaration" => {
                let receiver = self.receiver_type_name(node);
                if let Some(receiver) = receiver {
                    self.scope.push(receiver);
                    self.visit_named_container(node, SymbolType::Method);
                    self.scope.pop();
                } else {
                    self.visit_named_container(node, SymbolType::Method);
                }
            }
            "type_declaration" => {
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    match child.kind() {
                        "type_spec" => self.visit_type_spec(child),
                        "type_alias" => {
                            if let Some(name_node) = child.child_by_field_name("name") {
                                let name = self.text(name_node);
                                self.push_symbol(child, SymbolType::Field, &name);
                            }
                        }
                        _ => {}
                    }
                }
            }
            "field_declaration" => {
                let mut cursor = node.walk();
                let mut names: Vec<String> = node
                    .children_by_field_name("name", &mut cursor)
                    .map(|n| self.text(n))
                    .collect();
                if names.is_empty() {
                    if let Some(type_node) = node.child_by_field_name("type") {
                        names.push(self.text(type_node).trim_start_matches('*').to_string());
                    }
                }
                for name in names {
                    self.push_symbol(node, SymbolType::Field, &name);
                }
            }
            "method_elem" => {
                if let Some(name_node) = node.child_by_field_name("name") {
                    let name = self.text(name_node);
                    self.push_symbol(node, SymbolType::Method, &name);
                }
            }
            "const_declaration" | "var_declaration" => {
                let doc = self.doc_of(node);
                self.visit_var_specs(node, &doc);
                self.visit_children(node);
            }
            "import_declaration" => self.visit_import(node),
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
        } else {
            self.visit_children(node);
        }
        self.symbol_stack.pop();
        self.containers.pop();
        self.scope.pop();
    }

    fn visit_type_spec(&mut self, node: Node) {
        let Some(name_node) = node.child_by_field_name("name") else {
            self.visit_children(node);
            return;
        };
        let name = self.text(name_node);
        let doc = self
            .doc_of(node)
            .or_else(|| node.parent().and_then(|parent| self.doc_of(parent)));
        let Some(type_node) = node.child_by_field_name("type") else {
            self.push_symbol(node, SymbolType::Field, &name);
            if doc.is_some() {
                if let Some(last) = self.symbols.last_mut() {
                    last.doc = doc;
                }
            }
            return;
        };
        match type_node.kind() {
            "struct_type" | "interface_type" => {
                let keyword = if type_node.kind() == "struct_type" {
                    "struct"
                } else {
                    "interface"
                };
                let id = self.push_symbol(node, SymbolType::Class, &name);
                if let Some(last) = self.symbols.last_mut() {
                    last.signature = Some(format!("type {} {}", name, keyword));
                    if doc.is_some() {
                        last.doc = doc;
                    }
                }
                self.scope.push(name);
                self.containers.push("type_spec");
                self.symbol_stack.push(id);
                self.visit(type_node);
                self.symbol_stack.pop();
                self.containers.pop();
                self.scope.pop();
            }
            _ => {
                self.push_symbol(node, SymbolType::Field, &name);
                if doc.is_some() {
                    if let Some(last) = self.symbols.last_mut() {
                        last.doc = doc;
                    }
                }
            }
        }
    }

    fn visit_var_specs(&mut self, node: Node, doc: &Option<String>) {
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            match child.kind() {
                "const_spec" | "var_spec" => {
                    let mut field_cursor = child.walk();
                    let names: Vec<String> = child
                        .children_by_field_name("name", &mut field_cursor)
                        .map(|n| self.text(n))
                        .collect();
                    for name in names {
                        self.push_symbol(child, SymbolType::Field, &name);
                        if doc.is_some() {
                            if let Some(last) = self.symbols.last_mut() {
                                last.doc = doc.clone();
                            }
                        }
                    }
                }
                _ => self.visit_var_specs(child, doc),
            }
        }
    }

    fn visit_import(&mut self, node: Node) {
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            match child.kind() {
                "import_spec" => {
                    if let Some(path) = child.child_by_field_name("path") {
                        let target = self
                            .text(path)
                            .trim_matches(|c| c == '"' || c == '`')
                            .to_string();
                        if !target.is_empty() {
                            self.add_ref(child, RefType::Import, &target);
                        }
                    }
                }
                "import_spec_list" => self.visit_import(child),
                _ => {}
            }
        }
    }

    fn receiver_type_name(&self, node: Node) -> Option<String> {
        let receiver = node.child_by_field_name("receiver")?;
        let mut cursor = receiver.walk();
        for child in receiver.named_children(&mut cursor) {
            if child.kind() == "parameter_declaration" {
                if let Some(type_node) = child.child_by_field_name("type") {
                    let text = self.text(type_node);
                    return Some(text.trim_start_matches('*').to_string());
                }
            }
        }
        None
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
            "identifier" => Some(self.text(func)),
            "selector_expression" => Some(self.text(func)),
            "index_expression" => func
                .child_by_field_name("operand")
                .and_then(|operand| self.call_target_name(operand)),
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
            if sibling.kind() != "comment" {
                break;
            }
            let text = sibling.utf8_text(self.source).unwrap_or("");
            if let Some(doc) = text.strip_prefix("//") {
                lines.push(doc.trim().to_string());
                current = sibling.prev_named_sibling();
            } else if text.starts_with("/*") {
                let doc = text
                    .trim_start_matches("/*")
                    .trim_end_matches("*/")
                    .trim()
                    .to_string();
                lines.push(doc);
                current = sibling.prev_named_sibling();
            } else {
                break;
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

    const SAMPLE: &str = r#"package main

import (
	"fmt"
	os "os"
)

// Greeter doc
type Greeter struct {
	// Name doc
	Name string
	count int
}

type Speaker interface {
	Speak() string
}

type alias = string

const Pi = 3.14
var (
	DefaultName = "x"
	Other       = 1
)

// NewGreeter doc
func NewGreeter(name string) *Greeter {
	return &Greeter{Name: name}
}

func (g *Greeter) Greet() string {
	return g.Format()
}

func (g *Greeter) Format() string {
	return fmt.Sprintf("hi %s", g.Name)
}

func main() {
	g := NewGreeter("bob")
	fmt.Println(g.Greet())
	_ = os.Args
}
"#;

    fn parse_sample() -> ParsedFile {
        GoParser::new().parse("ws1", "cmd/main.go", SAMPLE).unwrap()
    }

    fn symbol<'a>(parsed: &'a ParsedFile, qualified: &str) -> &'a SymbolDto {
        parsed
            .symbols
            .iter()
            .find(|s| s.qualified_name == qualified)
            .unwrap_or_else(|| panic!("symbol {} not found", qualified))
    }

    #[test]
    fn extracts_file_and_package() {
        let parsed = parse_sample();
        let file = symbol(&parsed, "cmd/main.go");
        assert_eq!(file.symbol_type, SymbolType::File);
        assert_eq!(file.name, "main.go");
        assert_eq!(parsed.language, "go");

        let module = symbol(&parsed, "main");
        assert_eq!(module.symbol_type, SymbolType::Module);
        assert_eq!(module.start_line, 1);
    }

    #[test]
    fn extracts_struct_and_fields() {
        let parsed = parse_sample();
        let greeter = symbol(&parsed, "Greeter");
        assert_eq!(greeter.symbol_type, SymbolType::Class);
        assert_eq!(greeter.doc.as_deref(), Some("Greeter doc"));
        assert_eq!(greeter.signature.as_deref(), Some("type Greeter struct"));
        assert_eq!(greeter.start_line, 9);

        let name = symbol(&parsed, "Greeter::Name");
        assert_eq!(name.symbol_type, SymbolType::Field);
        assert_eq!(name.doc.as_deref(), Some("Name doc"));

        assert_eq!(symbol(&parsed, "Greeter::count").symbol_type, SymbolType::Field);
    }

    #[test]
    fn extracts_interface_and_type_alias() {
        let parsed = parse_sample();
        assert_eq!(symbol(&parsed, "Speaker").symbol_type, SymbolType::Class);
        let speak = symbol(&parsed, "Speaker::Speak");
        assert_eq!(speak.symbol_type, SymbolType::Method);

        assert_eq!(symbol(&parsed, "alias").symbol_type, SymbolType::Field);
    }

    #[test]
    fn extracts_const_and_var() {
        let parsed = parse_sample();
        assert_eq!(symbol(&parsed, "Pi").symbol_type, SymbolType::Field);
        assert_eq!(symbol(&parsed, "DefaultName").symbol_type, SymbolType::Field);
        assert_eq!(symbol(&parsed, "Other").symbol_type, SymbolType::Field);
    }

    #[test]
    fn extracts_functions_and_methods() {
        let parsed = parse_sample();
        let new_greeter = symbol(&parsed, "NewGreeter");
        assert_eq!(new_greeter.symbol_type, SymbolType::Function);
        assert_eq!(new_greeter.doc.as_deref(), Some("NewGreeter doc"));

        let greet = symbol(&parsed, "Greeter::Greet");
        assert_eq!(greet.symbol_type, SymbolType::Method);
        assert_eq!(greet.start_line, 32);

        assert_eq!(symbol(&parsed, "Greeter::Format").symbol_type, SymbolType::Method);

        let main_fn = parsed
            .symbols
            .iter()
            .find(|s| s.qualified_name == "main" && s.symbol_type == SymbolType::Function)
            .expect("main function not found");
        assert_eq!(main_fn.start_line, 40);
    }

    #[test]
    fn extracts_import_refs() {
        let parsed = parse_sample();
        let targets: Vec<&str> = parsed
            .refs
            .iter()
            .filter(|r| r.ref_type == RefType::Import)
            .map(|r| r.target_name.as_str())
            .collect();
        assert!(targets.contains(&"fmt"));
        assert!(targets.contains(&"os"));
    }

    #[test]
    fn extracts_call_refs() {
        let parsed = parse_sample();
        let main_id = parsed
            .symbols
            .iter()
            .find(|s| s.qualified_name == "main" && s.symbol_type == SymbolType::Function)
            .expect("main function not found")
            .id
            .clone();
        let format_id = symbol(&parsed, "Greeter::Format").id.clone();
        let greet_id = symbol(&parsed, "Greeter::Greet").id.clone();

        let sprintf = parsed
            .refs
            .iter()
            .find(|r| r.ref_type == RefType::Call && r.target_name == "fmt.Sprintf")
            .expect("fmt.Sprintf call not found");
        assert_eq!(sprintf.source_symbol_id, format_id);
        assert_eq!(sprintf.line, 37);

        let new_call = parsed
            .refs
            .iter()
            .find(|r| r.ref_type == RefType::Call && r.target_name == "NewGreeter")
            .expect("NewGreeter call not found");
        assert_eq!(new_call.source_symbol_id, main_id);

        let format_call = parsed
            .refs
            .iter()
            .find(|r| r.ref_type == RefType::Call && r.target_name == "g.Format")
            .expect("g.Format call not found");
        assert_eq!(format_call.source_symbol_id, greet_id);

        assert!(parsed
            .refs
            .iter()
            .any(|r| r.ref_type == RefType::Call && r.target_name == "fmt.Println"));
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
