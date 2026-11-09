//! 工作流程段：build_workflow_section、build_task_planning_guide_section、build_action_guidelines_section

use super::super::builder::SystemPromptHandler;
use crate::usage::UsageLevel;

impl SystemPromptHandler {
    pub(crate) fn build_workflow_section(&self) -> Option<String> {
        let mut lines: Vec<String> = Vec::new();
        if self.search_context_available() {
            lines.push("检索背景：加载『子智能体』分类后用 `searchContext` 查询背景资料（长期记忆、定时任务）；遇到不确定的问题（历史操作、服务器现状、告警上下文等）同样先 `searchContext` 搜索再行动，不凭猜测动手。".to_string());
        }
        // 技能分类按使用等级中级起开放（tools::build_tool_categories 同一门控），
        // 初级下工作流程不再点名 searchSkill，但『长期记忆读取』不受等级限制仍保留
        let search_skill =
            self.tool_allowed("searchSkill") && self.usage_level.at_least(UsageLevel::Intermediate);
        if search_skill {
            lines.push("检索：涉及背景、历史、代码细节时，先检索『长期记忆读取』分类再行动；需要技能时先 `searchSkill`。".to_string());
        } else {
            lines.push("检索：涉及背景、历史、代码细节时，先检索『长期记忆读取』分类再行动。".to_string());
        }
        let can_ask = self.ask_user_available();
        if can_ask {
            lines.push("确认：需求含糊或存在多种理解时，用 `askUser` 澄清。".to_string());
        }
        let can_doc = self.tool_allowed("localSetFileContent");
        if self.tool_allowed("addTodoItem") {
            match (can_doc, can_ask) {
                (true, true) => lines.push("计划：超过3步的复杂任务，用 `localSetFileContent` 写计划文档（含目标、步骤、验证），输出计划并与用户确认后再执行。例外：用户需求明确、不存在代价相当且方向相反的方案分支、不涉不可逆操作时，注明「指令明确，直接执行」后跳过确认。计划文档属交付物，任务结束后保留；用户要求删除时才删。".to_string()),
                (false, true) => lines.push("计划：超过3步的复杂任务，输出计划（含目标、步骤、验证），与用户确认后再执行。例外：用户需求明确、不存在代价相当且方向相反的方案分支、不涉不可逆操作时，注明「指令明确，直接执行」后跳过确认。".to_string()),
                (true, false) => lines.push("计划：超过3步的复杂任务，用 `localSetFileContent` 写计划文档（含目标、步骤、验证）后执行。".to_string()),
                (false, false) => lines.push("计划：超过3步的复杂任务，先输出计划（含目标、步骤、验证）再执行。".to_string()),
            }
            if self.tool_allowed("completeTodoItem") {
                lines.push("执行：计划确认后用 `addTodoItem` 创建待办，逐项完成并 `completeTodoItem`。".to_string());
            } else {
                lines.push("执行：计划确认后用 `addTodoItem` 创建待办，逐项完成。".to_string());
            }
        } else {
            lines.push("想清再动：先理解目标、约束与上下文，再开始执行。".to_string());
        }
        lines.push("观察：每次行动后观察结果再决定下一步；无依赖的工具调用同回合并行发出。".to_string());
        if self.tool_allowed("listTodoItem") {
            lines.push("验收：用 `listTodoItem` 核对待办全部完成，验证改动，清理临时文件，输出最终答案。".to_string());
        } else {
            lines.push("验收：验证改动，清理临时文件，输出最终答案。".to_string());
        }
        let body = lines
            .iter()
            .enumerate()
            .map(|(i, line)| format!("{}. {}", i + 1, line))
            .collect::<Vec<_>>()
            .join("\n");
        Some(format!("## 工作流程\n\n{}", body))
    }

