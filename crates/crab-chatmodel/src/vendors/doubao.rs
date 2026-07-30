//! 豆包 (Doubao / Volcengine Ark) 对话模型实现

use std::collections::BTreeMap;
use std::sync::Arc;
use chrono::Utc;
use futures_util::StreamExt;
use serde_json::Value;
use tokio::sync::RwLock;
use crate::context::ChatContextManager;
use crate::entity::{AiAnswer, AiTextAnswer, AiToolsAnswer};
use crate::event::ChatModelEvent;
use crate::model::{ChatAiModel, ChatModelBase, ChatModelError, ChatResult};
use crate::tool::FunctionTool;

crate::impl_openai_compatible_vendor!(DoubaoChat);
