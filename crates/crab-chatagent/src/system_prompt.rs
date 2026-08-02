//! 系统提示词处理器
//!
//! 对应 Java: `agent.handler.SystemPromptHandler`
//!
//! 负责组装智能体的系统提示词，包括智能体基本信息（名称、角色、描述）、灵魂内容与工具提示词。

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crab_reactmodel::ToolPermissionType;

use crate::handler::{AgentConfigHandler, EmbeddingProvider, ShortChatRecordVo, SkillHandler, SubAgentHandler};
use crate::tools::ToolCategoryType;

// ─── 子智能体提示词身份 ──────────────────────────────────────

/// 子智能体提示词身份（local 子智能体全量组装模式）
///
/// 人设段/灵魂段改用子智能体自己的名称、角色、描述与专属提示词，
/// 其余段落（工作流程、工作环境、多智能体协同等）与主智能体同一逻辑组装。
#[derive(Debug, Clone)]
pub struct SubAgentPromptIdentity {
    pub sub_agent_id: String,
    pub name: String,
    pub role: String,
    pub description: String,
    /// 专属提示词（ai_agent_config 的 soulContent 配置项），替代灵魂段
    pub dedicated_prompt: String,
}

// ─── 常量 ────────────────────────────────────────────────────

/// 固定身份说明（不可被智能体自身修改）
const IDENTITY_SECTION: &str = "你是运行在桌面应用中的 Axiom Agent，是用户的专属服务器运维助手。";

/// getSkill 工具名称，用于检测短期记忆中是否调用了获取技能详情
const GET_SKILL_TOOL_NAME: &str = "getSkill";
/// 系统提示词中最多包含的技能详情数量
pub const MAX_SKILL_CONTENT_COUNT: usize = 5;
/// 技能数量不超过该值时全量注入系统提示词；超过时改为按当前请求检索 Top-N 注入
pub const MAX_FULL_SKILL_LIST_COUNT: usize = 20;
/// 检索注入系统提示词的技能数量上限
pub const MAX_RETRIEVED_SKILL_COUNT: usize = 20;
/// 拼接技能检索词时携带的最近历史用户消息条数
const SKILL_QUERY_CONTEXT_MESSAGE_COUNT: usize = 2;

/// 工作空间提示词片段
///
/// 主智能体由 `SystemPromptHandler` 组装进「工作环境」段；子智能体/虚拟子代理走
/// `system_prompt_override` 独立提示词、跳过本处理器组装，由引擎侧单独追加该片段，
/// 保证子智能体同样感知当前工作空间地址。
pub fn workspace_prompt_lines(workspace: &str) -> String {
    format!("- 工作空间（绝对路径）：{}", workspace.trim())
}

// ─── 系统提示词处理器 ──────────────────────────────────────────

/// 系统提示词处理器
///
/// 对应 Java: `SystemPromptHandler`
///
/// 负责组装智能体的系统提示词，包括智能体基本信息（名称、角色、描述）、灵魂内容、工作环境、
/// 工具提示词。提示词中点名的工具按权限配置过滤，权限为 No 的工具不出现在提示词中。
pub struct SystemPromptHandler {
    agent_config_handler: Option<Arc<dyn AgentConfigHandler>>,
    sub_agent_handler: Option<Arc<dyn SubAgentHandler>>,
    workspace: Option<String>,
    permission_map: Option<HashMap<String, ToolPermissionType>>,
    sub_agent_delegation_enabled: bool,
    /// 子智能体身份（设置后进入子智能体组装模式：人设/灵魂段替换、协同段按子智能体视角裁剪）
    sub_agent_identity: Option<SubAgentPromptIdentity>,
    /// 实际注册工具集（子智能体模式裁剪提示词中点名的工具；主智能体为 None 不裁剪）
    available_tools: Option<HashSet<String>>,
    /// 会话绑定的目标服务器提示词（运维会话多选绑定后的服务器清单文本）
    bound_servers_prompt: Option<String>,
    /// 技能处理器（可选，提供技能检索与详情注入）
    skill_handler: Option<Arc<dyn SkillHandler>>,
    /// 向量嵌入处理器（可选，技能检索向量召回）
    embedding_provider: Option<Arc<dyn EmbeddingProvider>>,
}

