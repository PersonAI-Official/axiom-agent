//! 内容树节点与处理器 trait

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