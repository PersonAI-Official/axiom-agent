mod go;
mod java;
pub(crate) mod javascript;
mod rust;
pub(crate) mod typescript;
mod vue;

pub use go::GoParser;
pub use java::JavaParser;
pub use javascript::JavaScriptParser;
pub use rust::RustParser;
pub use typescript::TypeScriptParser;
pub use vue::VueParser;

use crate::dto::ParsedFile;
use crate::error::CodeGraphError;

pub trait LanguageParser: Send + Sync {
    fn language(&self) -> &'static str;

    fn extensions(&self) -> &'static [&'static str];

    fn parse(&self, workspace_id: &str, file_path: &str, source: &str) -> Result<ParsedFile, CodeGraphError>;
}
