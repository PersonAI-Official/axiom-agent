use tree_sitter::Language;

use crate::dto::ParsedFile;
use crate::error::CodeGraphError;
use crate::parser::javascript::parse_js_like;
use crate::parser::LanguageParser;

pub struct TypeScriptParser {
    typescript: Language,
    tsx: Language,
}

impl Default for TypeScriptParser {
    fn default() -> Self {
        Self::new()
    }
}

impl TypeScriptParser {
    pub fn new() -> Self {
        Self {
            typescript: tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            tsx: tree_sitter_typescript::LANGUAGE_TSX.into(),
        }
    }

    pub(crate) fn parse_typescript(
        &self,
        workspace_id: &str,
        file_path: &str,
        source: &str,
    ) -> Result<ParsedFile, CodeGraphError> {
        parse_js_like(&self.typescript, self.language(), workspace_id, file_path, source)
    }
}

impl LanguageParser for TypeScriptParser {
    fn language(&self) -> &'static str {
        "typescript"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["ts", "tsx", "mts", "cts"]
    }

    fn parse(&self, workspace_id: &str, file_path: &str, source: &str) -> Result<ParsedFile, CodeGraphError> {
        let extension = file_path.rsplit('.').next().unwrap_or("");
        let language = if extension == "tsx" {
            &self.tsx
        } else {
            &self.typescript
        };
        parse_js_like(language, self.language(), workspace_id, file_path, source)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::{RefType, SymbolDto, SymbolType};

    const SAMPLE: &str = r#"import { Injectable } from './di';

interface Shape {
  // area doc
  area(): number;
  name: string;
}

type Id = string | number;

enum Color {
  Red,
  Green = 2,
}

namespace Utils {
  export function noop(): void {}
}

abstract class Base {
  abstract render(): void;
}

class Circle extends Base implements Shape {
  name: string = 'c';
  area(): number {
    return compute(1);
  }
  render(): void {}
}

function compute(x: number): number {
  return x;
}

const c = new Circle();
c.area();
"#;

    fn parse_sample() -> ParsedFile {
        TypeScriptParser::new().parse("ws1", "src/app.ts", SAMPLE).unwrap()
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
        let file = symbol(&parsed, "src/app.ts");
        assert_eq!(file.symbol_type, SymbolType::File);
        assert_eq!(file.name, "app.ts");
        assert_eq!(parsed.language, "typescript");
    }

    #[test]
    fn extracts_interface_members() {
        let parsed = parse_sample();
        let shape = symbol(&parsed, "Shape");
        assert_eq!(shape.symbol_type, SymbolType::Class);
        assert_eq!(shape.start_line, 3);

        let area = symbol(&parsed, "Shape::area");
        assert_eq!(area.symbol_type, SymbolType::Method);
        assert_eq!(area.doc.as_deref(), Some("area doc"));

        assert_eq!(symbol(&parsed, "Shape::name").symbol_type, SymbolType::Field);
    }

    #[test]
    fn extracts_type_alias_enum_namespace() {
        let parsed = parse_sample();
        assert_eq!(symbol(&parsed, "Id").symbol_type, SymbolType::Field);

        assert_eq!(symbol(&parsed, "Color").symbol_type, SymbolType::Class);
        assert_eq!(symbol(&parsed, "Color::Red").symbol_type, SymbolType::Field);
        assert_eq!(symbol(&parsed, "Color::Green").symbol_type, SymbolType::Field);

        assert_eq!(symbol(&parsed, "Utils").symbol_type, SymbolType::Module);
        assert_eq!(symbol(&parsed, "Utils::noop").symbol_type, SymbolType::Function);
    }

    #[test]
    fn extracts_classes_and_methods() {
        let parsed = parse_sample();
        assert_eq!(symbol(&parsed, "Base").symbol_type, SymbolType::Class);
        assert_eq!(symbol(&parsed, "Base::render").symbol_type, SymbolType::Method);

        assert_eq!(symbol(&parsed, "Circle").symbol_type, SymbolType::Class);
        assert_eq!(symbol(&parsed, "Circle::name").symbol_type, SymbolType::Field);
        let area = symbol(&parsed, "Circle::area");
        assert_eq!(area.symbol_type, SymbolType::Method);
        assert_eq!(area.start_line, 26);
        assert_eq!(symbol(&parsed, "Circle::render").symbol_type, SymbolType::Method);

        assert_eq!(symbol(&parsed, "compute").symbol_type, SymbolType::Function);
    }

    #[test]
    fn extracts_refs() {
        let parsed = parse_sample();
        let file_id = symbol(&parsed, "src/app.ts").id.clone();
        let area_id = symbol(&parsed, "Circle::area").id.clone();

        let import = parsed
            .refs
            .iter()
            .find(|r| r.ref_type == RefType::Import)
            .expect("import ref not found");
        assert_eq!(import.target_name, "./di");
        assert_eq!(import.source_symbol_id, file_id);
        assert_eq!(import.line, 1);

        let compute_call = parsed
            .refs
            .iter()
            .find(|r| r.ref_type == RefType::Call && r.target_name == "compute" && r.line == 27)
            .expect("compute call not found");
        assert_eq!(compute_call.source_symbol_id, area_id);

        let area_call = parsed
            .refs
            .iter()
            .find(|r| r.ref_type == RefType::Call && r.target_name == "area" && r.line == 37)
            .expect("area call not found");
        assert_eq!(area_call.source_symbol_id, file_id);
    }

    #[test]
    fn tsx_extension_parses() {
        let source = "export const App = () => <div>{greet('x')}</div>;\nfunction greet(n: string) { return n; }\n";
        let parsed = TypeScriptParser::new().parse("ws1", "src/App.tsx", source).unwrap();
        assert!(parsed
            .symbols
            .iter()
            .any(|s| s.qualified_name == "App" && s.symbol_type == SymbolType::Function));
        assert!(parsed
            .refs
            .iter()
            .any(|r| r.ref_type == RefType::Call && r.target_name == "greet"));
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
