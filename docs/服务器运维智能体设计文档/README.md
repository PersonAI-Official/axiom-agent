# 服务器运维智能体设计文档

> 日期：2026-08-14（最近一次全量核对：2026-11-26）
> 状态：已实施。本套文档已按当前实际代码逐篇核对重写（数据库以 `migrations/` 下基线与 V1_1_3～V1_1_8 增量迁移为准、命令清单以 `src-tauri/src/lib.rs` 的 `generate_handler!` 为准、工具清单以 `crates/crab-chatagent/src/tools/mod.rs` 为准、路由以 `front/src/config/router/moudels/globalRouter.ts` 为准）。文中如"已建表未使用""内存态不落库"等均是与代码核对后的如实标注。

本项目为 Tauri v2 桌面应用，单内置"服务器运维智能体"架构：服务器资产管理（SSH 凭证，russh 连接池；支持客户端插件 plugin 方式经 gRPC 直连，见 02 §3.4.1）、数据库数据源管理（SQL 类连接：MySQL/MariaDB/PostgreSQL/SQLite/MSSQL/Doris/GreatDB 原生适配器 + OceanBase/达梦/人大金仓/Oracle JDBC 桥方言；连接池、凭证 AES-256-GCM 加密、SQL 五级风险判定与确认流、七大类指标采集与安全巡检）、中间件/应用资源管理（ops_resource 六表、内置 profile、协议/HTTP/SSH 只读采集、自动发现、依赖拓扑 Grafeo 图库，见 18 篇）、看板组件（AI 生成自包含 HTML、桌面固定窗口、http 桥，见 19 篇）、指标采集与阈值告警（联动智能体排查）、对话运维（命令生成 → 五级风险判定 → 阈值确认流 → SSH 执行，脚本执行确认等级按工具独立配置）、远程文件操作与备份（文件系统 FileBackupManager + backup-index.json）、技能库、全链路审计（ops_audit_log + ops_sql_exec_record）、指标聚合与趋势预测、日/周/月运维报表、规则库自动扫描与隐患管理（`OpsScanEngine` + `ops_finding`）、告警分析报告（`OpsAlertReportEngine`，每条告警排查成功即时生成一份，正文=智能体最终回答，一天可多份；服务器与数据源告警分 type='alert'/'db_alert' 存储展示）、通知渠道（desktop/webhook/email）、定时巡检、会话绑定服务器/数据源白名单。

本文档已按章节拆分为以下子文件：

