//! Rust 代码内容树处理器

use super::node::{ContentTreeNode, ContentTreeProcessor};

/// Rust 代码内容树处理器
///
/// 从 Rust 源代码中提取结构树：mod、struct、enum、trait、impl、fn、const、static、type 等。
pub struct RustTreeProcessor;

impl ContentTreeProcessor for RustTreeProcessor {
    fn supported_extensions(&self) -> Vec<String> {
        vec!["rs".to_string()]
    }

    fn content_type(&self) -> &str {
        "RUST"
    }

    fn match_score(&self, content: &str) -> i32 {
        let mut score = 0;
        if content.contains("fn ") {
            score += 30;
        }
        if content.contains("struct ") || content.contains("enum ") {
            score += 30;
        }
        if content.contains("impl ") || content.contains("let ") {
            score += 20;
        }
        if content.contains("use ") {
            score += 10;
        }
        if content.contains("pub ") {
            score += 10;
        }
        score
    }

    fn extract(&self, content: &str) -> ContentTreeNode {
        let mut root = ContentTreeNode::new("ROOT", "ROOT", 0);
        let mut depth: usize = 0;
        let mut path: Vec<usize> = Vec::new();
        let mut tracked_depth: Option<usize> = None;

        for (line_no, line) in content.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with('#') {
                continue;
            }

            let line_start_depth = depth;

            let mut in_string = false;
            let mut prev_ch = '\0';
            for ch in trimmed.chars() {
                if in_string {
                    if ch == '"' && prev_ch != '\\' {
                        in_string = false;
                    }
                } else {
                    match ch {
                        '/' => break,
                        '"' => in_string = true,
                        '{' => {
                            if let Some(td) = tracked_depth {
                                if depth == td {
                                    path.truncate(td);
                                    tracked_depth = None;
                                }
                            }
                            depth += 1;
                        }
                        '}' => {
                            if depth > 0 {
                                depth -= 1;
                                if let Some(td) = tracked_depth {
                                    if depth <= td {
                                        path.truncate(td);
                                        tracked_depth = None;
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
                prev_ch = ch;
            }

            if let Some((node_type, name)) = Self::extract_item_info(trimmed) {
                let node = ContentTreeNode::new(name, node_type, line_no + 1);
                path.truncate(line_start_depth);
                let added_idx = Self::add_child_at_path(&mut root, &path, node);

                if depth > line_start_depth {
                    path.truncate(line_start_depth);
                    path.push(added_idx);
                    tracked_depth = Some(line_start_depth);
                }
            }
        }

        root
    }
}

impl RustTreeProcessor {
    fn extract_item_info(line: &str) -> Option<(&'static str, String)> {
        let s = line.trim();
        if s.is_empty() {
            return None;
        }

        let mut rest = s;

        for &(prefix, skip_len) in &[
            ("pub(crate) ", 11),
            ("pub(self) ", 10),
            ("pub(super) ", 11),
            ("pub ", 4),
            ("crate ", 6),
        ] {
            if rest.starts_with(prefix) {
                rest = &rest[skip_len..];
                break;
            }
        }

        for &(prefix, skip_len) in &[
            ("unsafe ", 7),
            ("async ", 6),
            ("extern ", 7),
        ] {
            if rest.starts_with(prefix) {
                rest = &rest[skip_len..];
                break;
            }
        }

        if rest.starts_with("fn ") {
            return Some(("FUNCTION", Self::extract_name_after(rest, 3)));
        }
        if rest.starts_with("struct ") {
            return Some(("STRUCT", Self::extract_name_after(rest, 7)));
        }
        if rest.starts_with("enum ") {
            return Some(("ENUM", Self::extract_name_after(rest, 5)));
        }
        if rest.starts_with("trait ") {
            return Some(("TRAIT", Self::extract_name_after(rest, 6)));
        }
        if rest.starts_with("impl") {
            let after = &rest[4..];
            if after.is_empty() || after.starts_with(' ') || after.starts_with('<') {
                let name = Self::extract_impl_name(rest);
                return Some(("IMPL", name));
            }
        }
        if rest.starts_with("mod ") {
            return Some(("MODULE", Self::extract_name_after(rest, 4)));
        }
        if rest.starts_with("const ") {
            return Some(("CONST", Self::extract_name_after(rest, 6)));
        }
        if rest.starts_with("static ") {
            return Some(("STATIC", Self::extract_name_after(rest, 7)));
        }
        if rest.starts_with("type ") {
            return Some(("TYPE_ALIAS", Self::extract_name_after(rest, 5)));
        }

        None
    }

    fn extract_name_after(s: &str, keyword_len: usize) -> String {
        s[keyword_len..]
            .trim_start()
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect()
    }

    fn extract_impl_name(rest: &str) -> String {
        let after_impl = rest[4..].trim_start();
        let after_impl = after_impl.strip_prefix('<').unwrap_or(after_impl);
        let after_impl = after_impl.trim_start();

        let name: String = after_impl
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();

        if name.is_empty() {
            "impl".to_string()
        } else {
            name
        }
    }

    fn add_child_at_path(root: &mut ContentTreeNode, path: &[usize], child: ContentTreeNode) -> usize {
        let mut current = root;
        for &idx in path {
            current = &mut current.children[idx];
        }
        current.add_child(child);
        current.children.len() - 1
    }
}