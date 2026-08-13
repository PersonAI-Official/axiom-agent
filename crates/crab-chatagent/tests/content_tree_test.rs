use std::sync::Arc;

use crab_chatagent::util::content_tree::{render_tree, ContentTreeNode, ContentTreeProcessor, HtmlTreeProcessor, JavaScriptTreeProcessor, JavaTreeProcessor, MarkdownTreeProcessor, PythonTreeProcessor, RustTreeProcessor, TypeScriptTreeProcessor, VueTreeProcessor};
use crab_chatagent::ContentTreeExtractor;

// ─── ContentTreeNode 基础测试 ─────────────────────────────

#[test]
fn test_new_node() {
    let node = ContentTreeNode::new("Title", "H1", 5);
    assert_eq!(node.name, "Title");
    assert_eq!(node.node_type, "H1");
    assert_eq!(node.line_number, 5);
    assert!(node.children.is_empty());
    assert!(node.parent_index.is_none());
}

#[test]
fn test_add_child() {
    let mut root = ContentTreeNode::new("ROOT", "ROOT", 0);
    root.add_child(ContentTreeNode::new("Child1", "H1", 1));
    root.add_child(ContentTreeNode::new("Child2", "H2", 3));
    assert_eq!(root.children.len(), 2);
    assert_eq!(root.children[0].name, "Child1");
    assert_eq!(root.children[1].name, "Child2");
}

// ─── MarkdownTreeProcessor 测试 ──────────────────────────

#[test]
fn test_markdown_supported_extensions() {
    let p = MarkdownTreeProcessor;
    let exts = p.supported_extensions();
    assert!(exts.contains(&"md".to_string()));
    assert!(exts.contains(&"markdown".to_string()));
}

#[test]
fn test_markdown_match_score_with_heading() {
    let p = MarkdownTreeProcessor;
    assert_eq!(p.match_score("# Hello"), 90);
    assert_eq!(p.match_score("some text\n## Section"), 90);
    assert_eq!(p.match_score("no heading here"), 0);
}

#[test]
fn test_extract_single_h1() {
    let p = MarkdownTreeProcessor;
    let root = p.extract("# Title");
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.children[0].name, "Title");
    assert_eq!(root.children[0].node_type, "H1");
    assert_eq!(root.children[0].line_number, 1);
}

#[test]
fn test_extract_multiple_h1() {
    let p = MarkdownTreeProcessor;
    let content = "# First\n# Second\n# Third";
    let root = p.extract(content);
    assert_eq!(root.children.len(), 3);
    assert_eq!(root.children[0].name, "First");
    assert_eq!(root.children[1].name, "Second");
    assert_eq!(root.children[2].name, "Third");
}

#[test]
fn test_extract_h1_with_h2_children() {
    let p = MarkdownTreeProcessor;
    let content = "# Title\n## Section 1\n## Section 2";
    let root = p.extract(content);
    assert_eq!(root.children.len(), 1);
    let h1 = &root.children[0];
    assert_eq!(h1.name, "Title");
    assert_eq!(h1.children.len(), 2);
    assert_eq!(h1.children[0].name, "Section 1");
    assert_eq!(h1.children[0].node_type, "H2");
    assert_eq!(h1.children[0].line_number, 2);
    assert_eq!(h1.children[1].name, "Section 2");
    assert_eq!(h1.children[1].line_number, 3);
}

#[test]
fn test_extract_nested_headings() {
    let p = MarkdownTreeProcessor;
    let content = "# H1\n## H2\n### H3\n## H2-b";
    let root = p.extract(content);
    assert_eq!(root.children.len(), 1);
    let h1 = &root.children[0];
    assert_eq!(h1.children.len(), 2);
    assert_eq!(h1.children[0].name, "H2");
    assert_eq!(h1.children[0].children.len(), 1);
    assert_eq!(h1.children[0].children[0].name, "H3");
    assert_eq!(h1.children[0].children[0].node_type, "H3");
    assert_eq!(h1.children[1].name, "H2-b");
    assert!(h1.children[1].children.is_empty());
}

