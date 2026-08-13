//! C 风格语言（JavaScript/TypeScript）的通用花括号树提取

use super::node::{ContentTreeNode, ContentTreeProcessor};

/// 从标识符起始位置截取标识符（字母、数字、`_`、`$`）
pub fn take_identifier(s: &str) -> String {
    s.trim_start()
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$')
        .collect()
}

/// 判断标识符是否为控制流关键字（避免把 if/for 等误判为函数声明）
pub fn is_control_keyword(name: &str) -> bool {
    matches!(
        name,
        "if" | "for" | "while" | "switch" | "catch" | "return" | "else" | "do" | "new"
            | "throw" | "function" | "typeof" | "await" | "assert" | "synchronized"
    )
}

/// 基于花括号配对的通用结构树提取器
///
/// 供 JavaScript / TypeScript / Java 等 C 风格语言的处理器复用：
/// `classify` 判断某一行是否声明了结构节点，本函数按花括号深度构建嵌套关系。
/// `line_offset` 用于从文件中间提取片段时校准行号（如 Vue 的 script 块）。
pub fn extract_c_like_tree<F>(content: &str, line_offset: usize, mut classify: F) -> ContentTreeNode
where
    F: FnMut(&str) -> Option<(&'static str, String)>,
{
    let mut root = ContentTreeNode::new("ROOT", "ROOT", 0);
    let mut depth: usize = 0;
    // 栈：(节点打开花括号时的深度, 从根到该节点的索引路径)
    let mut stack: Vec<(usize, Vec<usize>)> = Vec::new();

    for (line_idx, line) in content.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }

        // 行首的闭合花括号先计入，使 `}` / `} else {` 行落在正确的层级
        let leading_close = trimmed.chars().take_while(|&c| c == '}').count();
        let line_depth = depth.saturating_sub(leading_close);
        while let Some((d, _)) = stack.last() {
            if *d >= line_depth {
                stack.pop();
            } else {
                break;
            }
        }

        let mut opens = 0usize;
        let mut closes = 0usize;
        let mut in_str: Option<char> = None;
        let mut prev_ch = '\0';
        let mut chars = trimmed.chars().peekable();
        while let Some(ch) = chars.next() {
            if let Some(q) = in_str {
                if ch == q && prev_ch != '\\' {
                    in_str = None;
                }
            } else {
                match ch {
                    '"' | '\'' | '`' => in_str = Some(ch),
                    '/' => {
                        if chars.peek() == Some(&'/') {
                            break;
                        }
                    }
                    '{' => opens += 1,
                    '}' => closes += 1,
                    _ => {}
                }
            }
            prev_ch = ch;
        }

        if let Some((node_type, name)) = classify(trimmed) {
            let node = ContentTreeNode::new(name, node_type, line_offset + line_idx + 1);
            let idx_path = match stack.last() {
                Some((_, path)) => {
                    let mut p = path.clone();
                    let added = add_child_at_path(&mut root, &p, node);
                    p.push(added);
                    p
                }
                None => {
                    root.add_child(node);
                    vec![root.children.len() - 1]
                }
            };
            // 该行打开了花括号，节点作为后续行的父级入栈
            if opens > 0 {
                stack.push((line_depth, idx_path));
            }
        }

        depth = (line_depth + opens).saturating_sub(closes - leading_close.min(closes));
    }

    root
}

/// 按路径在树中添加子节点
pub fn add_child_at_path(root: &mut ContentTreeNode, path: &[usize], child: ContentTreeNode) -> usize {
    let mut current = root;
    for &idx in path {
        current = &mut current.children[idx];
    }
    current.add_child(child);
    current.children.len() - 1
}

