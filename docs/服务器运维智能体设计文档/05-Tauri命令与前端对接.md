# 05. Tauri 命令清单与前端对接

> 上级文档：[服务器运维模式实施方案](README.md)

## 6. Tauri 命令清单

命令统一 `Res<T>` 响应包装（`{code, msg, data}`），命名 snake_case，在 `src-tauri/src/lib.rs:2280-2623` 的 `generate_handler!` 宏中注册，**共 303 个命令**。按注册顺序分组如下（行号均为 `src-tauri/src/lib.rs` 中的注册位置；题目里的「个」均指注册项数）。

### 6.1 基础命令（2 个，lib.rs:2282-2283）

| 命令 | 说明 |
|------|------|
| `write_app_log` / `read_desktop_log` | 应用日志写入 / 桌面日志读取（前端日志上报与「关于」页日志查看） |

> 旧版的 `select_directory` 已不在注册表（目录选择改由 dialog 插件承担）。

### 6.2 通用对话（12 个，commands/chat.rs + commands/chat/，lib.rs:2285-2296）

| 命令 | 说明 |
|------|------|
| `stream_chat_agui` | 通用对话流（AGUI 事件流回推） |
| `get_chat_history` / `get_chat_history_event` | 历史消息 / 历史事件查询 |
| `clear_short_memory` / `delete_chat_messages` / `start_new_session` | 短期记忆清理 / 消息删除 / 新会话 |
| `stop_answering` | 停止回答 |
| `answer_ask_user` / `confirm_tool_executions` | AskUser 应答 / 工具执行确认（同批决策整合提交；确认后的统一执行在后台 resume 路径完成，混合批次按「全部回答且决策完毕才续跑」门控） |
| `get_console_output` / `stop_command` | 控制台输出补拉 / 停止命令 |
| `get_answering_status` | 回答状态查询 |

> 这组是通用对话通道；运维模式的对话走 `ops_chat_send`（6.18）。前端未调用本组，属已注册保留能力。

### 6.3 系统配置（12 个，commands/config.rs，lib.rs:2298-2309）

| 命令 | 说明 |
|------|------|
| `get_initialized_status` | 对话模型 + 嵌入模型是否已配置（嵌入按来源判定：远程随网关授权，自定义按地址与模型编码） |
| `get_system_id` | 系统唯一标识 |
| `update_system_config` | 逐项 upsert（通用写入口，键覆盖范围见 08 篇 §11.7） |
| `get_config_list` | 全量列出配置，敏感值掩码 |
| `update_model_config` / `update_embedding_config` | 模型 / 嵌入模型专用写入口（含自定义模型列表、来源 `embeddingVendor`、自定义地址与密钥） |
| `test_local_model` / `check_env_keys` | 本地模型连通性测试 / 环境变量 Key 检查 |
| `get_chat_models` / `get_embedding_vendors` / `get_embedding_models` | 对话可选模型 / 嵌入厂商 / 远程启用中的嵌入模型列表（`GET /api/v1/multimedia/models?media_type=6`）；远程模型项携带 `providerCode`（服务端 `provider_code`），供前端拼厂商限定编码 |
| `test_embedding_config` | 嵌入模型连通性测试（返回向量即成功，并校验维度与向量表一致） |

### 6.4 记忆图谱（2 个，commands/memory.rs，lib.rs:2311-2312）

| 命令 | 说明 |
|------|------|
| `get_memory_graph_node_detail` / `get_memory_graph_all` | 全局记忆图谱节点详情 / 全图 |

> 前端未调用；运维侧图谱页使用 `ops_kg_graph` / `ops_kg_node_detail`（6.23）。

### 6.5 智能体配置（22 个，commands/agent_config.rs，lib.rs:2314-2336）

| 命令 | 说明 |
|------|------|
| `get_agent_initialized_status` / `set_agent_initialized` | 运维助手初始化状态 |
| `update_workspace_config` / `get_workspace_config` | 工作空间路径 |
| `get_agent_api_key` / `update_agent_api_key` | 智能体 API Key 读写（前端未调用） |
| `get_agent_soul_content` / `update_agent_soul_content` | 灵魂内容（`soulContent`） |
| `get_wecom_config` / `update_wecom_config` | 企业微信渠道配置 |
| `get_feishu_config` / `update_feishu_config` | 飞书渠道配置 |
| `get_weixin_config` / `update_weixin_config` | 微信渠道配置（读取回传 `clientRunning` / `runtimeError` / `sessionExpired`；敏感字段置空；保存后热重启渠道） |
| `get_channel_display_config` / `update_channel_display_config` | 渠道通用「消息展示」（`channelDisplayConfig`，`Option<bool>` 缺字段不覆盖；每条入站实时读取，默认关闭） |
| `get_tool_categories` / `get_tool_permissions` / `update_tool_permissions` | 工具分类与工具权限读写 |
| `start_weixin_qr_login` / `get_weixin_qr_login_status` / `get_weixin_qr_login_image` | 微信扫码登录（status 轮询到 success 即落 `enabled=true` 并启动渠道；`get_weixin_qr_login_image` 前端未调用） |

### 6.6 技能管理（7 个，commands/skill.rs，lib.rs:2338-2344）

| 命令 | 说明 |
|------|------|
| `get_skill_by_id` / `list_skills` / `page_skills` | 技能详情（正文 + 资源清单）/ 全量 / 分页 |
| `delete_skill` | 删除技能及其资源 |
| `search_remote_skills` / `install_remote_skill` | 远程技能市场搜索 / 安装（需 Person-AI 可用） |
| `import_local_skill` | 从本地目录导入技能 |