#[test]
fn test_extract_skip_non_heading_lines() {
    let p = MarkdownTreeProcessor;
    let content = "some text\n# Title\nparagraph\n## Sub\nmore text";
    let root = p.extract(content);
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.children[0].name, "Title");
    assert_eq!(root.children[0].line_number, 2);
    assert_eq!(root.children[0].children.len(), 1);
    assert_eq!(root.children[0].children[0].name, "Sub");
    assert_eq!(root.children[0].children[0].line_number, 4);
}

#[test]
fn test_extract_empty_content() {
    let p = MarkdownTreeProcessor;
    let root = p.extract("");
    assert!(root.children.is_empty());
}

#[test]
fn test_extract_no_headings() {
    let p = MarkdownTreeProcessor;
    let content = "just plain text\nnothing special\n";
    let root = p.extract(content);
    assert!(root.children.is_empty());
}

#[test]
fn test_extract_h2_without_h1() {
    let p = MarkdownTreeProcessor;
    let content = "## Orphan H2\n### Under H2";
    let root = p.extract(content);
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.children[0].name, "Orphan H2");
    assert_eq!(root.children[0].node_type, "H2");
    assert_eq!(root.children[0].children.len(), 1);
    assert_eq!(root.children[0].children[0].name, "Under H2");
}

// ─── render_tree 测试 ────────────────────────────────────

#[test]
fn test_render_tree_empty() {
    let root = ContentTreeNode::new("ROOT", "ROOT", 0);
    assert_eq!(render_tree(&root), "");
}

#[test]
fn test_render_tree_single_level() {
    let mut root = ContentTreeNode::new("ROOT", "ROOT", 0);
    root.add_child(ContentTreeNode::new("Title", "H1", 1));
    let output = render_tree(&root);
    assert_eq!(output, "Title [H1] (line 1)\n");
}

#[test]
fn test_render_tree_nested() {
    let mut root = ContentTreeNode::new("ROOT", "ROOT", 0);
    let mut h1 = ContentTreeNode::new("Chapter", "H1", 1);
    h1.add_child(ContentTreeNode::new("Section", "H2", 3));
    root.add_child(h1);
    let output = render_tree(&root);
    assert!(output.contains("Chapter [H1] (line 1)"));
    assert!(output.contains("  Section [H2] (line 3)"));
}

// ─── ContentTreeExtractor 测试 ───────────────────────────

#[test]
fn test_extractor_empty_content() {
    let ext = ContentTreeExtractor::new();
    let root = ext.extract_tree("", None);
    assert!(root.children.is_empty());
    assert_eq!(root.name, "ROOT");
}

#[test]
fn test_extractor_auto_detect_markdown() {
    let ext = ContentTreeExtractor::new();
    let content = "# Hello\n## World";
    let root = ext.extract_tree(content, None);
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.children[0].name, "Hello");
}

#[test]
fn test_extractor_explicit_content_type() {
    let ext = ContentTreeExtractor::new();
    let content = "# Title\n## Sub";
    let root = ext.extract_tree(content, Some("MARKDOWN"));
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.children[0].name, "Title");
}

#[test]
fn test_extractor_unknown_content_type() {
    let ext = ContentTreeExtractor::new();
    let content = "some random content";
    let root = ext.extract_tree(content, Some("UNKNOWN_TYPE"));
    assert!(root.children.is_empty());
}

#[test]
fn test_extractor_no_matching_processor() {
    let ext = ContentTreeExtractor::new();
    let content = "plain text without headings";
    let root = ext.extract_tree(content, None);
    assert!(root.children.is_empty());
}

#[test]
fn test_extractor_extract_tree_and_render() {
    let ext = ContentTreeExtractor::new();
    let content = "# Title\n## Section 1\n## Section 2";
    let output = ext.extract_tree_and_render(content, None);
    assert!(output.contains("Title [H1]"));
    assert!(output.contains("Section 1 [H2]"));
    assert!(output.contains("Section 2 [H2]"));
}

