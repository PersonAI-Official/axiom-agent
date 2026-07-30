//! 对话模型构建器
//!
//! 对应 Java: `ChatAiModelBuilder.java`

use std::sync::Arc;

use crate::context::ChatContextManager;
use crate::deepseek::DeepSeekChat;
use crate::doubao::DoubaoChat;
use crate::glm::GLMChat;
use crate::kimi::KimiChat;
use crate::minimax::MiniMaxChat;
use crate::openai::OpenChatAiChat;
use crate::openrouter::OpenRouterChat;
use crate::qwen::QwenChat;
use crate::server_remote::ServerRemoteChat;
use crate::tool::FunctionTool;
use crate::vendor::ChatAiModelVendor;

/// 对话模型类型 (构建结果)
pub enum ChatModelInstance {
    OpenAi(OpenChatAiChat),
    DeepSeek(DeepSeekChat),
    Doubao(DoubaoChat),
    GLM(GLMChat),
    Kimi(KimiChat),
    MiniMax(MiniMaxChat),
    Qwen(QwenChat),
    OpenRouter(OpenRouterChat),
    ServerRemote(ServerRemoteChat),
}

impl ChatModelInstance {
    pub fn add_function_tool(&mut self, tool: Arc<dyn FunctionTool>) -> &mut Self {
        match self {
            Self::OpenAi(m) => { m.add_function_tool(tool); }
            Self::DeepSeek(m) => { m.add_function_tool(tool); }
            Self::Doubao(m) => { m.add_function_tool(tool); }
            Self::GLM(m) => { m.add_function_tool(tool); }
            Self::Kimi(m) => { m.add_function_tool(tool); }
            Self::MiniMax(m) => { m.add_function_tool(tool); }
            Self::Qwen(m) => { m.add_function_tool(tool); }
            Self::OpenRouter(m) => { m.add_function_tool(tool); }
            Self::ServerRemote(m) => { m.add_function_tool(tool); }
        }
        self
    }

    pub fn enable_function_call(&mut self, enable: bool) -> &mut Self {
        match self {
            Self::OpenAi(m) => { m.enable_function_call(enable); }
            Self::DeepSeek(m) => { m.enable_function_call(enable); }
            Self::Doubao(m) => { m.enable_function_call(enable); }
            Self::GLM(m) => { m.enable_function_call(enable); }
            Self::Kimi(m) => { m.enable_function_call(enable); }
            Self::MiniMax(m) => { m.enable_function_call(enable); }
            Self::Qwen(m) => { m.enable_function_call(enable); }
            Self::OpenRouter(m) => { m.enable_function_call(enable); }
            Self::ServerRemote(m) => { m.enable_function_call(enable); }
        }
        self
    }

    pub fn enable_json_return(&mut self, enable: bool) -> &mut Self {
        match self {
            Self::OpenAi(m) => { m.enable_json_return(enable); }
            Self::DeepSeek(m) => { m.enable_json_return(enable); }
            Self::Doubao(m) => { m.enable_json_return(enable); }
            Self::GLM(m) => { m.enable_json_return(enable); }
            Self::Kimi(m) => { m.enable_json_return(enable); }
            Self::MiniMax(m) => { m.enable_json_return(enable); }
            Self::Qwen(m) => { m.enable_json_return(enable); }
            Self::OpenRouter(m) => { m.enable_json_return(enable); }
            Self::ServerRemote(m) => { m.enable_json_return(enable); }
        }
        self
    }

    pub fn enable_thinking(&mut self, enable: bool) -> &mut Self {
        match self {
            Self::OpenAi(m) => { m.enable_thinking(enable); }
            Self::DeepSeek(m) => { m.enable_thinking(enable); }
            Self::Doubao(m) => { m.enable_thinking(enable); }
            Self::GLM(m) => { m.enable_thinking(enable); }
            Self::Kimi(m) => { m.enable_thinking(enable); }
            Self::MiniMax(m) => { m.enable_thinking(enable); }
            Self::Qwen(m) => { m.enable_thinking(enable); }
            Self::OpenRouter(m) => { m.enable_thinking(enable); }
            Self::ServerRemote(m) => { m.enable_thinking(enable); }
        }
        self
    }

    pub fn set_chat_log_dir(&mut self, dir: impl Into<String>) -> &mut Self {
        let dir = dir.into();
        match self {
            Self::OpenAi(m) => { m.base_mut().chat_log_dir = Some(dir); }
            Self::DeepSeek(m) => { m.base_mut().chat_log_dir = Some(dir); }
            Self::Doubao(m) => { m.base_mut().chat_log_dir = Some(dir); }
            Self::GLM(m) => { m.base_mut().chat_log_dir = Some(dir); }
            Self::Kimi(m) => { m.base_mut().chat_log_dir = Some(dir); }
            Self::MiniMax(m) => { m.base_mut().chat_log_dir = Some(dir); }
            Self::Qwen(m) => { m.base_mut().chat_log_dir = Some(dir); }
            Self::OpenRouter(m) => { m.base_mut().chat_log_dir = Some(dir); }
            Self::ServerRemote(m) => { m.base_mut().chat_log_dir = Some(dir); }
        }
        self
    }

