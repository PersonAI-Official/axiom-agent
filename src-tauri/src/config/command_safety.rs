//! 命令安全判定器（AI 实现）
//!
//! 使用 low 档快速对话模型判断 shell 命令是否会执行文件创建/修改/删除/移动操作，
//! 供 runCommand 工具在执行前拦截（文件操作必须走专用文件工具以便自动备份）。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crab_chatagent::handler::CommandSafetyJudge;
use crab_chatmodel::builder::ChatModelInstance;
use crab_chatmodel::{ChatAiModelBuilder, ChatAiModelConfig, ChatContextManager};

/// 判定结果缓存上限，超过后清空重建（命令空间大，LRU 意义不大）
const CACHE_CAPACITY: usize = 128;

const JUDGE_PROMPT: &str = r#"判断下面这条 shell 命令在执行时，是否会直接创建、修改、删除或移动用户的文件或目录。

回答 YES（会执行文件操作，必须拦截并改用专用文件工具，以便变更可备份恢复）：
- 删除、移动、复制、重命名文件或目录（如 rm、del、erase、rmdir、rd、mv、move、cp、copy、ren、xcopy、robocopy）
- 重定向写入文件（>、>>）、tee 写文件、sed -i 原地修改
- 其他任何会直接改动已有文件内容或目录结构的操作

回答 NO（允许执行）：
- 只读操作：查看、搜索、打印、状态查询
- 编译、构建、测试、包管理等标准开发命令（如 cargo build、npm install），其写入仅限构建产物、缓存或依赖目录（target、dist、build、node_modules 等）
- git 等版本控制命令（版本库本身可恢复）
- 仅写入系统空设备（nul、/dev/null）

命令：
{command}

只回答 YES 或 NO，不要输出任何其他内容。"#;

/// 基于 low 档快速对话模型的命令安全判定器
///
/// 判定结果按命令文本缓存；模型不可用时 `try_new` 返回 `None`，
/// 调用方回退到本地规则检测。
pub struct AiCommandSafetyJudge {
    config: ChatAiModelConfig,
    cache: Mutex<HashMap<String, bool>>,
    chat_log_dir: Option<String>,
}

impl AiCommandSafetyJudge {
    /// 构建判定器；先用一份空上下文试构建模型实例，配置不完整时返回 None
    pub fn try_new(config: ChatAiModelConfig, chat_log_dir: Option<String>) -> Option<Arc<Self>> {
        Self::build_instance(&config, ChatContextManager::new(), chat_log_dir.as_deref()).ok()?;
        Some(Arc::new(Self {
            config,
            cache: Mutex::new(HashMap::new()),
            chat_log_dir,
        }))
    }

    fn build_instance(
        config: &ChatAiModelConfig,
        ctx: ChatContextManager,
        chat_log_dir: Option<&str>,
    ) -> Result<ChatModelInstance, String> {
        let mut builder = ChatAiModelBuilder::new()
            .vendor(config.vendor.clone().unwrap_or_else(|| "openai".to_string()))
            .model_code(config.model_code.clone().unwrap_or_default())
            .context_manager(ctx)
            .quality(crab_serverapi::gateway::QualityType::Low);
        if let Some(v) = &config.api_key {
            builder = builder.api_key(v.clone());
        }
        if let Some(v) = &config.model_url {
            builder = builder.model_url(v.clone());
        }
        if let Some(v) = &config.remote_server_api_key {
            builder = builder.remote_server_api_key(v.clone());
        }
        if let Some(v) = &config.client_id {
            builder = builder.client_id(v.clone());
        }
        if let Some(v) = &config.public_key {
            builder = builder.public_key(v.clone());
        }
        if let Some(dir) = chat_log_dir {
            builder = builder.chat_log_dir(dir);
        }
        builder.build()
    }
}

/// 向模型实例发送判定请求，返回回答文本
async fn ask_model(instance: &ChatModelInstance, conversation_id: &str) -> Result<String, String> {
    use crab_chatmodel::ChatAiModel;
    let answer = match instance {
        ChatModelInstance::OpenAi(m) => m.send_to_ai(conversation_id).await,
        ChatModelInstance::DeepSeek(m) => m.send_to_ai(conversation_id).await,
        ChatModelInstance::Doubao(m) => m.send_to_ai(conversation_id).await,
        ChatModelInstance::GLM(m) => m.send_to_ai(conversation_id).await,
        ChatModelInstance::Kimi(m) => m.send_to_ai(conversation_id).await,
        ChatModelInstance::MiniMax(m) => m.send_to_ai(conversation_id).await,
        ChatModelInstance::Qwen(m) => m.send_to_ai(conversation_id).await,
        ChatModelInstance::OpenRouter(m) => m.send_to_ai(conversation_id).await,
        ChatModelInstance::ServerRemote(m) => m.send_to_ai(conversation_id).await,
    }
    .map_err(|e| format!("调用判定模型失败: {}", e))?;
    Ok(answer.text_content().trim().to_string())
}

#[async_trait::async_trait]
impl CommandSafetyJudge for AiCommandSafetyJudge {
    async fn is_file_operation(&self, command: &str) -> Result<bool, String> {
        if let Some(v) = self.cache.lock().unwrap().get(command) {
            return Ok(*v);
        }

        let mut ctx = ChatContextManager::new();
        ctx.add_user_message(&JUDGE_PROMPT.replace("{command}", command));
        let instance = Self::build_instance(&self.config, ctx, self.chat_log_dir.as_deref())?;
        let answer = ask_model(&instance, "command-safety-judge").await?;
        let verdict = answer.to_ascii_uppercase();
        let result = if verdict.starts_with("YES") {
            true
        } else if verdict.starts_with("NO") {
            false
        } else {
            return Err(format!("判定模型返回无法解析: {}", answer));
        };

        let mut cache = self.cache.lock().unwrap();
        if cache.len() >= CACHE_CAPACITY {
            cache.clear();
        }
        cache.insert(command.to_string(), result);
        Ok(result)
    }
}
