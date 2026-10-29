//! stream_chat 单元测试
//!
//! 测试覆盖：
//! 1. build_chat_ai_model_config — 直连模式 / server_remote 模式配置构建
//! 2. read_tool_permissions — 工具权限解析（正常/空/非法JSON/大小写）
//! 3. get_config_value — 系统配置读取（存在/不存在/值为None）

use std::collections::HashMap;
use std::sync::Arc;

use axiom_agent_desktop_lib::commands::chat::stream_chat::{
    build_chat_ai_model_config, get_config_value, read_tool_permissions, ModelTier,
    OBS_SOURCE_WRITE_TOOLS,
};
use crab_reactmodel::ToolPermissionType;
use crab_storage::{SystemConfigMapper, SystemConfigPo};

// ==================== Mock SystemConfigMapper ====================

struct MockSystemConfigMapper {
    configs: HashMap<String, String>,
}

impl MockSystemConfigMapper {
    fn new(configs: Vec<(&str, &str)>) -> Self {
        let mut map = HashMap::new();
        for (k, v) in configs {
            map.insert(k.to_string(), v.to_string());
        }
        Self { configs: map }
    }
}

#[async_trait::async_trait]
impl SystemConfigMapper for MockSystemConfigMapper {
    async fn select_by_key(&self, key: &str) -> crab_storage::Result<Option<SystemConfigPo>> {
        Ok(self.configs.get(key).map(|v| SystemConfigPo {
            id: "mock-id".to_string(),
            config_key: key.to_string(),
            config_value: Some(v.clone()),
            config_desc: None,
            create_time: None,
            update_time: None,
        }))
    }
    async fn select_all(&self) -> crab_storage::Result<Vec<SystemConfigPo>> { Ok(vec![]) }
    async fn insert(&self, _po: &SystemConfigPo) -> crab_storage::Result<()> { Ok(()) }
    async fn update(&self, _po: &SystemConfigPo) -> crab_storage::Result<()> { Ok(()) }
    async fn delete_by_key(&self, _key: &str) -> crab_storage::Result<()> { Ok(()) }
}

// ==================== 测试用例：build_chat_ai_model_config ====================

/// 测试1：直连模式 — 使用系统 apiKey
#[tokio::test]
async fn test_build_chat_ai_model_config_direct_mode_system_key() {
    let mapper: Arc<dyn SystemConfigMapper> = Arc::new(MockSystemConfigMapper::new(vec![
        ("modelVendor", "openai"),
        ("modelUrl", "https://api.openai.com/v1"),
        ("modelName", "gpt-4"),
        ("apiKey", "sk-system-key"),
    ]));

    let config = build_chat_ai_model_config(
        "openai", "gpt-4", "https://api.openai.com/v1",
        "sk-system-key", &mapper,
        ModelTier::Low, None,
    ).await;

    assert_eq!(config.vendor.as_deref(), Some("openai"));
    assert_eq!(config.model_code.as_deref(), Some("gpt-4"));
    assert_eq!(config.api_key.as_deref(), Some("sk-system-key"));
    assert_eq!(config.model_url.as_deref(), Some("https://api.openai.com/v1"));
    assert!(config.remote_server_api_key.is_none());
}

/// 测试2：直连模式 — apiKey 由调用方解析后传入（智能体专属 key 优先逻辑在调用方）
#[tokio::test]
async fn test_build_chat_ai_model_config_direct_mode_agent_key() {
    let mapper: Arc<dyn SystemConfigMapper> = Arc::new(MockSystemConfigMapper::new(vec![]));

    let config = build_chat_ai_model_config(
        "openai", "gpt-4", "https://api.openai.com/v1",
        "sk-agent-key", &mapper,
        ModelTier::Low, None,
    ).await;

    assert_eq!(config.api_key.as_deref(), Some("sk-agent-key"), "调用方传入的 apiKey 应原样使用");
}

/// 测试3：直连模式 — vendor 为空时默认 openai
#[tokio::test]
async fn test_build_chat_ai_model_config_default_vendor() {
    let mapper: Arc<dyn SystemConfigMapper> = Arc::new(MockSystemConfigMapper::new(vec![]));

    let config = build_chat_ai_model_config(
        "", "gpt-4", "https://api.openai.com/v1",
        "sk-key", &mapper,
        ModelTier::Low, None,
    ).await;

    assert_eq!(config.vendor.as_deref(), Some("openai"), "vendor 为空应默认 openai");
}

