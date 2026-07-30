//! 内容树提取器
//!
//! 对应 Java: `agent.util.contentTreeExtractor`
//!
//! 根据文件后缀或内容类型，选择对应的 ContentTreeProcessor 来提取结构树。

use std::sync::Arc;

// ─── 内容树节点 ───────────────────────────────────────────────

/// 内容树节点
///
/// 对应 Java: `ContentTreeNode`
///
/// 用于表示从文本内容（Markdown、JavaScript 等）中提取出的结构化树形信息。
/// 每个节点包含名称、类型、所在行号以及子节点列表，可递归构建出文档/代码的大纲结构。
#[derive(Debug, Clone, Default)]
pub struct ContentTreeNode {
    /// 节点名称（如标题文本、变量名、函数名等）
    pub name: String,
    /// 节点类型（如 ROOT、GROUP、H1~H6、FUNCTION 等）
    pub node_type: String,
    /// 所在行号（从 1 开始，0 表示无行号）
    pub line_number: usize,
    /// 子节点列表
    pub children: Vec<ContentTreeNode>,
    /// 父节点（使用索引避免循环引用）
    pub parent_index: Option<usize>,
}

impl ContentTreeNode {
    /// 创建新节点
    pub fn new(name: impl Into<String>, node_type: impl Into<String>, line_number: usize) -> Self {
        Self {
            name: name.into(),
            node_type: node_type.into(),
            line_number,
            children: Vec::new(),
            parent_index: None,
        }
    }

    /// 添加子节点
    pub fn add_child(&mut self, child: ContentTreeNode) {
        self.children.push(child);
    }
}

// ─── 内容树处理器 trait ──────────────────────────────────────

/// 内容树处理器
///
/// 对应 Java: `ContentTreeProcessor`
///
/// 各语言/格式的处理器实现此 trait，负责从特定类型的文本内容中提取结构树。
pub trait ContentTreeProcessor: Send + Sync {
    /// 该处理器支持的文件扩展名（小写，不含点），如 "md"、"js"
    fn supported_extensions(&self) -> Vec<String>;

    /// 内容类型标识，如 "MARKDOWN"、"JAVASCRIPT"
    fn content_type(&self) -> &str;

    /// 按内容匹配评分（0-100），越高表示越匹配
    fn match_score(&self, content: &str) -> i32;

    /// 从字符串内容中提取结构树
    fn extract(&self, content: &str) -> ContentTreeNode;

    /// 提取并渲染为字符串树
    fn extract_and_render(&self, content: &str) -> String {
        let root = self.extract(content);
        render_tree(&root)
    }
}

/// 将节点树渲染为字符串
pub fn render_tree(node: &ContentTreeNode) -> String {
    let mut result = String::new();
    render_node(node, 0, &mut result);
    result
}

fn render_node(node: &ContentTreeNode, depth: usize, result: &mut String) {
    if depth > 0 {
        let indent = "  ".repeat(depth - 1);
        result.push_str(&format!(
            "{}{} [{}] (line {})",
            indent, node.name, node.node_type, node.line_number
        ));
        result.push('\n');
    }
    for child in &node.children {
        render_node(child, depth + 1, result);
    }
}

// ─── Markdown 树处理器 ──────────────────────────────────────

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

// ─── Rust 代码树处理器 ────────────────────────────────────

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

// ─── 内容树提取器 ───────────────────────────────────────────

/// 内容树提取器（门面 + 处理器注册表）
///
/// 对应 Java: `ContentTreeExtractor`
///
/// 根据文件后缀或内容类型，选择对应的 ContentTreeProcessor 来提取结构树。
/// 内置处理器在静态初始化时注册实例；支持通过 register_processor 注册自定义处理器。
pub struct ContentTreeExtractor {
    processors: Vec<Arc<dyn ContentTreeProcessor>>,
}

impl Default for ContentTreeExtractor {
    fn default() -> Self {
        Self::new()
    }
}

impl ContentTreeExtractor {
    /// 创建内容树提取器并注册内置处理器
    pub fn new() -> Self {
        let mut extractor = Self {
            processors: Vec::new(),
        };
        extractor.register_processor(Arc::new(MarkdownTreeProcessor));
        extractor.register_processor(Arc::new(RustTreeProcessor));
        // TODO: 注册更多内置处理器（JavaScript、Java、CSS、HTML、Vue、TypeScript、React 等）
        extractor
    }

    /// 注册自定义处理器
    pub fn register_processor(&mut self, processor: Arc<dyn ContentTreeProcessor>) {
        self.processors.retain(|p| p.content_type() != processor.content_type());
        self.processors.push(processor);
    }

    /// 从字符串内容中提取结构树
    pub fn extract_tree(&self, content: &str, content_type: Option<&str>) -> ContentTreeNode {
        if content.is_empty() {
            return ContentTreeNode::new("ROOT", "ROOT", 0);
        }
        match self.resolve_processor(content_type, content) {
            Some(processor) => processor.extract(content),
            None => ContentTreeNode::new("ROOT", "ROOT", 0),
        }
    }

    /// 从字符串内容中提取并渲染为字符串树
    pub fn extract_tree_and_render(&self, content: &str, content_type: Option<&str>) -> String {
        if content.is_empty() {
            return String::new();
        }
        match self.resolve_processor(content_type, content) {
            Some(processor) => processor.extract_and_render(content),
            None => String::new(),
        }
    }

    /// 按内容类型解析处理器
    fn resolve_processor(&self, content_type: Option<&str>, content: &str) -> Option<Arc<dyn ContentTreeProcessor>> {
        if let Some(ct) = content_type {
            if !ct.eq_ignore_ascii_case("AUTO") {
                for processor in &self.processors {
                    if processor.content_type().eq_ignore_ascii_case(ct) {
                        return Some(Arc::clone(processor));
                    }
                }
            }
        }
        self.resolve_by_score(content)
    }

    /// 按匹配评分选择得分最高的处理器
    fn resolve_by_score(&self, content: &str) -> Option<Arc<dyn ContentTreeProcessor>> {
        let mut best: Option<Arc<dyn ContentTreeProcessor>> = None;
        let mut best_score = -1;
        for processor in &self.processors {
            let score = processor.match_score(content);
            if score > best_score {
                best_score = score;
                best = Some(Arc::clone(processor));
            }
        }
        best
    }
}

