use tree_sitter::{Language, Node, Parser as TsParser};

use crate::dto::{ParsedFile, RefDto, RefType, SymbolDto, SymbolType};
use crate::error::CodeGraphError;
use crate::id::{content_hash, ref_id, symbol_id};
use crate::parser::LanguageParser;

pub struct JavaParser {
    language: Language,
}

impl Default for JavaParser {
    fn default() -> Self {
        Self::new()
    }
}

impl JavaParser {
    pub fn new() -> Self {
        Self {
            language: tree_sitter_java::LANGUAGE.into(),
        }
    }
}

impl LanguageParser for JavaParser {
    fn language(&self) -> &'static str {
        "java"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["java"]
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
            "package_declaration" => {
                if let Some(name_node) = node.named_child(0) {
                    let name = self.text(name_node);
                    self.push_symbol(node, SymbolType::Module, &name);
                }
            }
            "class_declaration" | "interface_declaration" | "enum_declaration"
            | "annotation_type_declaration" => self.visit_named_container(node, SymbolType::Class),
            "method_declaration" | "constructor_declaration" => {
                self.visit_named_container(node, SymbolType::Method)
            }
            "field_declaration" => {
                let doc = self.doc_of(node);
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    if child.kind() == "variable_declarator" {
                        if let Some(name_node) = child.child_by_field_name("name") {
                            let name = self.text(name_node);
                            self.push_symbol(child, SymbolType::Field, &name);
                            if doc.is_some() {
                                if let Some(last) = self.symbols.last_mut() {
                                    last.doc = doc.clone();
                                }
                            }
                        }
                    }
                }
                self.visit_children(node);
            }
            "enum_constant" => {
                if let Some(name_node) = node.child_by_field_name("name") {
                    let name = self.text(name_node);
                    self.push_symbol(node, SymbolType::Field, &name);
                }
                self.visit_children(node);
            }
            "import_declaration" => {
                let text = self.text(node);
                let target = text
                    .trim_start_matches("import")
                    .trim()
                    .trim_end_matches(';')
                    .trim()
                    .to_string();
                if !target.is_empty() {
                    self.add_ref(node, RefType::Import, &target);
                }
            }
            "method_invocation" => {
                if let Some(name_node) = node.child_by_field_name("name") {
                    let target = self.text(name_node);
                    self.add_ref(node, RefType::Call, &target);
                }
                self.visit_children(node);
            }
            "object_creation_expression" => {
                if let Some(type_node) = node.child_by_field_name("type") {
                    let target = self.text(type_node);
                    self.add_ref(node, RefType::Call, &target);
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
                "line_comment" => {
                    let text = sibling.utf8_text(self.source).unwrap_or("");
                    if let Some(doc) = text.strip_prefix("//") {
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

    const SAMPLE: &str = r#"package com.example.demo;

import java.util.List;
import java.util.ArrayList;

/** Greeter javadoc */
public class Greeter {
    // greeting doc
    private String greeting = "hi";
    private int a = 1, b = 2;

    public Greeter(String g) {
        this.greeting = g;
    }

    /** Says hello */
    public String greet(String name) {
        return format(name);
    }

    private String format(String name) {
        return greeting + name;
    }
}

interface Shape {
    double area();
}

enum Color {
    RED,
    GREEN;
}

class Main {
    void run() {
        Greeter g = new Greeter("yo");
        g.greet("bob");
        List<String> list = new ArrayList<String>();
        list.add("x");
    }
}
"#;

    fn parse_sample() -> ParsedFile {
        JavaParser::new().parse("ws1", "src/Main.java", SAMPLE).unwrap()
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
        let file = symbol(&parsed, "src/Main.java");
        assert_eq!(file.symbol_type, SymbolType::File);
        assert_eq!(file.name, "Main.java");
        assert_eq!(parsed.language, "java");
    }

    #[test]
    fn extracts_package_as_module() {
        let parsed = parse_sample();
        let module = symbol(&parsed, "com.example.demo");
        assert_eq!(module.symbol_type, SymbolType::Module);
    }

    #[test]
    fn extracts_class_fields_and_methods() {
        let parsed = parse_sample();
        let greeter = symbol(&parsed, "Greeter");
        assert_eq!(greeter.symbol_type, SymbolType::Class);
        assert_eq!(greeter.doc.as_deref(), Some("Greeter javadoc"));
        assert_eq!(greeter.start_line, 7);

        let greeting = symbol(&parsed, "Greeter::greeting");
        assert_eq!(greeting.symbol_type, SymbolType::Field);
        assert_eq!(greeting.doc.as_deref(), Some("greeting doc"));

        assert_eq!(symbol(&parsed, "Greeter::a").symbol_type, SymbolType::Field);
        assert_eq!(symbol(&parsed, "Greeter::b").symbol_type, SymbolType::Field);

        let ctor = symbol(&parsed, "Greeter::Greeter");
        assert_eq!(ctor.symbol_type, SymbolType::Method);

        let greet = symbol(&parsed, "Greeter::greet");
        assert_eq!(greet.symbol_type, SymbolType::Method);
        assert_eq!(greet.doc.as_deref(), Some("Says hello"));
        assert_eq!(greet.start_line, 17);

        assert_eq!(symbol(&parsed, "Greeter::format").symbol_type, SymbolType::Method);
    }

    #[test]
    fn extracts_interface_and_enum() {
        let parsed = parse_sample();
        assert_eq!(symbol(&parsed, "Shape").symbol_type, SymbolType::Class);
        let area = symbol(&parsed, "Shape::area");
        assert_eq!(area.symbol_type, SymbolType::Method);
        assert_eq!(area.signature.as_deref(), Some("double area()"));

        assert_eq!(symbol(&parsed, "Color").symbol_type, SymbolType::Class);
        assert_eq!(symbol(&parsed, "Color::RED").symbol_type, SymbolType::Field);
        assert_eq!(symbol(&parsed, "Color::GREEN").symbol_type, SymbolType::Field);
    }

    #[test]
    fn extracts_import_refs() {
        let parsed = parse_sample();
        let file_id = symbol(&parsed, "src/Main.java").id.clone();
        let targets: Vec<&str> = parsed
            .refs
            .iter()
            .filter(|r| r.ref_type == RefType::Import)
            .map(|r| r.target_name.as_str())
            .collect();
        assert!(targets.contains(&"java.util.List"));
        assert!(targets.contains(&"java.util.ArrayList"));
        let import = parsed
            .refs
            .iter()
            .find(|r| r.ref_type == RefType::Import && r.target_name == "java.util.List")
            .unwrap();
        assert_eq!(import.source_symbol_id, file_id);
        assert_eq!(import.line, 3);
    }

    #[test]
    fn extracts_call_refs() {
        let parsed = parse_sample();
        let run_id = symbol(&parsed, "Main::run").id.clone();
        let greet_id = symbol(&parsed, "Greeter::greet").id.clone();

        let new_call = parsed
            .refs
            .iter()
            .find(|r| r.ref_type == RefType::Call && r.target_name == "Greeter")
            .expect("new Greeter call not found");
        assert_eq!(new_call.source_symbol_id, run_id);

        let greet_call = parsed
            .refs
            .iter()
            .find(|r| r.ref_type == RefType::Call && r.target_name == "greet")
            .expect("greet call not found");
        assert_eq!(greet_call.source_symbol_id, run_id);

        let format_call = parsed
            .refs
            .iter()
            .find(|r| r.ref_type == RefType::Call && r.target_name == "format")
            .expect("format call not found");
        assert_eq!(format_call.source_symbol_id, greet_id);

        assert!(parsed
            .refs
            .iter()
            .any(|r| r.ref_type == RefType::Call && r.target_name == "add"));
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
