//! 内容树提取器（门面 + 处理器注册表）

use std::sync::Arc;
use super::node::{ContentTreeNode, ContentTreeProcessor};
use super::markdown::MarkdownTreeProcessor;
use super::rust::RustTreeProcessor;
use super::c_like::{JavaScriptTreeProcessor, TypeScriptTreeProcessor};
use super::html_vue_java_python::{VueTreeProcessor, HtmlTreeProcessor, JavaTreeProcessor, PythonTreeProcessor};
use super::json::JsonTreeProcessor;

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
        extractor.register_processor(Arc::new(VueTreeProcessor));
        extractor.register_processor(Arc::new(TypeScriptTreeProcessor));
        extractor.register_processor(Arc::new(JavaScriptTreeProcessor));
        extractor.register_processor(Arc::new(HtmlTreeProcessor));
        extractor.register_processor(Arc::new(JavaTreeProcessor));
        extractor.register_processor(Arc::new(PythonTreeProcessor));
        extractor.register_processor(Arc::new(JsonTreeProcessor));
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

    /// 按文件后缀提取结构树；后缀无匹配处理器时回退为按内容评分自动识别
    pub fn extract_tree_by_extension(&self, content: &str, extension: &str) -> ContentTreeNode {
        if content.is_empty() {
            return ContentTreeNode::new("ROOT", "ROOT", 0);
        }
        match self.resolve_by_extension(extension) {
            Some(processor) => processor.extract(content),
            None => self.extract_tree(content, None),
        }
    }

    /// 按文件后缀提取并渲染为字符串树；后缀无匹配处理器时回退为按内容评分自动识别
    pub fn extract_tree_and_render_by_extension(&self, content: &str, extension: &str) -> String {
        if content.is_empty() {
            return String::new();
        }
        match self.resolve_by_extension(extension) {
            Some(processor) => processor.extract_and_render(content),
            None => self.extract_tree_and_render(content, None),
        }
    }

    /// 按文件后缀（小写，不含点）解析处理器
    fn resolve_by_extension(&self, extension: &str) -> Option<Arc<dyn ContentTreeProcessor>> {
        let ext = extension.trim_start_matches('.').to_lowercase();
        if ext.is_empty() {
            return None;
        }
        self.processors
            .iter()
            .find(|p| p.supported_extensions().iter().any(|e| *e == ext))
            .map(Arc::clone)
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