# axiom运维智能体 架构设计文档

> axiom运维智能体：自研 Linux 服务器运维智能体（桌面端）。用户以自然语言对话驱动 Linux 服务器运维，智能体自主完成「环境接入 → 全域扫描 → 隐患识别 → 故障定位 → 自动修复 → 生成报告」全流程。
> 相关分模块详细设计见 `docs/服务器运维智能体设计文档/`（12 篇）。

---

## 1. 概述

axiom运维智能体 是单内置「运维助手」智能体架构的 Tauri v2 桌面应用：Rust 原生后端 + Vue3 前端 webview，经 Tauri IPC 通信，不启动任何 HTTP 服务。应用只有一个内置智能体（身份由常量 `OPS_AGENT_ID = "default"` 表达）和一个默认工作空间。

核心能力：

- **服务器资产管理**：主机 CRUD、SSH 凭证管理、连接测试、分组与动态分组规则
- **对话式智能运维**：ReAct 智能体引擎驱动，自然语言 → 命令生成 → 五级风险判定 → 执行闸门 → SSH 执行 → 结果解读
- **自动化巡检扫描**：内置 158 条只读扫描规则（security / fault / anomaly / virus 四类），周期调度自动扫描，命中落库并联动智能体排查
- **指标监控与告警**：后台采集 CPU/内存/磁盘/网络/磁盘读写/延迟丢包，阈值 + 突增 + 服务基线对比三类告警，告警自动联动智能体定位修复
- **自动修复**：无人值守执行闸门 + 备份先行 + 修复验证闭环，全过程可逆、可审计
- **报告生成**：告警分析报告即时生成，日/周/月周期报表，支持导出 Markdown / Excel
- **数据库数据源运维**（扩展能力）：适配器模式接入 MySQL / MariaDB / PostgreSQL / SQLite / MSSQL / Redis，SQL 五级风险判定与人工确认、七大类指标采集
- **审计日志**：运维操作全链路落库 `ops_audit_log`（谁、何时、哪台机器、执行了什么、结果如何）

## 2. 部署形态

```
运维工作 PC（Windows/Linux）
└── axiom运维智能体 桌面端（Tauri 2 + Rust 后端 + Vue3 前端，单机运行）
    └── SSH（22 端口，密码/私钥认证）──> 被纳管 Linux 主机（可多台）
```

- 智能体运行环境为普通办公 PC，无需服务端部署；仅通过 SSH 标准 22 端口接入目标主机，对目标主机零侵入（不安装 agent、不改配置）。
- 所有对目标主机的操作均由智能体经 SSH 会话下发，全程无需人工登录目标主机终端。
- 数据全部本地化：唯一 SQLite 库 `data/axiom-agent.db`，凭证加密存储，不出本机。

## 3. 总体架构

```
┌────────────────────────────────────────────────────────────────┐
│ 前端（front/，Vue3 + Element Plus + Pinia + vue-router）         │
│  13 个路由页：仪表盘/服务器/数据源/对话/自动化/扫描/备份/审计/     │
│  趋势/报表/技能工具/图谱/设置                                     │
├────────────────────────────────────────────────────────────────┤
│ Tauri 命令层（234 个 IPC 命令，src-tauri/src/lib.rs）             │
│  chat / ops / ops_scan / ops_report / datasource / schedule /   │
│  skill / mcp / memory / backup / config 等 25 组                │
├────────────────────────────────────────────────────────────────┤
│ 业务层与后台引擎（src-tauri/src/commands/ + src-tauri/src/config/）│
│  ├─ OpsScanEngine        自动扫描引擎（规则库周期扫描→隐患落库）   │
│  ├─ OpsScanRules         内置扫描规则库（158 条，四类）            │
│  ├─ OpsMetricCollector   指标采集器（阈值/突增/服务基线告警）      │
│  ├─ OpsAlertAnalyzer     告警联动排查器（驱动智能体无人值守处置）  │
│  ├─ OpsPredictionEngine  趋势预测（线性回归 + 3σ）                │
│  ├─ OpsReportEngine / OpsAlertReportEngine  报表与告警分析报告    │
│  ├─ OpsCommandRiskJudge  命令五级风险判定                         │
│  ├─ SshConnectionPool    SSH 连接池（ssh2）                      │
│  └─ 备份管理 / 通知调度 / 定时任务引擎 / 数据源连接池               │
├────────────────────────────────────────────────────────────────┤
│ 运维智能体（crab-chatagent + crab-reactmodel ReAct 引擎）         │
│  场景提示词 soul.txt + 6 个运维工具分类（40 个工具）+ 通用工具分类  │
│  命令生成 → 五级风险判定 → 执行闸门 → SSH 执行 → 结果回传解读      │
├────────────────────────────────────────────────────────────────┤
│ 存储层（crab-storage）                                            │
│  SQLite（data/axiom-agent.db）+ sqlite-vec 向量 + libsimple 分词  │
│  39 张表 + FTS5/vec0 虚拟表；ops_audit_log 全链路审计             │
└────────────────────────────────────────────────────────────────┘
```

