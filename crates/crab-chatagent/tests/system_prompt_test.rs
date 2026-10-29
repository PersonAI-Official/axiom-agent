use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crab_chatagent::handler::{skill, ShortChatRecordVo, SkillHandler};
use crab_chatagent::system_prompt::{SystemPromptHandler, MAX_SKILL_CONTENT_COUNT, workspace_prompt_lines};
use crab_chatagent::UsageLevel;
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
    // 中级下技能分类本已开放，此处验证权限 No 仍能单独裁掉技能段
    let handler = make_handler_with_permissions(&[("getSkill", ToolPermissionType::No)])
        .with_usage_level(UsageLevel::Intermediate);
    assert!(!handler.build_system_prompt(&[], None).contains("## 技能使用"));
}

#[test]
fn build_system_prompt_keeps_mentions_when_allowed_by_default() {
    let handler = make_handler().with_usage_level(UsageLevel::Intermediate);
    let prompt = handler.build_system_prompt(&[], None);
    assert!(prompt.contains("askUser"));
    assert!(prompt.contains("## 任务规划指南"));
    assert!(prompt.contains("## 技能使用"));
}

#[test]
fn build_system_prompt_searches_memory_and_skill_categories() {
    let handler = make_handler().with_usage_level(UsageLevel::Intermediate);
    let prompt = handler.build_system_prompt(&[], None);
    assert!(prompt.contains("先加载『长期记忆读取』『技能读取』分类检索再行动"));
}

#[test]
fn build_system_prompt_planning_requires_confirmation_by_default() {
    let handler = make_handler();
    let prompt = handler.build_system_prompt(&[], None);
    assert!(prompt.contains("`localSetFileContent` 写计划文档"));
    assert!(prompt.contains("与用户确认后再执行"));
    assert!(prompt.contains("注明「指令明确，直接执行」后跳过确认"));
    assert!(prompt.contains("计划文档属交付物，任务结束后保留；用户要求删除时才删"));
}

#[test]
fn build_system_prompt_planning_keeps_ask_user_when_denied() {
    let handler = make_handler_with_permissions(&[("askUser", ToolPermissionType::No)]);
    let prompt = handler.build_system_prompt(&[], None);
    assert!(prompt.contains("## 任务规划指南"));
    assert!(prompt.contains("`localSetFileContent` 写计划文档"));
    assert!(prompt.contains("与用户确认后再执行"));
}

