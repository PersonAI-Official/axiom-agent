use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crab_chatagent::handler::{skill, ShortChatRecordVo, SkillHandler};
use crab_chatagent::system_prompt::{SystemPromptHandler, MAX_SKILL_CONTENT_COUNT, workspace_prompt_lines};
use crab_reactmodel::ToolPermissionType;

fn make_handler() -> SystemPromptHandler {
    SystemPromptHandler::new(None, None, None, None)
}

fn make_handler_with_permissions(pairs: &[(&str, ToolPermissionType)]) -> SystemPromptHandler {
    let map: HashMap<String, ToolPermissionType> = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect();
    SystemPromptHandler::new(None, None, None, Some(map))
}

fn make_vo(role: &str, content: String) -> ShortChatRecordVo {
    ShortChatRecordVo {
        id: "record-1".to_string(),
        role: role.to_string(),
        content,
        agent_type: "main".to_string(),
        conversation_id: "conv-1".to_string(),
        input_token: None,
        output_token: None,
        cached_input_token: None,
        upload_file_bo_list: Vec::new(),
        create_time: chrono::Utc::now(),
        sequence_no: 1,
        workspace_id: None,
        quest_id: None,
    }
}

fn tools_answer(tool_calls: Vec<serde_json::Value>) -> String {
    serde_json::json!({
        "Tools": {
            "content": "",
            "reasoning_content": null,
            "tool_calls": tool_calls,
            "input_token": null,
            "output_token": null,
            "cached_input_token": null,
        }
    })
    .to_string()
}

fn get_skill_call(skill_name: &str) -> serde_json::Value {
    serde_json::json!({
        "id": "call-1",
        "type": "function",
        "function": {
            "name": "getSkill",
            "arguments": format!("{{\"name\":\"{}\"}}", skill_name),
        },
    })
}

#[test]
fn extract_skill_names_from_tools_answer() {
    let handler = make_handler();
    let memory = vec![make_vo("assistant", tools_answer(vec![get_skill_call("skill-1")]))];
    assert_eq!(
        handler.extract_skill_names(&memory),
        vec!["skill-1".to_string()]
    );
}

#[test]
fn extract_skill_names_deduplicates() {
    let handler = make_handler();
    let memory = vec![
        make_vo("assistant", tools_answer(vec![get_skill_call("skill-1")])),
        make_vo("assistant", tools_answer(vec![get_skill_call("skill-1")])),
    ];
    assert_eq!(
        handler.extract_skill_names(&memory),
        vec!["skill-1".to_string()]
    );
}

#[test]
fn extract_skill_names_truncates_to_max_count() {
    let handler = make_handler();
    let calls = (1..=6)
        .map(|i| get_skill_call(&format!("skill-{}", i)))
        .collect();
    let memory = vec![make_vo("assistant", tools_answer(calls))];
    assert_eq!(
        handler.extract_skill_names(&memory).len(),
        MAX_SKILL_CONTENT_COUNT
    );
}

#[test]
fn extract_skill_names_skips_unparseable_content() {
    let handler = make_handler();
    let memory = vec![
        make_vo(
            "assistant",
            "{\"Tools\":{\"content\":\"x\"...(truncated)".to_string(),
        ),
        make_vo("assistant", tools_answer(vec![get_skill_call("skill-1")])),
    ];
    assert_eq!(
        handler.extract_skill_names(&memory),
        vec!["skill-1".to_string()]
    );
}

#[test]
fn extract_skill_names_skips_text_variant() {
    let handler = make_handler();
    let content = serde_json::json!({
        "Text": {
            "content": "你好",
            "reasoning_content": null,
            "input_token": null,
            "output_token": null,
            "cached_input_token": null,
        }
    })
    .to_string();
    let memory = vec![make_vo("assistant", content)];
    assert!(handler.extract_skill_names(&memory).is_empty());
}

#[test]
fn extract_skill_names_skips_empty_arguments() {
    let handler = make_handler();
    let call = serde_json::json!({
        "id": "call-1",
        "type": "function",
        "function": {
            "name": "getSkill",
            "arguments": "",
        },
    });
    let memory = vec![make_vo("assistant", tools_answer(vec![call]))];
    assert!(handler.extract_skill_names(&memory).is_empty());
}

