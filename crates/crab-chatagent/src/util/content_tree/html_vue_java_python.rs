//! Vue / HTML / Java / Python 内容树处理器

use super::node::{ContentTreeNode, ContentTreeProcessor};
use super::c_like::{extract_c_like_tree, add_child_at_path, take_identifier, is_control_keyword, classify_ts_line};

// ─── Vue 单文件组件树处理器 ──────────────────────────────────

/// Vue 单文件组件（SFC）内容树处理器
///
/// 提取 template / script / style 块结构，script 块内部按 TypeScript 规则提取符号。
pub struct VueTreeProcessor;

impl ContentTreeProcessor for VueTreeProcessor {
    fn supported_extensions(&self) -> Vec<String> {
        vec!["vue".to_string()]
    }

    fn content_type(&self) -> &str {
        "VUE"
    }

    fn match_score(&self, content: &str) -> i32 {
        if content.contains("<template") && content.contains("<script") {
            90
        } else if content.contains("<template") || content.contains("<script setup") {
            60
        } else {
            0
        }
    }

    fn extract(&self, content: &str) -> ContentTreeNode {
        let mut root = ContentTreeNode::new("ROOT", "ROOT", 0);
        let lines: Vec<&str> = content.lines().collect();
        let mut i = 0;
        while i < lines.len() {
            let trimmed = lines[i].trim();
            let (tag, is_script) = if trimmed.starts_with("<template") {
                (Some("template"), false)
            } else if trimmed.starts_with("<script") {
                (Some(if trimmed.contains("setup") { "script setup" } else { "script" }), true)
            } else if trimmed.starts_with("<style") {
                (Some("style"), false)
            } else {
                (None, false)
            };

            if let Some(name) = tag {
                let mut node = ContentTreeNode::new(name, "SECTION", i + 1);
                let close_tag = format!("</{}>", name.split(' ').next().unwrap_or(name));
                let mut j = i + 1;
                while j < lines.len() && !lines[j].contains(close_tag.as_str()) {
                    j += 1;
                }
                if is_script && j > i + 1 {
                    let script_body = lines[i + 1..j].join("\n");
                    let script_root = extract_c_like_tree(&script_body, i + 1, |line| classify_ts_line(line));
                    node.children = script_root.children;
                }
                root.add_child(node);
                i = j + 1;
            } else {
                i += 1;
            }
        }
        root
    }
}

// ─── HTML 树处理器 ─────────────────────────────────────────

/// HTML 内容树处理器
///
/// 提取 h1~h6 标题层级以及 script / style 块。
pub struct HtmlTreeProcessor;

impl ContentTreeProcessor for HtmlTreeProcessor {
    fn supported_extensions(&self) -> Vec<String> {
        vec!["html".to_string(), "htm".to_string()]
    }

    fn content_type(&self) -> &str {
        "HTML"
    }

    fn match_score(&self, content: &str) -> i32 {
        let lower = content.to_lowercase();
        if lower.contains("<!doctype html") || lower.contains("<html") {
            90
        } else if lower.contains("<div") || lower.contains("<body") {
            50
        } else {
            0
        }
    }

    fn extract(&self, content: &str) -> ContentTreeNode {
        let mut root = ContentTreeNode::new("ROOT", "ROOT", 0);
        let mut path: Vec<usize> = Vec::new();
        let mut last_indices: [Option<usize>; 6] = [None; 6];

        for (line_no, line) in content.lines().enumerate() {
            let trimmed = line.trim();
            if let Some((level, text)) = Self::heading_tag(trimmed) {
                let node = ContentTreeNode::new(text, format!("H{}", level), line_no + 1);
                if level == 1 {
                    root.add_child(node);
                    let idx = root.children.len() - 1;
                    path.truncate(0);
                    path.push(idx);
                    last_indices[0] = Some(idx);
                } else {
                    let parent_level = level - 1;
                    if last_indices[parent_level - 1].is_some() {
                        path.truncate(parent_level);
                        let added_idx = add_child_at_path(&mut root, &path, node);
                        path.push(added_idx);
                        last_indices[level - 1] = Some(added_idx);
                    } else {
                        root.add_child(node);
                        let idx = root.children.len() - 1;
                        path.truncate(0);
                        path.push(idx);
                        last_indices[level - 1] = Some(idx);
                    }
                }
                continue;
            }
            for tag in ["<script", "<style"] {
                if trimmed.starts_with(tag) {
                    let name = tag.trim_start_matches('<');
                    root.add_child(ContentTreeNode::new(name, "SECTION", line_no + 1));
                    break;
                }
            }
        }

        root
    }
}

impl HtmlTreeProcessor {
    /// 解析 `<hN>文本</hN>` 形式的标题行，返回 (级别, 文本)
    fn heading_tag(line: &str) -> Option<(usize, String)> {
        let lower = line.to_lowercase();
        for level in 1..=6 {
            let open = format!("<h{}", level);
            let close = format!("</h{}>", level);
            if let Some(start) = lower.find(open.as_str()) {
                let after_open = &line[start + open.len()..];
                let text_start = after_open.find('>')? + 1;
                let body = &after_open[text_start..];
                let text_end = body.to_lowercase().find(close.as_str()).unwrap_or(body.len());
                let text = strip_html_tags(&body[..text_end]);
                if !text.is_empty() {
                    return Some((level, text));
                }
            }
        }
        None
    }
}