## 4. 工程结构（Cargo workspace）

根 `Cargo.toml` 定义 workspace，共 9 个成员，全部自研：

| crate | 路径 | 职责 |
|---|---|---|
| axiom-agent-desktop | `src-tauri/` | Tauri 应用主体：命令层、业务层、后台引擎、托盘、更新器 |
| crab-reactmodel | `crates/crab-reactmodel/` | **ReAct 循环引擎**：思考—行动—观察迭代、事件与协议 |
| crab-chatagent | `crates/crab-chatagent/` | 智能体框架：ChatAgent、工具分类构建、子智能体管理、系统提示词组装、定时任务引擎 |
| crab-chatmodel | `crates/crab-chatmodel/` | 聊天模型抽象与各厂商实现（OpenAI 兼容接口） |
| crab-embedding | `crates/crab-embedding/` | Embedding 抽象与厂商实现，供知识图谱/技能向量检索 |
| crab-storage | `crates/crab-storage/` | SQLite 存储：实体 + 40 个 mapper、DbPool、sqlite-vec/libsimple 扩展加载 |
| crab-mcp | `crates/crab-mcp/` | MCP 客户端运行时：stdio/http 连接管理、工具桥接 |
| crab-channels | `crates/crab-channels/` | 消息渠道运行时：企业微信/飞书/微信 |
| crab-skin | `crates/crab-skin/` | 皮肤管理：安装/激活/导入导出 |

关键依赖：Tauri 2.11、ssh2（SSH）、rusqlite（bundled SQLite）、rust_xlsxwriter（报表导出 Excel）、rustls/tokio-rustls。

## 5. 智能体引擎架构

### 5.1 ReAct 循环引擎（crab-reactmodel）

智能体决策核心为自研 ReAct（Reasoning + Acting）循环引擎：

```
用户指令/告警事件 → Thought（大模型推理）→ Action（工具调用）
      ↑                                      ↓
      └──────── Observation（执行结果回传）───┘
                     （迭代收敛，直至产出最终回答）
```

- 事件协议采用 AGUI 事件流，思考过程、工具调用、执行结果实时推送前端；
- 会话与事件全量持久化（`quest_info` / `event_record`），支持中断恢复与历史回放；
- 大模型经 OpenAI 兼容接口接入，可切换任意兼容厂商；模型不可用时命令生成回退本地规则引擎。

### 5.2 运维工具集（crab-chatagent）

工具按分类组织、按分类渐进式加载。运维专属 6 个分类共 40 个工具：

| 分类 | 工具数 | 代表工具 |
|---|---|---|
| 服务器资产 server | 7 | pageServer / searchServer / getServer / addServer / testServersConnection |
| 监控告警 monitor | 4 | queryMetrics / getClusterOverview / listAlerts / reportAlert |
| 远程执行 exec | 3 | remoteRunCommand / remoteGetExecOutput / remoteStopExec |
| 远程文件 file | 10 | remoteReadFile / remoteQueryLogs / remoteGrepFile / remoteEditFileByReplace / remoteRegexReplaceFile |
| 远程备份 backup | 3 | remoteListBackups / remoteRestoreBackup |
| 数据库数据源 database | 14 | listTables / querySlowSql / queryDeadlocks / execSql / killSession |