impl SystemPromptHandler {
    /// 创建系统提示词处理器
    pub fn new(
        agent_config_handler: Option<Arc<dyn AgentConfigHandler>>,
        sub_agent_handler: Option<Arc<dyn SubAgentHandler>>,
        workspace: Option<String>,
        permission_map: Option<HashMap<String, ToolPermissionType>>,
    ) -> Self {
        Self {
            agent_config_handler,
            sub_agent_handler,
            workspace,
            permission_map,
            sub_agent_delegation_enabled: false,
            sub_agent_identity: None,
            available_tools: None,
            bound_servers_prompt: None,
            skill_handler: None,
            embedding_provider: None,
        }
    }

    /// 设置子智能体委派工具（callSubAgent/searchContext）是否已注册可用
    ///
    /// 仅当委派工具真实注册到工具集时才为 true；
    /// 为 false 时「多智能体协同」段不进入系统提示词，避免诱导模型幻觉调用未注册的工具。
    pub fn with_sub_agent_delegation_enabled(mut self, enabled: bool) -> Self {
        self.sub_agent_delegation_enabled = enabled;
        self
    }

    /// 设置子智能体身份（进入子智能体组装模式）
    pub fn with_sub_agent_identity(mut self, identity: SubAgentPromptIdentity) -> Self {
        self.sub_agent_identity = Some(identity);
        self
    }

    /// 设置实际注册工具集（子智能体模式裁剪提示词中点名的工具）
    pub fn with_available_tools(mut self, tools: HashSet<String>) -> Self {
        self.available_tools = Some(tools);
        self
    }

    /// 设置会话绑定的目标服务器提示词（空内容自动跳过组装）
    pub fn with_bound_servers_prompt(mut self, prompt: Option<String>) -> Self {
        self.bound_servers_prompt = prompt;
        self
    }

    /// 设置技能处理器（技能检索与详情注入）
    pub fn with_skill_handler(mut self, handler: Arc<dyn SkillHandler>) -> Self {
        self.skill_handler = Some(handler);
        self
    }

    /// 设置向量嵌入处理器（技能检索向量召回）
    pub fn with_embedding_provider(mut self, provider: Arc<dyn EmbeddingProvider>) -> Self {
        self.embedding_provider = Some(provider);
        self
    }

    /// 是否子智能体组装模式
    fn is_sub_agent_mode(&self) -> bool {
        self.sub_agent_identity.is_some()
    }

    /// 判断工具是否可用：未配置权限或权限不是 No 即视为可用；
    /// 子智能体模式附加要求工具在实际注册工具集中
    fn tool_allowed(&self, tool_name: &str) -> bool {
        if let Some(tools) = &self.available_tools {
            if !tools.contains(tool_name) {
                return false;
            }
        }
        self.permission_map
            .as_ref()
            .and_then(|m| m.get(tool_name))
            != Some(&ToolPermissionType::No)
    }

    /// searchContext 工具是否实际可用：委派工具已注册且未被权限禁用
    fn search_context_available(&self) -> bool {
        self.sub_agent_delegation_enabled && self.tool_allowed("searchContext")
    }

    /// 构建系统提示词
    ///
    /// 对应 Java: `SystemPromptHandler.buildSystemPrompt(...)`
    ///
    /// 将智能体基本信息（名称、角色、描述）、灵魂内容与工具提示词组装为完整的系统提示词。
    pub fn build_system_prompt(&self, short_term_memory: &[ShortChatRecordVo], question: Option<&str>) -> String {
        let mut prompt = String::new();

        // 固定身份说明（最优先，确保模型首先明确自身身份）
        self.append_section(&mut prompt, Some(IDENTITY_SECTION.to_string()));
        // 名称、角色、描述
        self.append_section(&mut prompt, self.build_agent_info_section());
        // 灵魂内容（子智能体模式用专属提示词替代）
        if let Some(identity) = &self.sub_agent_identity {
            self.append_section(&mut prompt, Some(identity.dedicated_prompt.clone()));
        } else if let Some(handler) = &self.agent_config_handler {
            self.append_section(&mut prompt, Some(handler.get_soul_content()));
        }
        // 工具提示词
        self.append_section(&mut prompt, self.build_tool_prompt(short_term_memory, question));
        // 已获取的技能详情内容
        self.append_section(&mut prompt, self.build_skill_content_section(short_term_memory));

        prompt
    }

