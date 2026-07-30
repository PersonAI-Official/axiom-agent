use tree_sitter::{Language, Node, Parser as TsParser};

use crate::dto::{ParsedFile, RefDto, RefType, SymbolDto, SymbolType};
use crate::error::CodeGraphError;
use crate::id::{content_hash, ref_id, symbol_id};
use crate::parser::LanguageParser;

pub struct JavaScriptParser {
    language: Language,
}

impl Default for JavaScriptParser {
    fn default() -> Self {
        Self::new()
    }
}

impl JavaScriptParser {
    pub fn new() -> Self {
        Self {
            language: tree_sitter_javascript::LANGUAGE.into(),
        }
    }
}

impl LanguageParser for JavaScriptParser {
    fn language(&self) -> &'static str {
        "javascript"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["js", "jsx", "mjs", "cjs"]
    }

    fn parse(&self, workspace_id: &str, file_path: &str, source: &str) -> Result<ParsedFile, CodeGraphError> {
        parse_js_like(&self.language, self.language(), workspace_id, file_path, source)
    }
}

pub(crate) fn parse_js_like(
    ts_language: &Language,
    language_name: &str,
    workspace_id: &str,
    file_path: &str,
    source: &str,
) -> Result<ParsedFile, CodeGraphError> {
    let mut ts_parser = TsParser::new();
    ts_parser
        .set_language(ts_language)
        .map_err(|e| CodeGraphError::Parse(e.to_string()))?;
    let tree = ts_parser
        .parse(source, None)
        .ok_or_else(|| CodeGraphError::Parse("tree-sitter returned no tree".to_string()))?;

    let mut ctx = JsLikeCtx {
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
        language: language_name.to_string(),
        content_hash: content_hash(source.as_bytes()),
        symbols: ctx.symbols,
        refs: ctx.refs,
    })
}

pub(crate) struct JsLikeCtx<'a> {
    source: &'a [u8],
    workspace_id: &'a str,
    file_path: &'a str,
    symbols: Vec<SymbolDto>,
    refs: Vec<RefDto>,
    scope: Vec<String>,
    containers: Vec<&'static str>,
    symbol_stack: Vec<String>,
}

impl<'a> JsLikeCtx<'a> {
    fn text(&self, node: Node) -> String {
        node.utf8_text(self.source).unwrap_or("").to_string()
    }