#[test]
fn test_extractor_extract_tree_and_render_empty() {
    let ext = ContentTreeExtractor::new();
    assert_eq!(ext.extract_tree_and_render("", None), "");
}

#[test]
fn test_register_custom_processor() {
    struct DummyProcessor;
    impl ContentTreeProcessor for DummyProcessor {
        fn supported_extensions(&self) -> Vec<String> {
            vec!["dummy".to_string()]
        }
        fn content_type(&self) -> &str {
            "DUMMY"
        }
        fn match_score(&self, content: &str) -> i32 {
            if content.contains("DUMMY") { 100 } else { 0 }
        }
        fn extract(&self, _content: &str) -> ContentTreeNode {
            let mut root = ContentTreeNode::new("ROOT", "ROOT", 0);
            root.add_child(ContentTreeNode::new("DUMMY_NODE", "DUMMY", 1));
            root
        }
    }

    let mut ext = ContentTreeExtractor::new();
    ext.register_processor(Arc::new(DummyProcessor));
    let root = ext.extract_tree("DUMMY content", Some("DUMMY"));
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.children[0].name, "DUMMY_NODE");
}

#[test]
fn test_register_processor_replaces_existing() {
    struct AltMarkdown;
    impl ContentTreeProcessor for AltMarkdown {
        fn supported_extensions(&self) -> Vec<String> { vec![] }
        fn content_type(&self) -> &str { "MARKDOWN" }
        fn match_score(&self, _: &str) -> i32 { 0 }
        fn extract(&self, _: &str) -> ContentTreeNode {
            ContentTreeNode::new("ALT_ROOT", "ROOT", 0)
        }
    }

    let mut ext = ContentTreeExtractor::new();
    ext.register_processor(Arc::new(AltMarkdown));
    let root = ext.extract_tree("# test", Some("MARKDOWN"));
    assert_eq!(root.name, "ALT_ROOT");
}

#[test]
fn test_extractor_auto_mode_skips_explicit() {
    let ext = ContentTreeExtractor::new();
    let content = "# Auto detect me";
    let root = ext.extract_tree(content, Some("AUTO"));
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.children[0].name, "Auto detect me");
}

// ─── 综合场景测试 ────────────────────────────────────────

#[test]
fn test_complex_markdown_document() {
    let content = r#"# Project
## Introduction
Some text here.
### Background
More details.
### Goals
- Goal 1
- Goal 2
## Architecture
### Frontend
### Backend
# Appendix
## References
"#;
    let ext = ContentTreeExtractor::new();
    let root = ext.extract_tree(content, None);
    assert_eq!(root.children.len(), 2);
    assert_eq!(root.children[0].name, "Project");
    assert_eq!(root.children[1].name, "Appendix");

    let project = &root.children[0];
    assert_eq!(project.children.len(), 2);
    assert_eq!(project.children[0].name, "Introduction");
    assert_eq!(project.children[1].name, "Architecture");

    let intro = &project.children[0];
    assert_eq!(intro.children.len(), 2);
    assert_eq!(intro.children[0].name, "Background");
    assert_eq!(intro.children[1].name, "Goals");

    let arch = &project.children[1];
    assert_eq!(arch.children.len(), 2);
    assert_eq!(arch.children[0].name, "Frontend");
    assert_eq!(arch.children[1].name, "Backend");

    let appendix = &root.children[1];
    assert_eq!(appendix.children.len(), 1);
    assert_eq!(appendix.children[0].name, "References");
}

#[test]
fn test_heading_with_extra_spaces() {
    let p = MarkdownTreeProcessor;
    let content = "  ##   Spaced Heading  ";
    let root = p.extract(content);
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.children[0].name, "Spaced Heading");
}

#[test]
fn test_seven_hashes_not_heading() {
    let p = MarkdownTreeProcessor;
    let content = "####### Not a heading";
    let root = p.extract(content);
    assert!(root.children.is_empty());
}

// ─── RustTreeProcessor 测试 ─────────────────────────────

#[test]
fn test_rust_supported_extensions() {
    let p = RustTreeProcessor;
    assert!(p.supported_extensions().contains(&"rs".to_string()));
}

