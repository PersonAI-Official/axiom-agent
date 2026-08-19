# 服务器运维智能体设计文档

> 日期：2026-08-14
> 状态：已实施。本套文档已按当前实际代码逐篇核对重写（数据库以 `migrations/V1_1_2_20260416__init.sql` 为准、命令清单以 `src-tauri/src/lib.rs` 的 `generate_handler!` 为准、工具清单以 `crates/crab-chatagent/src/tools/mod.rs` 为准）。文中如"已建表未使用""内存态不落库"等均是与代码核对后的如实标注。

本项目为 Tauri v2 桌面应用，单内置"服务器运维智能体"架构：服务器资产管理（SSH 凭证，ssh2 连接池）、指标采集与阈值告警（联动智能体排查）、对话运维（命令生成 → 五级风险判定 → 阈值确认流 → SSH 执行，脚本执行确认等级按工具独立配置）、远程文件操作与备份（文件系统 FileBackupManager + backup-index.json）、技能库、全链路审计（ops_audit_log）、指标聚合与趋势预测、日/周/月运维报表、规则库自动扫描与隐患管理（`OpsScanEngine` + `ops_finding`）、告警分析报告（`OpsAlertReportEngine`，每条告警排查成功即时生成一份，正文=智能体最终回答，一天可多份）、通知渠道（desktop/webhook/email）、定时巡检、会话绑定服务器白名单。

本文档已按章节拆分为以下子文件：