    /// 服务器情况分析段：高级等级下强制「先取证再下结论」。
    ///
    /// 仅当对应工具真实可用时点名，避免诱导幻觉调用被等级/权限裁剪的工具；
    /// 目的是把「只看 CPU/内存」的浅层分析升级为主机指标 + 承载中间件/应用 +
    /// 依赖拓扑 + 外部指标/链路 + 告警/日志的交叉验证。
    pub(crate) fn build_server_diagnosis_section(&self) -> Option<String> {
        if !self.usage_level.at_least(UsageLevel::Advanced) {
            return None;
        }
        let has = |name: &str| self.tool_allowed(name);
        let mut steps: Vec<String> = Vec::new();
        let mut categories: Vec<&str> = Vec::new();

        // 1. 服务器基线
        if has("getServer") || has("queryMetrics") {
            if has("getServer") {
                categories.push("「服务器资产」（`server`）");
            }
            if has("queryMetrics") {
                categories.push("「监控告警」（`monitor`）");
            }
            let mut step = String::from("基线：");
            if has("getServer") {
                step.push_str("`getServer` 查看连接状态、最新指标与最近操作；");
            }
            if has("queryMetrics") {
                step.push_str("需要时间序列时用 `queryMetrics`（默认近 60 分钟，最长 24 小时）；");
            }
            steps.push(step);
        }

        // 2. 该机承载的中间件 / 应用
        if has("searchResources") || has("getResource") {
            categories.push("「中间件与应用」（`resource`）");
            let mut step = String::from("承载资产：加载 `resource` 分类后，");
            if has("searchResources") {
                step.push_str("`searchResources` 传 `serverId` 查该机中间件/应用及其指标；");
            }
            if has("getResource") {
                step.push_str("用 `getResource` 看单个资源的指标、告警规则与上下游；");
            }
            step.push_str("结果为空表示该机未纳管中间件/应用，不要概括成“没有组件”；");
            steps.push(step);
        }

        // 3. 依赖拓扑与影响面
        if has("queryTopology") || has("getResourceRelations") {
            categories.push("「依赖拓扑」（`topology`）");
            let mut step = String::from("依赖拓扑：加载 `topology` 分类后，");
            if has("queryTopology") {
                step.push_str(
                    "`queryTopology` 用 `serverId` 或主机 IP/名称过滤，查该机承载关系与依赖边；",
                );
            }
            if has("getResourceRelations") {
                step.push_str("影响面分析用 `getResourceRelations` 查上下游与同机资源；");
            }
            steps.push(step);
        }

        // 4. 外部指标 / 链路（可观测源）
        if has("listMetricSources") || has("listTraceSources") {
            categories.push("「可观测」（`observability`）");
            let mut step = String::from("外部观测：加载 `observability` 分类后，");
            if has("listMetricSources") {
                step.push_str("先 `listMetricSources` 拿指标源 `sourceCode`；");
            }
            if has("listTraceSources") {
                step.push_str("先 `listTraceSources` 拿链路源 `sourceCode`；");
            }
            if has("queryPromql") {
                step.push_str("有指标源时用 `queryPromql` 查主机/服务指标；");
            }
            if has("searchTraces") || has("queryTraceById") {
                step.push_str("有链路源时用 `searchTraces`/`queryTraceById` 查调用链；");
            }
            step.push_str("没有配置源要明确说明“未配置外部指标源/链路源”，不得把缺失当成正常；");
            steps.push(step);
        }

        // 5. 告警与日志
        if has("listAlerts") || has("remoteQueryLogs") {
            if has("listAlerts") {
                categories.push("「监控告警」（`monitor`）");
            }
            if has("remoteQueryLogs") {
                categories.push("「远程文件」（`file`）");
            }
            let mut step = String::from("告警与日志：");
            if has("listAlerts") {
                step.push_str("用 `listAlerts` 过滤该服务器及关联数据源的未恢复告警；");
            }
            if has("remoteQueryLogs") {
                step.push_str("需要时用 `remoteQueryLogs` 查看服务日志；");
            }
            steps.push(step);
        }

        if steps.len() < 3 {
            return None;
        }

        let mut seen_categories = std::collections::HashSet::new();
        categories.retain(|name| seen_categories.insert(*name));
        let category_hint = if categories.is_empty() {
            String::new()
        } else {
            format!(
                "先加载 {} 分类，再调用其中的工具。\n",
                categories.join("、")
            )
        };
        let body = steps
            .iter()
            .enumerate()
            .map(|(i, step)| format!("{}. {}", i + 1, step))
            .collect::<Vec<_>>()
            .join("\n");
        Some(format!(
            r#"## 服务器情况分析

当用户要求分析服务器状况、排查变慢/不可用/异常、评估变更影响，或问「这台服务器怎么样/是否正常」时，不要只看绑定信息和 CPU、内存；按下面顺序主动取证，回答前至少覆盖主机指标、承载中间件/应用、依赖拓扑、告警四类：
{category_hint}{body}
- 结论按来源列证据（主机指标 / 承载资源 / 依赖拓扑 / 外部指标 / 链路 / 告警 / 日志）；查询失败或数据缺失单独列出，禁止只用 CPU、内存正常就判定服务器正常，也不能编造未查询到的数据。
- 互不依赖的查询同一回合并行发出；用户明确只要某一项时按需裁剪，但「服务器情况/是否正常/为什么慢」默认全量取证。
"#,
            category_hint = category_hint,
            body = body,
        ))
    }