/// JS/TS 通用的函数声明识别（function、箭头函数、类方法、getter/setter）
fn classify_js_like(rest: &str) -> Option<(&'static str, String)> {
    if let Some(r) = rest.strip_prefix("function ") {
        let r = r.trim_start_matches('*').trim_start();
        return Some(("FUNCTION", take_identifier(r)));
    }

    for kw in ["const ", "let ", "var "] {
        if let Some(r) = rest.strip_prefix(kw) {
            let name = take_identifier(r);
            if name.is_empty() {
                return None;
            }
            let mut after = r[name.len()..].trim_start();
            // 跳过 TS 类型标注（: Type = ...）
            if after.starts_with(':') {
                after = match after.find('=') {
                    Some(eq) => after[eq..].trim_start(),
                    None => return None,
                };
            }
            if let Some(rhs) = after.strip_prefix('=') {
                let rhs = rhs.trim_start();
                if rhs.starts_with("function") || rhs.contains("=>") {
                    return Some(("FUNCTION", name));
                }
                if rhs.starts_with("class") {
                    return Some(("CLASS", name));
                }
            }
            return None;
        }
    }

    for kw in ["get ", "set "] {
        if let Some(r) = rest.strip_prefix(kw) {
            if r.contains('(') {
                return Some(("FUNCTION", take_identifier(r)));
            }
        }
    }

    // 类/对象方法：name(args) { 或 name(args): Type {
    if let Some(paren) = rest.find('(') {
        let name_part = rest[..paren].trim();
        let name = take_identifier(name_part);
        if !name.is_empty() && name.len() == name_part.len() && !is_control_keyword(&name) {
            // 方法签名须以 `{` 收尾，或带 TS 返回类型标注（排除普通函数调用语句）
            if rest.contains('{') || rest.contains("):") {
                return Some(("FUNCTION", name));
            }
        }
    }

    None
}

// ─── JavaScript 树处理器 ────────────────────────────────────

/// JavaScript 内容树处理器
///
/// 提取 class、function、箭头函数、方法等结构。
pub struct JavaScriptTreeProcessor;

impl ContentTreeProcessor for JavaScriptTreeProcessor {
    fn supported_extensions(&self) -> Vec<String> {
        vec!["js".to_string(), "jsx".to_string(), "mjs".to_string(), "cjs".to_string()]
    }

    fn content_type(&self) -> &str {
        "JAVASCRIPT"
    }

    fn match_score(&self, content: &str) -> i32 {
        let mut score = 0;
        if content.contains("function ") {
            score += 30;
        }
        if content.contains("=>") {
            score += 30;
        }
        if content.contains("const ") || content.contains("let ") {
            score += 20;
        }
        if content.contains("require(") || content.contains("module.exports") {
            score += 20;
        }
        score
    }

    fn extract(&self, content: &str) -> ContentTreeNode {
        extract_c_like_tree(content, 0, |line| classify_js_line(line))
    }
}

fn classify_js_line(line: &str) -> Option<(&'static str, String)> {
    let mut rest = line;
    for prefix in ["export default ", "export ", "async "] {
        if let Some(r) = rest.strip_prefix(prefix) {
            rest = r;
        }
    }
    if rest.starts_with("import ") {
        return None;
    }
    if let Some(r) = rest.strip_prefix("class ") {
        return Some(("CLASS", take_identifier(r)));
    }
    classify_js_like(rest)
}

// ─── TypeScript 树处理器 ────────────────────────────────────

/// TypeScript 内容树处理器
///
/// 在 JavaScript 基础上额外提取 interface、type、enum 等结构。
pub struct TypeScriptTreeProcessor;

impl ContentTreeProcessor for TypeScriptTreeProcessor {
    fn supported_extensions(&self) -> Vec<String> {
        vec!["ts".to_string(), "tsx".to_string()]
    }

    fn content_type(&self) -> &str {
        "TYPESCRIPT"
    }

    fn match_score(&self, content: &str) -> i32 {
        let mut score = 0;
        if content.contains("interface ") {
            score += 40;
        }
        if content.contains(": string") || content.contains(": number") {
            score += 30;
        }
        if content.contains("export ") {
            score += 20;
        }
        if content.contains("function ") || content.contains("=>") {
            score += 20;
        }
        score
    }

    fn extract(&self, content: &str) -> ContentTreeNode {
        extract_c_like_tree(content, 0, |line| classify_ts_line(line))
    }
}

pub fn classify_ts_line(line: &str) -> Option<(&'static str, String)> {
    let mut rest = line;
    for prefix in [
        "export default ",
        "export ",
        "declare ",
        "public ",
        "private ",
        "protected ",
        "readonly ",
        "abstract ",
        "static ",
        "async ",
        "override ",
    ] {
        if let Some(r) = rest.strip_prefix(prefix) {
            rest = r;
        }
    }
    if rest.starts_with("import ") {
        return None;
    }
    for (kw, node_type) in [
        ("class ", "CLASS"),
        ("interface ", "INTERFACE"),
        ("enum ", "ENUM"),
    ] {
        if let Some(r) = rest.strip_prefix(kw) {
            return Some((node_type, take_identifier(r)));
        }
    }
    if let Some(r) = rest.strip_prefix("type ") {
        let name = take_identifier(r);
        if !name.is_empty() && r[name.len()..].trim_start().starts_with('=') {
            return Some(("TYPE_ALIAS", name));
        }
        return None;
    }
    classify_js_like(rest)
}