#[test]
fn build_system_prompt_contains_action_guidelines() {
    let handler = make_handler();
    let prompt = handler.build_system_prompt(&[], None);
    assert!(prompt.contains("## 行动准则"));
    assert!(prompt.contains("## 工作流程"));
    assert!(prompt.contains("## 输出规范"));
    assert!(!prompt.contains("核心定位"));
    assert!(!prompt.contains("技能使用大师"));
    assert!(!prompt.contains("Markdown 格式输出专家"));
    assert!(!prompt.contains("协同编排专家"));
    let planning_pos = prompt.find("## 任务规划指南").unwrap();
    let action_pos = prompt.find("## 行动准则").unwrap();
    assert!(action_pos > planning_pos);
}

#[test]
fn build_system_prompt_is_deterministic() {
    let handler = make_handler();
    assert_eq!(
        handler.build_system_prompt(&[], None),
        handler.build_system_prompt(&[], None)
    );
}

#[test]
fn build_system_prompt_filters_denied_tools() {
    let handler = make_handler_with_permissions(&[
        ("askUser", ToolPermissionType::No),
        ("addTodoItem", ToolPermissionType::No),
    ]);
    let prompt = handler.build_system_prompt(&[], None);
    // askUser 豁免权限过滤，始终可用
    assert!(prompt.contains("askUser"));
    assert!(!prompt.contains("## 任务规划指南"));
    assert!(!prompt.contains("`addTodoItem`"));
}

#[test]
fn build_system_prompt_omits_skill_section_when_get_skill_denied() {
    let handler = make_handler_with_permissions(&[("getSkill", ToolPermissionType::No)]);
    assert!(!handler.build_system_prompt(&[], None).contains("## 技能使用"));
}

#[test]
fn build_system_prompt_keeps_mentions_when_allowed_by_default() {
    let handler = make_handler();
    let prompt = handler.build_system_prompt(&[], None);
    assert!(prompt.contains("askUser"));
    assert!(prompt.contains("## 任务规划指南"));
    assert!(prompt.contains("## 技能使用"));
}

#[test]
fn build_system_prompt_searches_memory_and_skill_categories() {
    let handler = make_handler();
    let prompt = handler.build_system_prompt(&[], None);
    assert!(prompt.contains("先加载『长期记忆读取』『技能读取』分类检索再行动"));
}

#[test]
fn build_system_prompt_planning_requires_confirmation_by_default() {
    let handler = make_handler();
    let prompt = handler.build_system_prompt(&[], None);
    assert!(prompt.contains("`setFileContent` 写计划文档"));
    assert!(prompt.contains("`askUser` 确认后再执行"));
    assert!(prompt.contains("注明「指令明确，直接执行」后跳过确认"));
    assert!(prompt.contains("计划文档属交付物，任务结束后保留；用户要求删除时才删"));
}

#[test]
fn build_system_prompt_planning_keeps_ask_user_when_denied() {
    let handler = make_handler_with_permissions(&[("askUser", ToolPermissionType::No)]);
    let prompt = handler.build_system_prompt(&[], None);
    assert!(prompt.contains("## 任务规划指南"));
    assert!(prompt.contains("`setFileContent` 写计划文档"));
    assert!(prompt.contains("`askUser` 确认后再执行"));
}

#[test]
fn build_system_prompt_planning_omits_file_tool_when_denied() {
    let handler = make_handler_with_permissions(&[("setFileContent", ToolPermissionType::No)]);
    let prompt = handler.build_system_prompt(&[], None);
    assert!(prompt.contains("## 任务规划指南"));
    assert!(!prompt.contains("`setFileContent` 写计划文档"));
    assert!(prompt.contains("`askUser` 确认后再执行"));
}

#[test]
fn build_system_prompt_injects_workspace_path() {
    let handler = SystemPromptHandler::new(None, None, Some("D:/ws/test".to_string()), None);
    let prompt = handler.build_system_prompt(&[], None);
    assert!(prompt.contains("## 工作环境"));
    assert!(prompt.contains("D:/ws/test"));
    assert!(prompt.contains("getCurrentTime"));
}