> `create_skill` / `update_skill` / `update_skill_content` 在后端不存在，前端 `api/moudels/skill.ts` 仍有 3 个死封装（调用会报「命令未注册」）。

### 6.7 MCP Server 管理（13 个，commands/mcp.rs，lib.rs:2346-2358）

| 命令 | 说明 |
|------|------|
| `list_mcp_servers` / `add_mcp_server` / `update_mcp_server` / `delete_mcp_server` / `set_mcp_server_enabled` | MCP 服务器 CRUD 与启停 |
| `test_mcp_connection` / `refresh_mcp_server` | 连接测试 / 工具刷新 |
| `authorize_mcp_server` / `cancel_mcp_authorize` | OAuth 授权 / 取消授权 |
| `list_mcp_server_tools` / `get_mcp_runtime_status` | 工具清单 / 运行时状态 |
| `install_mcp_npm` / `install_mcp_uv` | 安装 npm / uv 运行环境 |

### 6.8 定时任务（6 个，commands/schedule.rs，lib.rs:2360-2365）

| 命令 | 说明 |
|------|------|
| `get_schedule_task_by_id` / `list_schedule_tasks` / `page_schedule_tasks` | 详情 / 列表 / 分页 |
| `create_schedule_task` / `update_schedule_task` / `delete_schedule_task` | 任务 CRUD（巡检任务为 `task_type=2`） |

### 6.9 工作空间 + Quest（7 个，commands/workspace.rs，lib.rs:2367-2373）

| 命令 | 说明 |
|------|------|
| `get_workspace_tree` / `get_workspace_quests` / `search_quests` | 工作空间树 / Quest 列表 / 搜索 |
| `create_quest` / `delete_quest` | Quest 创建 / 删除 |
| `update_quest_model` | 更新会话使用的模型 |
| `list_workspace_files` | 工作空间文件列表 |

> 前端未调用；运维会话侧栏的 Quest 列表由 `ops_chat_session_*` 驱动。

### 6.10 记忆管理（3 个，commands/memory.rs，lib.rs:2375-2377）

| 命令 | 说明 |
|------|------|
| `list_raw_memories` / `list_short_term_memories` | 原始记忆 / 短期记忆列表 |
| `backfill_fts_content` | FTS 内容回填 |

> 前端未调用（维护入口）。

### 6.11 待办事项（6 个，commands/todo_item.rs，lib.rs:2379-2384）

| 命令 | 说明 |
|------|------|
| `add_todo_item` / `update_todo_item` / `delete_todo_item` / `get_todo_item_by_id` / `list_todo_items` / `page_todo_items` | 待办 CRUD 与分页 |

### 6.12 密钥管理（5 个，commands/secret_key.rs，lib.rs:2386-2390）

| 命令 | 说明 |
|------|------|
| `add_secret_key` / `update_secret_key_basic` / `update_secret_key_content` / `delete_secret_key` / `list_secret_keys` | 密钥 CRUD（设置页「密钥配置」；看板/网络工具的占位符来源） |

### 6.13 文件操作（6 个，commands/file.rs，lib.rs:2392-2397）

| 命令 | 说明 |
|------|------|
| `upload_and_read_file` / `get_file_content` / `update_file_content` | 上传读取 / 内容读 / 内容写 |
| `save_file_to` / `save_text_to_path` / `save_binary_to_path` | 另存为 / 文本落盘 / 二进制落盘 |

> 前端未直接调用（对话附件与导出走工具/内部路径）。

### 6.14 服务器资产与 SSH（7 个，commands/ops/server_commands.rs，lib.rs:2399-2405）

| 命令 | 说明 |
|------|------|
| `ops_server_list` / `ops_server_add` / `ops_server_update` / `ops_server_delete` | 资产 CRUD（凭证存 `ops_server.credential`，对外脱敏） |
| `ops_server_export` / `ops_server_import` | 资产导出 / 导入 |
| `ops_server_test_connection` | SSH 连接测试（新增/编辑时） |

### 6.15 指标采集与告警（9 个，commands/ops/server_commands.rs，lib.rs:2407-2411、2447-2451）

| 命令 | 说明 |
|------|------|
| `ops_server_refresh` | 手动触发单台/全部指标刷新 |
| `ops_metric_series` / `ops_metric_latest` / `ops_overview_trends` | 仪表盘监控序列 / 全部最新采样 / 总览趋势 |
| `ops_alert_list` / `ops_alert_stats` / `ops_alert_retry_analysis` | 告警列表（未恢复优先）/ 统计 / 重新触发 AI 排查 |
| `ops_service_list` / `ops_service_set_probe_url` | 服务/容器状态基线 / 设置 URL 探测地址（`opsUrlProbeEnabled` 控制是否周期探测） |

### 6.16 中间件与应用资源（24 个，commands/ops/resource_commands.rs，lib.rs:2413-2436）