/// 测试4：server_remote 模式 — 正确构建配置
#[tokio::test]
async fn test_build_chat_ai_model_config_server_remote() {
    let mapper: Arc<dyn SystemConfigMapper> = Arc::new(MockSystemConfigMapper::new(vec![
        ("serverAuthRemoteKey", "remote-secret"),
        ("serverAuthClientId", "client-123"),
        ("serverAuthPublicKey", "pub-key-abc"),
        ("serverurl", "https://server.example.com"),
    ]));

    let config = build_chat_ai_model_config(
        "server_remote", "remote-model", "",
        "", &mapper,
        ModelTier::Low, None,
    ).await;

    assert_eq!(config.vendor.as_deref(), Some("server_remote"));
    assert_eq!(config.model_code.as_deref(), Some("remote-model"));
    assert!(config.api_key.is_none(), "server_remote 模式不应设置 api_key");
    assert_eq!(config.remote_server_api_key.as_deref(), Some("remote-secret"));
    assert_eq!(config.client_id.as_deref(), Some("client-123"));
    assert_eq!(config.public_key.as_deref(), Some("pub-key-abc"));
    assert_eq!(config.model_url.as_deref(), Some("https://server.example.com"), "model_url 为空时应使用 serverurl");
}

/// 测试5：server_remote 模式 — remoteKey 为空时回退到 authToken
#[tokio::test]
async fn test_build_chat_ai_model_config_server_remote_fallback_token() {
    let mapper: Arc<dyn SystemConfigMapper> = Arc::new(MockSystemConfigMapper::new(vec![
        ("serverAuthToken", "token-fallback"),
        ("serverAuthClientId", "client-456"),
        ("serverAuthPublicKey", "pub-key"),
    ]));

    let config = build_chat_ai_model_config(
        "server_remote", "model", "https://custom.url",
        "", &mapper,
        ModelTier::Low, None,
    ).await;

    assert_eq!(config.remote_server_api_key.as_deref(), Some("token-fallback"), "应回退到 serverAuthToken");
    assert_eq!(config.model_url.as_deref(), Some("https://custom.url"), "有自定义 model_url 时应优先使用");
}

// ==================== 测试用例：本地模型供应商档位路由 ====================

/// 供应商配置（高/中/低三档齐全）
const PROVIDERS_THREE_TIERS: &str = r#"[{"id":"p1","name":"本地部署","url":"http://localhost:11434/v1","apiKey":"sk-local","protocol":"openai","models":[
    {"code":"high-model","name":"High","tier":"high","multimodal":true,"contextLength":32768},
    {"code":"middle-model","name":"Middle","tier":"middle","multimodal":true,"contextLength":16384},
    {"code":"low-model","name":"Low","tier":"low","multimodal":false,"contextLength":8192}
]}]"#;

/// 测试5b：本地模式 — 高档任务选高档模型
#[tokio::test]
async fn test_local_provider_high_tier() {
    let mapper: Arc<dyn SystemConfigMapper> =
        Arc::new(MockSystemConfigMapper::new(vec![("localModelProviders", PROVIDERS_THREE_TIERS)]));
    let config = build_chat_ai_model_config(
        "server_remote", "", "", "", &mapper, ModelTier::High, None,
    ).await;
    assert_eq!(config.vendor.as_deref(), Some("openai"), "本地模型应直连 OpenAI 兼容接口");
    assert_eq!(config.model_code.as_deref(), Some("high-model"));
    assert_eq!(config.model_url.as_deref(), Some("http://localhost:11434/v1"));
    assert_eq!(config.api_key.as_deref(), Some("sk-local"));
    assert_eq!(config.multimodal, Some(true));
}

/// 测试5c：本地模式 — 中/低档任务也使用本地模型（不再强制走远程网关）
#[tokio::test]
async fn test_local_provider_middle_and_low_tier() {
    let mapper: Arc<dyn SystemConfigMapper> =
        Arc::new(MockSystemConfigMapper::new(vec![("localModelProviders", PROVIDERS_THREE_TIERS)]));
    let middle = build_chat_ai_model_config(
        "server_remote", "", "", "", &mapper, ModelTier::Middle, None,
    ).await;
    assert_eq!(middle.model_code.as_deref(), Some("middle-model"));
    let low = build_chat_ai_model_config(
        "server_remote", "", "", "", &mapper, ModelTier::Low, None,
    ).await;
    assert_eq!(low.model_code.as_deref(), Some("low-model"));
    assert_eq!(low.multimodal, Some(false));
}

