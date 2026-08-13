//! 内容树提取器
//!
//! 对应 Java: `agent.util.contentTreeExtractor`
//!
//! 根据文件后缀或内容类型，选择对应的 ContentTreeProcessor 来提取结构树。

pub mod node;
pub mod markdown;
pub mod rust;
pub mod c_like;
pub mod html_vue_java_python;
pub mod json;
pub mod extractor;

pub use node::{ContentTreeNode, ContentTreeProcessor, render_tree};
pub use markdown::MarkdownTreeProcessor;
pub use rust::RustTreeProcessor;
pub use c_like::{JavaScriptTreeProcessor, TypeScriptTreeProcessor};
pub use html_vue_java_python::{VueTreeProcessor, HtmlTreeProcessor, JavaTreeProcessor, PythonTreeProcessor};
pub use json::JsonTreeProcessor;
pub use extractor::ContentTreeExtractor;