    pub async fn send_to_ai(
        &self,
        conversation_id: &str,
    ) -> crate::model::ChatResult<crate::entity::AiAnswer> {
        use crate::model::ChatAiModel;
        match self {
            Self::OpenAi(m) => m.send_to_ai(conversation_id).await,
            Self::DeepSeek(m) => m.send_to_ai(conversation_id).await,
            Self::Doubao(m) => m.send_to_ai(conversation_id).await,
            Self::GLM(m) => m.send_to_ai(conversation_id).await,
            Self::Kimi(m) => m.send_to_ai(conversation_id).await,
            Self::MiniMax(m) => m.send_to_ai(conversation_id).await,
            Self::Qwen(m) => m.send_to_ai(conversation_id).await,
            Self::OpenRouter(m) => m.send_to_ai(conversation_id).await,
            Self::ServerRemote(m) => m.send_to_ai(conversation_id).await,
        }
    }
}

/// 对话模型构建器
pub struct ChatAiModelBuilder {
    vendor: Option<String>,
    model_code: Option<String>,
    api_key: Option<String>,
    model_url: Option<String>,
    system: Option<String>,
    agent_name: Option<String>,
    remote_server_api_key: Option<String>,
    client_id: Option<String>,
    public_key: Option<String>,
    context_manager: Option<ChatContextManager>,
    chat_log_dir: Option<String>,
    quality: Option<crab_serverapi::gateway::QualityType>,
}

impl ChatAiModelBuilder {
    pub fn new() -> Self {
        Self {
            vendor: None, model_code: None, api_key: None, model_url: None,
            system: None, agent_name: None, remote_server_api_key: None,
            client_id: None, public_key: None, context_manager: None,
            chat_log_dir: None, quality: None,
        }
    }

    pub fn vendor(mut self, vendor: impl Into<String>) -> Self { self.vendor = Some(vendor.into()); self }
    pub fn model_code(mut self, v: impl Into<String>) -> Self { self.model_code = Some(v.into()); self }
    pub fn api_key(mut self, v: impl Into<String>) -> Self { self.api_key = Some(v.into()); self }
    pub fn model_url(mut self, v: impl Into<String>) -> Self { self.model_url = Some(v.into()); self }
    pub fn system(mut self, v: impl Into<String>) -> Self { self.system = Some(v.into()); self }
    pub fn agent_name(mut self, v: impl Into<String>) -> Self { self.agent_name = Some(v.into()); self }
    pub fn remote_server_api_key(mut self, v: impl Into<String>) -> Self { self.remote_server_api_key = Some(v.into()); self }
    pub fn client_id(mut self, v: impl Into<String>) -> Self { self.client_id = Some(v.into()); self }
    pub fn public_key(mut self, v: impl Into<String>) -> Self { self.public_key = Some(v.into()); self }
    pub fn context_manager(mut self, m: ChatContextManager) -> Self { self.context_manager = Some(m); self }
    pub fn chat_log_dir(mut self, v: impl Into<String>) -> Self { self.chat_log_dir = Some(v.into()); self }
    pub fn quality(mut self, q: crab_serverapi::gateway::QualityType) -> Self { self.quality = Some(q); self }