| 命令 | 说明 |
|------|------|
| `ops_resource_profiles` | 全部内置类型 profile（指标定义 / 单位 / 建议阈值 / 采集口径） |
| `ops_resource_list` / `ops_resource_summary` / `ops_resource_get` | 资源列表（筛选 + 诊断指标 + 趋势微图）/ 概览统计 / 详情 |
| `ops_resource_topology` | 全局依赖拓扑（服务器 → 应用/负载 → 中间件；图库不可用时返回降级原因） |
| `ops_resource_create` / `ops_resource_update` | 新增 / 更新（`credential` 缺省不变更，`clear_credential=true` 显式清空） |
| `ops_resource_delete` / `ops_resource_set_enabled` | 删除（级联规则/指标/日志/告警/图节点）/ 启停 |
| `ops_resource_test` / `ops_resource_probe_draft` | 立即检测（真实采集一次**并落指标/日志/状态/告警**；函数注释仍写「不落库」，与实现不符，以本行为准）/ 表单未保存配置的探活（只采样、不落库） |
| `ops_resource_discover` / `ops_resource_import` | 从服务基线发现候选 / 批量导入 |
| `ops_resource_metric_trend` | 指标趋势（明细/小时/日按时间范围自动切换） |
| `ops_resource_rules` / `ops_resource_rule_update` / `ops_resource_rule_reset` | 告警规则列表 / 改单条 / 重置为 profile 建议值 |
| `ops_resource_collect_logs` / `ops_resource_alerts` | 采集日志 / 未恢复告警 |
| `ops_resource_chat_context` | 组装「排查会话」上下文（资源 + 主机 + 指标 + 规则 + 日志 + 告警） |
| `ops_resource_dependency_add` / `ops_resource_dependency_remove` | 人工登记 / 删除依赖边（manual） |
| `ops_resource_collect_all` / `ops_server_resources` | 手动全量采集 / 服务器详情的「承载资源」页签 |

### 6.17 可观测源与查询（11 个，commands/ops/obs_source_commands.rs / server_commands.rs，lib.rs:2411、2437-2446）

| 命令 | 说明 |
|------|------|
| `ops_obs_source_list` / `ops_obs_source_save` / `ops_obs_source_delete` | 指标源/链路源清单、保存、删除（token 只回 `hasToken`，不回明文） |
| `ops_obs_source_test` / `ops_obs_source_test_batch` | 单源 / 批量连通性测试 |
| `ops_metric_query` / `ops_metric_probe` / `ops_metric_tags` / `ops_metric_tags_refresh` | PromQL 查询 / 原始探测 / 标签发现（缓存）/ 刷新标签缓存 |
| `ops_trace_search` / `ops_trace_services` | Jaeger 链路检索 / 服务清单 |

### 6.18 运维助手与对话（15 个，commands/ops/chat_commands.rs，lib.rs:2453-2467）

| 命令 | 说明 |
|------|------|
| `ops_agent_ensure` | 确保运维助手已初始化（幂等回填 soulContent / workspacePath） |
| `ops_chat_session_list` / `ops_chat_session_create` / `ops_chat_session_delete` | 会话管理（create 支持 `datasourceIds` 绑定数据源白名单） |
| `ops_chat_session_archive` / `ops_chat_session_rename` | 归档 / 重命名（同步 `quest_info.name`） |
| `ops_chat_session_bind_servers` | 绑定目标服务器（可选同步数据源白名单，传 None 不变更既有绑定） |
| `ops_chat_session_search` / `ops_chat_session_export` | 会话搜索 / 导出 |
| `ops_chat_history` / `ops_sub_agent_history` | 历史消息 / 子智能体执行历史（分页） |
| `ops_chat_send` | 发送消息（驱动运维智能体，`agui-event` 流式回推） |
| `ops_chat_stop` | 停止当前会话执行 |
| `ops_get_exec_output` / `ops_stop_exec` | 后台命令输出/退出码补拉 / 停止后台命令 |

> `ops_chat_send` / `update_quest_model` 的 `modelCode`：远程模型由前端拼成 `provider_code/model_code`（取 `get_chat_models` 的 `providerCode`），服务端据此精确路由跨厂商同编码模型；本地模型为裸编码。落库的会话偏好同口径，消息队列/无状态恢复路径直接回放。

> `ops_chat_confirm` / `ops_chat_cancel` 已从后端移除；命令/SQL 确认分别复用通用对话的 `answer_ask_user` / `confirm_tool_executions`（6.2）与数据源 `datasource_sql_confirm` / `datasource_sql_cancel`（6.27）。

### 6.19 审计 / 远程备份 / 网关状态（5 个，commands/ops/，lib.rs:2469-2473）

| 命令 | 说明 |
|------|------|
| `ops_audit_list` | 审计多条件分页查询 |
| `ops_backup_list` / `ops_backup_content` / `ops_backup_restore` | 远程备份列表 / 版本内容 / 恢复（索引在 `backup-index.json`，非数据库） |
| `ops_gateway_status` | 网关状态卡（在线数/总数 + 最近采样时间） |

### 6.20 通知渠道（9 个，commands/ops_notify.rs，lib.rs:2475-2483）

| 命令 | 说明 |
|------|------|
| `ops_notify_channel_list` / `ops_notify_channel_create` / `ops_notify_channel_update` / `ops_notify_channel_delete` | 渠道 CRUD（`channel_type` 仅 desktop/webhook/email） |
| `ops_notify_channel_set_enabled` / `ops_notify_channel_test` | 启停 / 测试发送 |
| `ops_notify_log_list` / `ops_notify_log_by_alert` | 通知日志（前端未调用） |
| `ops_server_update_notify_channels` | 服务器绑定通知渠道 |

### 6.21 快捷操作（5 个，commands/ops_quick_action.rs，lib.rs:2485-2489）

| 命令 | 说明 |
|------|------|
| `ops_quick_action_list` / `ops_quick_action_save` / `ops_quick_action_delete` | 快捷指令模板 CRUD |
| `ops_quick_action_run` / `ops_quick_diagnose` | 执行快捷指令 / 一键诊断 |

### 6.22 服务器分组（8 个，commands/ops_server_group.rs，lib.rs:2491-2498）