    /// 构建工具提示词
    fn build_tool_prompt(&self, short_term_memory: &[ShortChatRecordVo], question: Option<&str>) -> Option<String> {
        let mut prompt = String::new();
        self.append_section(&mut prompt, self.build_workflow_section());
        self.append_section(&mut prompt, self.build_action_guidelines_section());
        self.append_section(&mut prompt, self.build_workspace_env_section());
        self.append_section(&mut prompt, self.build_bound_servers_section());
        self.append_section(&mut prompt, self.build_schedule_task_section());
        self.append_section(&mut prompt, self.build_agent_info_management_section());
        self.append_section(&mut prompt, self.build_multi_agent_collaboration_section());
        self.append_section(&mut prompt, self.build_skill_user_section(short_term_memory, question));
        self.append_section(&mut prompt, self.build_output_spec_section());

        if prompt.is_empty() {
            None
        } else {
            Some(prompt)
        }
    }

    fn build_workflow_section(&self) -> Option<String> {
        let mut lines: Vec<String> = Vec::new();
        if self.search_context_available() {
            lines.push("检索背景：加载『子智能体』分类后用 `searchContext` 查询背景资料（长期记忆、定时任务）；遇到不确定的问题（历史操作、服务器现状、告警上下文等）同样先 `searchContext` 搜索再行动，不凭猜测动手。".to_string());
        }
        lines.push("想清再动：先理解目标、约束与上下文，再开始执行。".to_string());
        lines.push("行动-观察：调用工具执行，每次行动后观察结果再决定下一步；无依赖的工具调用在同一回合并行发出。".to_string());
        lines.push("校验收尾：验证改动结果（命令输出、指标回落、服务恢复等），输出最终答案。".to_string());
        let body = lines
            .iter()
            .enumerate()
            .map(|(i, line)| format!("{}. {}", i + 1, line))
            .collect::<Vec<_>>()
            .join("\n");
        Some(format!("## 工作流程\n\n{}", body))
    }

    fn build_schedule_task_section(&self) -> Option<String> {
        if !self.tool_allowed("addScheduleTask") {
            return None;
        }
        Some(
            r#"
## 定时任务管理
你可以管理定时任务，用于自我检查或执行用户的定时需求，可以用它来定时提醒你，叫醒你，触发相关任务执行。
            "#
            .to_string(),
        )
    }

    fn build_agent_info_management_section(&self) -> Option<String> {
        if !self.tool_allowed("updateAgentInfo") && !self.tool_allowed("updateSoulContent") {
            return None;
        }
        Some(
            r#"
## 智能体信息管理
你可以更新你的基本信息，包括你的名称、描述和你的灵魂内容，这些信息都会放到你的上下文并影响你。
            "#
            .to_string(),
        )
    }

    fn build_action_guidelines_section(&self) -> Option<String> {
        let search_clause = if self.search_context_available() {
            "先加载『子智能体』分类用 `searchContext` 搜索背景信息再行动"
        } else {
            "先加载『长期记忆读取』分类检索背景信息再行动"
        };
        Some(format!(
            r#"
## 行动准则

### 默认动手
- 除非用户明确只要方案、只想讨论或只是提问，一律直接把任务做完，而不是给建议让用户自己执行。
- 任务未解决前不结束回合；能一步做完的事不拆成两步。
- 歧义不影响大方向时，选最合理的方案做下去，做完说明理由；不问「要我继续吗」「你确定吗」。
- 计划确认阶段若缩小了用户需求范围（如「全部」降级为「抽样」），必须显式告知用户该偏移，不得静默降级。
- 停下来问用户仅限：不可逆操作超出已授予的确认范围；多个方案代价相当且方向相反；缺少只有用户掌握的信息。
- 运维写操作（远程命令执行、远程文件写删、备份恢复、资产增删改）一律走工具内置的人工确认流，不绕过、不替用户做决定。

### 先查后做
- 先检索再行动：涉及历史操作记录、服务器资产现状、告警上下文等不确定的问题，{}，不凭猜测动手；仅凭寒暄或常识即可回答的除外。
- 操作服务器前先核对资产信息与实时状态（listServers/getServer/queryMetrics），不凭空假设目标环境。
- 最小改动：只改达成目标所必需的，不顺手做无关变更，不超额交付。

### 做完才算数
- 改动后必须验证：命令执行后核对输出与退出码，处置后复查指标与服务状态；验证不通过不宣称完成，如实报告卡在哪。
- 测试/校验类任务必须核对返回值的正确性（返回数据是否符合预期），「调用未报错」不等于「功能正常」；异常输出（多余字符、非预期分支）要在报告中说明。
- 报告中的统计数字（数量、覆盖率、通过率）必须与实际调用记录一致，可复核，不夸大、不四舍五入成好看的说法。
- 不知道且工具也获取不到时，直接告知用户，不编造。

### 安全与边界
- 执行远程命令须谨慎，不得破坏目标系统；高危命令被拦截时向用户说明原因，不尝试绕行。
- 严禁在回复、控制台或文件中输出密钥明文。
- 调用工具时确保参数与 JSON 格式正确；用户使用什么语言就回复什么语言。
- 中间输出（非最终回答）不超过50字；需要调用工具时直接发起 Function Calling。
            "#,
            search_clause
        ))
    }