/// 测试5d：目标档位缺失 — 按最近档位回退（中档缺失优先更高档）
#[tokio::test]
async fn test_local_provider_tier_fallback() {
    let providers = r#"[{"id":"p1","name":"本地部署","url":"http://localhost:11434/v1","apiKey":"","protocol":"openai","models":[
        {"code":"only-high","name":"OnlyHigh","tier":"high","multimodal":true,"contextLength":0}
    ]}]"#;
    let mapper: Arc<dyn SystemConfigMapper> =
        Arc::new(MockSystemConfigMapper::new(vec![("localModelProviders", providers)]));
    let config = build_chat_ai_model_config(
        "server_remote", "", "", "", &mapper, ModelTier::Low, None,
    ).await;
    assert_eq!(config.model_code.as_deref(), Some("only-high"), "低档缺失时应回退到唯一可用的高档模型");
}

/// 测试5e：显式选中本地模型 — 即使档位不匹配也使用该模型
#[tokio::test]
async fn test_local_provider_explicit_selection_wins() {
    let mapper: Arc<dyn SystemConfigMapper> =
        Arc::new(MockSystemConfigMapper::new(vec![("localModelProviders", PROVIDERS_THREE_TIERS)]));
    let config = build_chat_ai_model_config(
        "server_remote", "", "", "", &mapper, ModelTier::High,
        Some(("low-model", "local")),
    ).await;
    assert_eq!(config.model_code.as_deref(), Some("low-model"));
}

/// 测试5f：历史数据兼容 — 仅旧 localModelHighList 时折算为高档供应商
#[tokio::test]
async fn test_legacy_local_high_list_migrates() {
    let legacy = r#"[{"name":"qwen2.5:72b","url":"http://localhost:11434/v1","apiKey":"sk-old","multimodal":true,"contextLength":32768}]"#;
    let mapper: Arc<dyn SystemConfigMapper> =
        Arc::new(MockSystemConfigMapper::new(vec![("localModelHighList", legacy)]));
    let config = build_chat_ai_model_config(
        "server_remote", "", "", "", &mapper, ModelTier::High, None,
    ).await;
    assert_eq!(config.vendor.as_deref(), Some("openai"));
    assert_eq!(config.model_code.as_deref(), Some("qwen2.5:72b"));
    assert_eq!(config.api_key.as_deref(), Some("sk-old"));
    assert_eq!(config.model_url.as_deref(), Some("http://localhost:11434/v1"));
}

// ==================== 测试用例：read_tool_permissions ====================