#[test]
fn test_rust_match_score() {
    let p = RustTreeProcessor;
    assert!(p.match_score("pub fn foo() {}") > 0);
    assert!(p.match_score("struct Foo {}") > 0);
    assert!(p.match_score("impl Foo {}") > 0);
    assert_eq!(p.match_score("hello world"), 0);
}

#[test]
fn test_rust_extract_single_fn() {
    let p = RustTreeProcessor;
    let content = "fn hello() {\n    println!(\"hi\");\n}";
    let root = p.extract(content);
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.children[0].name, "hello");
    assert_eq!(root.children[0].node_type, "FUNCTION");
    assert_eq!(root.children[0].line_number, 1);
}

#[test]
fn test_rust_extract_pub_fn() {
    let p = RustTreeProcessor;
    let content = "pub fn greet() {}";
    let root = p.extract(content);
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.children[0].name, "greet");
    assert_eq!(root.children[0].node_type, "FUNCTION");
}

#[test]
fn test_rust_extract_struct() {
    let p = RustTreeProcessor;
    let content = "struct Point {\n    x: f64,\n    y: f64,\n}";
    let root = p.extract(content);
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.children[0].name, "Point");
    assert_eq!(root.children[0].node_type, "STRUCT");
}

#[test]
fn test_rust_extract_enum() {
    let p = RustTreeProcessor;
    let content = "enum Color {\n    Red,\n    Green,\n    Blue,\n}";
    let root = p.extract(content);
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.children[0].name, "Color");
    assert_eq!(root.children[0].node_type, "ENUM");
}

#[test]
fn test_rust_extract_trait() {
    let p = RustTreeProcessor;
    let content = "trait Drawable {\n    fn draw(&self);\n}";
    let root = p.extract(content);
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.children[0].name, "Drawable");
    assert_eq!(root.children[0].node_type, "TRAIT");
    assert_eq!(root.children[0].children.len(), 1);
    assert_eq!(root.children[0].children[0].name, "draw");
    assert_eq!(root.children[0].children[0].node_type, "FUNCTION");
}

#[test]
fn test_rust_extract_impl_with_methods() {
    let p = RustTreeProcessor;
    let content = "impl Point {\n    fn new(x: f64, y: f64) -> Self {\n        Point { x, y }\n    }\n    fn distance(&self) -> f64 {\n        0.0\n    }\n}";
    let root = p.extract(content);
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.children[0].name, "Point");
    assert_eq!(root.children[0].node_type, "IMPL");
    assert_eq!(root.children[0].children.len(), 2);
    assert_eq!(root.children[0].children[0].name, "new");
    assert_eq!(root.children[0].children[0].node_type, "FUNCTION");
    assert_eq!(root.children[0].children[1].name, "distance");
    assert_eq!(root.children[0].children[1].node_type, "FUNCTION");
}

#[test]
fn test_rust_extract_multiple_top_level() {
    let content = "use std::fmt;\n\nstruct Foo {}\n\nfn bar() {}\n\nimpl Foo {}";
    let p = RustTreeProcessor;
    let root = p.extract(content);
    assert_eq!(root.children.len(), 3);
    assert_eq!(root.children[0].name, "Foo");
    assert_eq!(root.children[0].node_type, "STRUCT");
    assert_eq!(root.children[1].name, "bar");
    assert_eq!(root.children[1].node_type, "FUNCTION");
    assert_eq!(root.children[2].name, "Foo");
    assert_eq!(root.children[2].node_type, "IMPL");
}

#[test]
fn test_rust_extract_nested_mod() {
    let content = "mod utils {\n    pub fn helper() {}\n    struct Inner {}\n}";
    let p = RustTreeProcessor;
    let root = p.extract(content);
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.children[0].name, "utils");
    assert_eq!(root.children[0].node_type, "MODULE");
    assert_eq!(root.children[0].children.len(), 2);
    assert_eq!(root.children[0].children[0].name, "helper");
    assert_eq!(root.children[0].children[0].node_type, "FUNCTION");
    assert_eq!(root.children[0].children[1].name, "Inner");
    assert_eq!(root.children[0].children[1].node_type, "STRUCT");
}