#[test]
fn build_system_prompt_omits_workspace_path_but_keeps_time_hint() {
    let handler = make_handler();
    let prompt = handler.build_system_prompt(&[], None);
    assert!(prompt.contains("## 工作环境"));
    assert!(prompt.contains("getCurrentTime"));
    assert!(!prompt.contains("- 工作空间："));
}

#[test]
fn workspace_prompt_lines_contains_workspace_path() {
    let lines = workspace_prompt_lines(" D:/ws/test ");
    assert!(lines.contains("- 工作空间：D:/ws/test"));
    assert!(!lines.contains("getDirectoryTree"));
}

#[test]
fn build_system_prompt_does_not_embed_current_time() {
    let handler = make_handler();
    let prompt = handler.build_system_prompt(&[], None);
    // 系统提示词不再注入具体日期时间，保证跨分钟构建结果一致、可命中前缀缓存
    assert!(!prompt.contains("- 当前时间："));
    let now = chrono::Local::now();
    assert!(!prompt.contains(&now.format("%Y-%m-%d").to_string()));
}

// ─── 技能列表注入（数量阈值 + 检索 Top-N）─────────────────────

struct ConfigurableSkillHandler {
    all: Vec<skill::SkillVo>,
    search_results: Vec<skill::SkillVo>,
    last_query: Mutex<Option<String>>,
}

impl ConfigurableSkillHandler {
    fn new(skill_count: usize, search_results: Vec<skill::SkillVo>) -> Self {
        let all = (1..=skill_count)
            .map(|i| skill::SkillVo {
                id: format!("skill-{}", i),
                name: format!("技能{}", i),
                description: format!("描述{}", i),
                score: 0.0,
            })
            .collect();
        Self {
            all,
            search_results,
            last_query: Mutex::new(None),
        }
    }
}

impl SkillHandler for ConfigurableSkillHandler {
    fn add(&self, _request: skill::SkillSaveDto) -> String {
        unreachable!()
    }
    fn get_by_id(&self, _id: &str) -> Option<skill::SkillDetailVo> {
        None
    }
    fn get_by_name(&self, _name: &str) -> Option<skill::SkillDetailVo> {
        None
    }
    fn search(&self, query: &str, _embedding: Option<&[f32]>) -> Vec<skill::SkillVo> {
        *self.last_query.lock().unwrap() = Some(query.to_string());
        self.search_results.clone()
    }
    fn count(&self) -> usize {
        self.all.len()
    }
    fn update_basic_info(&self, _id: &str, _request: skill::SkillSaveDto) -> bool {
        unreachable!()
    }
    fn update_content(&self, _id: &str, _content: &str) -> bool {
        unreachable!()
    }
    fn update_resource(&self, _id: &str, _resource_id: &str, _content: &str) -> bool {
        unreachable!()
    }
    fn delete_resource(&self, _id: &str, _resource_id: &str) -> bool {
        unreachable!()
    }
    fn delete(&self, _id: &str) -> bool {
        unreachable!()
    }
    fn get_resource(&self, _skill_id: &str, _resource_id: &str) -> Option<String> {
        None
    }
    fn load_skill_to_files(&self, _skill_id: &str, _target_dir: &str) -> bool {
        unreachable!()
    }
    fn query_remote_skills(&self, _keyword: &str) -> Vec<skill::RemoteSkillVo> {
        vec![]
    }
    fn list_all(&self) -> Vec<skill::SkillVo> {
        self.all.clone()
    }
    fn install_remote_skill(&self, _skill_id: &str) -> String {
        unreachable!()
    }
}

fn make_handler_with_skills(skill_handler: Arc<ConfigurableSkillHandler>) -> SystemPromptHandler {
    SystemPromptHandler::new(None, Some(skill_handler), None, None)
}

fn make_skill_hit(id: &str, name: &str) -> skill::SkillVo {
    skill::SkillVo {
        id: id.to_string(),
        name: name.to_string(),
        description: format!("{}的描述", name),
        score: 0.9,
    }
}