| 命令 | 说明 |
|------|------|
| `ops_group_tree` / `ops_group_save` / `ops_group_delete` | 分组树 CRUD |
| `ops_server_move_group` | 移动分组 |
| `ops_dynamic_rule_list` / `ops_dynamic_rule_save` / `ops_dynamic_rule_delete` / `ops_dynamic_rule_refresh` | 动态分组规则 CRUD / 立即刷新 |

### 6.23 运维知识图谱（2 个，commands/ops_graph.rs，lib.rs:2500-2501）

| 命令 | 说明 |
|------|------|
| `ops_kg_graph` / `ops_kg_node_detail` | 图谱查询 / 节点详情（「图谱记忆」页使用） |

### 6.24 预测分析（9 个，commands/ops_prediction.rs，lib.rs:2503-2511）

| 命令 | 说明 |
|------|------|
| `ops_prediction_list_by_metric` / `ops_prediction_get` / `ops_prediction_all` | 预测结果查询（前端主要用 `ops_prediction_all`） |
| `ops_metric_daily_series` / `ops_metric_monthly_series` / `ops_metric_yearly_series` | 日 / 月 / 年聚合序列 |
| `ops_prediction_run` / `ops_metric_aggregate_now` | 手动触发预测 / 立即聚合 |
| `ops_analysis_capacity` | 容量建议分析 |

### 6.25 运维报表（6 个，commands/ops_report.rs，lib.rs:2513-2518）

| 命令 | 说明 |
|------|------|
| `ops_report_list` / `ops_report_get` | 报表列表 / 详情 |
| `ops_alert_report_by_alert` | 按告警查关联的分析报告 |
| `ops_report_generate` | 手动生成报表（daily/weekly/monthly） |
| `ops_report_export_excel` / `ops_report_export_markdown` | 导出 Excel / 导出 Markdown（alert/db_alert 不提供 Excel） |

### 6.26 自动扫描（9 个，commands/ops_scan.rs，lib.rs:2520-2528）

| 命令 | 说明 |
|------|------|
| `ops_scan_rule_list` / `ops_scan_rule_set_enabled` | 内置规则目录（含 platform 筛选）/ 启停单条（heavy 默认禁用） |
| `ops_scan_task_list` / `ops_scan_task_save` / `ops_scan_task_delete` / `ops_scan_task_run` | 扫描任务列表 / 保存 / 删除 / 立即触发（同步等待完成） |
| `ops_finding_list` / `ops_finding_update_status` / `ops_finding_batch_update_status` | 隐患分页 / 状态更新 / 批量更新 |

### 6.27 数据库数据源管理（18 个，commands/datasource.rs，lib.rs:2530-2547）

| 命令 | 说明 |
|------|------|
| `datasource_list` / `datasource_add` / `datasource_update` / `datasource_delete` | 数据源 CRUD（凭证 AES-256-GCM 密文，主密钥 `secret.key` 不落库） |
| `datasource_export` | 资产导出（**含凭据明文**，刻意不脱敏；单条解密失败置空不中断） |
| `datasource_test_connection` | 连接测试（超时 `opsDbTestTimeoutSec`） |
| `datasource_exec_sql` / `datasource_sql_confirm` / `datasource_sql_cancel` | SQL 控制台执行（中危及以上走确认流 `ops_db_command_*`）/ 确认 / 取消 |
| `datasource_sql_list` | 执行记录分页 |
| `datasource_table_list` / `datasource_table_desc` | 表/视图清单 / 表结构 |
| `datasource_refresh` / `datasource_metric_latest` / `datasource_metric_series` / `datasource_metric_agg_series` | 手动采集 / 最新水位 / 明细序列 / hourly 或 day 聚合序列 |
| `datasource_master_key_status` / `datasource_reset_master_key` | 主密钥状态 / 重置（重置后存量凭证不可解密） |

> **仅 SQL 类连接**：Redis 已迁入「中间件与应用」（6.16，见 18 篇），不再有 Redis 数据源与命令模式；`datasource_export` 与 SQL 控制台前端封装在 `api/moudels/datasource.ts`。

### 6.28 授权认证（10 个，commands/server_auth.rs，lib.rs:2549-2559）

| 命令 | 说明 |
|------|------|
| `get_server_auth_status` / `get_bootstrap_status` / `get_token_status` | 登录态聚合查询（bootstrap 启动拉取） |
| `create_auth_session` / `get_auth_session` / `cancel_auth_session` | 认证会话（网页登录，前端后台轮询） |
| `save_auth_result` / `logout_server_auth` / `refresh_auth_token` | 结果保存 / 登出 / token 刷新（`refresh_auth_token` 前端未调用） |
| `get_account_info` | 账户信息 |

### 6.29 外部链接（1 个，commands/external.rs，lib.rs:2552）

| 命令 | 说明 |
|------|------|
| `open_external_url` | 用系统默认浏览器打开 http/https 链接（Windows 返回 Verified/Unverified，失败由前端引导复制链接） |

### 6.30 Person-AI Provider（2 个，commands/person_ai.rs，lib.rs:2561-2562）

| 命令 | 说明 |
|------|------|
| `get_person_ai_status` | Provider 选中态、登录凭据完整性、能力矩阵（模型/嵌入/搜索/多媒体/建站/语音/皮肤市场/远程技能/通知/反馈/积分） |
| `update_person_ai_provider` | 启用/停用与名称、地址；**改地址会清除旧登录凭据**（需重新登录） |

### 6.31 语音转写（4 个，commands/voice.rs，lib.rs:2564-2568）

| 命令 | 说明 |
|------|------|
| `voice_transcribe_start` / `voice_transcribe_send` / `voice_transcribe_stop` | 实时语音转写会话 |
| `transcribe_audio_file` | 音频文件转写 |