#[test]
fn build_system_prompt_planning_omits_file_tool_when_denied() {
    let handler = make_handler_with_permissions(&[("localSetFileContent", ToolPermissionType::No)]);
    let prompt = handler.build_system_prompt(&[], None);
    assert!(prompt.contains("## 任务规划指南"));
    assert!(!prompt.contains("`localSetFileContent` 写计划文档"));
    assert!(prompt.contains("与用户确认后再执行"));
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

/// 工具名即作用域：本机/远程前缀规则必须进入工作环境段，避免模型把 remote* 工具当本机用
#[test]
fn build_system_prompt_declares_local_and_remote_tool_scope() {
    let handler = make_handler();
    let prompt = handler.build_system_prompt(&[], None);
    assert!(prompt.contains("`local*` 只作用于本机"));
    assert!(prompt.contains("`remote*` 只作用于会话已绑定的远程服务器"));
    assert!(prompt.contains("localRunCommand"));
    assert!(prompt.contains("remoteRunCommand"));
}

#[test]
fn workspace_prompt_lines_contains_workspace_path() {
    let lines = workspace_prompt_lines(" D:/ws/test ");
    assert!(lines.contains("- 工作空间：D:/ws/test"));
    assert!(!lines.contains("localGetDirectoryTree"));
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
    // 技能分类中级起开放，技能注入相关测试统一在中级下验证
    SystemPromptHandler::new(None, Some(skill_handler), None, None)
        .with_usage_level(UsageLevel::Intermediate)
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
        // 定时任务/技能分类中级起开放，子智能体段落裁剪测试统一在中级下验证注册与权限门控
        .with_usage_level(UsageLevel::Intermediate)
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
    assert!(prompt.contains("axiom运维智能体"), "固定身份句不变");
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

// ─── 使用等级门控（提示词层与工具分类裁剪、后台引擎门控同源） ──────────

#[test]
fn usage_level_basic_injects_capability_boundary_and_hides_gated_sections() {
    // 缺省回退初级（usageLevel 缺失或非法时的应用层缺省档）
    let handler = make_handler();
    let prompt = handler.build_system_prompt(&[], None);
    assert!(prompt.contains("## 当前版本能力"), "初级应注入能力边界说明");
    assert!(prompt.contains("初级版（basic）"));
    // 指标采集全等级运行：能力边界段说明采集持续、页面可见，不再宣称无指标数据
    assert!(prompt.contains("指标采集持续运行"), "应说明指标采集不随等级裁剪");
    assert!(!prompt.contains("不会产生新的指标数据"));
    assert!(prompt.contains("不会产生新的告警数据"), "告警链路仍仅高级运行");
    assert!(prompt.contains("切换为高级"), "应引导用户切换等级而非自行解锁");
    assert!(!prompt.contains("## 定时任务管理"), "初级不点名定时巡检/指标采集");
    assert!(!prompt.contains("## 技能使用"));
    assert!(!prompt.contains("需要技能时先 `searchSkill`"));
    assert!(!prompt.contains("『技能读取』"));
    assert!(!prompt.contains("需要指标数据时调用 queryMetrics"), "初级不点名监控工具");
    assert!(prompt.contains("只有用户需要其他服务器资产信息时才调用 searchServer"));
}

#[test]
fn usage_level_intermediate_keeps_schedule_and_skill_sections() {
    let handler = make_handler().with_usage_level(UsageLevel::Intermediate);
    let prompt = handler.build_system_prompt(&[], None);
    assert!(prompt.contains("## 当前版本能力"));
    assert!(prompt.contains("中级版（intermediate）"), "中级仍需说明监控告警未开放");
    // 指标采集全等级运行：不再宣称无指标数据（告警数据仍不产生）
    assert!(prompt.contains("指标采集持续运行"));
    assert!(!prompt.contains("不会产生新的指标数据"));
    assert!(prompt.contains("不会产生新的告警数据"));
    assert!(prompt.contains("## 定时任务管理"));
    assert!(prompt.contains("## 技能使用"));
    assert!(prompt.contains("『长期记忆读取』『技能读取』"));
    assert!(!prompt.contains("需要指标数据时调用 queryMetrics"), "中级不点名监控工具");
    // 中级下巡检会话没有监控工具，巡检定位降级为命令级
    assert!(prompt.contains("用 remoteRunCommand 等远程工具"));
    assert!(!prompt.contains("queryMetrics、getClusterOverview、remoteRunCommand"));
}

#[test]
fn usage_level_advanced_omits_capability_section_and_names_monitor_tools() {
    let handler = make_handler().with_usage_level(UsageLevel::Advanced);
    let prompt = handler.build_system_prompt(&[], None);
    assert!(!prompt.contains("## 当前版本能力"), "高级全量时无需能力边界说明");
    assert!(prompt.contains("需要指标数据时调用 queryMetrics"));
    assert!(prompt.contains("## 定时任务管理"));
    assert!(prompt.contains("## 技能使用"));
    assert!(prompt.contains("queryMetrics、getClusterOverview、remoteRunCommand"), "高级巡检点名监控工具");
}

#[test]
fn usage_level_prunes_metric_tools_from_bound_servers_section() {
    let advanced = make_handler()
        .with_usage_level(UsageLevel::Advanced)
        .with_bound_servers_prompt(Some("- srv-1（192.168.1.10）".to_string()));
    let prompt = advanced.build_system_prompt(&[], None);
    assert!(prompt.contains("## 当前会话绑定的目标服务器"));
    assert!(prompt.contains("queryMetrics、reportAlert、updateServer"));

    let basic = make_handler()
        .with_usage_level(UsageLevel::Basic)
        .with_bound_servers_prompt(Some("- srv-1（192.168.1.10）".to_string()));
    let prompt = basic.build_system_prompt(&[], None);
    // 初级同样注入绑定段（标题与高级一致：## 当前会话绑定的目标服务器；
    // 旧断言 "## 目标服务器" 是 7706520 改名前的遗留，已失效）
    assert!(prompt.contains("## 当前会话绑定的目标服务器"));
    assert!(!prompt.contains("queryMetrics、reportAlert、updateServer"), "初级下绑定段不点名监控工具");
    assert!(prompt.contains("updateServer、removeServer 等资产变更"), "其余点名清单保持完整");
}