#[test]
fn skill_list_fully_injected_when_at_or_below_threshold() {
    let skill_handler = Arc::new(ConfigurableSkillHandler::new(10, vec![]));
    let handler = make_handler_with_skills(skill_handler);
    let prompt = handler.build_system_prompt(&[], Some("随便聊聊"));
    assert!(prompt.contains("### 已注册技能列表"));
    assert!(prompt.contains("技能10"));
    assert!(!prompt.contains("与当前请求相关的技能"));
}

#[test]
fn skill_list_retrieved_by_query_when_above_threshold() {
    let hits = vec![make_skill_hit("skill-3", "技能3"), make_skill_hit("skill-7", "技能7")];
    let skill_handler = Arc::new(ConfigurableSkillHandler::new(25, hits));
    let handler = make_handler_with_skills(skill_handler.clone());
    let memory = vec![make_vo(
        "user",
        "{\"question\":\"历史问题\",\"uploadFileList\":[]}".to_string(),
    )];
    let prompt = handler.build_system_prompt(&memory, Some("当前问题"));
    assert!(prompt.contains("### 与当前请求相关的技能（共注册 25 个）"));
    assert!(prompt.contains("技能3"));
    assert!(prompt.contains("技能7"));
    assert!(!prompt.contains("### 已注册技能列表"));
    assert!(!prompt.contains("技能5"));
    // 检索词为当前用户消息 + 历史用户消息拼接
    let query = skill_handler.last_query.lock().unwrap().clone().unwrap();
    assert!(query.contains("当前问题"));
    assert!(query.contains("历史问题"));
}

#[test]
fn skill_list_falls_back_to_recent_when_search_empty() {
    let skill_handler = Arc::new(ConfigurableSkillHandler::new(25, vec![]));
    let handler = make_handler_with_skills(skill_handler);
    let prompt = handler.build_system_prompt(&[], Some("当前问题"));
    assert!(prompt.contains("### 与当前请求相关的技能（共注册 25 个）"));
    assert!(prompt.contains("技能10"));
    assert!(prompt.contains("技能20"));
    assert!(!prompt.contains("技能21"));
    assert!(!prompt.contains("技能25"));
}

#[test]
fn skill_list_excludes_skills_already_fetched_via_get_skill() {
    let hits = vec![make_skill_hit("skill-3", "技能3"), make_skill_hit("skill-7", "技能7")];
    let skill_handler = Arc::new(ConfigurableSkillHandler::new(25, hits));
    let handler = make_handler_with_skills(skill_handler);
    let memory = vec![make_vo("assistant", tools_answer(vec![get_skill_call("技能3")]))];
    let prompt = handler.build_system_prompt(&memory, Some("当前问题"));
    assert!(!prompt.contains("技能3"));
    assert!(prompt.contains("技能7"));
}

// ─── 技能详情动态注入 provider ─────────────────────────────

use crab_chatagent::system_prompt::build_skill_content_provider;
use crab_chatmodel::entity::ToolCallFunction;
use crab_chatmodel::{AiMessage, ToolCall};

struct DetailSkillHandler {
    details: Vec<skill::SkillDetailVo>,
}

impl SkillHandler for DetailSkillHandler {
    fn add(&self, _request: skill::SkillSaveDto) -> String {
        unreachable!()
    }
    fn get_by_id(&self, _id: &str) -> Option<skill::SkillDetailVo> {
        None
    }
    fn get_by_name(&self, name: &str) -> Option<skill::SkillDetailVo> {
        self.details.iter().find(|d| d.name == name).cloned()
    }
    fn search(&self, _query: &str, _embedding: Option<&[f32]>) -> Vec<skill::SkillVo> {
        vec![]
    }
    fn count(&self) -> usize {
        self.details.len()
    }
    fn update_basic_info(&self, _id: &str, _request: skill::SkillSaveDto) -> bool {
        unreachable!()
    }
    fn update_content(&self, _id: &str, _content: &str) -> bool {
        unreachable!()
    }
    fn update_resource(&self, _id: &str, _resource_id: &str, _content: &str) -> bool {
        unreachable!()
    }
    fn delete_resource(&self, _id: &str, _resource_id: &str) -> bool {
        unreachable!()
    }
    fn delete(&self, _id: &str) -> bool {
        unreachable!()
    }
    fn get_resource(&self, _skill_id: &str, _resource_id: &str) -> Option<String> {
        None
    }
    fn load_skill_to_files(&self, _skill_id: &str, _target_dir: &str) -> bool {
        unreachable!()
    }
    fn query_remote_skills(&self, _keyword: &str) -> Vec<skill::RemoteSkillVo> {
        vec![]
    }
    fn list_all(&self) -> Vec<skill::SkillVo> {
        vec![]
    }
    fn install_remote_skill(&self, _skill_id: &str) -> String {
        unreachable!()
    }
}