> 前端未调用（保留能力，需 Person-AI）。

### 6.32 渠道（2 个，commands/channel.rs，lib.rs:2570-2571）

| 命令 | 说明 |
|------|------|
| `get_channel_by_id` / `list_channels` | 渠道查询 |

> 前端未调用；设置页渠道面板走 6.5 的 wecom/feishu/weixin 配置命令。

### 6.33 皮肤管理（17 个，commands/skin.rs，lib.rs:2573-2589）

| 命令 | 说明 |
|------|------|
| `list_skins` / `get_skin` / `get_active_skin` / `activate_skin` | 列表 / 详情 / 当前激活 / 激活 |
| `install_skin` / `import_skin` / `install_skin_files` | ZIP 安装 / 路径导入 / 文件直装 |
| `save_skin` / `create_skin` / `uninstall_skin` / `export_skin` | 编辑 / 新建 / 卸载 / 导出 |
| `read_skin_resource` / `write_skin_resource` | 资源读写 |
| `list_market_skins` / `get_market_skin` / `download_market_skin` | 皮肤市场（需 Person-AI） |
| `ai_generate_skin` | AI 生成皮肤（本地模型直连） |

> 皮肤变更后发 `skin-changed`，前端热更新 CSS 变量。

### 6.34 看板组件（11 个，commands/widget.rs，lib.rs:2591-2601）

| 命令 | 说明 |
|------|------|
| `widget_list` / `widget_get` | 列表（含固定状态与窗口几何）/ 单个详情（含完整 HTML） |
| `widget_delete` / `widget_rename` | 删除（桌面窗口由前端先关）/ 重命名（桌面窗口标题同步） |
| `widget_set_pinned` / `widget_set_geometry` / `widget_set_always_on_top` / `widget_reorder` | 固定状态 / 几何持久化 / 置顶 / 拖拽排序 |
| `widget_open_desktop_window` / `widget_close_desktop_window` | 创建（已存在则聚焦）/ 关闭桌面独立窗口 |
| `widget_http_fetch` | 看板 http 桥（主机不限；请求头追加放行；`${secretName}` 占位符；超时 ≤10s、请求体 ≤64KB、响应 ≤1MB、重定向 ≤5 跳且跨 origin 剥凭据） |

### 6.35 检查更新（5 个，commands/updater.rs，lib.rs:2603-2607）

| 命令 | 说明 |
|------|------|
| `get_app_version` / `check_update` / `start_download_update` / `apply_update` / `get_update_status` | 版本检查与更新（进度经 `update:status-changed`） |

> 版本/下载接口是服务端公开接口，无需登录，只依赖 `serverurl`。

### 6.36 插件客户端（2 个，commands/plugin_client.rs，lib.rs:2609-2610）

| 命令 | 说明 |
|------|------|
| `plugin_client_check` | 查询堡垒机客户端最新版本与可下载包（公开接口，404/网络异常返回 available=false） |
| `plugin_client_download_url` | 按版本+平台实时获取签名下载地址（临时地址） |

### 6.37 反馈会话（3 个，commands/feedback.rs，lib.rs:2612-2614）

| 命令 | 说明 |
|------|------|
| `feedback_unread_count` | 未读回复数（启动/回前台低频轮询，>0 显示红点） |
| `feedback_messages` | 分页拉取会话（查看即已读，管理员回复自动置已读） |
| `feedback_send_message` | 发送反馈（文本 + 图片 base64），返回已保存消息 |

> 需 Person-AI Provider 已选中且登录；未登录返回明确错误。

### 6.38 积分与签到（4 个，commands/credits.rs，lib.rs:2616-2619）

| 命令 | 说明 |
|------|------|
| `get_credits_quota` | 配额概览（会员信息、今日/周期汇总、剩余积分与使用率） |
| `get_credits_history` | 消耗记录分页（按时间倒序） |
| `get_checkin_status` | 签到状态（今日是否已签、连续天数、奖励档位、最近记录） |
| `daily_checkin` | 每日签到（每人每自然日一次，重复由服务端拒绝） |

### 6.39 服务端通知（2 个，commands/notifications.rs，lib.rs:2621-2622）

| 命令 | 说明 |
|------|------|
| `notification_unread` | 拉取未读通知（sticky 固定通知随机轮换 `stickyLimit` 条，默认 3） |
| `notification_mark_read` | 批量标记已读（幂等；后台静默，失败下次仍返回） |

> 需 Person-AI 可用；未选中/未登录时返回空列表而不是报错。 |


## 7. 前端对接设计

### 7.1 IPC 适配层

前端不直接裸调 `invoke`，统一走 `front/src/utils/invoke.ts`：

- `invokeCommand<T>(command, args)`（`invoke.ts:46`）：调用 Tauri command 并解包 `Res<T>`——`code === 200` 返回 `data`，否则弹错误提示并抛出；Tauri 层错误尝试按 `{"code":..,"msg":..}` JSON 解析（`invoke.ts:139`）。`code === 501`（未授权）弹提示框。
- `invokeRaw<T>`（`invoke.ts:91`）：返回完整 `Res<T>`，用于需要检查 code/msg 的场景。
- Mock 模式：`VITE_MOCK=true` 时所有调用被拦截到 `front/src/mock/mockInvoke.ts` 返回静态数据，mock 数据不进生产包。

### 7.2 API 模块

`front/src/api/apiList.ts` 用 `import.meta.glob` 自动收集 `api/moudels/*.ts`，挂到 `$api`。实际 18 个模块：