#[test]
fn test_rust_extract_const_and_static() {
    let content = "const MAX_SIZE: usize = 100;\nstatic COUNT: AtomicUsize = AtomicUsize::new(0);";
    let p = RustTreeProcessor;
    let root = p.extract(content);
    assert_eq!(root.children.len(), 2);
    assert_eq!(root.children[0].name, "MAX_SIZE");
    assert_eq!(root.children[0].node_type, "CONST");
    assert_eq!(root.children[1].name, "COUNT");
    assert_eq!(root.children[1].node_type, "STATIC");
}

#[test]
fn test_rust_extract_type_alias() {
    let p = RustTreeProcessor;
    let content = "type Result<T> = std::result::Result<T, MyError>;";
    let root = p.extract(content);
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.children[0].name, "Result");
    assert_eq!(root.children[0].node_type, "TYPE_ALIAS");
}

#[test]
fn test_rust_extract_async_fn() {
    let p = RustTreeProcessor;
    let content = "pub async fn fetch_data() -> String {\n    String::new()\n}";
    let root = p.extract(content);
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.children[0].name, "fetch_data");
    assert_eq!(root.children[0].node_type, "FUNCTION");
}

#[test]
fn test_rust_skip_comments_and_attributes() {
    let content = "// this is a comment\n#[derive(Debug)]\nstruct Foo {}";
    let p = RustTreeProcessor;
    let root = p.extract(content);
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.children[0].name, "Foo");
    assert_eq!(root.children[0].node_type, "STRUCT");
}

#[test]
fn test_rust_empty_content() {
    let p = RustTreeProcessor;
    let root = p.extract("");
    assert!(root.children.is_empty());
}

#[test]
fn test_rust_no_items() {
    let p = RustTreeProcessor;
    let content = "// just comments\n\n// more comments";
    let root = p.extract(content);
    assert!(root.children.is_empty());
}

#[test]
fn test_rust_impl_trait_for_type() {
    let content = "impl Drawable for Circle {\n    fn draw(&self) {}\n}";
    let p = RustTreeProcessor;
    let root = p.extract(content);
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.children[0].name, "Drawable");
    assert_eq!(root.children[0].node_type, "IMPL");
    assert_eq!(root.children[0].children.len(), 1);
    assert_eq!(root.children[0].children[0].name, "draw");
}

#[test]
fn test_rust_extract_via_extractor() {
    let ext = ContentTreeExtractor::new();
    let content = "fn main() {}\nstruct App {}";
    let root = ext.extract_tree(content, Some("RUST"));
    assert_eq!(root.children.len(), 2);
    assert_eq!(root.children[0].name, "main");
    assert_eq!(root.children[1].name, "App");
}

#[test]
fn test_rust_auto_detect() {
    let ext = ContentTreeExtractor::new();
    let content = "pub fn hello() {}\nstruct World {}";
    let root = ext.extract_tree(content, None);
    assert_eq!(root.children.len(), 2);
    assert_eq!(root.children[0].name, "hello");
    assert_eq!(root.children[1].name, "World");
}

