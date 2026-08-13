//! Markdown 内容树处理器

use super::node::{ContentTreeNode, ContentTreeProcessor};

/// Markdown 内容树处理器
///
/// 对应 Java: `MarkdownTreeProcessor`
pub struct MarkdownTreeProcessor;

impl ContentTreeProcessor for MarkdownTreeProcessor {
    fn supported_extensions(&self) -> Vec<String> {
        vec!["md".to_string(), "markdown".to_string()]
    }

    fn content_type(&self) -> &str {
        "MARKDOWN"
    }

    fn match_score(&self, content: &str) -> i32 {
        if content.starts_with("#") || content.contains("\n#") {
            90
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
            if let Some(level) = Self::heading_level(trimmed) {
                let node = ContentTreeNode::new(
                    trimmed.trim_start_matches('#').trim(),
                    format!("H{}", level),
                    line_no + 1,
                );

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
                        let added_idx = Self::add_child_by_path(&mut root, &path, node);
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
            }
        }

        root
    }
}

impl MarkdownTreeProcessor {
    fn heading_level(line: &str) -> Option<usize> {
        let trimmed = line.trim_start();
        if !trimmed.starts_with('#') {
            return None;
        }
        let mut count = 0;
        for ch in trimmed.chars() {
            if ch == '#' {
                count += 1;
            } else {
                break;
            }
        }
        if count > 0 && count <= 6 {
            Some(count)
        } else {
            None
        }
    }

    fn add_child_by_path(root: &mut ContentTreeNode, path: &[usize], child: ContentTreeNode) -> usize {
        let mut current = root;
        for &idx in path {
            current = &mut current.children[idx];
        }
        current.add_child(child);
        current.children.len() - 1
    }
}