fn strip_html_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.trim().to_string()
}

// ─── Java 树处理器 ─────────────────────────────────────────

/// Java 内容树处理器
///
/// 提取 package、class、interface、enum、record、方法等结构。
pub struct JavaTreeProcessor;

impl ContentTreeProcessor for JavaTreeProcessor {
    fn supported_extensions(&self) -> Vec<String> {
        vec!["java".to_string()]
    }

    fn content_type(&self) -> &str {
        "JAVA"
    }

    fn match_score(&self, content: &str) -> i32 {
        let mut score = 0;
        if content.contains("public class ") || content.contains("public interface ") {
            score += 40;
        }
        if content.contains("package ") {
            score += 20;
        }
        if content.contains("import java") {
            score += 20;
        }
        if content.contains("void ") {
            score += 10;
        }
        score
    }

    fn extract(&self, content: &str) -> ContentTreeNode {
        extract_c_like_tree(content, 0, |line| classify_java_line(line))
    }
}

fn classify_java_line(line: &str) -> Option<(&'static str, String)> {
    let mut rest = line;

    if let Some(r) = rest.strip_prefix("package ") {
        let name = r.trim_end_matches(';').trim();
        if !name.is_empty() {
            return Some(("PACKAGE", name.to_string()));
        }
        return None;
    }
    if rest.starts_with("import ") {
        return None;
    }
    if let Some(r) = rest.strip_prefix("@interface ") {
        return Some(("ANNOTATION", take_identifier(r)));
    }
    if rest.starts_with('@') {
        return None;
    }

    loop {
        let before = rest;
        for prefix in [
            "public ", "protected ", "private ", "abstract ", "static ", "final ",
            "synchronized ", "native ", "default ", "strictfp ", "sealed ",
        ] {
            if let Some(r) = rest.strip_prefix(prefix) {
                rest = r;
            }
        }
        if rest.len() == before.len() {
            break;
        }
    }

    for (kw, node_type) in [
        ("class ", "CLASS"),
        ("interface ", "INTERFACE"),
        ("enum ", "ENUM"),
        ("record ", "RECORD"),
    ] {
        if let Some(r) = rest.strip_prefix(kw) {
            return Some((node_type, take_identifier(r)));
        }
    }

    // 方法/构造器：返回类型可选，取 `(` 前的最后一个标识符
    if let Some(paren) = rest.find('(') {
        let before_paren = rest[..paren].trim();
        if before_paren.contains('=') {
            return None;
        }
        let name: String = before_paren
            .chars()
            .rev()
            .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$')
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        if !name.is_empty() && !is_control_keyword(&name) {
            return Some(("FUNCTION", name));
        }
    }

    None
}

// ─── Python 树处理器 ───────────────────────────────────────

/// Python 内容树处理器
///
/// 按缩进层级提取 class、def、async def 结构。
pub struct PythonTreeProcessor;

impl ContentTreeProcessor for PythonTreeProcessor {
    fn supported_extensions(&self) -> Vec<String> {
        vec!["py".to_string()]
    }

    fn content_type(&self) -> &str {
        "PYTHON"
    }

    fn match_score(&self, content: &str) -> i32 {
        let mut score = 0;
        if content.contains("def ") {
            score += 40;
        }
        if content.contains("import ") || content.contains("from ") {
            score += 20;
        }
        if content.contains("self") {
            score += 20;
        }
        if content.contains("class ") {
            score += 10;
        }
        score
    }

    fn extract(&self, content: &str) -> ContentTreeNode {
        let mut root = ContentTreeNode::new("ROOT", "ROOT", 0);
        // 栈：(缩进宽度, 从根到该节点的索引路径)
        let mut stack: Vec<(usize, Vec<usize>)> = Vec::new();

        for (line_no, line) in content.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let indent = line.len() - line.trim_start().len();

            let (node_type, name) = if let Some(r) = trimmed.strip_prefix("class ") {
                ("CLASS", take_identifier(r))
            } else if let Some(r) = trimmed.strip_prefix("def ") {
                ("FUNCTION", take_identifier(r))
            } else if let Some(r) = trimmed.strip_prefix("async def ") {
                ("FUNCTION", take_identifier(r))
            } else {
                continue;
            };
            if name.is_empty() {
                continue;
            }

            while let Some((ind, _)) = stack.last() {
                if *ind >= indent {
                    stack.pop();
                } else {
                    break;
                }
            }

            let node = ContentTreeNode::new(name, node_type, line_no + 1);
            let path = match stack.last() {
                Some((_, parent_path)) => {
                    let mut p = parent_path.clone();
                    let added = add_child_at_path(&mut root, &p, node);
                    p.push(added);
                    p
                }
                None => {
                    root.add_child(node);
                    vec![root.children.len() - 1]
                }
            };
            stack.push((indent, path));
        }

        root
    }
}