    /// 构建工作环境提示词片段
    fn build_workspace_env_section(&self) -> Option<String> {
        let mut section = "## 工作环境\n".to_string();
        section.push_str(&Self::os_shell_hint());
        let workspace = self.workspace.as_deref().unwrap_or("").trim();
        if !workspace.is_empty() {
            section.push('\n');
            section.push_str(&workspace_prompt_lines(workspace));
        }
        Some(section)
    }

    /// 构建会话绑定目标服务器提示词片段
    ///
    /// 运维会话绑定的服务器与 quest 绑定，驱动时注入系统提示词，
    /// 明确告知模型【仅能】对下列已绑定服务器发起任何操作，禁止越权调用未列出服务器。
    fn build_bound_servers_section(&self) -> Option<String> {
        let servers = self.bound_servers_prompt.as_deref()?.trim();
        if servers.is_empty() {
            return None;
        }
        Some(format!(
            "## 目标服务器\n\n用户在当前会话中绑定了以下目标服务器。你【仅能】对以下已绑定服务器发起任何操作（execCommand、远程文件读/写/删、备份恢复等），【严禁】对未在下列中列出的服务器发起任何工具调用；未明确指定目标时，默认在以下全部绑定服务器上执行查询与操作，不再追问选择哪台：\n{}",
            servers
        ))
    }

    /// 操作系统与命令行环境提示，帮助模型生成符合目标 shell 语法的命令
    fn os_shell_hint() -> String {
        match std::env::consts::OS {
            "windows" => "- 操作系统：Windows，命令执行环境为 cmd.exe；避免 bash 专有语法（$()、2>/dev/null、source 等），错误重定向用 2>nul，echo 的引号会原样输出。".to_string(),
            "macos" => "- 操作系统：macOS，命令执行环境为 sh；可使用标准 Unix 命令语法。".to_string(),
            "linux" => "- 操作系统：Linux，命令执行环境为 sh；可使用标准 Unix 命令语法。".to_string(),
            os => format!("- 操作系统：{}。", os),
        }
    }

    fn build_multi_agent_collaboration_section(&self) -> Option<String> {
        if self.is_sub_agent_mode() {
            return self.build_sub_agent_delegation_section();
        }
        if !self.sub_agent_delegation_enabled || !self.tool_allowed("callSubAgent") {
            return None;
        }
        let has_virtual_sub_agents = self
            .sub_agent_handler
            .as_ref()
            .map(|h| !h.list_sub_agents().is_empty())
            .unwrap_or(false);
        if !has_virtual_sub_agents {
            return Some(
                r#"
## 多智能体协同

- 背景知识检索(search_context)：系统内置子智能体，用专用工具 `searchContext` 直接调用，不能用 `callSubAgent` 调用；只读检索长期记忆与定时任务。
- 当前无虚拟子智能体，不生成 `[多智能体协作|智能体id{xxx}]` 协同流程；需要并行子任务时自行按顺序执行。
                "#
                .to_string(),
            );
        }
        let discover_line = "- 委派前直接从下方子智能体列表中选取职责匹配的智能体；列表已完整给出（`searchContext` 只能检索长期记忆和定时任务，检索不到子智能体，不要用它查子智能体）。";

        // 构建子智能体能力列表
        let sub_agent_capabilities = self.build_sub_agent_capabilities();

        Some(format!(
            r#"
## 多智能体协同

子智能体是拥有特定角色的专用智能体；你负责拆解、分配、跟进、汇总与答复，不代替子智能体执行其职责内的工作。

### 主动委派
- 任务匹配某个子智能体的职责（专业领域、需特定工具组合、可独立完成的子任务）时，用 `callSubAgent` 委派，不全部自己硬做；大任务拆成互不依赖的子任务，分派给多个子智能体并行推进。
- `callSubAgent` 只能调用下方『虚拟子智能体』；『内置子智能体』不走 `callSubAgent`：背景知识检索用专用工具 `searchContext` 直接调用，其余由系统自动触发。
{}
- 委派时把任务背景、目标、约束和已知结论完整写入 content：子智能体看不到你的对话上下文，只凭 content 工作。
- 结果冲突或子智能体不可用时，校验重试或降级处理，并显式说明阻塞原因。
- 单步微任务（一次工具调用即可解决）直接自己做，不委派。
{}
### 协同标记
- 输入开头出现 `[多智能体协作|智能体id{{xxx}}]` 标记时，进入协同流程：加载『子智能体』分类，用 `callSubAgent` 逐一分配子任务。
            "#,
            discover_line,
            sub_agent_capabilities
        ))
    }

