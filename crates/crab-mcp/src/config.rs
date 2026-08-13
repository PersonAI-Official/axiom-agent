use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use serde::{Deserialize, Serialize};

/// MCP Server 连接配置
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerConfig {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub transport: McpTransportConfig,
    pub timeout_secs: u64,
}

/// 传输方式配置
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum McpTransportConfig {
    /// 本地子进程，通过标准输入输出通信
    Stdio {
        command: String,
        args: Vec<String>,
        env: HashMap<String, String>,
    },
    /// 远程 Streamable HTTP 服务
    Http {
        url: String,
        headers: HashMap<String, String>,
        /// 是否启用 OAuth 授权
        #[serde(default)]
        oauth: bool,
    },
}

impl McpServerConfig {
    pub fn config_hash(&self) -> String {
        let mut normalized = String::new();
        match &self.transport {
            McpTransportConfig::Stdio { command, args, env } => {
                normalized.push_str("stdio|");
                normalized.push_str(command);
                normalized.push('|');
                normalized.push_str(&args.join("\u{1f}"));
                normalized.push('|');
                push_sorted_map(&mut normalized, env);
            }
            McpTransportConfig::Http {
                url,
                headers,
                oauth,
            } => {
                normalized.push_str("http|");
                normalized.push_str(url);
                normalized.push('|');
                push_sorted_map(&mut normalized, headers);
                normalized.push('|');
                normalized.push_str(if *oauth { "oauth" } else { "plain" });
            }
        }
        normalized.push('|');
        normalized.push_str(&self.timeout_secs.to_string());
        let mut hasher = DefaultHasher::new();
        normalized.hash(&mut hasher);
        format!("{:016x}", hasher.finish())
    }
}

fn push_sorted_map(out: &mut String, map: &HashMap<String, String>) {
    let mut pairs: Vec<(&String, &String)> = map.iter().collect();
    pairs.sort_by(|a, b| a.0.cmp(b.0));
    for (k, v) in pairs {
        out.push_str(k);
        out.push('=');
        out.push_str(v);
        out.push('\u{1e}');
    }
}
