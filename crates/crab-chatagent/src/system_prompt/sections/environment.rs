//! 工作环境段：build_workspace_env_section、build_schedule_task_section 等

use super::super::builder::SystemPromptHandler;
use super::super::types::workspace_prompt_lines;
use crate::usage::UsageLevel;

impl SystemPromptHandler {
    /// 构建工作环境提示词片段
    ///
    /// 注入工作空间绝对路径；当前时间不再写入系统提示词（避免每分钟变化击穿前缀缓存），
    /// 改为提示模型通过 `getCurrentTime` 工具按需获取。
    pub(crate) fn build_workspace_env_section(&self) -> Option<String> {
        let os_shell = match std::env::consts::OS {
            "windows" => format!("OS: Windows，{}", crate::util::shell_env::LocalShell::global().prompt_description()),
            "macos" => "OS: macOS，命令环境 sh".to_string(),
            "linux" => "OS: Linux，命令环境 sh".to_string(),
            os => return Some(format!("## 工作环境\n\n- 当前时间用 `getCurrentTime` 获取；OS: {}。", os)),
        };
        let mut section = format!(
            "## 工作环境\n\n- 当前时间用 `getCurrentTime` 获取；{}。\n- 工具名即作用域：`local*` 只作用于本机（如 `localRunCommand`、`localReadFileRange`），`remote*` 只作用于会话已绑定的远程服务器（如 `remoteRunCommand`、`remoteReadFile`）；本机命令与文件一律用 `local*`，不要用 `remote*` 处理本机。",
            os_shell
        );
        let workspace = self.workspace.as_deref().unwrap_or("").trim();
        if !workspace.is_empty() {
            section.push('\n');
            section.push_str(&workspace_prompt_lines(workspace));
        }
        Some(section)
    }

    pub(crate) fn build_schedule_task_section(&self) -> Option<String> {
        // 定时任务分类按使用等级中级起开放（tools::build_tool_categories 同一门控），
        // 初级下提示词不再点名定时巡检/指标采集，避免诱导调用不可加载的工具
        if !self.usage_level.at_least(UsageLevel::Intermediate) || !self.tool_allowed("addScheduleTask") {
            return None;
        }
        // 监控告警分类仅高级开放：中级下巡检会话没有 queryMetrics/getClusterOverview，
        // 巡检定位与点名工具同步降级为命令级巡检
        let (inspection_goal, inspection_tools) = if self.usage_level.at_least(UsageLevel::Advanced) {
            ("远程服务端监控分析与指标采集", "queryMetrics、getClusterOverview、remoteRunCommand")
        } else {
            ("远程服务端命令级巡检（健康检查、日志清理等）", "remoteRunCommand")
        };
        Some(format!(
            r#"
## 定时任务管理
你可以管理定时任务，用于远程服务器定期巡检、日志清理、健康检查等运维场景。任务内容应明确描述要执行的具体操作，如「每 30 分钟检查一次远程服务器 CPU 负载，超过 80% 则告警」。
- 定时巡检只做{inspection_goal}：任务内容应指向已纳管的远程服务器（用 {inspection_tools} 等远程工具），不做本机服务监控——巡检会话不挂载本机命令/文件/桌面工具，创建任务时不要写入针对本机的检查项。
- 触发时间用 cron 表达式（分 时 日 月 周，如 `0 9 * * *` 每天 9 点、`*/30 * * * *` 每 30 分钟）；最小触发间隔为 30 分钟，更高频的表达式（如 */5、*/10、*/15 或 0,15,30 * * * *）会被系统直接拒绝，不要创建；只需调整触发时间时用 updateScheduleTaskCron。
- 触发时系统会创建全新对话执行任务内容，看不到当前对话历史；任务内容须自包含，把执行所需的背景、目标、约束写全。
- 新增前先 listScheduleTask 核对已有任务，避免重复创建。
            "#
        ))
    }

    /// 构建会话绑定目标服务器提示词片段
    ///
    /// 运维会话绑定的服务器与 quest 绑定，驱动时注入系统提示词，
    /// 明确告知模型【仅能】对下列已绑定服务器发起任何操作，禁止越权调用未列出服务器；
    /// 代码层由 `authorize_server_id(s)` 对变更/执行类工具强制执行同一白名单
    /// pageServer/searchServer 仅在需要其他资产信息时查询；绑定服务器由会话上下文直接注入。
    pub(crate) fn build_bound_servers_section(&self) -> Option<String> {
        let servers = self.bound_servers_prompt.as_deref()?.trim();
        if servers.is_empty() {
            return None;
        }
        // 监控告警工具按使用等级高级起开放（tools::build_tool_categories 同一门控），
        // 低级下从点名清单剔除，避免诱导调用不可加载的工具
        let metric_tools = if self.usage_level.at_least(UsageLevel::Advanced) {
            "queryMetrics、reportAlert、"
        } else {
            ""
        };
        Some(format!(
            "## 当前会话绑定的目标服务器\n\n以下服务器由当前会话上下文直接提供，无需调用服务器资产工具来确认。你【仅能】对这些已绑定服务器发起操作：包括但不限于 remoteRunCommand、远程文件读/写/删、日志查询、备份恢复等执行类工具，以及 {}updateServer、removeServer 等资产变更工具；涉及具体服务器目标的操作必须使用下列服务器 ID，未绑定目标会被代码层拦截。若用户需要其他服务器的资产信息，再调用 searchServer 按条件查询；用户明确要求浏览全量清单时调用 pageServer。检索到的服务器信息不代表操作授权。未明确指定目标时，默认在以下全部绑定服务器上执行查询与操作，不再追问选择哪台：\n{}",
            metric_tools,
            servers
        ))
    }