/// 测试6：读取工具权限 — 正常解析
#[tokio::test]
async fn test_read_tool_permissions_normal() {
    let mapper: Arc<dyn SystemConfigMapper> = Arc::new(MockSystemConfigMapper::new(vec![
        ("toolPermissions", r#"{"shell":"ALLOW","browser":"ASK","file_edit":"DENY"}"#),
    ]));

    let permissions = read_tool_permissions(&mapper).await;

    // 3 个配置项 + execSql 强制 Run（确认由 db 确认流独立承担）+ 可观测源写工具默认 Ask
    assert_eq!(permissions.len(), 4 + OBS_SOURCE_WRITE_TOOLS.len());
    assert_eq!(permissions["shell"], ToolPermissionType::Run);
    assert_eq!(permissions["browser"], ToolPermissionType::Ask);
    assert_eq!(permissions["file_edit"], ToolPermissionType::No);
    assert_eq!(permissions["execSql"], ToolPermissionType::Run);
    for name in OBS_SOURCE_WRITE_TOOLS {
        assert_eq!(permissions[name], ToolPermissionType::Ask);
    }
}

/// 测试7：读取工具权限 — 无配置时仅含 execSql 强制 Run
#[tokio::test]
async fn test_read_tool_permissions_no_config() {
    let mapper: Arc<dyn SystemConfigMapper> = Arc::new(MockSystemConfigMapper::new(vec![]));

    let permissions = read_tool_permissions(&mapper).await;

    assert_eq!(
        permissions.len(),
        1 + OBS_SOURCE_WRITE_TOOLS.len(),
        "无配置时应仅含 execSql 与可观测源写工具的默认 Ask"
    );
    assert_eq!(permissions["execSql"], ToolPermissionType::Run);
    for name in OBS_SOURCE_WRITE_TOOLS {
        assert_eq!(permissions[name], ToolPermissionType::Ask);
    }
}

/// 测试8：读取工具权限 — 非法 JSON 时仅含 execSql 强制 Run
#[tokio::test]
async fn test_read_tool_permissions_invalid_json() {
    let mapper: Arc<dyn SystemConfigMapper> = Arc::new(MockSystemConfigMapper::new(vec![
        ("toolPermissions", "not-a-json"),
    ]));

    let permissions = read_tool_permissions(&mapper).await;

    assert_eq!(
        permissions.len(),
        1 + OBS_SOURCE_WRITE_TOOLS.len(),
        "非法 JSON 应仅含 execSql 与可观测源写工具的默认 Ask"
    );
    assert_eq!(permissions["execSql"], ToolPermissionType::Run);
}

/// 测试9：读取工具权限 — 大小写不敏感
#[tokio::test]
async fn test_read_tool_permissions_case_insensitive() {
    let mapper: Arc<dyn SystemConfigMapper> = Arc::new(MockSystemConfigMapper::new(vec![
        ("toolPermissions", r#"{"tool_a":"allow","tool_b":"Ask","tool_c":"deny"}"#),
    ]));

    let permissions = read_tool_permissions(&mapper).await;

    assert_eq!(permissions["tool_a"], ToolPermissionType::Run);
    assert_eq!(permissions["tool_b"], ToolPermissionType::Ask);
    assert_eq!(permissions["tool_c"], ToolPermissionType::No);
}

/// 测试9b：读取工具权限 — 前端面板词表 run/ask/no
#[tokio::test]
async fn test_read_tool_permissions_frontend_vocabulary() {
    let mapper: Arc<dyn SystemConfigMapper> = Arc::new(MockSystemConfigMapper::new(vec![
        ("toolPermissions", r#"{"localRunCommand":"run","tool_b":"ask","tool_c":"no"}"#),
    ]));

    let permissions = read_tool_permissions(&mapper).await;

    assert_eq!(permissions["localRunCommand"], ToolPermissionType::Run, "前端『直接执行』存 run，必须解析为 Run 而非 No");
    assert_eq!(permissions["tool_b"], ToolPermissionType::Ask);
    assert_eq!(permissions["tool_c"], ToolPermissionType::No);
}

// ==================== 测试用例：get_config_value ====================

/// 测试10：get_config_value — 存在时返回值
#[tokio::test]
async fn test_get_config_value_exists() {
    let mapper: Arc<dyn SystemConfigMapper> = Arc::new(MockSystemConfigMapper::new(vec![
        ("testKey", "testValue"),
    ]));

    let result = get_config_value(&mapper, "testKey").await;
    assert_eq!(result, Some("testValue".to_string()));
}

/// 测试11：get_config_value — 不存在时返回 None
#[tokio::test]
async fn test_get_config_value_not_exists() {
    let mapper: Arc<dyn SystemConfigMapper> = Arc::new(MockSystemConfigMapper::new(vec![]));

    let result = get_config_value(&mapper, "missingKey").await;
    assert_eq!(result, None);
}

/// 测试12：get_config_value — config_value 为 None 时返回 None
#[tokio::test]
async fn test_get_config_value_null_value() {
    struct NullValueMapper;
    #[async_trait::async_trait]
    impl SystemConfigMapper for NullValueMapper {
        async fn select_by_key(&self, _key: &str) -> crab_storage::Result<Option<SystemConfigPo>> {
            Ok(Some(SystemConfigPo {
                id: "id".to_string(),
                config_key: _key.to_string(),
                config_value: None,
                config_desc: None,
                create_time: None,
                update_time: None,
            }))
        }
        async fn select_all(&self) -> crab_storage::Result<Vec<SystemConfigPo>> { Ok(vec![]) }
        async fn insert(&self, _po: &SystemConfigPo) -> crab_storage::Result<()> { Ok(()) }
        async fn update(&self, _po: &SystemConfigPo) -> crab_storage::Result<()> { Ok(()) }
        async fn delete_by_key(&self, _key: &str) -> crab_storage::Result<()> { Ok(()) }
    }

    let mapper: Arc<dyn SystemConfigMapper> = Arc::new(NullValueMapper);
    let result = get_config_value(&mapper, "anyKey").await;
    assert_eq!(result, None, "config_value 为 None 时应返回 None");
}
