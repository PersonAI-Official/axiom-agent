//! JSON 内容树处理器

use super::node::{ContentTreeNode, ContentTreeProcessor};

/// JSON 内容树处理器
///
/// 从 JSON 文件中提取键值结构树，展示对象的键层级与值类型，支持嵌套对象和数组。
pub struct JsonTreeProcessor;

const MAX_DEPTH: usize = 20;
const MAX_ARRAY_ELEMENTS: usize = 5;

impl ContentTreeProcessor for JsonTreeProcessor {
    fn supported_extensions(&self) -> Vec<String> {
        vec!["json".to_string()]
    }

    fn content_type(&self) -> &str {
        "JSON"
    }

    fn match_score(&self, content: &str) -> i32 {
        let trimmed = content.trim_start();
        if trimmed.starts_with('{') || trimmed.starts_with('[') {
            90
        } else {
            0
        }
    }

    fn extract(&self, content: &str) -> ContentTreeNode {
        let mut root = ContentTreeNode::new("ROOT", "ROOT", 0);
        let mut scanner = JsonScanner::new(content);
        scanner.skip_ws();
        match scanner.peek() {
            Some('{') => scanner.parse_object(&mut root, None, scanner.line, 0),
            Some('[') => scanner.parse_array(&mut root, None, scanner.line, 0),
            _ => {}
        }
        root
    }
}

struct JsonScanner {
    chars: Vec<char>,
    pos: usize,
    line: usize,
}

impl JsonScanner {
    fn new(content: &str) -> Self {
        Self {
            chars: content.chars().collect(),
            pos: 0,
            line: 1,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn advance(&mut self) -> Option<char> {
        let ch = self.chars.get(self.pos).copied();
        if let Some(c) = ch {
            self.pos += 1;
            if c == '\n' {
                self.line += 1;
            }
        }
        ch
    }

    fn skip_ws(&mut self) {
        while let Some(ch) = self.peek() {
            if ch.is_whitespace() {
                self.advance();
            } else {
                break;
            }
        }
    }

    fn read_string(&mut self) -> (String, usize) {
        let line = self.line;
        self.advance();
        let mut result = String::new();
        while let Some(ch) = self.peek() {
            if ch == '\\' {
                self.advance();
                if let Some(escaped) = self.advance() {
                    match escaped {
                        '"' | '\\' | '/' => result.push(escaped),
                        'n' => result.push('\n'),
                        't' => result.push('\t'),
                        'r' => result.push('\r'),
                        'u' => {
                            for _ in 0..4 {
                                self.advance();
                            }
                            result.push('?');
                        }
                        _ => result.push(escaped),
                    }
                }
            } else if ch == '"' {
                self.advance();
                break;
            } else {
                self.advance();
                result.push(ch);
            }
        }
        (result, line)
    }

    fn skip_value(&mut self) {
        self.skip_ws();
        match self.peek() {
            Some('{') | Some('[') => self.skip_braced(),
            Some('"') => {
                self.read_string();
            }
            _ => {
                while let Some(ch) = self.peek() {
                    if ch == ',' || ch == '}' || ch == ']' {
                        break;
                    }
                    self.advance();
                }
            }
        }
    }

    fn skip_braced(&mut self) {
        let open = match self.advance() {
            Some('{') => '{',
            Some('[') => '[',
            _ => return,
        };
        let close = if open == '{' { '}' } else { ']' };
        let mut nesting = 1;
        while nesting > 0 {
            match self.peek() {
                Some('"') => {
                    self.read_string();
                }
                Some(ch) => {
                    self.advance();
                    if ch == open {
                        nesting += 1;
                    } else if ch == close {
                        nesting -= 1;
                    }
                }
                None => break,
            }
        }
    }

    fn parse_object(
        &mut self,
        parent: &mut ContentTreeNode,
        key: Option<&str>,
        open_line: usize,
        depth: usize,
    ) {
        self.advance();
        let name = key
            .map(|s| s.to_string())
            .unwrap_or_else(|| "(root)".to_string());
        let mut node = ContentTreeNode::new(name, "OBJECT", open_line);

        loop {
            self.skip_ws();
            match self.peek() {
                Some('}') => {
                    self.advance();
                    break;
                }
                Some('"') => {
                    let (key_str, key_line) = self.read_string();
                    self.skip_ws();
                    if self.peek() == Some(':') {
                        self.advance();
                    }
                    self.parse_value(&mut node, Some(&key_str), key_line, depth + 1);
                    self.skip_ws();
                    if self.peek() == Some(',') {
                        self.advance();
                    }
                }
                _ => break,
            }
        }
        parent.add_child(node);
    }

    fn parse_array(
        &mut self,
        parent: &mut ContentTreeNode,
        key: Option<&str>,
        open_line: usize,
        depth: usize,
    ) {
        self.advance();
        let name = key
            .map(|s| s.to_string())
            .unwrap_or_else(|| "(root)".to_string());
        let mut node = ContentTreeNode::new(name, "ARRAY", open_line);

        let mut index = 0;
        loop {
            self.skip_ws();
            match self.peek() {
                Some(']') => {
                    self.advance();
                    break;
                }
                _ => {
                    if index < MAX_ARRAY_ELEMENTS && depth < MAX_DEPTH {
                        let elem_key = format!("[{}]", index);
                        let elem_line = self.line;
                        self.parse_value(&mut node, Some(&elem_key), elem_line, depth + 1);
                    } else {
                        self.skip_value();
                    }
                    self.skip_ws();
                    if self.peek() == Some(',') {
                        self.advance();
                    }
                    index += 1;
                }
            }
        }
        parent.add_child(node);
    }

    fn parse_value(
        &mut self,
        parent: &mut ContentTreeNode,
        key: Option<&str>,
        key_line: usize,
        depth: usize,
    ) {
        self.skip_ws();
        let name = key
            .map(|s| s.to_string())
            .unwrap_or_else(|| "(value)".to_string());
        match self.peek() {
            Some('{') => {
                if depth < MAX_DEPTH {
                    self.parse_object(parent, key, key_line, depth);
                } else {
                    self.skip_braced();
                    parent.add_child(ContentTreeNode::new(name, "OBJECT", key_line));
                }
            }
            Some('[') => {
                if depth < MAX_DEPTH {
                    self.parse_array(parent, key, key_line, depth);
                } else {
                    self.skip_braced();
                    parent.add_child(ContentTreeNode::new(name, "ARRAY", key_line));
                }
            }
            Some('"') => {
                self.read_string();
                parent.add_child(ContentTreeNode::new(name, "STRING", key_line));
            }
            _ => {
                let type_str = match self.peek() {
                    Some('t') | Some('f') => "BOOLEAN",
                    Some('n') => "NULL",
                    _ => "NUMBER",
                };
                while let Some(ch) = self.peek() {
                    if ch == ',' || ch == '}' || ch == ']' {
                        break;
                    }
                    self.advance();
                }
                parent.add_child(ContentTreeNode::new(name, type_str, key_line));
            }
        }
    }
}