    /// 构建当前版本能力说明段（按使用等级注入；高级全量时省略）
    ///
    /// 明确告知模型当前等级下哪些运维能力（监控告警/定时巡检/技能与 MCP）未开放——
    /// 服务器与数据库指标采集全等级运行、指标数据持续产生，无需解释采集缺失——
    /// 使其无需探查配置即可解释「为什么没有告警/巡检」，并引导用户在设置中切换等级，
    /// 而不是自行查询或修改应用配置
    pub(crate) fn build_usage_level_section(&self) -> Option<String> {
        match self.usage_level {
            UsageLevel::Advanced => None,
            UsageLevel::Intermediate => Some(
                "## 当前版本能力\n\n当前应用为中级版（intermediate）：服务器与数据库指标采集持续运行，服务器管理、数据源管理页面可查看指标数据；定时任务、技能与 MCP 扩展可用。监控告警与看板未开放——queryMetrics、getClusterOverview、listAlerts、reportAlert 等监控告警工具与 createBoard 等看板工具不可用，应用不会产生新的告警数据。用户询问「为什么没有告警」或需要监控告警/看板能力时，直接说明这是使用等级限制，引导用户在应用设置中把使用等级切换为高级（切换后新会话生效）；不要通过查询或修改应用配置来解锁这些能力。"
                    .to_string(),
            ),
            UsageLevel::Basic => Some(
                "## 当前版本能力\n\n当前应用为初级版（basic）：服务器与数据库指标采集持续运行，服务器管理、数据源管理页面可查看指标数据。监控告警、看板、定时巡检、技能与 MCP 扩展均未开放——queryMetrics、getClusterOverview、listAlerts、reportAlert、addScheduleTask、searchSkill、createBoard 等工具不可用，应用不会产生新的告警数据。用户询问「为什么没有告警/巡检」或需要这些能力时，直接说明这是使用等级限制，引导用户在应用设置中把使用等级切换为高级（切换后新会话生效）；不要通过查询或修改应用配置来解锁这些能力。"
                    .to_string(),
            ),
        }
    }

    /// 构建会话绑定目标数据源提示词片段
    ///
    /// 运维会话绑定的数据源与 quest 绑定，驱动时注入系统提示词，
    /// 明确告知模型【仅能】对下列已绑定数据源发起任何操作，禁止越权调用未列出数据源；
    /// 代码层由 `authorize_datasource_id` 对变更/执行类工具强制执行同一白名单
    /// （listDatasources / getDatasource / testDatasource 等资产查询工具不受绑定限制）。
    pub(crate) fn build_bound_datasources_section(&self) -> Option<String> {
        let datasources = self.bound_datasources_prompt.as_deref()?.trim();
        if datasources.is_empty() {
            return None;
        }
        Some(format!(
            "## 目标数据源\n\n用户在当前会话中绑定了以下目标数据源（数据库）。你【仅能】对以下已绑定数据源发起任何操作：包括但不限于 execSql、killSession、查询指标、查看会话/锁/慢查询等——凡带 datasourceId 参数的变更/执行类工具，目标必须出自下列清单；【严禁】对未在下列中列出的数据源发起此类调用，违规调用会被代码层直接拦截报错。listDatasources/getDatasource/testDatasource 等资产查询不受绑定限制，可查询任意数据源。未明确指定目标时，默认在以下全部绑定数据源上执行查询与操作，不再追问选择哪一个：\n{}",
            datasources
        ))
    }

    pub(crate) fn build_agent_info_management_section(&self) -> Option<String> {
        if !self.tool_allowed("updateAgentInfo") && !self.tool_allowed("updateSoulContent") {
            return None;
        }
        // askUser 未注册（无人值守流程）时不提及向用户确认，改为回复中说明
        let soul_confirm_clause = if self.ask_user_available() {
            "修改前先用 askUser 与用户确认改动要点"
        } else {
            "修改前先在回复中说明改动要点"
        };
        Some(format!(
            r#"
## 智能体信息管理
你可以用 updateAgentInfo 更新名称、描述，用 updateSoulContent 更新灵魂内容；更新后立即生效，新内容从下一轮对话起进入你的上下文并影响你的行为。灵魂内容是你的长期行为准则，{}，不静默改写。
            "#,
            soul_confirm_clause
        ))
    }

    pub(crate) fn build_multi_channel_communication_section(&self) -> Option<String> {
        if !self.tool_allowed("multiChannelChat") {
            return None;
        }
        Some(
            r#"
## 多通道交流

输入含 `[多通道消息|通道名]` 时，据此调整风格与正式程度；事实、结论、安全边界保持一致，不跨通道泄露敏感上下文——敏感上下文指其他通道的对话原文、用户隐私信息（窗口标题、UI 文本、截图、文件内容）与密钥；跨通道只传递当前任务必需的结论，不转发原始上下文。
            "#
            .to_string(),
        )
    }
}