#[test]
fn test_rust_complex_file() {
    let content = r#"use std::collections::HashMap;

const VERSION: &str = "1.0";

pub struct Config {
    name: String,
}

impl Config {
    pub fn new(name: String) -> Self {
        Config { name }
    }

    pub fn get_name(&self) -> &str {
        &self.name
    }
}

trait Validatable {
    fn validate(&self) -> bool;
}

impl Validatable for Config {
    fn validate(&self) -> bool {
        !self.name.is_empty()
    }
}

fn main() {
    let cfg = Config::new("test".to_string());
}
"#;
    let p = RustTreeProcessor;
    let root = p.extract(content);
    assert_eq!(root.children.len(), 6);
    assert_eq!(root.children[0].name, "VERSION");
    assert_eq!(root.children[0].node_type, "CONST");
    assert_eq!(root.children[1].name, "Config");
    assert_eq!(root.children[1].node_type, "STRUCT");
    assert_eq!(root.children[2].name, "Config");
    assert_eq!(root.children[2].node_type, "IMPL");
    assert_eq!(root.children[2].children.len(), 2);
    assert_eq!(root.children[2].children[0].name, "new");
    assert_eq!(root.children[2].children[1].name, "get_name");
    assert_eq!(root.children[3].name, "Validatable");
    assert_eq!(root.children[3].node_type, "TRAIT");
    assert_eq!(root.children[3].children.len(), 1);
    assert_eq!(root.children[4].name, "Validatable");
    assert_eq!(root.children[4].node_type, "IMPL");
    assert_eq!(root.children[4].children.len(), 1);
    assert_eq!(root.children[4].children[0].name, "validate");
    assert_eq!(root.children[5].name, "main");
    assert_eq!(root.children[5].node_type, "FUNCTION");
}

// ─── JavaScriptTreeProcessor 测试 ───────────────────────────

#[test]
fn test_js_supported_extensions() {
    let p = JavaScriptTreeProcessor;
    let exts = p.supported_extensions();
    assert!(exts.contains(&"js".to_string()));
    assert!(exts.contains(&"jsx".to_string()));
}

#[test]
fn test_js_extract_function_and_arrow() {
    let p = JavaScriptTreeProcessor;
    let content = "function hello() {\n  return 1;\n}\n\nconst add = (a, b) => {\n  return a + b;\n};";
    let root = p.extract(content);
    assert_eq!(root.children.len(), 2);
    assert_eq!(root.children[0].name, "hello");
    assert_eq!(root.children[0].node_type, "FUNCTION");
    assert_eq!(root.children[0].line_number, 1);
    assert_eq!(root.children[1].name, "add");
    assert_eq!(root.children[1].node_type, "FUNCTION");
    assert_eq!(root.children[1].line_number, 5);
}

#[test]
fn test_js_extract_class_with_methods() {
    let p = JavaScriptTreeProcessor;
    let content = "export class App {\n  constructor() {\n    this.x = 1;\n  }\n  render() {\n    return null;\n  }\n}";
    let root = p.extract(content);
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.children[0].name, "App");
    assert_eq!(root.children[0].node_type, "CLASS");
    assert_eq!(root.children[0].children.len(), 2);
    assert_eq!(root.children[0].children[0].name, "constructor");
    assert_eq!(root.children[0].children[1].name, "render");
    assert_eq!(root.children[0].children[1].line_number, 5);
}

#[test]
fn test_js_skip_control_keywords() {
    let p = JavaScriptTreeProcessor;
    let content = "if (ready) {\n  doSomething();\n}\nfunction real() {}";
    let root = p.extract(content);
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.children[0].name, "real");
}

// ─── TypeScriptTreeProcessor 测试 ───────────────────────────

#[test]
fn test_ts_supported_extensions() {
    let p = TypeScriptTreeProcessor;
    let exts = p.supported_extensions();
    assert!(exts.contains(&"ts".to_string()));
    assert!(exts.contains(&"tsx".to_string()));
}

#[test]
fn test_ts_extract_interface_and_type() {
    let p = TypeScriptTreeProcessor;
    let content = "export interface User {\n  name: string;\n  age: number;\n}\n\ntype Result = User | null;";
    let root = p.extract(content);
    assert_eq!(root.children.len(), 2);
    assert_eq!(root.children[0].name, "User");
    assert_eq!(root.children[0].node_type, "INTERFACE");
    assert_eq!(root.children[1].name, "Result");
    assert_eq!(root.children[1].node_type, "TYPE_ALIAS");
    assert_eq!(root.children[1].line_number, 6);
}