| 子文档 | 内容 |
|--------|------|
| [01-概述与架构](01-概述与架构.md) | 单内置智能体 + 单默认工作空间架构定位、9 个 workspace crate 职责、303 个 Tauri 命令总览、48 张物理表 + 4 张 FTS5/vec0 虚拟表、9 分类 64 个运维工具、前端 20 路由页、启动流程 11 步、§8 与旧设计/理想形态的偏差汇总 |
| [02-数据库设计](02-数据库设计.md) | 迁移执行机制（基线 `V1_1_2_20260416__init.sql`，user_version=14，首启一次性执行；V1_1_3～V1_1_8 增量 + 数据源 5 表 + 资源 6 表 + 列补齐，幂等每次启动执行）、全部通用表与 31 张 `ops_*` 表逐表 DDL（含数据源 5 表、看板 `ops_widget`、资源 6 表、可观测 `ops_obs_source`）、FTS/vec 虚拟表与 10 个触发器、`system_config` 种子清单（26 个 `opsDb*` 键 id 71–99 + 8 个 `opsResource*` 键 + 看板/使用等级键）；如实标注 `ops_file_version`/`ops_file_snapshot` 已从基线删除（备份走文件系统）、`sub_agent` 表已删除 |
| [03-后端模块设计](03-后端模块设计.md) | SSH 连接池（TOFU/SFTP）、数据源适配器层与连接池（DatabaseAdapter 7 原生 + 4 JDBC 方言 + DatasourceConnectionPool；Redis 不注册）、中间件/应用采集与拓扑（指向 18 篇）、凭证 AES-256-GCM 加密（主密钥 secret.key 不落库）、SQL 风险判定与确认流（DbSqlRiskJudge / DbConfirmManager）、指标采集器（服务器 + 数据源 OpsDbMetricCollector 七大类指标）、告警分析器（含数据源 db_alert 分支）、五级风险判定 + 阈值确认流（确认等级按工具独立配置，`remoteRunCommand`/`localRunCommand`/`execSql` 取 `toolPermissions` per-tool `confirmLevel`，未配置回退全局阈值；critical 不硬拦截，如实标注）、远程/本地文件备份、定时巡检（task_type=2）、指标聚合（hourly 30 天/daily 1 年/明细 24h，数据源同构两级聚合）、预测引擎、报表引擎、通知分发（desktop/webhook/email，无 relay 渠道） |
| [04-运维智能体设计](04-运维智能体设计.md) | 系统提示词组装（soulContent 回填）、9 个运维工具分类 64 个工具逐一参数表（server 7/monitor 4/observability 10/resource 7/topology 4/exec 3/file 12/backup 3/database 14）、阈值制确认流与 `ops_command_*` / `ops_db_command_*` 事件、会话服务器与数据源双白名单（`ops_chat_session.server_ids` / `datasource_ids` → authorize_*）、ops_audit_log + ops_sql_exec_record 审计、子智能体（内存态）与运维安全机制的联动 |
| [05-Tauri命令与前端对接](05-Tauri命令与前端对接.md) | 303 个 Tauri 命令按注册顺序分 39 组（含行号，含 resource 组 24 个、widget 组 11 个、datasource 组 18 个）、前后端事件对照表（含 4 个 `ops_db_command_*` 事件）、前端 IPC 适配层与 ops store/页面结构（20 路由页、15 个设置面板）；如实标注"已注册但前端未调用"的命令组与前端死封装 |
| [07-皮肤管理功能设计](07-皮肤管理功能设计.md) | 皮肤包结构与校验（preview 双轨制）、crab-skin 生命周期（原子替换/install_lock/内置集合）、17 个 Tauri 命令、6 个 LLM 皮肤工具、`ai_generate_skin` 本地模型直连生成、前端皮肤引擎（5 个背景槽位）与热更新链路 |
| [08-系统配置功能设计](08-系统配置功能设计.md) | `system_config` 种子键清单与全部实际读取点、配置/智能体配置/密钥/工具权限/MCP/通知渠道命令、前端设置页 15 个面板（含使用等级、快捷键、渠道消息展示）；§11.7 如实记录 `update_system_config` 键覆盖不全等已知偏差 |
| [09-移动端接入设计](09-移动端接入设计.md) | **该功能已于 2026-08-14 移除**（relay 命令层、RelayRuntime、自动连接逻辑全部删除，`crab-serverapi` 仅保留授权/皮肤市场/语音/版本检查等 REST 用途）；正文保留为移除前实现的历史记录，仅供追溯 |
| [10-子智能体设计](10-子智能体设计.md) | 内存态注册表（不落库、无 sub_agent 表）、local/virtual 类型体系、4 个内置处理器（search_context/long_memory/ontology/skill_refiner）与后置维护链、委派机制（循环防护/挂起续跑/完成冒泡）、`recover_interrupted_delegations` 重启恢复、§13.15 已知偏差（graphWrite 白名单缺失等 5 项） |
| [11-知识图谱设计](11-知识图谱设计.md) | kg_entities/kg_entity_content/kg_relations + FTS/vec 触发器、5 个固定骨架节点（代码初始化非 SQL seed）、graphRead/graphWrite 各 7 个工具、双路召回 hybrid_rank（0.6 向量 + 0.4 BM25 + 强度加权）、命中强化、与运维流程的集成现状（告警/资产/审计均不回写图谱，如实标注）、前端自绘 SVG 力导向图谱弹窗 |
| [12-定时任务模块](12-定时任务模块.md) | 定时任务业务统一描述：自研 5 字段 cron 引擎（分钟级 tick、本地时区）、schedule_task 表（无启停/无执行历史）、task_type=2 定时巡检执行链路（超时/run_ops_agent_quest_full）、6 个 Agent 工具 + 6 个 Tauri 命令、前端自动化页面与 CronPicker、边界行为（不补跑/无并发控制/不重试/cron 不校验）与已知不一致点 |
| [13-使用等级功能设计](13-使用等级功能设计.md) | 系统配置页「使用等级」配置（basic/intermediate/advanced 三档递进，面向不同用户群体）：页面功能矩阵（20 路由页 × 等级，resource/topology 仅高级）、智能体工具分类矩阵（monitor 仅高级、schedule/技能/MCP 中级起）、后台引擎裁剪清单（指标采集全等级运行仅告警判定高级、告警/扫描/定时高级或中级）、`usageLevel` 配置键与生效时机、等级切换边界行为、实施落点清单 |
| [14-快捷键配置功能设计](14-快捷键配置功能设计.md) | 系统配置页的快捷键录入与保存、macOS Option 组合的物理键码识别、会话创建和菜单导航监听、使用等级与弹窗边界、默认绑定及验证场景 |
| [15-告警梯度设计](15-告警梯度设计.md) | **设计稿（未实施）**：现状"三档硬编码、单阈值即定级"的 18 条结构性问题取证（逐处 `file:line`）、12 个主流运维平台对标、四档 `p0~p3` 梯度模型与二维准入表、五类正交梯度机制（阈值带/持续时间/连续采样/基线偏离/缺失即告警/复合条件 + 恢复期与迟滞）、逐指标梯度矩阵与旧键→新键迁移（含默认行为变更清单 B1~B11）、去重与抑制/聚合/静默/维护窗口、分级路由与确认升级、与命令风险等级的解耦、`ops_alert_rule` 等 4 张新表与 `ops_alert` 新增列的 DDL 草案、梯度矩阵编辑器交互设计、迁移回填与灰度、20 条验收标准与 P0/P1/P2 分期 |
| [16-对话图表渲染设计](16-对话图表渲染设计.md) | 对话内 Mermaid 图表渲染：参考 Codex 客户端提取包（mermaid 11.16.0 + @mermaid-js/layout-elk 0.2.1），codex-flowchart ELK 布局（节点 padding 16/高度≥60/圆角 16、判断节点转圆角矩形+2 2 虚线、边标签 13px/600 且高度≥26、开放箭头）、Shadow DOM 布局测量隔离；宿主主题映射（真实底色合成、强调色→7 套 palette、深色 classDef 填色 22% 混合、皮肤切换订阅重渲染）；x-markdown-vue `codeXRender` 接入 MermaidBlock（懒加载、450ms 流式 debounce、缓存、错误卡、复制/下载/缩放/全屏）；`mermaid-elk` 独立按需 chunk 与已知限制、验证矩阵 |
| [17-告警梯度简化版实施方案](17-告警梯度简化版实施方案.md) | **可实施版（M1，约 10 人日）**：只做四件事——`ops_alert` 加 `severity` 四档列、每指标三档阈值（11 个新键，最低档=现状阈值故触发面不变）、四档各自配通知渠道（4 个新键）、告警页签改梯度表。核心不变量为"改造前后告警条数/对象/时间点逐条一致、只有等级标签变化"，因此不含确认期/恢复期/新表，可安全直接上线；含 DDL、判定规则、固定映射、前端表格形态、回填与 8 条验收标准 |
| [18-中间件与应用资源管理设计](18-中间件与应用资源管理设计.md) | 中间件/应用/工作负载资源模型（ops_resource 6 表，键值指标 + 独立告警规则 + 采集日志）、内置 profile 类型清单、协议/HTTP/SSH 只读采集口径与状态机、自动发现与自动纳管（服务基线、跳过清单）、依赖拓扑（Grafeo 图库、auto/k8s 边、启动对齐）、24 个 Tauri 命令、resource 7 + topology 4 个智能体工具、前端 /ops/resources 与 /ops/topology、8 个 opsResource* 配置键与 Redis 数据源迁入迁移 |
| [19-看板组件设计](19-看板组件设计.md) | AI 对话生成的自包含 HTML 看板组件：ops_widget 表与 pinned/always_on_top/窗口几何、看板页与编辑页、桌面固定窗口生命周期与启动恢复、widget_http_fetch http 桥（主机不限 + 请求头追加放行 + 密钥占位符 + 重定向剥凭据 + 回显脱敏）、11 个 Tauri 命令、5 个智能体工具、使用等级与已知边界 |
| [20-防止工具执行死循环设计](20-防止工具执行死循环设计.md) | ReAct 工具循环治理：重复调用检测（默认第 3 次提醒、第 5 次终止，相邻间隔窗口）、同一工具连续失败检测、`ignore_tools` / `restart_tools` 豁免与重置、迭代上限、工具批/委派/子智能体超时、用户取消、委派循环与深度防护、循环内压缩、`LoopDetectionConfig` 与 system_config 键及设置页面、测试与已知边界 |