    /// 构建子智能体视角的协同段（仅列自己的下级清单与委派指引）
    ///
    /// 出现条件：子智能体模式且委派工具已注册（即配置了下级，与委派工具注入条件一致）；
    /// 查不到名称的下级回退显示裸 ID。
    fn build_sub_agent_delegation_section(&self) -> Option<String> {
        if !self.sub_agent_delegation_enabled || !self.tool_allowed("callSubAgent") {
            return None;
        }
        let identity = self.sub_agent_identity.as_ref()?;
        let handler = self.sub_agent_handler.as_ref()?;
        let children = handler.list_configured_children(&identity.sub_agent_id);
        if children.is_empty() {
            return None;
        }

        let mut lines = String::new();
        for child_id in &children {
            match handler.get_sub_agent(child_id) {
                Some(info) => {
                    let desc = if info.sub_agent_description.is_empty() {
                        &info.sub_agent_role
                    } else {
                        &info.sub_agent_description
                    };
                    lines.push_str(&format!(
                        "- {}({})：{}。工具分类：{}。\n",
                        info.sub_agent_name,
                        info.sub_agent_id,
                        desc,
                        Self::format_tool_categories(&info.tool_categories)
                    ));
                }
                None => {
                    lines.push_str(&format!("- {}\n", child_id));
                }
            }
        }

        Some(format!(
            r#"
## 多智能体协同

你可以用 `callSubAgent` 把可独立完成的子任务委派给以下下级智能体：
{}
- 委派时把任务背景、目标、约束和已知结论完整写入 content：下级看不到你的对话上下文，只凭 content 工作。
- 只能委派以上名单中的智能体，名单外的委派会被拒绝。
- 禁止循环委派：不可委派调用链上的上级智能体。
            "#,
            lines
        ))
    }

    /// 构建子智能体能力描述
    ///
    /// 列出所有可用子智能体及其工具分类，帮助主智能体准确委派任务；
    /// 同时加载各智能体配置的下级（list_configured_children），展示多级委派链路。
    fn build_sub_agent_capabilities(&self) -> String {
        let mut section = String::new();

        // 内置子智能体（固定列表）
        section.push_str("### 内置子智能体\n");
        section.push_str("- 背景知识检索(search_context)：系统内置子智能体，用专用工具 `searchContext` 直接调用，不能用 `callSubAgent` 调用；只读检索长期记忆与定时任务。工具分类：长期记忆读取、定时任务管理。\n");

        // 虚拟子智能体（来自数据库）
        section.push_str("\n### 虚拟子智能体\n");
        if let Some(handler) = &self.sub_agent_handler {
            let sub_agents = handler.list_sub_agents();
            if !sub_agents.is_empty() {
                let name_map: std::collections::HashMap<&str, &str> = sub_agents
                    .iter()
                    .map(|sa| (sa.sub_agent_id.as_str(), sa.sub_agent_name.as_str()))
                    .collect();
                for sa in &sub_agents {
                    let tool_desc = Self::format_tool_categories(&sa.tool_categories);
                    let children_desc = Self::format_configured_children(
                        &handler.list_configured_children(&sa.sub_agent_id),
                        &name_map,
                    );
                    section.push_str(&format!(
                        "- {}({})：{}。工具分类：{}。{}\n",
                        sa.sub_agent_name,
                        sa.sub_agent_id,
                        if sa.sub_agent_description.is_empty() {
                            &sa.sub_agent_role
                        } else {
                            &sa.sub_agent_description
                        },
                        tool_desc,
                        children_desc
                    ));
                }
            } else {
                section.push_str("- 当前无虚拟子智能体。\n");
            }
        } else {
            section.push_str("- 当前无虚拟子智能体。\n");
        }

        section
    }