#[test]
fn test_ts_extract_enum_and_typed_arrow() {
    let p = TypeScriptTreeProcessor;
    let content = "enum Color {\n  Red,\n  Green,\n}\n\nconst greet = (name: string): string => {\n  return name;\n};";
    let root = p.extract(content);
    assert_eq!(root.children.len(), 2);
    assert_eq!(root.children[0].name, "Color");
    assert_eq!(root.children[0].node_type, "ENUM");
    assert_eq!(root.children[1].name, "greet");
    assert_eq!(root.children[1].node_type, "FUNCTION");
    assert_eq!(root.children[1].line_number, 6);
}

// ─── VueTreeProcessor 测试 ──────────────────────────────────

#[test]
fn test_vue_extract_sections_and_script_symbols() {
    let p = VueTreeProcessor;
    let content = "<template>\n  <div>{{ msg }}</div>\n</template>\n\n<script setup lang=\"ts\">\nimport { ref } from 'vue';\n\nconst msg = ref('hi');\n\nfunction submit() {\n  console.log(msg.value);\n}\n</script>\n\n<style scoped>\n.app { color: red; }\n</style>";
    let root = p.extract(content);
    assert_eq!(root.children.len(), 3);
    assert_eq!(root.children[0].name, "template");
    assert_eq!(root.children[0].node_type, "SECTION");
    assert_eq!(root.children[0].line_number, 1);
    assert_eq!(root.children[1].name, "script setup");
    assert_eq!(root.children[1].line_number, 5);
    assert_eq!(root.children[1].children.len(), 1);
    assert_eq!(root.children[1].children[0].name, "submit");
    assert_eq!(root.children[1].children[0].node_type, "FUNCTION");
    assert_eq!(root.children[1].children[0].line_number, 10);
    assert_eq!(root.children[2].name, "style");
    assert_eq!(root.children[2].line_number, 15);
}

// ─── HtmlTreeProcessor 测试 ─────────────────────────────────

#[test]
fn test_html_extract_headings_nested() {
    let p = HtmlTreeProcessor;
    let content = "<html>\n<body>\n<h1>Main Title</h1>\n<p>text</p>\n<h2>Section A</h2>\n<h3>Sub A1</h3>\n<h2>Section B</h2>\n</body>\n</html>";
    let root = p.extract(content);
    assert_eq!(root.children.len(), 1);
    let h1 = &root.children[0];
    assert_eq!(h1.name, "Main Title");
    assert_eq!(h1.node_type, "H1");
    assert_eq!(h1.line_number, 3);
    assert_eq!(h1.children.len(), 2);
    assert_eq!(h1.children[0].name, "Section A");
    assert_eq!(h1.children[0].children.len(), 1);
    assert_eq!(h1.children[0].children[0].name, "Sub A1");
    assert_eq!(h1.children[1].name, "Section B");
    assert_eq!(h1.children[1].line_number, 7);
}

#[test]
fn test_html_extract_script_section() {
    let p = HtmlTreeProcessor;
    let content = "<html>\n<script src=\"app.js\"></script>\n</html>";
    let root = p.extract(content);
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.children[0].name, "script");
    assert_eq!(root.children[0].node_type, "SECTION");
    assert_eq!(root.children[0].line_number, 2);
}

// ─── JavaTreeProcessor 测试 ─────────────────────────────────

#[test]
fn test_java_extract_class_and_methods() {
    let p = JavaTreeProcessor;
    let content = "package com.example;\n\npublic class UserService {\n    private String name;\n\n    public UserService(String name) {\n        this.name = name;\n    }\n\n    public String getName() {\n        return name;\n    }\n}";
    let root = p.extract(content);
    assert_eq!(root.children.len(), 2);
    assert_eq!(root.children[0].name, "com.example");
    assert_eq!(root.children[0].node_type, "PACKAGE");
    let class = &root.children[1];
    assert_eq!(class.name, "UserService");
    assert_eq!(class.node_type, "CLASS");
    assert_eq!(class.line_number, 3);
    assert_eq!(class.children.len(), 2);
    assert_eq!(class.children[0].name, "UserService");
    assert_eq!(class.children[0].node_type, "FUNCTION");
    assert_eq!(class.children[0].line_number, 6);
    assert_eq!(class.children[1].name, "getName");
    assert_eq!(class.children[1].line_number, 10);
}