> 历史说明：早期编号为 14 的病毒扫描设计稿未随代码保留；当前病毒扫描实现以 [03-后端模块设计](03-后端模块设计.md) 和 [13-使用等级功能设计](13-使用等级功能设计.md) 中的现状说明为准。编号 14 现用于快捷键配置设计。

## 2026-11-26 代码—文档一致性核对

以当前代码重新核对后修正的主要口径：

| 项 | 旧文档 | 当前代码（已按此更新） |
|----|--------|------------------------|
| Tauri 命令 | 234 个 / 31 组 | **303 个 / 39 组**（新增 resource 24、widget 11、person_ai 2、feedback 3、credits 4、notifications 2、plugin_client 2、external 1 等；移除 select_directory、ops_chat_confirm/cancel、本地 backup 组） |
| 物理表 | 39 张 + 4 虚拟 | **48 张 + 4 虚拟**；`ops_*` 共 31 张（基线 20 + 数据源 5 + 资源 6） |
| 运维工具 | 6 分类 36 个 | **9 分类 64 个**（server 7 / monitor 4 / observability 10 / resource 7 / topology 4 / exec 3 / file 12 / backup 3 / database 14） |
| 前端路由 | 13 个 | **20 个** `/ops` 路由页；设置页 12 个页签 |
| 数据源适配器 | 6 个（含 Redis） | **7 原生 + 4 JDBC 方言**；Redis 不注册、已迁入中间件资源模型（V1_1_8） |
| 迁移 | 基线 + 数据源增量 | 基线 + **V1_1_3～V1_1_8** + 数据源 5 表 + 资源 6 表 + 列补齐/空间回收 |
| 缺失文档 | —— | 新增 [18 中间件与应用资源管理](18-中间件与应用资源管理设计.md)、[19 看板组件](19-看板组件设计.md) |

核对中确认、**尚未修正的代码侧不一致**（已写入各篇“已知缺口”，供后续治理）：

- `ops_resource_test` 函数注释写“不落库”，实际调用 `collect_one` 落指标/日志/状态/告警（18 §18.11-9）。
- 看板 `pinned` 没有置 1 的页面调用路径（19 §19.10-1）。
- 资源/规则级 `notify_channel_ids` 入库但派发不读取（18 §18.11-3）。
- `opsResourceAggregateHourlyIntervalSec` / `opsResourceAggregateDailyIntervalSec` 有种子无读取点（18 §18.11-4）。