同会话另挂载通用分类：知识图谱读写、子智能体委派、技能检索、定时任务管理、本地文件/脚本、网络访问、MCP 服务器管理等。

crab-chatagent 侧工具只做参数校验与透传（不透传凭证明文），风险判定、确认流、备份、审计、事件推送全部在 src-tauri 侧 handler 内完成——**能力与安全策略解耦**。

### 5.3 子智能体委派

支持创建虚拟子智能体并行承担子任务（`callSubAgent` / `addVirtualSubAgent`），用于复杂故障的多路并行分析；子智能体的运维工具调用与主智能体同规则（白名单 + 风险判定 + 审计全覆盖），禁止嵌套委派。

### 5.4 后置子智能体维护链

ReAct 主循环之外，引擎在每个任务正常收尾后自动触发一条**后置子智能体维护链**（`crab-chatagent/src/agent/runtime.rs` 的 `trigger_post_maintenance`），异步执行、不阻塞主流程返回、失败仅记日志。链条按序串联三个专职子智能体，提示词独立维护于 `resources/ai/subAgent/`：

```
ReAct 主循环完成（任务收尾）
        │
        ▼ 异步触发（tokio::spawn，挂起态任务跳过，待续跑完成后正常收尾）
┌─────────────────┐     ┌─────────────────┐     ┌─────────────────┐
│ ① 长期记忆维护   │────>│ ② 本体论维护     │────>│ ③ 技能提炼       │
│ longMemoryMgr   │摘要 │ ontologyMaint.  │变更 │ skillRefiner    │
│ 提炼本轮对话的   │     │ 依据记忆变更摘要 │     │ 把可复用的排查/  │
│ 故障根因与处置   │     │ 更新知识图谱本体 │     │ 修复套路沉淀为   │
│ 经验入长期记忆   │     │ （无变更则跳过） │     │ 技能库条目       │
└─────────────────┘     └─────────────────┘     └─────────────────┘
        下一轮任务经 searchContext / 知识图谱检索直接复用上述沉淀
```

- **级联输入**：② 的输入是 ① 的变更摘要，命中「无变更」契约标记或执行失败时自动跳过后续环节，避免无效推理开销；
- **运行时检索子智能体**：除后置链外，`searchContext` 子智能体在任务进行中按需检索长期记忆与历史任务背景，为主智能体提供上下文；
- **价值闭环**：主智能体负责「干活」，后置子智能体负责「沉淀」——同类故障复发时根因与修复方案可直接检索复用，定位速度随使用持续提升。

### 5.5 场景提示词

运维场景提示词存于 `system_config.soulContent`（出厂默认 `resources/ai/ops/soul.txt`），含核心行为准则与**严厉禁止操作清单**：删库、删系统、删驱动、其他不可逆灾难级操作四类，无论用户是否要求一律拒绝并给出替代方案；数据库操作遵循只读优先、高危必确认准则。

## 6. 后端结构（src-tauri/src/）

```
src-tauri/src/
├── lib.rs            # 应用入口：日志、迁移、setup、234 个命令注册
├── constants.rs      # 单智能体/单工作空间常量
├── commands/         # Tauri 命令层（按功能分文件）
│   ├── ops/          #   运维核心：server / chat / backup 命令
│   ├── ops_scan.rs / ops_report.rs / ops_prediction.rs / ops_graph.rs
│   ├── datasource.rs #   数据库数据源管理（18 个命令）
│   └── chat/ config/ schedule/ skill/ mcp/ memory/ ...
└── config/           # 业务层与后台引擎
    ├── app_state.rs              # 依赖注入容器（全部 mapper + 引擎句柄）
    ├── handler_context/          # 智能体工具 handler 实现（ops_handlers/ 六组）
    ├── ssh_connection_pool.rs    # SSH 连接池（ssh2，spawn_blocking 隔离）
    ├── ops_command_risk_judge.rs # 命令五级风险判定
    ├── ops_confirm.rs            # 命令人工确认管理器
    ├── ops_scan_engine.rs        # 自动扫描引擎
    ├── ops_scan_rules.rs         # 内置扫描规则库（158 条）
    ├── ops_metric_collector.rs   # 指标采集器（后台循环）
    ├── ops_alert_analyzer.rs     # 告警联动排查器（后台循环）
    ├── ops_prediction_engine.rs  # 趋势预测
    ├── ops_report_engine.rs      # 日/周/月报生成
    ├── ops_alert_report.rs       # 告警分析报告引擎
    ├── credential_crypto.rs      # 凭证 AES-256-GCM 加解密
    └── notify/                   # 通知调度：desktop / webhook / email
```

