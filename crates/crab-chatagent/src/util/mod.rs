//! 工具模块
//!
//! 对应 Java: `agent.util/` 包
//!
//! 包含内容树提取器、脚本执行器、短期记忆整理器等工具。

pub mod command_executor;
pub mod content_tree;
pub mod dialogue_summary;
pub mod edit_engine;
pub mod file_hash;
pub mod hybrid_rank;
pub mod memory_text;
pub mod quest_log_dir;
pub mod shell_env;
pub mod short_term_memory_organizer;
pub mod vector;

pub use command_executor::{CommandExecutor, ExecResult, ShellSession};
pub use shell_env::LocalShell;
pub use content_tree::{ContentTreeExtractor, ContentTreeNode, ContentTreeProcessor, HtmlTreeProcessor, JavaScriptTreeProcessor, JavaTreeProcessor, MarkdownTreeProcessor, PythonTreeProcessor, RustTreeProcessor, TypeScriptTreeProcessor, VueTreeProcessor, render_tree};
pub use quest_log_dir::{find_quest_log_dir, quest_log_dir};
pub use short_term_memory_organizer::{
    estimate_tokens, FixedModelContextWindowResolver, ModelContextWindowResolver,
    ShortTermMemoryConfig, ShortTermMemoryOrganizeResult, ShortTermMemoryOrganizer,
    FALLBACK_MODEL_CONTEXT_WINDOW,
};