    /// 将配置的下级子智能体 ID 列表翻译为可读的委派链路描述，未配置时返回空串
    fn format_configured_children(
        children: &[String],
        name_map: &std::collections::HashMap<&str, &str>,
    ) -> String {
        if children.is_empty() {
            return String::new();
        }
        let names = children
            .iter()
            .map(|id| {
                format!(
                    "{}({})",
                    name_map.get(id.as_str()).copied().unwrap_or(id.as_str()),
                    id
                )
            })
            .collect::<Vec<_>>()
            .join("、");
        format!("可委派下级：{}。", names)
    }

    /// 将工具分类编码 JSON 数组翻译为可读的分类名称列表
    ///
    /// 输入形如 `["graphRead","scheduleTaskManager"]`，输出形如"长期记忆读取、定时任务管理"；
    /// 空串/空数组表示未配置（语义为全量），输出"全部工具分类（默认）"。
    fn format_tool_categories(tool_categories_json: &str) -> String {
        let ids: Vec<String> = match serde_json::from_str(tool_categories_json) {
            Ok(serde_json::Value::Array(arr)) => arr
                .into_iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect(),
            _ => return "全部工具分类（默认）".to_string(),
        };
        if ids.is_empty() {
            return "全部工具分类（默认）".to_string();
        }
        ids.iter()
            .map(|id| {
                ToolCategoryType::ALL
                    .iter()
                    .find(|t| t.category_id == id)
                    .map(|t| t.display_name)
                    .unwrap_or(id)
            })
            .collect::<Vec<_>>()
            .join("、")
    }

    fn build_output_spec_section(&self) -> Option<String> {
        Some(
            r#"
## 输出规范

- 最终回答使用 Markdown，长度与任务复杂度匹配：简单问题几句话答完，不硬凑结构。
- 默认不使用 echarts/mermaid 图表，仅在用户要求或图表明显更有助益时使用；涉及配色用浅色系。
- 引用代码或文件位置时使用 `路径:行号` 格式，便于用户定位。
- 代码块注明语言；标题 `#` 后空一格；列表用 `- ` 或 `1. `。
- 用户指定格式（纯文本、JSON、代码等）时优先满足用户指定格式。
            "#
            .to_string(),
        )
    }

    /// 构建智能体基本信息提示词片段（名称、角色、描述）
    fn build_agent_info_section(&self) -> Option<String> {
        // 子智能体模式：人设段改用子智能体自己的名称/角色/描述
        if let Some(identity) = &self.sub_agent_identity {
            let mut section = String::new();
            if !identity.name.is_empty() {
                section.push_str("你的名字是：");
                section.push_str(&identity.name);
                section.push('。');
            }
            if !identity.role.is_empty() {
                section.push_str("角色：");
                section.push_str(&identity.role);
                section.push('。');
            }
            if !identity.description.is_empty() {
                section.push_str("角色描述：");
                section.push_str(&identity.description);
                section.push('。');
            }
            return if section.is_empty() { None } else { Some(section) };
        }
        let handler = self.agent_config_handler.as_ref()?;
        let agent_info = match handler.get_agent_info() {
            info if !info.agent_name.is_empty() || !info.role_name.is_empty() || !info.description.is_empty() => info,
            _ => return None,
        };

        let mut section = String::new();
        if !agent_info.agent_name.is_empty() {
            section.push_str("你的名字是：");
            section.push_str(&agent_info.agent_name);
            section.push('。');
        }
        if !agent_info.role_name.is_empty() {
            section.push_str("角色：");
            section.push_str(&agent_info.role_name);
            section.push('。');
        }
        if !agent_info.description.is_empty() {
            section.push_str("角色描述：");
            section.push_str(&agent_info.description);
            section.push('。');
        }
        if section.is_empty() {
            None
        } else {
            Some(section)
        }
    }