## 7. 数据架构

- **唯一 SQLite 库** `data/axiom-agent.db`（rusqlite bundled），运维表以 `ops_` 前缀区分；加载 sqlite-vec 向量扩展与 libsimple 中文分词扩展。
- **基线迁移**：`migrations/V1_1_2_20260416__init.sql`（39 张表 + 4 张 FTS5/vec0 虚拟表 + 触发器），数据源模块 5 张表走幂等增量迁移。
- **核心运维表**：

| 表 | 用途 |
|---|---|
| `ops_server` | 服务器资产（凭证脱敏，对外接口置空） |
| `ops_metric` / `ops_metric_hourly` / `ops_metric_daily` | 指标明细与两级聚合 |
| `ops_alert` | 告警（含联动排查结论 `analysis`） |
| `ops_finding` | 扫描隐患（指纹去重，自动 resolved） |
| `ops_audit_log` | 全链路审计（operator / intent / command / risk / status / output / duration / confirmed_by） |
| `ops_report` / `ops_alert_report` | 报表与告警分析报告 |
| `ops_chat_session` | 运维会话（绑定服务器白名单） |
| `quest_info` / `event_record` | 智能体会话与事件持久化 |

- **文件备份区** `data/back/`：远程文件变更前自动备份，由 `FileBackupManager` 维护索引。
- **凭证安全**：数据源凭证 AES-256-GCM 加密存储，主密钥 32 字节随机生成写入 `{data_dir}/secret.key`（不落库）。

## 8. 安全架构

贯穿全部变更操作的多层防护：

1. **会话白名单**：会话绑定目标服务器/数据源 ID 列表，所有带目标 ID 的工具执行前强制校验，越权目标直接拒绝，不进入后续流程。
2. **五级风险判定**：`OpsCommandRiskJudge` 结合目标主机最近 10 条历史命令上下文，由 low 档模型输出「safe / low / medium / high / critical」等级 + 命令解释 + 影响说明；模型不可用回退保守 high 级。
3. **执行闸门**：阈值制确认——风险等级 ≥ 配置阈值需人工确认（5 分钟超时自动取消）；无人值守模式下确认等级固定 critical，critical 命令直接拒绝并写 blocked 审计。
4. **备份先行**：远程文件写/改/删/恢复前自动拉取原内容到本地备份区，备份失败中止操作；支持一键回滚（`remoteRestoreBackup`）。
5. **审计全覆盖**：所有远程执行与文件变更逐台写 `ops_audit_log`；数据源执行另写 `ops_sql_exec_record`；取消/超时写 blocked。
6. **参数注入防护**：路径/正则等参数服务端校验（禁 `;` `|` 反引号 `$()` 等），serverId 必须为库中资产。
7. **提示词底线**：四类灾难级操作提示词层一律拒绝，与风险判定形成双保险。
8. **登录通道保护**：对 SSH 服务的加固操作限定不影响既有登录通道（不变更 22 端口、不切断既有管理账号登录），变更前备份配置、变更后 `sshd -t` 校验。

## 9. 后台引擎联动

### 9.1 自动化流水线总览

指标采集、规则扫描、阈值告警、自动处置、报告生成五个环节由后台引擎群串成一条**全自动流水线**，全程无需人工介入：