    pub fn build(self) -> Result<ChatModelInstance, String> {
        let vendor_str = self.vendor.as_deref().ok_or("vendor 不能为空")?;
        let vendor = ChatAiModelVendor::get_by_code(vendor_str)
            .ok_or(format!("不支持的厂商: {vendor_str}"))?;
        let model_code = self.model_code.as_deref().ok_or("modelCode 不能为空")?;
        let context_manager = self.context_manager.ok_or("contextManager 不能为空")?;
        let agent_name = self.agent_name.unwrap_or_else(|| "default".to_string());
        let chat_log_dir = self.chat_log_dir;

        let mut instance = match vendor {
            ChatAiModelVendor::ServerRemote => {
                let remote_key = self.remote_server_api_key.as_deref()
                    .ok_or("SERVER_REMOTE 模式下 remoteServerApiKey 不能为空")?;
                let client_id = self.client_id.as_deref()
                    .ok_or("SERVER_REMOTE 模式下 clientId 不能为空")?;
                let public_key = self.public_key.as_deref()
                    .ok_or("SERVER_REMOTE 模式下 publicKey 不能为空")?;
                let server_url = self.model_url.as_deref()
                    .ok_or("SERVER_REMOTE 模式下 modelUrl 不能为空")?;
                let mut instance = ServerRemoteChat::new(
                    self.system, server_url, model_code, agent_name,
                    remote_key, client_id, public_key, context_manager,
                );
                if let Some(q) = self.quality {
                    instance = instance.with_quality(q);
                }
                Ok(ChatModelInstance::ServerRemote(instance))
            }
            ref v if v.is_openai_compatible() => {
                let api_key = self.api_key.as_deref().ok_or("apiKey 不能为空")?;
                let model_url = self.model_url.as_deref()
                    .or(v.default_url())
                    .ok_or("modelUrl 不能为空")?;
                match v {
                    ChatAiModelVendor::OpenAi => Ok(ChatModelInstance::OpenAi(OpenChatAiChat::new(
                        self.system, model_url, model_code, api_key, agent_name, context_manager))),
                    ChatAiModelVendor::DeepSeek => Ok(ChatModelInstance::DeepSeek(DeepSeekChat::new(
                        self.system, model_url, model_code, api_key, agent_name, context_manager))),
                    ChatAiModelVendor::Doubao => Ok(ChatModelInstance::Doubao(DoubaoChat::new(
                        self.system, model_url, model_code, api_key, agent_name, context_manager))),
                    ChatAiModelVendor::GLM => Ok(ChatModelInstance::GLM(GLMChat::new(
                        self.system, model_url, model_code, api_key, agent_name, context_manager))),
                    ChatAiModelVendor::Kimi => Ok(ChatModelInstance::Kimi(KimiChat::new(
                        self.system, model_url, model_code, api_key, agent_name, context_manager))),
                    ChatAiModelVendor::MiniMax => Ok(ChatModelInstance::MiniMax(MiniMaxChat::new(
                        self.system, model_url, model_code, api_key, agent_name, context_manager))),
                    ChatAiModelVendor::Qwen => Ok(ChatModelInstance::Qwen(QwenChat::new(
                        self.system, model_url, model_code, api_key, agent_name, context_manager))),
                    ChatAiModelVendor::OpenRouter => Ok(ChatModelInstance::OpenRouter(OpenRouterChat::new(
                        self.system, model_url, model_code, api_key, agent_name, context_manager))),
                    _ => unreachable!(),
                }
            }
            _ => Err(format!("不支持的厂商: {}", vendor.desc())),
        }?;

        // 设置 chat_log_dir
        if let Some(dir) = chat_log_dir {
            instance.set_chat_log_dir(dir);
        }

        Ok(instance)
    }

    pub async fn check_model_config(&self) -> bool {
        let vendor_str = match &self.vendor {
            Some(v) => v,
            None => return false,
        };
        let _vendor = match ChatAiModelVendor::get_by_code(vendor_str) {
            Some(v) => v,
            None => return false,
        };
        let mut manager = self.context_manager.as_ref()
            .map(|m| m.copy())
            .unwrap_or_default();
        manager.add_user_message("1+1等于几");

        let mut builder = ChatAiModelBuilder::new();
        builder.vendor = self.vendor.clone();
        builder.model_code = self.model_code.clone();
        builder.api_key = self.api_key.clone();
        builder.model_url = self.model_url.clone();
        builder.system = self.system.clone();
        builder.agent_name = self.agent_name.clone();
        builder.remote_server_api_key = self.remote_server_api_key.clone();
        builder.client_id = self.client_id.clone();
        builder.public_key = self.public_key.clone();
        builder.context_manager = Some(manager);
        builder.chat_log_dir = self.chat_log_dir.clone();
        builder.quality = self.quality;

        match builder.build() {
            Ok(instance) => {
                use crate::model::ChatAiModel;
                match instance {
                    ChatModelInstance::OpenAi(m) => m.send_to_ai("test").await.is_ok(),
                    ChatModelInstance::DeepSeek(m) => m.send_to_ai("test").await.is_ok(),
                    ChatModelInstance::Doubao(m) => m.send_to_ai("test").await.is_ok(),
                    ChatModelInstance::GLM(m) => m.send_to_ai("test").await.is_ok(),
                    ChatModelInstance::Kimi(m) => m.send_to_ai("test").await.is_ok(),
                    ChatModelInstance::MiniMax(m) => m.send_to_ai("test").await.is_ok(),
                    ChatModelInstance::Qwen(m) => m.send_to_ai("test").await.is_ok(),
                    ChatModelInstance::OpenRouter(m) => m.send_to_ai("test").await.is_ok(),
                    ChatModelInstance::ServerRemote(m) => m.send_to_ai("test").await.is_ok(),
                }
            }
            Err(_) => false,
        }
    }
}

impl Default for ChatAiModelBuilder {
    fn default() -> Self { Self::new() }
}
