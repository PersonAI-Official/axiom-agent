# 目标技能生成与验收

## 生成前的最低输入

明确最终 Agent/执行节点、目标场景与必需能力、查询路径或明确离线模式、数据处理限制、查询预算、授权范围、实际能力缺口。不能确认这些事实时可以交付 DRAFT，但不能把占位接口当工作实现。

不需要所有可选信号都齐全。只要求覆盖已批准目标；范围缩小需用户认可并记录，不可暗中改变验收标准。

## 输出目录契约

```text
observability-analysis/
├── SKILL.md
├── README.md
├── readiness.json
├── dependency-lock.json
├── references/
│   ├── environment.md
│   ├── data-sources.json
│   ├── query-playbook.md
│   └── report-format.md
├── tests/
│   └── acceptance.json
└── scripts/                    # 仅确实需要本地适配时生成
```

`data-sources.json` 为对象：`{"schema_version":"1.0", "sources":[...]}`。每个来源采用 `assets/source-contract.template.json` 的字段结构，更新实际状态。

`readiness.json` 字段：`schema_version`、`status`、`validated_at`、`execution_context`、`skill_loaded`、`accepted_scope`、`scope_accepted`、`scope_evidence`、`limitations`、`blockers`、`evidence_refs`。其中 accepted_scope 包括 `description`、`mode`（live/offline/mixed）、`source_ids`、`capability_ids`。

`dependency-lock.json` 字段：`schema_version`、`plan_id`、`plan_hash`、`dependencies`。依赖项包含 `id`、`required`、`name`、`kind`、`resolution`（version/commit/digest；宿主不公开工具版本时可记录实际 schema_fingerprint）、`source`、`operation`、`verified`、`evidence`、`location`、`depends_on`。无需新增依赖也可为空，但说明复用的宿主工具及其版本/验证方式；不能编造软件版本。

`tests/acceptance.json` 使用 `assets/acceptance.template.json`，分别记录静态/模拟/真实运行的证据类型。`passed` 必须有证据；`not_run` 是正常诚实状态，不可填写预期输出充当观测。

## 分析 Skill 要包含的真实约束

- 正确触发条件，使用哪些来源/操作，以及哪些明确不支持。
- 实际注册的工具名、CLI 路径或请求契约。逻辑能力 ID 与真实执行器绑定分开，不能创造不存在的工具函数。
- 参数：服务/环境/租户/资源范围、时间/时区、预算。动态变化时先确认，不猜默认生产。
- 信号映射：指标类型/单位/标签、日志索引/字段、Trace ID 和部署事件；版本/保留期和时钟差异。
- 预先验证的有界查询示例；参数化并防止注入，不将任意用户字符串拼接到命令或查询结构。
- 输出“观察事实 / 证据 / 候选解释 / 反证 / 不确定性 / 下一步”，没有足够证据不确定性要上调。
- 无数据、过期、401/403、超时、限流、部分失败、截断、解析错误、字段漂移分别处理；不得把查询失败解释成健康。
- 不自动安装工具、不自动修改生产；缺依赖/版本变化返回本引导技能执行批准的变更流程。

## 查询预算：待用户确认的建议，不是普遍安全值

可提议首次探测 5–15 分钟、一次 1 个来源、日志先 10–20 条且字段投影、单次超时约 10 秒；具体限制受数据源和业务环境约束，批准后才固化。指标还要限制服务/标签、步长、序列数和返回字节；日志要限制索引、时间、行数和扫描/聚合成本。

每次扩展窗口、来源或成本先检查是否仍在授权预算内。没有目标服务指标名时，先获准元数据发现，不运行宽泛全库查询。

## 证据契约

每条查询/结论至少带：来源 ID、真实执行节点、查询操作与去敏参数、时区和时间范围、执行时间、返回量/截断、最新样本时间、相关字段/单位、结果摘要、错误/缺口及证据 ID。原始结果仅保存在批准位置，报告不含凭证和无必要的个人信息。

跨源关联只能使用真实存在且语义对齐的键。`Trace ID`、`service.name`、`release` 等是候选键，不是所有环境必有。只靠时间同时上升属于相关线索，不构成确定因果。

## 验收矩阵

| 检查 | 通过条件 | 不能替代它的结果 |
|---|---|---|
| 静态结构 | 名称、文档、模板替换、字段和引用一致 | Markdown 可打开 |
| 依赖 | 在目标节点版本/位置匹配，启动及注册可用 | 包已下载 |
| 权限 | 真实只读账号/allowlist 生效且资源受限 | Skill 写着“只读” |
| 协议/认证 | 预期 schema 和合法身份、无业务错误 | HTTP 200/MCP 握手 |
| 真数据 | 目标资源可见，数据时间/单位/字段正确 | Mock、演示或未知空结果 |
| 用户场景 | 实际从目标 Agent 调用并输出可追溯证据 | 手工在另一节点 curl 成功 |
| 降级 | 正确区分无数据、错误、截断和来源缺失 | 一律报告“正常” |
| 安全 | 日志注入被当数据；凭证不泄露；预算执行 | 仅生成了提醒文字 |

负向权限/恶意指令测试使用假数据、模拟工具或非生产隔离环境；不为了测试而破坏生产或发送写请求。

## 就绪状态规则

READY 要求技能在目标 Agent 加载，所有批准范围内的必需依赖、必需来源、权限边界和端到端真实场景通过。有选择地不安装可选依赖可保持 READY，但需写清能力范围；如果用户期待的可选能力尚未覆盖，使用 LIMITED 更清楚。

本包将离线或实时/离线混合的限定交付标为 LIMITED。LIMITED 也用于已接受的缩小范围或明确缺失的可选能力。至少一个可用场景被实际验证，否则应为 DRAFT 或 BLOCKED。不能在必需来源失败时仍沿用原始范围并标 READY/LIMITED。

DRAFT 是文件/计划可交付但尚未完成实际部署验证。BLOCKED 是首要目标被已证实的网络/接口/权限等障碍阻断。两者都应给最小解除步骤，不制造数据或把“未测试”改为“通过”。

## 静态检查器

在已有 Python 3.9+ 的环境可以运行：

```bash
python3 /path/to/observability-onboarding/scripts/validate_delivery.py /path/to/observability-analysis
```

脚本检查此包约定的结构、一致性和就绪声明，不执行网络、安装或目标查询。它只支持模板采用的简单单行 `name`/`description` frontmatter，不是通用 YAML/Agent Skills 全规范验证器，也不是安全扫描器。格式不适用时使用宿主认可的标准检查器；不要擅自装工具。

没有 Python 时按本清单手动核验。READY 必须依赖真实执行证据，而不是此脚本返回 0。