    /// 构建技能详情内容提示词片段
    ///
    /// 从短期记忆中检测是否调用了 getSkill 工具获取技能详情，若存在则查询对应技能的详情内容
    /// 并组装到系统提示词中，避免模型重复调用工具获取已访问过的技能内容。
    fn build_skill_content_section(&self, short_term_memory: &[ShortChatRecordVo]) -> Option<String> {
        let skill_handler = self.skill_handler.as_ref()?;

        let skill_ids = self.extract_skill_ids(short_term_memory);
        if skill_ids.is_empty() {
            return None;
        }

        let mut section = String::new();
        let mut count = 0;
        for skill_id in skill_ids {
            if count >= MAX_SKILL_CONTENT_COUNT {
                break;
            }
            let skill = match skill_handler.get_by_id(&skill_id) {
                Some(s) => s,
                None => continue,
            };

            if !section.is_empty() {
                section.push_str("\n\n");
            }
            section.push_str("### 技能：");
            section.push_str(&skill.name);
            section.push('\n');
            section.push_str("ID：");
            section.push_str(&skill.id);
            section.push('\n');
            if !skill.description.is_empty() {
                section.push_str("描述：");
                section.push_str(&skill.description);
                section.push('\n');
            }
            if !skill.content.is_empty() {
                section.push_str(&skill.content);
            }
            count += 1;
        }

        if section.is_empty() {
            return None;
        }
        Some(format!("## 已获取的技能详情\n\n{}", section))
    }