#[test]
fn test_java_extract_interface_enum_record() {
    let p = JavaTreeProcessor;
    let content = "public interface Drawable {\n    void draw();\n}\n\nenum Color {\n    RED, GREEN\n}\n\npublic record Point(int x, int y) {}";
    let root = p.extract(content);
    assert_eq!(root.children.len(), 3);
    assert_eq!(root.children[0].name, "Drawable");
    assert_eq!(root.children[0].node_type, "INTERFACE");
    assert_eq!(root.children[0].children.len(), 1);
    assert_eq!(root.children[0].children[0].name, "draw");
    assert_eq!(root.children[1].name, "Color");
    assert_eq!(root.children[1].node_type, "ENUM");
    assert_eq!(root.children[2].name, "Point");
    assert_eq!(root.children[2].node_type, "RECORD");
}

// ─── PythonTreeProcessor 测试 ───────────────────────────────

#[test]
fn test_python_extract_nested() {
    let p = PythonTreeProcessor;
    let content = "import os\n\nclass Animal:\n    def __init__(self, name):\n        self.name = name\n\n    def speak(self):\n        pass\n\ndef main():\n    print('hi')\n\nasync def fetch():\n    pass";
    let root = p.extract(content);
    assert_eq!(root.children.len(), 3);
    let class = &root.children[0];
    assert_eq!(class.name, "Animal");
    assert_eq!(class.node_type, "CLASS");
    assert_eq!(class.line_number, 3);
    assert_eq!(class.children.len(), 2);
    assert_eq!(class.children[0].name, "__init__");
    assert_eq!(class.children[0].node_type, "FUNCTION");
    assert_eq!(class.children[0].line_number, 4);
    assert_eq!(class.children[1].name, "speak");
    assert_eq!(class.children[1].line_number, 7);
    assert_eq!(root.children[1].name, "main");
    assert_eq!(root.children[1].line_number, 10);
    assert_eq!(root.children[2].name, "fetch");
    assert_eq!(root.children[2].node_type, "FUNCTION");
    assert_eq!(root.children[2].line_number, 13);
}

// ─── 按后缀解析测试 ────────────────────────────────────────

#[test]
fn test_extractor_by_extension_markdown() {
    let ext = ContentTreeExtractor::new();
    let root = ext.extract_tree_by_extension("# Title\n## Sub", "md");
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.children[0].name, "Title");
    assert_eq!(root.children[0].children.len(), 1);
}

#[test]
fn test_extractor_by_extension_vue() {
    let ext = ContentTreeExtractor::new();
    let content = "<template>\n</template>\n<script setup>\nfunction go() {}\n</script>";
    let root = ext.extract_tree_by_extension(content, "vue");
    assert_eq!(root.children.len(), 2);
    assert_eq!(root.children[1].name, "script setup");
    assert_eq!(root.children[1].children[0].name, "go");
}

#[test]
fn test_extractor_by_extension_ts_prefers_ts_over_js() {
    let ext = ContentTreeExtractor::new();
    let content = "interface Foo {\n  x: number;\n}";
    let root = ext.extract_tree_by_extension(content, "ts");
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.children[0].node_type, "INTERFACE");
}

#[test]
fn test_extractor_by_extension_case_and_dot() {
    let ext = ContentTreeExtractor::new();
    let root = ext.extract_tree_by_extension("def f():\n    pass", ".PY");
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.children[0].name, "f");
}

#[test]
fn test_extractor_by_extension_unknown_fallback_to_score() {
    let ext = ContentTreeExtractor::new();
    let root = ext.extract_tree_by_extension("# Title", "txt");
    assert_eq!(root.children.len(), 1);
    assert_eq!(root.children[0].name, "Title");
}

#[test]
fn test_extractor_render_by_extension() {
    let ext = ContentTreeExtractor::new();
    let output = ext.extract_tree_and_render_by_extension("public class App {\n    void run() {}\n}", "java");
    assert!(output.contains("App [CLASS] (line 1)"));
    assert!(output.contains("run [FUNCTION] (line 2)"));
}