| 子文档 | 内容 |
|--------|------|
| [01-概述与架构](01-概述与架构.md) | 单内置智能体 + 单默认工作空间架构定位、9 个 workspace crate 职责、214 个 Tauri 命令总览、34 张物理表 + 4 张 FTS5/vec0 虚拟表、5 分类 24 个运维工具、前端 12 路由页、启动流程 10 步、§8 与旧设计/理想形态的偏差汇总 |
| [02-数据库设计](02-数据库设计.md) | 唯一合并基线迁移 `V1_1_2_20260416__init.sql`（user_version=14，首启一次性执行）、全部通用表与 17 张 `ops_*` 表逐表 DDL、FTS/vec 虚拟表与 10 个触发器、`system_config` 种子清单；如实标注 `ops_file_version`/`ops_file_snapshot` 已从基线删除（备份走文件系统）、`sub_agent` 表已删除 |
| [03-后端模块设计](03-后端模块设计.md) | SSH 连接池（TOFU/SFTP）、指标采集器、告警分析器、五级风险判定 + 阈值确认流（确认等级按工具独立配置，`execCommand`/`runCommand` 取 `toolPermissions` per-tool `confirmLevel`，未配置回退全局 `opsScriptConfirmLevel`；critical 不硬拦截，如实标注）、远程/本地文件备份、定时巡检（task_type=2）、指标聚合（hourly 30 天/daily 1 年/明细 24h）、预测引擎、报表引擎、通知分发（desktop/webhook/email，无 relay 渠道） |
| [04-运维智能体设计](04-运维智能体设计.md) | 系统提示词组装（soulContent 回填）、5 个运维工具分类 24 个工具逐一参数表（server 6/monitor 4/exec 3/file 8/backup 3）、阈值制确认流与 `ops_command_*` 事件（实际推送 4 个）、会话服务器白名单（`ops_chat_session.server_ids` → `authorize_server_ids`）、ops_audit_log 审计、子智能体（内存态）与运维安全机制的联动 |
| [05-Tauri命令与前端对接](05-Tauri命令与前端对接.md) | 214 个 Tauri 命令按注册顺序分 30 组（含行号）、14 个前后端事件对照表、前端 IPC 适配层与 ops store/页面结构；如实标注"已注册但前端未调用"的命令组与前端死封装 |
| [07-皮肤管理功能设计](07-皮肤管理功能设计.md) | 皮肤包结构与校验（preview 双轨制）、crab-skin 生命周期（原子替换/install_lock/内置集合）、17 个 Tauri 命令、6 个 LLM 皮肤工具、`ai_generate_skin` 本地模型直连生成、前端皮肤引擎（5 个背景槽位）与热更新链路 |
| [08-系统配置功能设计](08-系统配置功能设计.md) | `system_config` 种子键清单与全部实际读取点、配置/智能体配置/密钥/工具权限/MCP/通知渠道命令、前端设置页 10 个面板；§11.7 如实记录 `update_system_config` 键覆盖不全等 6 处已知偏差 |
| [09-移动端接入设计](09-移动端接入设计.md) | **该功能已于 2026-08-14 移除**（relay 命令层、RelayRuntime、自动连接逻辑全部删除，`crab-serverapi` 仅保留授权/皮肤市场/语音/版本检查等 REST 用途）；正文保留为移除前实现的历史记录，仅供追溯 |
| [10-子智能体设计](10-子智能体设计.md) | 内存态注册表（不落库、无 sub_agent 表）、local/virtual 类型体系、4 个内置处理器（search_context/long_memory/ontology/skill_refiner）与后置维护链、委派机制（循环防护/挂起续跑/完成冒泡）、`recover_interrupted_delegations` 重启恢复、§13.15 已知偏差（graphWrite 白名单缺失等 5 项） |
| [11-知识图谱设计](11-知识图谱设计.md) | kg_entities/kg_entity_content/kg_relations + FTS/vec 触发器、5 个固定骨架节点（代码初始化非 SQL seed）、graphRead/graphWrite 各 7 个工具、双路召回 hybrid_rank（0.6 向量 + 0.4 BM25 + 强度加权）、命中强化、与运维流程的集成现状（告警/资产/审计均不回写图谱，如实标注）、前端自绘 SVG 力导向图谱弹窗 |
| [12-定时任务模块](12-定时任务模块.md) | 定时任务业务统一描述：自研 5 字段 cron 引擎（分钟级 tick、本地时区）、schedule_task 表（无启停/无执行历史）、task_type=2 定时巡检执行链路（超时/run_ops_agent_quest）、6 个 Agent 工具 + 6 个 Tauri 命令、前端自动化页面与 CronPicker、边界行为（不补跑/无并发控制/不重试/cron 不校验）与已知不一致点 |
| [13-数据库安全管理设计](13-数据库安全管理设计.md) | **改造方案设计**（非现状文档）：数据源连接管理新增需求——5 张新表（ops_datasource / ops_sql_exec_record / ops_datasource_metric + 小时/日聚合）、后端 datasource 命令组 + 连接池 + SQL 风险判定与确认流 + **数据源指标采集器（OpsDbMetricCollector：连接数/SQL 执行线程/QPS/慢查询，阈值告警 + 两级聚合）**、凭证 AES-GCM 加密方案（含现有 ops_server.credential / secret_key 明文存证的升级建议）、前端数据源页面 + SQL 控制台 + 指标趋势、**智能体新增 database 工具分类（12 工具：数据源 CRUD/测试、execSql、表结构与会话/死锁/慢 SQL 排查、killSession、setMaxConnections，含 handler trait + 写工具确认流/审计 + 会话数据源白名单）**，按阶段 A-E 拆分实施清单 |
| 病毒扫描（原 14 号设计稿未随代码保留） | **已落地**：规则库自动扫描的 `virus` 类别——仅指纹/特征检测（不依赖外部杀毒引擎），13 条规则（`ops_scan_rules.rs`，10 轻：已知恶意进程/内核模块指纹、系统目录与动态库新增非包管理二进制、隐藏命名可执行文件、持久化点位与 /etc 新增、memfd 内存马、服务名与路径不符、临时目录外连；3 重：全盘 SUID 新增 / 用户可写目录特征 / ELF 加壳）；指纹名单存于「系统配置-运维配置-病毒特征库」可编辑（`opsVirusProcFp`/`opsVirusLkmFp`/`opsVirusFilePattern`，引擎执行前替换 `@@VIRUS_*@@` 占位符，空值回退内置默认常量 `DEFAULT_VIRUS_*`），无种子行、旧库升级自动走默认名单 |
