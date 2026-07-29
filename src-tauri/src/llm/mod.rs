//! LLM 客户端（OpenAI 兼容接口）。所有错误返回 None，由调用方回退本地规则引擎。

pub mod rule_engine;

use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct GeneratedCommand {
    pub intent: String,
    pub command: String,
    pub explanation: String,
    pub impact: Option<String>,
}

pub struct OpenAiClient {
    http: reqwest::Client,
    base_url: String,
    api_key: String,
    model: String,
}

#[derive(Serialize)]
struct ChatRequest<'a> {
    model: &'a str,
    messages: Vec<Message<'a>>,
    temperature: f32,
}

#[derive(Serialize)]
struct Message<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Deserialize)]
struct ChatResponse {
    choices: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    message: RespMessage,
}

#[derive(Deserialize)]
struct RespMessage {
    content: String,
}

impl OpenAiClient {
    pub fn new(http: reqwest::Client, base_url: &str, api_key: &str, model: &str) -> Self {
        Self {
            http,
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key: api_key.to_string(),
            model: model.to_string(),
        }
    }

    async fn chat(&self, system: &str, user: &str) -> Option<String> {
        let req = ChatRequest {
            model: &self.model,
            messages: vec![
                Message { role: "system", content: system },
                Message { role: "user", content: user },
            ],
            temperature: 0.2,
        };
        let resp = tokio::time::timeout(
            Duration::from_secs(30),
            self.http
                .post(format!("{}/chat/completions", self.base_url))
                .bearer_auth(&self.api_key)
                .json(&req)
                .send(),
        )
        .await
        .ok()?
        .ok()?;
        if !resp.status().is_success() {
            tracing::warn!("LLM 请求失败: HTTP {}", resp.status());
            return None;
        }
        let body: ChatResponse = resp.json().await.ok()?;
        body.choices.into_iter().next().map(|c| c.message.content)
    }

    /// 意图识别 + 命令生成：要求模型输出严格 JSON {intent, command, explanation, impact}
    pub async fn generate_command(&self, user_text: &str, servers_desc: &str) -> Option<GeneratedCommand> {
        let system = "你是一个 Linux 服务器运维助手。根据用户的自然语言意图，生成一条可在目标 Linux 主机上执行的 shell 命令。\n\
                      严格只输出 JSON（不要 markdown 代码块、不要额外文字），格式：\n\
                      {\"intent\": \"意图概括(中文)\", \"command\": \"shell 命令\", \"explanation\": \"命令说明(中文)\", \"impact\": \"影响说明(中文，只读命令可为 null)\"}\n\
                      优先使用只读诊断命令；涉及写操作必须给出 impact。";
        let user = format!("目标主机：{}\n用户意图：{}", servers_desc, user_text);
        let content = self.chat(system, &user).await?;
        parse_generated_command(&content)
    }

    /// 结果解读：中文 2-3 句总结
    pub async fn summarize(&self, command: &str, output: &str, exit_code: i32) -> Option<String> {
        let system = "你是 Linux 运维助手。用中文 2-3 句话简要总结命令执行结果的关键信息，不要复述全部输出。";
        let truncated: String = output.chars().take(4000).collect();
        let user = format!("命令：{}\n退出码：{}\n输出：\n{}", command, exit_code, truncated);
        self.chat(system, &user).await
    }
}

/// 从模型输出解析 GeneratedCommand：容忍 ```json 代码块包裹
fn parse_generated_command(content: &str) -> Option<GeneratedCommand> {
    let trimmed = content.trim();
    let json_str = if let Some(start) = trimmed.find('{') {
        let end = trimmed.rfind('}')? + 1;
        &trimmed[start..end]
    } else {
        trimmed
    };
    let v: serde_json::Value = serde_json::from_str(json_str).ok()?;
    let intent = v.get("intent")?.as_str()?.to_string();
    let command = v.get("command")?.as_str()?.to_string();
    if command.trim().is_empty() {
        return None;
    }
    let explanation = v
        .get("explanation")
        .and_then(|e| e.as_str())
        .unwrap_or_default()
        .to_string();
    let impact = v
        .get("impact")
        .and_then(|i| i.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    Some(GeneratedCommand {
        intent,
        command,
        explanation,
        impact,
    })
}