    fn visit(&mut self, node: Node) {
        match node.kind() {
            "class_declaration" | "abstract_class_declaration" | "interface_declaration" => {
                self.visit_named_container(node, SymbolType::Class)
            }
            "enum_declaration" => self.visit_enum(node),
            "internal_module" => self.visit_named_container(node, SymbolType::Module),
            "function_declaration" | "generator_function_declaration" => {
                self.visit_named_container(node, SymbolType::Function)
            }
            "method_definition" => self.visit_named_container(node, SymbolType::Method),
            "abstract_method_signature" | "method_signature" | "function_signature" => {
                if let Some(name_node) = node.child_by_field_name("name") {
                    let name = self.text(name_node);
                    self.push_symbol(node, SymbolType::Method, &name);
                }
            }
            "field_definition" | "public_field_definition" | "property_signature" => {
                let name_node = node
                    .child_by_field_name("name")
                    .or_else(|| node.child_by_field_name("property"));
                if let Some(name_node) = name_node {
                    let name = self.text(name_node);
                    self.push_symbol(node, SymbolType::Field, &name);
                }
                self.visit_children(node);
            }
            "type_alias_declaration" => {
                if let Some(name_node) = node.child_by_field_name("name") {
                    let name = self.text(name_node);
                    self.push_symbol(node, SymbolType::Field, &name);
                }
            }
            "variable_declarator" => self.visit_variable_declarator(node),
            "import_statement" => {
                if let Some(source_node) = node.child_by_field_name("source") {
                    let target = self
                        .text(source_node)
                        .trim_matches(|c| c == '"' || c == '\'')
                        .to_string();
                    if !target.is_empty() {
                        self.add_ref(node, RefType::Import, &target);
                    }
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
        } else {
            self.visit_children(node);
        }
        self.symbol_stack.pop();
        self.containers.pop();
        self.scope.pop();
    }

    fn visit_enum(&mut self, node: Node) {
        let Some(name_node) = node.child_by_field_name("name") else {
            self.visit_children(node);
            return;
        };
        let name = self.text(name_node);
        let id = self.push_symbol(node, SymbolType::Class, &name);
        self.scope.push(name);
        self.containers.push("enum_declaration");
        self.symbol_stack.push(id);
        if let Some(body) = node.child_by_field_name("body") {
            let mut cursor = body.walk();
            for child in body.named_children(&mut cursor) {
                match child.kind() {
                    "enum_assignment" => {
                        if let Some(member_name) = child.child_by_field_name("name") {
                            let member_name = self.text(member_name);
                            self.push_symbol(child, SymbolType::Field, &member_name);
                        }
                        self.visit_children(child);
                    }
                    "property_identifier" => {
                        let member_name = self.text(child);
                        self.push_symbol(child, SymbolType::Field, &member_name);
                    }
                    _ => self.visit(child),
                }
            }
        }
        self.symbol_stack.pop();
        self.containers.pop();
        self.scope.pop();
    }

    fn visit_variable_declarator(&mut self, node: Node) {
        let Some(name_node) = node.child_by_field_name("name") else {
            self.visit_children(node);
            return;
        };
        if name_node.kind() != "identifier" {
            self.visit_children(node);
            return;
        }
        let name = self.text(name_node);
        let doc = self
            .doc_of(node)
            .or_else(|| node.parent().and_then(|parent| self.doc_of(parent)));
        let Some(value) = node.child_by_field_name("value") else {
            self.push_symbol(node, SymbolType::Field, &name);
            if doc.is_some() {
                if let Some(last) = self.symbols.last_mut() {
                    last.doc = doc;
                }
            }
            return;
        };
        match value.kind() {
            "arrow_function" | "function_expression" | "function" => {
                let id = self.push_symbol(node, SymbolType::Function, &name);
                if doc.is_some() {
                    if let Some(last) = self.symbols.last_mut() {
                        last.doc = doc;
                    }
                }
                self.scope.push(name);
                self.containers.push("variable_declarator");
                self.symbol_stack.push(id);
                if let Some(body) = value.child_by_field_name("body") {
                    self.visit(body);
                }
                self.symbol_stack.pop();
                self.containers.pop();
                self.scope.pop();
            }
            "class" | "class_expression" => {
                let id = self.push_symbol(node, SymbolType::Class, &name);
                if doc.is_some() {
                    if let Some(last) = self.symbols.last_mut() {
                        last.doc = doc;
                    }
                }
                self.scope.push(name);
                self.containers.push("variable_declarator");
                self.symbol_stack.push(id);
                if let Some(body) = value.child_by_field_name("body") {
                    self.visit(body);
                }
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
                self.visit(value);
            }
        }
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
            "member_expression" => func.child_by_field_name("property").map(|p| self.text(p)),
            "call_expression" => func
                .child_by_field_name("function")
                .and_then(|f| self.call_target_name(f)),
            "non_null_expression" => func.named_child(0).and_then(|f| self.call_target_name(f)),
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
            if text.starts_with("/**") {
                let doc = text
                    .trim_start_matches("/**")
                    .trim_end_matches("*/")
                    .trim()
                    .to_string();
                lines.push(doc);
                current = sibling.prev_named_sibling();
            } else if let Some(doc) = text.strip_prefix("//") {
                lines.push(doc.trim().to_string());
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

    const SAMPLE: &str = r#"import { helper } from './helper';
import * as fs from 'fs';

/** Greeter doc */
class Greeter {
  // name doc
  name = 'x';
  static count = 0;

  greet(name) {
    return helper(name);
  }
}

const add = (a, b) => a + b;
let factor = 2;
var legacy = 1;

function freeFn(x) {
  return add(x, factor);
}

function* gen() { yield 1; }

const obj = new Greeter();
obj.greet('bob');
"#;

    fn parse_sample() -> ParsedFile {
        JavaScriptParser::new().parse("ws1", "src/app.js", SAMPLE).unwrap()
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
        let file = symbol(&parsed, "src/app.js");
        assert_eq!(file.symbol_type, SymbolType::File);
        assert_eq!(file.name, "app.js");
        assert_eq!(parsed.language, "javascript");
    }

    #[test]
    fn extracts_class_members() {
        let parsed = parse_sample();
        let greeter = symbol(&parsed, "Greeter");
        assert_eq!(greeter.symbol_type, SymbolType::Class);
        assert_eq!(greeter.doc.as_deref(), Some("Greeter doc"));
        assert_eq!(greeter.start_line, 5);

        let name = symbol(&parsed, "Greeter::name");
        assert_eq!(name.symbol_type, SymbolType::Field);
        assert_eq!(name.doc.as_deref(), Some("name doc"));

        assert_eq!(symbol(&parsed, "Greeter::count").symbol_type, SymbolType::Field);
        assert_eq!(symbol(&parsed, "Greeter::greet").symbol_type, SymbolType::Method);
    }

    #[test]
    fn extracts_functions_and_variables() {
        let parsed = parse_sample();
        assert_eq!(symbol(&parsed, "add").symbol_type, SymbolType::Function);
        assert_eq!(symbol(&parsed, "factor").symbol_type, SymbolType::Field);
        assert_eq!(symbol(&parsed, "legacy").symbol_type, SymbolType::Field);
        assert_eq!(symbol(&parsed, "freeFn").symbol_type, SymbolType::Function);
        assert_eq!(symbol(&parsed, "gen").symbol_type, SymbolType::Function);

        let free_fn = symbol(&parsed, "freeFn");
        assert_eq!(free_fn.start_line, 19);
    }

    #[test]
    fn extracts_import_refs() {
        let parsed = parse_sample();
        let file_id = symbol(&parsed, "src/app.js").id.clone();
        let import = parsed
            .refs
            .iter()
            .find(|r| r.ref_type == RefType::Import && r.target_name == "./helper")
            .expect("import ref not found");
        assert_eq!(import.source_symbol_id, file_id);
        assert_eq!(import.line, 1);
        assert!(parsed
            .refs
            .iter()
            .any(|r| r.ref_type == RefType::Import && r.target_name == "fs"));
    }

    #[test]
    fn extracts_call_refs() {
        let parsed = parse_sample();
        let greet_id = symbol(&parsed, "Greeter::greet").id.clone();
        let free_fn_id = symbol(&parsed, "freeFn").id.clone();
        let file_id = symbol(&parsed, "src/app.js").id.clone();

        let helper_call = parsed
            .refs
            .iter()
            .find(|r| r.ref_type == RefType::Call && r.target_name == "helper")
            .expect("helper call not found");
        assert_eq!(helper_call.source_symbol_id, greet_id);
        assert_eq!(helper_call.line, 11);

        let add_call = parsed
            .refs
            .iter()
            .find(|r| r.ref_type == RefType::Call && r.target_name == "add")
            .expect("add call not found");
        assert_eq!(add_call.source_symbol_id, free_fn_id);

        let greet_call = parsed
            .refs
            .iter()
            .find(|r| r.ref_type == RefType::Call && r.target_name == "greet" && r.line == 26)
            .expect("greet call not found");
        assert_eq!(greet_call.source_symbol_id, file_id);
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