| 模块 | 路径 | 覆盖命令 |
|------|------|----------|
| ops | `api/moudels/ops.ts` | 服务器资产/指标/告警/对话/子智能体历史/审计/远程备份/网关/通知/快捷操作/分组/知识图谱/预测/报表 |
| opsScan | `api/moudels/opsScan.ts` | 自动扫描 9 个命令（6.26） |
| datasource | `api/moudels/datasource.ts` | 数据源 18 个命令（6.27）+ `ops_db_command_*` payload 类型 |
| resource | `api/moudels/resource.ts` | 中间件/应用资源与拓扑 24 个命令（6.16） |
| widget | `api/moudels/widget.ts` | 看板组件 11 个命令（6.34） |
| config | `api/moudels/config.ts` | 系统配置 + 智能体配置 + 工具权限 + 渠道配置/扫码登录/消息展示 |
| mcp | `api/moudels/mcp.ts` | MCP 服务器 13 个命令 |
| schedule | `api/moudels/schedule.ts` | 定时任务 6 个命令 |
| secretKey | `api/moudels/secretKey.ts` | 密钥管理 5 个命令 |
| serverAuth | `api/moudels/serverAuth.ts` | 授权认证（缺 `get_bootstrap_status`，由 `utils/bootstrap.ts` 单独调用；缺 `refresh_auth_token`） |
| personAi | `api/moudels/personAi.ts` | Provider 状态/更新与能力矩阵 |
| credits | `api/moudels/credits.ts` | 积分配额/消耗记录/签到 |
| feedback | `api/moudels/feedback.ts` | 反馈未读数/消息/发送 |
| notification | `api/moudels/notification.ts` | 服务端通知拉取/标记已读 |
| pluginClient | `api/moudels/pluginClient.ts` | 插件客户端版本检查/下载地址 |
| skill | `api/moudels/skill.ts` | 技能命令（含 3 个后端已删除的死封装，见 6.6） |
| skin | `api/moudels/skin.ts` | 皮肤管理 17 个命令 |
| updater | `api/moudels/updater.ts` | 版本更新 5 个命令 |

无对应前端模块的命令组：基础日志、通用对话（chat）、记忆（memory）、工作空间（workspace）、待办（todo_item）、文件（file）、语音（voice）、渠道（channel）——均为后端已注册、前端未使用的保留能力；本地备份命令组已随 `commands/backup.rs` 从注册表移除。


### 7.3 运维类型与元数据

`front/src/views/ops/types.ts` 与 `front/src/views/ops/meta.ts`：

- `RiskLevel`：五档（`safe / low / medium / high / critical`）
- `riskMeta`（`meta.ts:13-19`）：五档中文标签与语义色调（safe=ok、low=info、medium=warn、high/critical=danger），组件直接引用 `--app-*` 皮肤变量
- `execMeta`（`meta.ts:21-27`）：`success / failed / blocked / cancelled / pending`
- `serverStatusMeta`：`online / warning / offline`；`backupChangeMeta`：`added / modified / deleted`

### 7.4 路由与页面

路由（`front/src/config/router/moudels/globalRouter.ts:1-173`）：应用默认进入 `/ops`（重定向 `/ops/dashboard`），无独立登录门禁页；Person-AI 云端能力在「设置 → 模型」中按需启用并直接打开浏览器登录。`/ops` 下 **20 个子路由**（`credits` 带 `meta.requiresPersonAi`，其余按使用等级放行）：

| 页面 | 形态 | Store | 说明 |
|------|------|-------|------|
| 运维仪表盘 | `/ops/dashboard` | `stores/servers.ts` + `stores/datasources.ts` | 服务器/数据源统计、告警列表（60s 刷新，监听 `ops_alert_analyzed`）、数据源水位块 |
| 看板 | `/ops/board` | - | 看板组件网格；固定到桌面的组件在独立窗口渲染（见 19 篇） |
| 看板编辑 | `/ops/board-edit` | - | 组件 HTML 编辑/预览/固定 |
| 服务器管理 | `/ops/servers` | `stores/servers.ts` | 资产列表、分组树、SSH 凭证、连接测试、详情抽屉（服务/容器/承载资源）、导入导出 |
| 数据源管理 | `/ops/datasources` | `stores/datasources.ts` | 数据源列表、新增/编辑、连接测试、SQL 控制台（`ops_db_command_*`）、指标趋势 |
| 依赖拓扑 | `/ops/topology` | - | 全局依赖图；图库不可用时显示降级原因 |
| 中间件与应用 | `/ops/resources` | - | 资源列表/详情/规则/采集日志/自动发现（见 18 篇） |
| 对话运维 | `/ops/chat` | `stores/chat/` | 消息流、命令审查卡、SQL 确认卡、Quest 侧栏、子智能体卡片 |
| 自动化 | `/ops/schedule` | `stores/schedule.ts` | 巡检任务 CRUD、CronPicker、内置任务模板 |
| 危险扫描 | `/ops/scan` | `stores/scan.ts` | 规则 / 扫描任务 / 隐患三 Tab（`ops_scan_progress` 监听） |
| 文件备份 | `/ops/backup` | `stores/backup.ts` | 远程备份列表/预览/恢复 |
| 审计日志 | `/ops/audit` | `stores/audit.ts` | 服务端分页查询，风险/状态过滤（200ms 防抖） |
| 全部告警 | `/ops/alerts` | - | 全量告警（含数据源/资源告警） |
| 趋势分析 | `/ops/trends` | - | 日/月/年聚合序列、预测结果、容量建议 |
| 报表中心 | `/ops/reports` | - | daily/weekly/monthly/alert/db_alert；监听 `ops_alert_report_generated` |
| 技能与工具 | `/ops/skill-tools` | - | MCP 服务 / 技能管理（含远程技能、模板导入） |
| 图谱记忆 | `/ops/graph` | `stores/kg.ts` | 自绘 SVG 力导向图谱（`ops_kg_graph`） |
| 采集日志 | `/ops/collect-log` | - | 服务器/数据源/资源采集日志（`ops_collect_log`） |
| 系统配置 | `/ops/settings` | - | 见 7.5 |
| 我的积分 | `/ops/credits` | - | 配额/消耗记录/签到（需 Person-AI） |