fn make_skill_detail(name: &str) -> skill::SkillDetailVo {
    skill::SkillDetailVo {
        id: format!("id-{}", name),
        name: name.to_string(),
        description: format!("{}的描述", name),
        content: format!("# {} 正文\n按步骤执行。", name),
        resources: vec![],
    }
}

fn get_skill_msg(skill_name: &str) -> AiMessage {
    AiMessage::Tools(crab_chatmodel::entity::ToolsMessage {
        role: "assistant".into(),
        content: String::new(),
        reasoning_content: None,
        tool_calls: vec![ToolCall {
            id: "call-1".to_string(),
            r#type: "function".to_string(),
            function: ToolCallFunction {
                name: "getSkill".to_string(),
                arguments: format!("{{\"name\":\"{}\"}}", skill_name),
            },
        }],
    })
}

fn other_tool_msg() -> AiMessage {
    AiMessage::Tools(crab_chatmodel::entity::ToolsMessage {
        role: "assistant".into(),
        content: String::new(),
        reasoning_content: None,
        tool_calls: vec![ToolCall {
            id: "call-2".to_string(),
            r#type: "function".to_string(),
            function: ToolCallFunction {
                name: "searchSkill".to_string(),
                arguments: "{\"query\":\"x\"}".to_string(),
            },
        }],
    })
}

#[test]
fn provider_returns_none_without_get_skill_calls() {
    let provider = build_skill_content_provider(Arc::new(DetailSkillHandler {
        details: vec![make_skill_detail("技能A")],
    }));
    let messages = vec![AiMessage::user("你好"), other_tool_msg()];
    assert!(provider(&messages).is_none());
}

#[test]
fn provider_injects_skill_content_section() {
    let provider = build_skill_content_provider(Arc::new(DetailSkillHandler {
        details: vec![make_skill_detail("技能A")],
    }));
    let messages = vec![AiMessage::user("领券"), get_skill_msg("技能A")];
    let section = provider(&messages).expect("命中 getSkill 调用应注入技能详情段");
    assert!(section.starts_with("## 已获取的技能详情"));
    assert!(section.contains("### 技能：技能A"));
    assert!(section.contains("ID：id-技能A"));
    assert!(section.contains("描述：技能A的描述"));
    assert!(section.contains("# 技能A 正文"));
}

#[test]
fn provider_deduplicates_and_prefers_recent() {
    let provider = build_skill_content_provider(Arc::new(DetailSkillHandler {
        details: vec![make_skill_detail("技能A"), make_skill_detail("技能B")],
    }));
    let messages = vec![
        get_skill_msg("技能A"),
        get_skill_msg("技能B"),
        get_skill_msg("技能A"),
    ];
    let section = provider(&messages).unwrap();
    assert_eq!(section.matches("### 技能：").count(), 2, "重复获取的技能只注入一次");
    // 最后一次调用是技能A，倒序优先保留最近访问的技能
    let pos_a = section.find("### 技能：技能A").unwrap();
    let pos_b = section.find("### 技能：技能B").unwrap();
    assert!(pos_a < pos_b, "最近访问的技能排在前面");
}

#[test]
fn provider_caps_at_max_count() {
    let details: Vec<skill::SkillDetailVo> = (1..=MAX_SKILL_CONTENT_COUNT + 2)
        .map(|i| make_skill_detail(&format!("技能{}", i)))
        .collect();
    let provider = build_skill_content_provider(Arc::new(DetailSkillHandler { details }));
    let messages: Vec<AiMessage> = (1..=MAX_SKILL_CONTENT_COUNT + 2)
        .map(|i| get_skill_msg(&format!("技能{}", i)))
        .collect();
    let section = provider(&messages).unwrap();
    assert_eq!(section.matches("### 技能：").count(), MAX_SKILL_CONTENT_COUNT);
}