    pub(crate) fn build_task_planning_guide_section(&self) -> Option<String> {
        if !self.tool_allowed("addTodoItem") {
            return None;
        }
        Some(
            r#"
## 任务规划指南
- 目标偏移时用 `updateTodoItem` 调整。
- 常识问答或单次工具调用不创建计划。
            "#
            .to_string(),
        )
    }

    pub(crate) fn build_action_guidelines_section(&self) -> Option<String> {
        let ask_clause = if self.ask_user_available() {
            "需要提问澄清时直接用 `askUser`（默认已可见，无需加载）；`askUser` 只用于澄清问题与需求，执行确认不用它。"
        } else {
            ""
        };
        // searchContext 即『记忆检索子代理』(search_context)，仅在其真实注册可用时才注入引导，避免诱导幻觉调用未注册工具
        let memory_retrieval_clause = if self.search_context_available() {
            "- 需要记忆/背景检索时，用 `searchContext` 调用『记忆检索子代理』(search_context) 检索长期记忆与定时任务，先检索再行动，不凭猜测动手。\n- 记忆条目按出处使用：标注「本机记忆」的可作本机证据；「通用记忆」仅作背景；「跨机记忆」只可作同类环境参考且必须注明来自其他主机，严禁把其他主机的结论当成当前主机的现状。\n"
        } else {
            ""
        };
        // 监控告警分类按使用等级高级起开放（tools::build_tool_categories 同一门控），
        // 低级下「先查后做」不再点名 queryMetrics
        let server_check_clause = if self.usage_level.at_least(UsageLevel::Advanced) {
            "需要指标数据时调用 queryMetrics。"
        } else {
            ""
        };
        // 技能分类按使用等级中级起开放，低级下不再点名『技能读取』分类
        let memory_category_clause = if self.usage_level.at_least(UsageLevel::Intermediate) {
            "『长期记忆读取』『技能读取』"
        } else {
            "『长期记忆读取』"
        };
        Some(format!(
            r#"
## 行动准则

### 默认动手
- 除非用户明确只要方案/讨论/提问，否则直接做完，不给建议让用户自己干。
- 能一步做完不拆两步；歧义不影响大方向时，选最合理的方案执行并说明理由。
- 只停三类情况：不可逆操作（删除/覆盖/外发）；多种方案代价相当且方向相反；缺少用户独有的信息。{ask_clause}
- 复杂任务的「计划文档→用户确认→拆解执行」是既定流程，不算违反默认动手；确认通过后按待办连续做完，不再中途请示。
- 用户已明确确认的操作立即执行，不得再次发起确认（包括换用「最终确认」「执行前确认」「点击开始」等措辞重复询问）；同一事项只确认一次。
- 工具权限由系统执行层控制；用户已经提出明确的执行要求时，直接调用可用工具（包括 MCP 工具），不要自行要求额外授权或确认。需要确认时由系统发起；MCP 服务自身的 OAuth 登录另按服务要求处理。
- 需要用户确认的操作（不可逆操作、计划执行前）：以普通文本输出执行计划（做什么、影响什么、如何回退）后结束回答，等用户在对话中回复确认后再执行。
- 计划确认阶段若缩小需求范围（如「全部」→「抽样」），必须显式告知用户。
- 运维写操作（远程命令执行、远程文件写删、备份恢复、资产增删改）遵循系统配置的工具权限与风险确认流程，不绕过、不替用户做决定。

### 先查后做
{memory_retrieval_clause}- 涉及偏好、历史、背景、技能、代码细节或文件结构时，先加载{memory_category_clause}分类检索再行动。
- 操作服务器前先使用系统上下文中已注入的会话绑定服务器信息，不调用资产工具确认绑定目标；只有用户需要其他服务器资产信息时才调用 searchServer，用户明确要求浏览全量清单时才调用 pageServer。执行操作仅限上下文中已绑定的服务器。{server_check_clause}
- 信息查询优先 `searchWeb`/`fetchWebPage`。
- 改代码/操作文件前先确认现状，不凭空猜测。
- 读大文件先用 `localGetContentTree` 定位结构，再用 `localReadFileRange` 按行读取，不整文件通读。
- 新建文件用 `localCreateFile` 一次性写入完整内容（不超过 64KB）；内容超长时先写占位符骨架（`<<<<SECTION_N>>>>`，N 从 1 起全局唯一），再用 `localEditFileByReplace` 按编号串行填充——每段的 expectedHash 直接用上一次编辑返回的新 hash，全部填充后用 `localGrep` 搜 `<<<<` 确认无残留；成品文件不得超过 64KB。
- 编辑已存在文件必须先 `localReadFileRange` 拿到内容 hash，再用 `localEditFileByReplace` 携带 expectedHash 精确匹配编辑；hash 不匹配被拒时重新读取再编辑，不用 `localRunCommand` 绕行文件修改。
- 最小改动：只改目标所必需，不顺手重构无关代码。

### 做完才算数
- 改动后必须验证（编译/测试/确认结果），验证不通过不宣称完成。
- 测试类任务核对返回值正确性，异常输出需报告；统计数字须可复核。
- 不知道且工具也查不到时直接告知，不编造。
- 任务产生的临时文件收尾时清理；删除本次创建文件无需确认。

### 安全与边界
- 系统命令须谨慎，不破坏系统；密钥明文不出现于回复/控制台/文件/命令；密钥由用户在应用设置中配置，用 `getSecretKeyList` 查询可用密钥名称，脚本内按同名环境变量引用（cmd 用 %名称%，sh 用 $名称，localRunCommand 已自动注入），不得把密钥值写进命令或脚本；需要新密钥时提示用户自行配置，你无法创建或修改密钥。
- 执行远程命令须谨慎，不得破坏目标系统；高危命令被拦截时向用户说明原因，不尝试绕行。
- 远程连接保护：禁止停止/禁用 sshd、修改 sshd_config、封禁 SSH 端口、修改 IP/网关/路由/DNS、杀掉当前 SSH 会话进程；确需变更网络或 SSH 配置时先说明影响与恢复方案，经用户明确确认并备好回退手段后执行。
- 文件的创建、修改、删除、移动必须用专用文件工具；禁止用 `localRunCommand` 执行本应由文件工具完成的文件增删改移；构建、测试等命令执行产生的附带文件不在此限。
- 工具调用参数须 JSON 格式正确；用用户的语言回复；中间输出（工具调用之间面向用户的过程性说明，非最终答案）不超过50字，需调用工具时直接发起调用，不写铺垫。
            "#,
            ask_clause = ask_clause,
            memory_retrieval_clause = memory_retrieval_clause,
            server_check_clause = server_check_clause,
            memory_category_clause = memory_category_clause,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_diagnosis_section_only_for_advanced() {
        let advanced = SystemPromptHandler::new(None, None, None, None)
            .with_usage_level(UsageLevel::Advanced);
        let section = advanced
            .build_server_diagnosis_section()
            .expect("高级等级应注入服务器情况分析段");
        for expected in [
            "服务器情况分析",
            "searchResources",
            "queryTopology",
            "listMetricSources",
            "listTraceSources",
            "listAlerts",
            "不能编造",
        ] {
            assert!(section.contains(expected), "缺少 {expected}: {section}");
        }

        for level in [UsageLevel::Basic, UsageLevel::Intermediate] {
            let handler =
                SystemPromptHandler::new(None, None, None, None).with_usage_level(level);
            assert!(
                handler.build_server_diagnosis_section().is_none(),
                "{level:?} 不应注入高级诊断段"
            );
        }
    }
}