导航壳 `OpsShell.vue`：主菜单 4 项（运维仪表盘/服务器管理/数据源管理/自动化）+ 更多菜单 12 项（中间件与应用/依赖拓扑/看板管理/技能与工具/危险扫描/文件备份/审计日志/全部告警/趋势分析/报表中心/图谱记忆/采集日志）。对话入口在会话侧栏；系统配置、我的积分经用户卡片进入。更多菜单支持 hover 后点击钉子固定到「自动化」之后（`stores/pinnedMenu.ts` + localStorage），再次点击取消。


### 7.5 设置面板

系统配置页 `front/src/views/ops/setting/SettingsPage.vue` 为左侧边栏布局，共 **12 个页签**（`SETTINGS_TABS`：system / usageLevel / model / soul / ops / notify / channel / secretKey / toolPermission / skin / shortcuts / about）：

| 面板 | 组件 | 说明 |
|------|------|------|
| 系统配置 | SystemSettingsPanel | System ID、ReAct 参数、会话窗口等 |
| 使用等级 | UsageLevelSettingsPanel | basic / intermediate / advanced（见 13 篇） |
| 模型配置 | ModelSettingsPanel | 对话模型（含自定义模型）/ 嵌入模型 / Person-AI Provider 登录 |
| 灵魂内容 | SoulSettingsPanel | `soulContent` |
| 运维配置 | OpsSettingsPanel | 采集间隔、确认阈值、各类阈值、失联判定、「告警自动处理」开关（`opsAlertAutoHandle`，种子默认 `false`）、数据库指标采集、主密钥状态/重置 |
| 通知设置 | NotifySettingsPanel | desktop/webhook/email 渠道 |
| 通道配置 | ChannelSettingsPanel + ChannelDisplayPanel + WeixinChannelPanel | 渠道通用「消息展示」两开关 + 企微/飞书/微信（扫码登录） |
| 密钥配置 | SecretKeySettingsPanel | 密钥 CRUD |
| 工具权限 | ToolPermissionPanel | 分类/按工具授权；脚本类工具（remoteRunCommand / localRunCommand / execSql）可配二级确认等级 |
| 皮肤 | SkinSettingsPanel + SkinMarketPanel + SkinEditorDialog | 列表/市场/编辑器 |
| 快捷键 | ShortcutSettingsPanel | 录入与保存（见 14 篇） |
| 关于 | AboutPanel | 版本、检查更新、登出、插件客户端下载 |

> MCP 服务器管理（McpSettingsPanel）在「技能与工具」页的 Tab 中，不是设置页签；NotifySettingsPanel 渠道类型仅 desktop/webhook/email。


### 7.6 运维组件

`front/src/views/ops/components/` 共 38 个组件，主要如下：

| 组件 | 说明 |
|------|------|
| OpsShell | 主壳：导航、网关状态卡（60s）、Quest 侧栏、快捷指令、全局事件监听 |
| ChatMessage / SubAgentCard / MarkdownContent / MermaidBlock | 消息渲染、子智能体卡片、Markdown、Mermaid 图表 |
| Badge / Sparkline / StatCard / ResourceBar / PageHeader | 徽标 / 迷你图 / 统计卡 / 资源条 / 页头 |
| ServerAddDialog / ServerImportDialog / ServerDetailDrawer / ServerMultiSelect / ServerQuickActionDialog / ServerResourcesSection / ServiceProbeUrlDialog | 服务器新增/导入/详情/多选/快捷操作/承载资源/探测地址 |
| DatasourceAddDialog / DatasourceImportDialog / DatasourceDetailDrawer / DbMetricTrends / SqlConsoleDialog / ExecSqlCard | 数据源新增/导入/详情/趋势/SQL 控制台/执行卡 |
| ResourceUpsertDialog / ResourceDetailDrawer / ResourceDiscoverDialog | 资源新增编辑/详情/自动发现 |
| ObsSourceDialog | 可观测源配置 |
| CronPicker / RunCommandCard / JsonPathTree | Cron 选择 / 命令卡 / JSON 树 |
| WidgetFrame / WidgetToolCard | 看板组件 iframe 容器与工具卡 |
| RemoteSkillDialog / LocalSkillImportDialog | 远程技能 / 本地技能导入 |
| Drawer / Modal / SystemIntroTip / MetricTrendChart | 容器与辅助 |


### 7.7 事件订阅（后端 → 前端）

前端通过 `@tauri-apps/api/event` 的 `listen` 订阅，与后端 `app.emit` / 事件 sink 对应：