#[test]
fn provider_skips_deleted_skills() {
    // 全部已删除 → None
    let provider = build_skill_content_provider(Arc::new(DetailSkillHandler { details: vec![] }));
    let messages = vec![get_skill_msg("技能A")];
    assert!(provider(&messages).is_none());

    // 部分已删除 → 仅注入仍存在的技能
    let provider = build_skill_content_provider(Arc::new(DetailSkillHandler {
        details: vec![make_skill_detail("技能B")],
    }));
    let messages = vec![get_skill_msg("技能A"), get_skill_msg("技能B")];
    let section = provider(&messages).unwrap();
    assert!(!section.contains("### 技能：技能A"));
    assert!(section.contains("### 技能：技能B"));
}

// ─── 多智能体协同段与子智能体组装模式（从 back 恢复，适配当前构造器与文案） ──

use crab_chatagent::handler::{SubAgentHandler, SubAgentInfo};
use crab_chatagent::system_prompt::SubAgentPromptIdentity;

#[test]
fn collaboration_section_omitted_when_delegation_disabled() {
    let handler = make_handler();
    let prompt = handler.build_system_prompt(&[], None);
    assert!(!prompt.contains("## 多智能体协同"));
    assert!(!prompt.contains("callSubAgent"));
    assert!(!prompt.contains("searchContext"));
}

#[test]
fn collaboration_section_included_when_delegation_enabled() {
    let handler = make_handler().with_sub_agent_delegation_enabled(true);
    let prompt = handler.build_system_prompt(&[], None);
    assert!(prompt.contains("## 多智能体协同"));
    assert!(prompt.contains("searchContext"));
}

#[test]
fn collaboration_section_filtered_when_call_sub_agent_denied() {
    let handler = make_handler_with_permissions(&[("callSubAgent", ToolPermissionType::No)])
        .with_sub_agent_delegation_enabled(true);
    let prompt = handler.build_system_prompt(&[], None);
    assert!(!prompt.contains("## 多智能体协同"));
}

struct ConfigurableSubAgentHandler {
    children: Vec<String>,
    records: Vec<SubAgentInfo>,
}

impl SubAgentHandler for ConfigurableSubAgentHandler {
    fn list_sub_agents(&self) -> Vec<SubAgentInfo> { self.records.clone() }
    fn get_sub_agent(&self, id: &str) -> Option<SubAgentInfo> {
        self.records.iter().find(|r| r.sub_agent_id == id).cloned()
    }
    fn add_virtual_sub_agent(&self, _info: SubAgentInfo) -> String { "id".to_string() }
    fn delete_virtual_sub_agent(&self, _id: &str) -> bool { true }
    fn list_configured_children(&self, _source_agent_id: &str) -> Vec<String> {
        self.children.clone()
    }
    fn tool_permission_map(
        &self,
        _sub_agent_id: &str,
    ) -> HashMap<String, ToolPermissionType> {
        HashMap::new()
    }
}

fn make_sub_agent_info(id: &str, name: &str, desc: &str) -> SubAgentInfo {
    SubAgentInfo {
        sub_agent_id: id.to_string(),
        sub_agent_name: name.to_string(),
        sub_agent_role: "测试角色".to_string(),
        sub_agent_description: desc.to_string(),
        r#type: "local".to_string(),
        tool_categories: String::new(),
        system_prompt: None,
    }
}

fn make_identity() -> SubAgentPromptIdentity {
    SubAgentPromptIdentity {
        sub_agent_id: "agent-x".to_string(),
        name: "子代理X".to_string(),
        role: "测试员".to_string(),
        description: "负责测试工作".to_string(),
        dedicated_prompt: "你是严谨的测试专家，只关注测试。".to_string(),
    }
}

fn make_sub_agent_mode_handler(
    sub_handler: ConfigurableSubAgentHandler,
    available_tools: &[&str],
    permission_pairs: &[(&str, ToolPermissionType)],
) -> SystemPromptHandler {
    let map: HashMap<String, ToolPermissionType> = permission_pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect();
    SystemPromptHandler::new(None, None, None, Some(map))
        .with_sub_agent_handler(Some(Arc::new(sub_handler)))
        .with_sub_agent_identity(make_identity())
        .with_available_tools(available_tools.iter().map(|s| s.to_string()).collect())
        .with_sub_agent_delegation_enabled(available_tools.contains(&"callSubAgent"))
}