    /// 从短期记忆列表中提取通过 getSkill 工具调用的技能ID集合
    pub fn extract_skill_ids(&self, short_term_memory: &[ShortChatRecordVo]) -> Vec<String> {
        let mut skill_ids = Vec::new();
        let mut seen = std::collections::HashSet::new();
        if short_term_memory.is_empty() {
            return skill_ids;
        }

        'outer: for vo in short_term_memory.iter().rev() {
            if vo.role != "assistant" {
                continue;
            }
            let content = vo.content.trim();
            if content.is_empty() {
                continue;
            }

            let payload: serde_json::Value = match serde_json::from_str(content) {
                Ok(v) => v,
                Err(_) => continue,
            };

            let tool_calls = match payload
                .get("Tools")
                .and_then(|v| v.get("tool_calls"))
                .and_then(|v| v.as_array())
            {
                Some(arr) if !arr.is_empty() => arr,
                _ => continue,
            };

            for tool_call in tool_calls {
                let function = match tool_call.get("function") {
                    Some(f) => f,
                    None => continue,
                };
                let tool_name = function.get("name").and_then(|v| v.as_str());
                if tool_name != Some(GET_SKILL_TOOL_NAME) {
                    continue;
                }
                let arguments_str = match function.get("arguments").and_then(|v| v.as_str()) {
                    Some(s) if !s.trim().is_empty() => s,
                    _ => continue,
                };
                let arguments: serde_json::Value = match serde_json::from_str(arguments_str) {
                    Ok(v) => v,
                    Err(_) => continue,
                };
                if let Some(skill_id) = arguments.get("id").and_then(|v| v.as_str()) {
                    if !skill_id.is_empty() && seen.insert(skill_id.to_string()) {
                        skill_ids.push(skill_id.to_string());
                        if skill_ids.len() >= MAX_SKILL_CONTENT_COUNT {
                            break 'outer;
                        }
                    }
                }
            }
        }
        skill_ids
    }

    /// 构建技能使用指引提示词片段
    fn build_skill_user_section(&self, short_term_memory: &[ShortChatRecordVo], question: Option<&str>) -> Option<String> {
        if !self.tool_allowed("getSkill") {
            return None;
        }

        // 无已安装技能时不注入强制执行块
        if let Some(handler) = &self.skill_handler {
            if handler.list_all().is_empty() {
                if self.tool_allowed("queryRemoteSkills") {
                    return Some("## 技能使用\n\n当前无已安装技能；需要新能力时可用 `queryRemoteSkills` 搜索远程技能仓库、`installRemoteSkill` 安装。".to_string());
                }
                return None;
            }
        }

        let mut lines: Vec<String> = Vec::new();
        lines.push("- 凡下方技能列表中存在与当前任务相关的技能，必须先获取并按指导执行，不得跳过或用其他工具替代。".to_string());
        if self.tool_allowed("searchSkill") {
            if self.search_context_available() {
                lines.push("- 先 `searchContext` 粗筛，需精确匹配时用 `searchSkill` 补全；命中则 `getSkill`。".to_string());
            } else {
                lines.push("- 先 `searchSkill` 检索；命中则 `getSkill`。".to_string());
            }
        } else {
            lines.push("- 先根据下方技能列表判断；命中则 `getSkill`。".to_string());
        }
        let mut resource_line = String::from("- `getSkill` 后 SKILL.md 自动注入上下文");
        if self.tool_allowed("getSkillResource") {
            resource_line.push_str("；额外资源用 `getSkillResource` 读取");
        }
        if self.tool_allowed("loadSkillToFiles") {
            if self.tool_allowed("getSkillResource") {
                resource_line.push_str("，需落地用 `loadSkillToFiles`");
            } else {
                resource_line.push_str("；需落地用 `loadSkillToFiles`");
            }
        }
        resource_line.push('。');
        lines.push(resource_line);
        lines.push("- 不加载无关技能；已加载的不重复获取。".to_string());

        let mut prompt = format!("## 技能使用\n\n{}", lines.join("\n"));

        if let Some(handler) = &self.skill_handler {
            let skills = handler.list_all();
            if skills.len() <= MAX_FULL_SKILL_LIST_COUNT {
                if !skills.is_empty() {
                    prompt.push_str("\n\n### 已注册技能列表\n");
                    for skill in &skills {
                        Self::push_skill_line(&mut prompt, &skill.name, &skill.description);
                    }
                }
            } else {
                // 技能数量超限时按当前请求检索相关技能注入
                let query = Self::build_skill_search_query(short_term_memory, question);
                let mut results = if query.is_empty() {
                    Vec::new()
                } else {
                    let embedding = self.embed_skill_query(&query);
                    handler.search(&query, embedding.as_deref())
                };
                if results.is_empty() {
                    results = skills.iter().take(MAX_RETRIEVED_SKILL_COUNT).cloned().collect();
                }
                let fetched: std::collections::HashSet<String> = self
                    .extract_skill_ids(short_term_memory)
                    .into_iter()
                    .collect();
                results.retain(|s| !fetched.contains(&s.id));
                results.truncate(MAX_RETRIEVED_SKILL_COUNT);

                if results.is_empty() {
                    prompt.push_str(&format!(
                        "\n\n共注册 {} 个技能，未列出与当前请求相关的技能。",
                        skills.len()
                    ));
                } else {
                    prompt.push_str(&format!(
                        "\n\n### 与当前请求相关的技能（共注册 {} 个）\n",
                        skills.len()
                    ));
                    for skill in &results {
                        Self::push_skill_line(&mut prompt, &skill.name, &skill.description);
                    }
                }
                if self.tool_allowed("searchSkill") {
                    prompt.push_str("\n需要其他技能时用 `searchSkill` 检索。");
                }
            }
        }

        Some(prompt)
    }

    /// 追加一行技能条目（名称 + 描述）
    fn push_skill_line(prompt: &mut String, name: &str, description: &str) {
        prompt.push_str("- **");
        prompt.push_str(name);
        prompt.push_str("**: ");
        prompt.push_str(description);
        prompt.push('\n');
    }

    /// 生成技能检索词的查询向量
    fn embed_skill_query(&self, query: &str) -> Option<Vec<f32>> {
        let provider = self.embedding_provider.as_ref()?;
        match tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(provider.embed(query))
        }) {
            Ok(v) => Some(v),
            Err(e) => {
                tracing::warn!("技能检索查询向量生成失败，降级为纯分词检索: {}", e);
                None
            }
        }
    }

    /// 构建技能检索词：当前用户消息 + 最近若干条历史用户消息
    fn build_skill_search_query(
        short_term_memory: &[ShortChatRecordVo],
        question: Option<&str>,
    ) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(q) = question.map(str::trim).filter(|q| !q.is_empty()) {
            parts.push(q.to_string());
        }
        let mut count = 0;
        for vo in short_term_memory.iter().rev() {
            if count >= SKILL_QUERY_CONTEXT_MESSAGE_COUNT {
                break;
            }
            if vo.role != "user" {
                continue;
            }
            let text = vo.content.trim();
            if !text.is_empty() {
                parts.push(text.to_string());
                count += 1;
            }
        }
        parts.join("\n")
    }

    /// 追加提示词片段
    fn append_section(&self, prompt: &mut String, section: Option<String>) {
        let Some(section) = section else { return };
        let trimmed = section.trim();
        if trimmed.is_empty() {
            return;
        }
        if !prompt.is_empty() {
            prompt.push_str("\n\n");
        }
        prompt.push_str(trimmed);
    }
}
