use crate::dto::{ParsedFile, SymbolDto, SymbolType};
use crate::error::CodeGraphError;
use crate::id::{content_hash, symbol_id};
use crate::parser::javascript::JavaScriptParser;
use crate::parser::typescript::TypeScriptParser;
use crate::parser::LanguageParser;

pub struct VueParser {
    js: JavaScriptParser,
    ts: TypeScriptParser,
}

impl Default for VueParser {
    fn default() -> Self {
        Self::new()
    }
}

impl VueParser {
    pub fn new() -> Self {
        Self {
            js: JavaScriptParser::new(),
            ts: TypeScriptParser::new(),
        }
    }
}

struct ScriptBlock {
    start: usize,
    end: usize,
    typescript: bool,
}

impl LanguageParser for VueParser {
    fn language(&self) -> &'static str {
        "vue"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["vue"]
    }

    fn parse(&self, workspace_id: &str, file_path: &str, source: &str) -> Result<ParsedFile, CodeGraphError> {
        let file_name = file_path.rsplit('/').next().unwrap_or(file_path);
        let file_id = symbol_id(workspace_id, file_path, file_path, SymbolType::File.as_str());
        let end_line = source.lines().count().max(1) as u32;
        let mut symbols = vec![SymbolDto {
            id: file_id,
            symbol_type: SymbolType::File,
            name: file_name.to_string(),
            qualified_name: file_path.to_string(),
            start_line: 1,
            end_line,
            start_col: 0,
            end_col: 0,
            signature: None,
            doc: None,
        }];
        let mut refs = Vec::new();

        for block in find_script_blocks(source) {
            let content = &source[block.start..block.end];
            let offset = source[..block.start].bytes().filter(|b| *b == b'\n').count() as u32;
            let parsed = if block.typescript {
                self.ts.parse_typescript(workspace_id, file_path, content)?
            } else {
                self.js.parse(workspace_id, file_path, content)?
            };
            for mut symbol in parsed.symbols {
                if symbol.symbol_type == SymbolType::File {
                    continue;
                }
                symbol.start_line += offset;
                symbol.end_line += offset;
                symbols.push(symbol);
            }
            for mut reference in parsed.refs {
                reference.line += offset;
                refs.push(reference);
            }
        }

        let mut seen_symbols = std::collections::HashSet::new();
        symbols.retain(|s| seen_symbols.insert(s.id.clone()));
        let mut seen_refs = std::collections::HashSet::new();
        refs.retain(|r| seen_refs.insert(r.id.clone()));

        Ok(ParsedFile {
            path: file_path.to_string(),
            language: self.language().to_string(),
            content_hash: content_hash(source.as_bytes()),
            symbols,
            refs,
        })
    }
}

fn find_script_blocks(source: &str) -> Vec<ScriptBlock> {
    let bytes = source.as_bytes();
    let mut blocks = Vec::new();
    let mut pos = 0;
    while let Some(idx) = source[pos..].find("<script").map(|i| i + pos) {
        let after = idx + "<script".len();
        let is_tag = bytes
            .get(after)
            .map(|c| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'/'))
            .unwrap_or(false);
        if !is_tag {
            pos = after;
            continue;
        }
        let Some(gt) = source[after..].find('>').map(|i| i + after) else {
            break;
        };
        let tag = &source[idx..gt];
        pos = gt + 1;
        if tag.trim_end().ends_with('/') {
            continue;
        }
        let typescript = tag_has_ts_lang(tag);
        let content_start = gt + 1;
        let content_end = source[content_start..]
            .find("</script")
            .map(|i| i + content_start)
            .unwrap_or(source.len());
        blocks.push(ScriptBlock {
            start: content_start,
            end: content_end,
            typescript,
        });
        pos = content_end;
    }
    blocks
}

fn tag_has_ts_lang(tag: &str) -> bool {
    let Some(lang_pos) = tag.find("lang") else {
        return false;
    };
    let rest = tag[lang_pos + "lang".len()..].trim_start();
    let Some(rest) = rest.strip_prefix('=') else {
        return false;
    };
    let rest = rest.trim_start();
    let Some(quote) = rest.chars().next() else {
        return false;
    };
    if quote != '"' && quote != '\'' {
        return false;
    }
    let value: String = rest[1..].chars().take_while(|c| *c != quote).collect();
    matches!(value.to_ascii_lowercase().as_str(), "ts" | "tsx" | "typescript")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::RefType;

    const SAMPLE: &str = r#"<template>
  <div>{{ msg }}</div>
</template>

<script>
import { helper } from './helper';
export default {
  data() { return { msg: 'x' }; }
};
</script>

<script setup lang="ts">
interface Props {
  msg: string;
}
const props = defineProps<Props>();
function greet(name: string): string {
  return helper(name);
}
</script>
"#;

    fn parse_sample() -> ParsedFile {
        VueParser::new().parse("ws1", "src/App.vue", SAMPLE).unwrap()
    }

    fn symbol<'a>(parsed: &'a ParsedFile, qualified: &str) -> &'a SymbolDto {
        parsed
            .symbols
            .iter()
            .find(|s| s.qualified_name == qualified)
            .unwrap_or_else(|| panic!("symbol {} not found", qualified))
    }

    #[test]
    fn extracts_single_file_symbol_covering_whole_file() {
        let parsed = parse_sample();
        assert_eq!(parsed.language, "vue");
        let files: Vec<&SymbolDto> = parsed
            .symbols
            .iter()
            .filter(|s| s.symbol_type == SymbolType::File)
            .collect();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].name, "App.vue");
        assert_eq!(files[0].start_line, 1);
        assert_eq!(files[0].end_line, 20);
    }

    #[test]
    fn merges_script_blocks_with_line_offsets() {
        let parsed = parse_sample();
        let props = symbol(&parsed, "Props");
        assert_eq!(props.symbol_type, SymbolType::Class);
        assert_eq!(props.start_line, 13);

        let msg = symbol(&parsed, "Props::msg");
        assert_eq!(msg.symbol_type, SymbolType::Field);
        assert_eq!(msg.start_line, 14);

        let greet = symbol(&parsed, "greet");
        assert_eq!(greet.symbol_type, SymbolType::Function);
        assert_eq!(greet.start_line, 17);
        assert_eq!(greet.end_line, 19);

        assert_eq!(symbol(&parsed, "props").symbol_type, SymbolType::Field);
        assert_eq!(symbol(&parsed, "data").symbol_type, SymbolType::Method);
    }

    #[test]
    fn refs_have_offset_lines_and_sources() {
        let parsed = parse_sample();
        let file_id = symbol(&parsed, "src/App.vue").id.clone();
        let greet_id = symbol(&parsed, "greet").id.clone();

        let import = parsed
            .refs
            .iter()
            .find(|r| r.ref_type == RefType::Import)
            .expect("import ref not found");
        assert_eq!(import.target_name, "./helper");
        assert_eq!(import.source_symbol_id, file_id);
        assert_eq!(import.line, 6);

        let helper_call = parsed
            .refs
            .iter()
            .find(|r| r.ref_type == RefType::Call && r.target_name == "helper")
            .expect("helper call not found");
        assert_eq!(helper_call.source_symbol_id, greet_id);
        assert_eq!(helper_call.line, 18);

        assert!(parsed
            .refs
            .iter()
            .any(|r| r.ref_type == RefType::Call && r.target_name == "defineProps" && r.line == 16));
    }

    #[test]
    fn content_hash_uses_whole_file() {
        let parsed = parse_sample();
        assert_eq!(parsed.content_hash, content_hash(SAMPLE.as_bytes()));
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