#[test]
fn sub_agent_mode_identity_and_dedicated_prompt_replace_main_sections() {
    let handler = make_sub_agent_mode_handler(
        ConfigurableSubAgentHandler { children: vec![], records: vec![] },
        &[],
        &[],
    );
    let prompt = handler.build_system_prompt(&[], None);
    assert!(prompt.contains("名字：子代理X"), "人设段应为子智能体名称");
    assert!(prompt.contains("角色：测试员"), "人设段应为子智能体角色");
    assert!(prompt.contains("描述：负责测试工作"), "人设段应为子智能体描述");
    assert!(prompt.contains("你是严谨的测试专家，只关注测试。"), "专属提示词应替代灵魂段");
    assert!(prompt.contains("Axiom Agent"), "固定身份句不变");
}

#[test]
fn sub_agent_mode_delegation_section_lists_only_own_children() {
    let handler = make_sub_agent_mode_handler(
        ConfigurableSubAgentHandler {
            children: vec!["child-a".to_string(), "ghost".to_string()],
            records: vec![make_sub_agent_info("child-a", "测试下级", "负责单元测试")],
        },
        &["callSubAgent"],
        &[],
    );
    let prompt = handler.build_system_prompt(&[], None);
    assert!(prompt.contains("## 多智能体协同"), "配置了下级应出现协同段");
    assert!(prompt.contains("测试下级(child-a)：负责单元测试"), "应列出下级名称与描述");
    assert!(prompt.contains("- ghost\n"), "查不到名称的下级应回退显示裸 ID");
    assert!(prompt.contains("只能委派以上名单中的智能体，名单外的委派会被拒绝"));
    assert!(!prompt.contains("虚拟子智能体"), "子智能体视角不展示主智能体的全量拓扑");

    let no_children = make_sub_agent_mode_handler(
        ConfigurableSubAgentHandler { children: vec![], records: vec![] },
        &["callSubAgent"],
        &[],
    );
    let prompt = no_children.build_system_prompt(&[], None);
    assert!(!prompt.contains("## 多智能体协同"), "无下级时协同段不出现");
}

#[test]
fn sub_agent_mode_available_tools_prunes_sections() {
    let without_schedule = make_sub_agent_mode_handler(
        ConfigurableSubAgentHandler { children: vec![], records: vec![] },
        &[],
        &[],
    );
    let prompt = without_schedule.build_system_prompt(&[], None);
    assert!(!prompt.contains("## 定时任务管理"), "未注册 addScheduleTask 时对应段落不出现");

    let with_schedule = make_sub_agent_mode_handler(
        ConfigurableSubAgentHandler { children: vec![], records: vec![] },
        &["addScheduleTask"],
        &[],
    );
    let prompt = with_schedule.build_system_prompt(&[], None);
    assert!(prompt.contains("## 定时任务管理"), "已注册 addScheduleTask 时对应段落出现");
}

#[test]
fn sub_agent_mode_permission_no_prunes_section() {
    let handler = make_sub_agent_mode_handler(
        ConfigurableSubAgentHandler { children: vec![], records: vec![] },
        &["addScheduleTask"],
        &[("addScheduleTask", ToolPermissionType::No)],
    );
    let prompt = handler.build_system_prompt(&[], None);
    assert!(!prompt.contains("## 定时任务管理"), "权限 map 为 No 的工具对应段落不出现");
}

#[test]
fn build_system_prompt_omits_ask_user_when_disabled() {
    // askUser 未注册（无人值守自动化流程）时，提示词不添加任何 askUser 相关描述
    let handler = make_handler().with_ask_user_enabled(false);
    let prompt = handler.build_system_prompt(&[], None);
    assert!(!prompt.contains("askUser"));
    // 计划段回退为无需人工确认的表述
    assert!(prompt.contains("写计划文档（含目标、步骤、验证）后执行"));
}