```
┌────────────────────────── ① 数据采集层（后台循环） ──────────────────────────┐
│                                                                              │
│  OpsMetricCollector        OpsScanEngine                OpsPredictionEngine  │
│  （指标采集，默认 60s）      （规则扫描，默认 300s）        （趋势预测，每日）   │
│  ───────────────          ───────────────              ───────────────      │
│  CPU/内存/磁盘/网络/        158 条只读规则                线性回归 + 3σ        │
│  磁盘读写/延迟丢包/loadavg  security/fault/anomaly/      磁盘耗尽等容量预测     │
│  + systemd 服务与容器状态   virus 四类逐台并发扫描                            │
│        │                        │                            │               │
│        ▼                        ▼                            ▼               │
│  ┌───────────────┐      ┌───────────────┐          ┌───────────────┐        │
│  │ 阈值告警判定   │      │ 扫描命中判定   │          │ 越限预测判定   │        │
│  │ CPU 90 /      │      │ 输出非空即命中 │          │ 预测值穿越阈值 │        │
│  │ 内存 85 /     │      │ upsert        │          │ → 容量预警     │        │
│  │ 磁盘 85       │      │ ops_finding   │          │               │        │
│  │ 速率突增+300% │      │（指纹去重，    │          │               │        │
│  │ 服务基线对比  │      │ 复扫消失自动   │          │               │        │
│  │ 连续失败→失联 │      │ resolved）    │          │               │        │
│  └───────┬───────┘      └───────┬───────┘          └───────┬───────┘        │
└──────────┼──────────────────────┼──────────────────────────┼────────────────┘
           ▼                      ▼                          ▼
┌──────────────────── ② 告警汇聚（统一待处理队列） ───────────────────────────┐
│                                                                              │
│              ops_alert 表（analyze_status = 'pending'）                      │
│   ┌──────────────────┐  ┌──────────────────┐  ┌──────────────────┐           │
│   │ 阈值/突增/基线告警│  │ [自动扫描]聚合告警│  │   趋势预测告警    │           │
│   │ （单条即时写入）  │  │（单台本轮命中聚合 │  │  （预测结论写入） │           │
│   │                  │  │  为一条告警）     │  │                  │           │
│   └──────────────────┘  └──────────────────┘  └──────────────────┘           │
│                                                                              │
│              同时 → NotifyDispatcher 按路由分发（desktop/webhook/email）      │
└───────────────────────────────────┬──────────────────────────────────────────┘
                                    ▼
┌──────────────────── ③ 自动化处置（OpsAlertAnalyzer，每 5 分钟轮询） ─────────┐
│                                                                              │
│   取 pending 告警（串行，一条处置完再取下一条；防抖窗口 2 小时）               │
│        │                                                                     │
│        ▼                                                                     │
│   创建无人值守排查会话（operator='agent-auto'，白名单自动绑定告警所属服务器）  │
│        │                                                                     │
│        ▼                                                                     │
│   ┌──────────────── ReAct 智能体排查循环 ────────────────┐                   │
│   │ 思考 → 只读诊断（指标/日志/配置/进程）→ 观察 → 收敛根因 │                   │
│   └──────────────────────┬───────────────────────────────┘                   │
│                          ▼                                                   │
│   根因定位 → opsAlertAutoHandle=true 且风险 ≤ 执行闸门等级（缺省 high）？      │
│        │                                                                     │
│        ├─ 是 → 自动修复（备份先行 → SSH 执行 → 审计）→ 修复验证闭环           │
│        │       （复扫规则 / 复采指标 / 复核服务状态，确认故障消除）            │
│        │                                                                     │
│        └─ 否 → 不执行修复，输出根因 + 修复建议；critical 级命令直接拒绝       │
│                并写 blocked 审计                                              │
│                          │                                                   │
│                          ▼                                                   │
│   结论回写 ops_alert.analysis（analyze_status='done'），推送前端事件          │
└───────────────────────────────────┬──────────────────────────────────────────┘
                                    ▼
┌────────────────────────── ④ 报告生成 ───────────────────────────────────────┐
│                                                                              │
│  OpsAlertReportEngine                OpsReportEngine                         │
│  （告警分析报告，事件触发）            （周期报表，定时生成）                  │
│  ──────────────────                  ──────────────────                     │
│  每条告警排查成功（done）              日报 00:05 / 周报周一 00:10 /          │
│  即时生成一份报告，正文=               月报每月 1 日 00:15                    │
│  智能体最终回答（根因+处置）           概览/告警趋势/SLA/MTTR/                │
│  → ops_report(type='alert')           操作热力/健康排名                       │
│                                       → ops_report(type='daily/weekly/      │
│                                         monthly')                           │
│                          │                                                   │
│                          ▼                                                   │
│   前端报表中心展示 + 导出 Markdown / Excel ──→ 汇总为标准运维报告             │
│   （巡检概览 / 故障清单 / 根因分析 / 修复记录 / 修复建议）                    │
└──────────────────────────────────────────────────────────────────────────────┘
```