| 事件名 | 后端发射位置 | 前端订阅位置 | 说明 |
|--------|--------------|--------------|------|
| `agui-event` | `handler/tauri_event_listener.rs`、`commands/chat/`、`commands/ops/chat_commands.rs` | `stores/chat/events.ts` | 对话流（文本/推理/工具调用/子智能体） |
| `ops_command_finished` | `handler_context/ops_handlers/shared.rs:79`（`exec_handler.rs` 发射） | `stores/chat/events.ts` | 命令执行终态；output 缺失时前端调 `ops_get_exec_output`。命令确认本身走引擎权限请求（AGUI），没有 `ops_command_pending/confirmed/cancelled` 事件 |
| `ops_db_command_pending` / `confirmed` / `cancelled` / `finished` | `config/db_confirm.rs`（sink 注入见 `lib.rs`） | `stores/chat/events.ts`、`SqlConsoleDialog.vue` | 数据源 SQL 确认流 |
| `ops_session_title_updated` | `config/channel_handler.rs`（渠道 /新会话） | `stores/chat/events.ts` | 渠道建会话/改名后刷新侧栏 |
| `quest-title-updated` | `commands/workspace.rs:190` | 前端未订阅 | Quest 标题更新（保留） |
| `ops_alert_analyzed` | `config/ops_alert_analyzer.rs` | `DashboardPage.vue`、`AlertsPage.vue` | 告警分析完成 |
| `ops_alert_report_generated` | `config/ops_alert_report.rs:153` | `ReportsPage.vue` | 告警报告生成（payload 带 type） |
| `ops_scan_progress` | `config/ops_scan_engine.rs` | `stores/scan.ts` | 立即扫描进度 |
| `ops_collect_log` | `config/ops_log_bridge.rs` | `CollectLogPage.vue` | 采集日志实时行 |
| `ops-widget-changed` | `commands/widget.rs`、`handler/widget_event.rs`、`lib.rs`（窗口关闭/销毁） | `BoardPage.vue`、`BoardEditPage.vue` | 看板组件变更/窗口状态 |
| `ops-widget-data` | `config/ops_metric_collector.rs` | `utils/widgetBridge.ts` 转发 | 看板数据刷新信号 |
| `ops-widget-annotate` | `front/src/widget-host/main.ts`（独立窗口 → 主窗口） | `OpsShell.vue` | 桌面看板右键批注回传（跨 webview 事件，非后端发射） |
| `skin-changed` | `commands/skin.rs`、`handler/skin_event.rs` | `config/pinia/skin.ts` | 皮肤热更新 |
| `skills-changed` | `commands/skill.rs`、`data_handlers.rs` | `ChatPage.vue` | 技能变更刷新 |
| `server-auth-invalidated` | `commands/server_auth.rs:81` | `OpsShell.vue` | 登录失效提示 |
| `mcp-oauth-authorize` / `mcp-tools-changed` | MCP 运行时事件桥 | `McpSettingsPanel.vue` | 打开授权 URL / 刷新工具 |
| `update:status-changed` | 更新器 | `AboutPanel.vue` | 下载进度 |

> `ops_desktop_notify` 由通知渠道发桌面通知，前端不订阅（桌面通知走系统能力）；前端的 `channelDisplayConfig` 每条入站实时读取，不走事件。


### 7.8 关键交互

- **命令确认流**：智能体发起工具调用 → 引擎按 `toolPermissions` 判定（run / ask / deny）→ 需确认时引擎挂起并发权限请求（AGUI）→ 前端渲染审查卡 → 用户同意/拒绝 → `answer_ask_user` / `confirm_tool_executions` 恢复循环 → 执行结束发 `ops_command_finished` 更新卡片。没有 `ops_command_pending` / `ops_chat_confirm` 这套旧事件与命令。
- **SQL 确认流**：控制台/工具执行中危及以上 → `datasource_exec_sql` 返回 `needConfirm=true` + `ops_db_command_pending` → `SqlConsoleDialog` 渲染确认卡 → `datasource_sql_confirm` / `datasource_sql_cancel` → `ops_db_command_confirmed` / `cancelled` / `finished`。
- **看板交互**：对话工具 `createBoard` / `updateBoard` 生成/修改看板 → `ops-widget-changed` → 看板页刷新；固定到桌面 → `widget_open_desktop_window` 建窗口（`widget-host.html`），窗口移动/缩放调 `widget_set_geometry`；右键批注由独立窗口发 `ops-widget-annotate` 回主窗口。
- **资源采集可视化**：`/ops/resources` 调 `ops_resource_list`/`ops_resource_get`；「自动发现」走 `ops_resource_discover`+`ops_resource_import`；规则改动后由 `OpsResourceCollector` 下一轮采集生效，不需要重启。
- **事件路由**：`stores/chat/events.ts` 维护 `byConfirmId` / `byExecutorId` / `byToolCallId` / `bySubAgentInvocation` 等索引 Map，把事件定位到具体消息节点。
- **审计查询**：kw/risk/status 变更 200ms 防抖重新查询（`stores/audit.ts:47-50`）。
- **网关状态卡 / 仪表盘**：均 60s 定时刷新；仪表盘另监听 `ops_alert_analyzed` 即时刷新。
- **皮肤热更新**：`skin-changed` 事件触发前端重新加载激活皮肤的 CSS 变量，无需重启。
- **微信会话失效可见性**：网关 `errcode=-14` 且有限恢复失败后，渠道置类型化 `sessionExpired` 标志并退出长轮询；通道配置页据此把状态显示为「会话已失效」并提示重新扫码，后端另每 10s 轮询该标志、由可用变失效时弹一次桌面通知（见 03 篇 §4.14）。
- **告警分析报告**：ReportsPage 的第 4 种报表类型 `alert`（`ReportsPage.vue:27`）——**无手动生成入口**，报告由后端在每条告警排查成功（done）后即时生成（正文=智能体最终回答），完成经 `ops_alert_report_generated` 事件自动刷新列表；列表项以生成时间（createdAt）为主标题，一天可有多份；正文 Markdown 渲染（MarkdownContent），不显示统计摘要，不提供 Excel 导出（导出按钮仅 `type !== 'alert'` 时显示，`ReportsPage.vue:308`）。