流程要点：

1. **双通道发现**：运行态隐患由指标采集器经「阈值 + 突增 + 服务基线」三重判定即时发现；配置态/潜伏态隐患由扫描引擎经 158 条规则周期发现；容量类隐患由预测引擎提前发现——三路告警统一汇入 `ops_alert` 待处理队列。
2. **告警即任务**：任何来源的告警落库即为 `pending`，由 OpsAlertAnalyzer 统一消费，处置路径唯一，避免多引擎各自为政。
3. **排查修复一体**：联动会话内一次完成「根因定位 → 自动修复 → 验证」，结论与证据（命令、输出、耗时）全量落审计。
4. **报告双引擎**：处置完成即产单条告警分析报告（事件触发、零延迟），周期报表按日/周/月聚合全局视图；两者数据同源自审计与告警表，保证报告结论真实可追溯。

### 9.2 引擎职责明细

| 引擎 | 职责 | 联动 |
|---|---|---|
| OpsMetricCollector | 60s 间隔采集；阈值告警（CPU 90/内存 85/磁盘 85，可配）；速率突增检测（滑动窗口基线 +300%）；服务/容器状态基线对比；连续 3 次失败判失联 | 新告警触发 OpsAlertAnalyzer |
| OpsAlertAnalyzer | 每 5 分钟轮询 pending 告警串行排查；无人值守驱动智能体「排查+修复」同会话完成 | 结论回写 `ops_alert.analysis`，成功后触发报告生成 |
| OpsScanEngine | 周期调度规则库扫描（默认 300s，可配），信号量并发 8 逐台扫描，只读命令分段合并为一次 SSH exec | 命中落 `ops_finding`，聚合为 `[自动扫描]` 告警进入联动排查 |
| OpsPredictionEngine | 每日全量预测（线性回归 + 3σ），磁盘耗尽等容量预警 | 预测结论写告警，走同一联动排查 |
| OpsReportEngine | 日报 00:05 / 周报周一 00:10 / 月报每月 1 日 00:15，幂等覆盖 | 落 `ops_report` 供报表页与导出 |
| OpsAlertReportEngine | 每条告警排查成功即生成一份分析报告（正文=智能体最终回答） | 落 `ops_report(type='alert')` |
| NotifyDispatcher | desktop / webhook / email 三渠道 | 告警按路由分发 |
| ScheduleEngine | 定时任务（定时巡检 task_type=2 驱动智能体巡检会话） | 巡检任务由智能体自主创建 |

## 10. 架构设计要点小结

- **零侵入纳管**：目标主机仅需开放 SSH，不装 agent；
- **能力与安全解耦**：工具层透传、安全策略集中在 handler 层统一实施；
- **全流程自闭环**：扫描 → 识别 → 定位 → 修复 → 验证 → 报告无需人工介入，人工仅做审阅与高层确认；
- **可逆可审计**：备份先行 + 全链路审计，任何变更可回放、可回滚；
- **本地优先**：数据不出本机，模型接口可替换，离线降级有兜底。
