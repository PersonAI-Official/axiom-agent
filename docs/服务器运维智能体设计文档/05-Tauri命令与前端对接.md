# 05. Tauri 命令清单与前端对接

> 上级文档：[服务器运维模式实施方案](README.md)

## 6. Tauri 命令清单

命令统一 `Res<T>` 响应包装（`{code, msg, data}`），命名 snake_case，在 `src-tauri/src/lib.rs:951-1217` 的 `generate_handler!` 宏中注册，**共 234 个命令**。按注册顺序分组如下（行号均为 `src-tauri/src/lib.rs` 中的注册位置）。

### 6.1 基础命令（3 个，lib.rs:952-955）

| 命令 | 说明 |
|------|------|
| `select_directory` | 选择目录（前端 `front/src/utils/tauri.ts:83` 直接调用） |
| `write_app_log` / `read_desktop_log` | 应用日志写入 / 桌面日志读取 |

### 6.2 通用对话（12 个，commands/chat.rs + commands/chat/，lib.rs:956-968）

| 命令 | 说明 |
|------|------|
| `stream_chat_agui` | 通用对话流（AGUI 事件流回推） |
| `get_chat_history` / `get_chat_history_event` | 历史消息 / 历史事件查询 |
| `clear_short_memory` / `delete_chat_messages` / `start_new_session` | 短期记忆清理 / 消息删除 / 新会话 |
| `stop_answering` | 停止回答 |
| `answer_ask_user` / `confirm_tool_executions` | AskUser 应答 / 工具执行确认（同批决策整合后一次性提交，仅记录决策立即返回，确认后的统一执行在后台 resume 路径完成；混合批次门控：同轮 askUser 与权限工具并存时，先提交的一方只落库不续跑，待同批全部回答且决策完毕才恢复循环） |
| `get_console_output` / `stop_command` | 控制台输出补拉 / 停止命令 |
| `get_answering_status` | 回答状态查询 |

> **注意**：这组是通用对话通道。当前运维模式的对话走 `ops_chat_send`（见 6.16），前端 `front/src` 中没有任何对这组命令的调用，属于已注册但前端未使用的保留能力。

### 6.3 系统配置（10 个，commands/config.rs，lib.rs:1610-1622）

| 命令 | 说明 |
|------|------|
| `get_initialized_status` | 对话模型 + 嵌入模型是否已配置（嵌入按来源判定：远程随网关授权，自定义按地址与模型编码） |
| `get_system_id` | 系统唯一标识 |
| `update_system_config` | 逐项 upsert（通用写入口） |
| `get_config_list` | 全量列出配置，敏感值掩码 |
| `update_model_config` / `update_embedding_config` | 模型 / 嵌入模型专用写入口（嵌入模型含来源 `embeddingVendor`、模型编码、自定义地址与密钥） |
| `get_chat_models` / `get_embedding_vendors` | 对话可选模型与嵌入厂商列表 |
| `get_embedding_models` | 远程启用中的嵌入模型列表（`GET /api/v1/multimedia/models?media_type=6`），供「远程」下拉选择 |
| `test_embedding_config` | 嵌入模型连通性测试（发送测试文本，返回向量即成功，并校验维度与向量表是否一致） |

### 6.4 记忆图谱（2 个，commands/memory.rs，lib.rs:978-980）

| 命令 | 说明 |
|------|------|
| `get_memory_graph_node_detail` / `get_memory_graph_all` | 全局记忆图谱节点详情 / 全图 |

> 前端未调用；运维侧的图谱弹窗实际使用 `ops_kg_graph` / `ops_kg_node_detail`（见 6.21）。

### 6.5 智能体配置（22 个，commands/agent_config.rs，lib.rs:981-1001）

| 命令 | 说明 |
|------|------|
| `get_agent_initialized_status` / `set_agent_initialized` | 运维助手初始化状态 |
| `update_workspace_config` / `get_workspace_config` | 工作空间路径 |
| `get_agent_api_key` / `update_agent_api_key` | 智能体 API Key 读写（前端未调用） |
| `get_agent_soul_content` / `update_agent_soul_content` | 灵魂内容（`soulContent` 配置项） |
| `get_wecom_config` / `update_wecom_config` | 企业微信渠道配置 |
| `get_feishu_config` / `update_feishu_config` | 飞书渠道配置 |
| `get_weixin_config` / `update_weixin_config` | 微信渠道配置（`weixinConfig`）；读取回传运行态 `clientRunning` / `runtimeError` / `sessionExpired`（该字段为 true 时前端把「已绑定」替换为「会话已失效，请重新扫码」）；`botToken` 等敏感字段置空不回传，保存后 `refresh_channel_runtime` 热重启，启动失败返回业务错误而非仅提示保存成功 |
| `get_channel_display_config` / `update_channel_display_config` | 渠道通用「消息展示」配置（与具体渠道无关，存 `channelDisplayConfig`）；`update` 为 `Option<bool>` + `serde(default)`，**缺字段＝不覆盖**；保存后无需重启渠道（每条入站实时读取），两开关默认关闭（`agent_config.rs:379-411`） |
| `get_tool_categories` / `get_tool_permissions` / `update_tool_permissions` | 工具分类与工具权限读写 |
| `start_weixin_qr_login` / `get_weixin_qr_login_status` / `get_weixin_qr_login_image` | 微信扫码登录；`status` 轮询到 `success` 即落 `enabled=true` 并启动渠道实例（无实例 / 旧 token / 残留运行错误时重建），扫码后无需再手动保存启用（`agent_config.rs:508-640`；`get_weixin_qr_login_image` 前端未调用） |

### 6.6 技能管理（6 个，commands/skill.rs，lib.rs:1002-1008）

| 命令 | 说明 |
|------|------|
| `get_skill_by_id` | 技能详情（含正文 SKILL.md 与资源文件清单） |
| `list_skills` | 全量技能列表（名称 + 描述） |
| `page_skills` | 技能分页查询 |
| `delete_skill` | 删除技能及其资源 |
| `search_remote_skills` / `install_remote_skill` | 远程技能市场搜索 / 安装 |

> **偏差**：旧版文档中的 `create_skill` / `update_skill` / `update_skill_content` 在后端已不存在（`src-tauri/src/commands/skill.rs` 中无对应函数），但前端 `front/src/api/moudels/skill.ts` 仍封装了这 3 个调用——属于前端残留死代码，运行时调用会报"命令未注册"。

### 6.7 MCP Server 管理（13 个，commands/mcp.rs，lib.rs:1009-1022）

| 命令 | 说明 |
|------|------|
| `list_mcp_servers` / `add_mcp_server` / `update_mcp_server` / `delete_mcp_server` / `set_mcp_server_enabled` | MCP 服务器 CRUD 与启停 |
| `test_mcp_connection` / `refresh_mcp_server` | 连接测试 / 工具刷新 |
| `authorize_mcp_server` / `cancel_mcp_authorize` | OAuth 授权 / 取消授权 |
| `list_mcp_server_tools` / `get_mcp_runtime_status` | 工具清单 / 运行时状态 |
| `install_mcp_npm` / `install_mcp_uv` | 安装 npm / uv 运行环境 |

### 6.8 定时任务（6 个，commands/schedule.rs，lib.rs:1023-1029）

| 命令 | 说明 |
|------|------|
| `get_schedule_task_by_id` / `list_schedule_tasks` / `page_schedule_tasks` | 详情 / 列表 / 分页 |
| `create_schedule_task` / `update_schedule_task` / `delete_schedule_task` | 任务 CRUD（巡检任务为 `task_type=2`） |

### 6.9 工作空间 + Quest（6 个，commands/workspace.rs，lib.rs:1030-1036）

| 命令 | 说明 |
|------|------|
| `get_workspace_tree` / `get_workspace_quests` / `search_quests` | 工作空间树 / Quest 列表 / 搜索 |
| `create_quest` / `delete_quest` / `list_workspace_files` | Quest 创建 / 删除 / 文件列表 |

> 前端未调用。当前为"单工作空间 + Quest"形态，运维会话侧栏的"Quest 列表"实际由 `ops_chat_session_*` 命令驱动，与本组命令无关。

### 6.10 记忆管理（3 个，commands/memory.rs，lib.rs:1037-1040）

| 命令 | 说明 |
|------|------|
| `list_raw_memories` / `list_short_term_memories` | 原始记忆 / 短期记忆列表 |
| `backfill_fts_content` | FTS 内容回填 |

> 前端未调用（保留的维护入口）。

### 6.11 待办事项（6 个，commands/todo_item.rs，lib.rs:1041-1047）

| 命令 | 说明 |
|------|------|
| `add_todo_item` / `update_todo_item` / `delete_todo_item` / `get_todo_item_by_id` / `list_todo_items` / `page_todo_items` | 待办 CRUD 与分页 |

> 前端未调用。

### 6.12 密钥管理（5 个，commands/secret_key.rs，lib.rs:1048-1053）

| 命令 | 说明 |
|------|------|
| `add_secret_key` / `update_secret_key_basic` / `update_secret_key_content` / `delete_secret_key` / `list_secret_keys` | 密钥 CRUD（设置页"密钥配置"面板使用） |

### 6.13 文件操作（4 个，commands/file.rs，lib.rs:1054-1058）

| 命令 | 说明 |
|------|------|
| `upload_and_read_file` / `get_file_content` / `update_file_content` / `save_file_to` | 文件上传读取 / 内容读写 / 另存为 |

> 前端未直接调用。

### 6.14 服务器资产与 SSH（7 个，commands/ops/，lib.rs:1059-1066）

| 命令 | 说明 |
|------|------|
| `ops_server_list` / `ops_server_add` / `ops_server_update` / `ops_server_delete` | 资产 CRUD（`add` 携带 `authType`/`credential`，凭证存 `ops_server.credential`） |
| `ops_server_export` / `ops_server_import` | 资产导出 / 导入 |
| `ops_server_test_connection` | SSH 连接测试（新增/编辑时） |

### 6.15 指标采集与告警（6 个，commands/ops/，lib.rs:1067-1073）

| 命令 | 说明 |
|------|------|
| `ops_server_refresh` | 手动触发单台/全部指标刷新 |
| `ops_metric_series` | 仪表盘监控序列（近 N 分钟明细） |
| `ops_metric_latest` | 全部服务器最新采样 |
| `ops_alert_list` | 告警列表（未恢复优先） |
| `ops_alert_stats` | 告警统计 |
| `ops_service_list` | 服务/容器状态基线列表（采集器周期刷新，installType 区分 direct/docker/podman；`commands/ops/server_commands.rs:221`，供详情抽屉「服务状态」「容器」卡片） |

### 6.16 运维助手与对话（15 个，commands/ops/，lib.rs:1074-1089）

| 命令 | 说明 |
|------|------|
| `ops_agent_ensure` | 确保运维助手已初始化 |
| `ops_chat_session_list` / `ops_chat_session_create` / `ops_chat_session_delete` | 会话管理（create 支持 `datasourceIds` 可选参数绑定数据源白名单，见 6.24b） |
| `ops_chat_session_archive` | 归档（`ops_session_set_favorite` 已从后端移除，前端亦无残留调用） |
| `ops_chat_session_bind_servers` | 绑定目标服务器（服务器白名单；`datasourceIds` 可选参数同步绑定数据源白名单，传 None 不变更既有绑定） |
| `ops_chat_session_search` / `ops_chat_session_export` | 会话搜索 / 导出 |
| `ops_chat_history` | 加载历史消息 |
| `ops_sub_agent_history` | 子智能体执行历史（分页，供 SubAgentCard 展开） |
| `ops_chat_send` | 发送消息（驱动运维智能体，`agui-event` 事件流回推，`commands/ops/chat_commands.rs:349`） |
| `ops_chat_confirm` / `ops_chat_cancel` | 待执行命令确认 / 取消 |
| `ops_chat_stop` | 停止当前会话执行 |
| `ops_get_exec_output` | 后台执行输出/退出码补拉（`ops_command_finished` 事件 output 缺失时补拉，`commands/ops/chat_commands.rs:356`） |

### 6.17 审计 / 远程备份 / 网关状态（5 个，commands/ops/，lib.rs:1090-1095）

| 命令 | 说明 |
|------|------|
| `ops_audit_list` | 审计多条件分页查询 |
| `ops_backup_list` / `ops_backup_content` / `ops_backup_restore` | 远程备份列表 / 版本内容 / 恢复（备份内容存文件系统 `backup-index.json`，非数据库） |
| `ops_gateway_status` | 网关状态卡（在线数/总数 + 最近采样时间） |

### 6.18 通知渠道（9 个，commands/ops_notify.rs，lib.rs:1096-1105）

| 命令 | 说明 |
|------|------|
| `ops_notify_channel_list` / `ops_notify_channel_create` / `ops_notify_channel_update` / `ops_notify_channel_delete` | 渠道 CRUD（channel_type 仅支持 desktop/webhook/email，校验见 `ops_notify.rs:76-80`） |
| `ops_notify_channel_set_enabled` | 启用/停用 |
| `ops_notify_channel_test` | 测试发送 |
| `ops_notify_log_list` / `ops_notify_log_by_alert` | 通知日志查询（前端未调用） |
| `ops_server_update_notify_channels` | 服务器绑定通知渠道 |

### 6.19 快捷操作（5 个，commands/ops_quick_action.rs，lib.rs:1106-1111）

| 命令 | 说明 |
|------|------|
| `ops_quick_action_list` / `ops_quick_action_save` / `ops_quick_action_delete` | 快捷指令模板 CRUD |
| `ops_quick_action_run` | 执行快捷指令 |
| `ops_quick_diagnose` | 一键诊断 |

### 6.20 服务器分组（8 个，commands/ops_server_group.rs，lib.rs:1112-1120）

| 命令 | 说明 |
|------|------|
| `ops_group_tree` / `ops_group_save` / `ops_group_delete` | 分组树 CRUD |
| `ops_server_move_group` | 移动分组（`ops_server_update_env` 已从后端移除，前端亦无残留调用） |
| `ops_dynamic_rule_list` / `ops_dynamic_rule_save` / `ops_dynamic_rule_delete` / `ops_dynamic_rule_refresh` | 动态分组规则 |

### 6.21 运维知识图谱（2 个，commands/ops_graph.rs，lib.rs:1121-1123）

| 命令 | 说明 |
|------|------|
| `ops_kg_graph` / `ops_kg_node_detail` | 图谱查询 / 节点详情（前端"图谱记忆"弹窗 KnowledgeGraphDialog 使用） |

### 6.22 预测分析（9 个，commands/ops_prediction.rs，lib.rs:1124-1133）

| 命令 | 说明 |
|------|------|
| `ops_prediction_list_by_metric` / `ops_prediction_get` / `ops_prediction_all` | 预测结果查询（前端仅用 `ops_prediction_all`） |
| `ops_metric_daily_series` / `ops_metric_monthly_series` / `ops_metric_yearly_series` | 日级 / 月级 / 年级聚合序列 |
| `ops_prediction_run` | 手动触发预测 |
| `ops_metric_aggregate_now` | 立即执行一次聚合 |
| `ops_analysis_capacity` | 容量建议分析 |

> 旧版文档中的 `ops_metric_hourly_series` 已不存在，聚合序列命令为日/月/年三档。

### 6.23 运维报表（5 个，commands/ops_report.rs，lib.rs:1134-1139）

| 命令 | 说明 |
|------|------|
| `ops_report_list` / `ops_report_get` | 报表列表 / 详情 |
| `ops_report_generate` | 手动生成报表（daily/weekly/monthly） |
| `ops_report_export_excel` / `ops_report_export_markdown` | 导出 Excel / 导出告警分析报告 Markdown |

### 6.24 自动扫描（9 个，commands/ops_scan.rs，lib.rs:1140-1149）

| 命令 | 说明 |
|------|------|
| `ops_scan_rule_list` / `ops_scan_rule_set_enabled` | 内置扫描规则目录（含 `platform` 平台分类，前端按 Linux / Windows 筛选）/ 启停单条规则（heavy 重规则默认禁用） |
| `ops_scan_task_list` / `ops_scan_task_save` / `ops_scan_task_delete` / `ops_scan_task_run` | 扫描任务列表 / 保存（无 id 为新建）/ 删除 / 立即触发一次扫描 |
| `ops_finding_list` / `ops_finding_update_status` / `ops_finding_batch_update_status` | 隐患（finding）分页查询 / 状态更新（open / resolved / ignored）/ 批量状态更新 |

### 6.24b 数据库数据源管理（18 个，commands/datasource.rs，lib.rs:1150-1167）

注册位置在自动扫描组与授权认证组之间（lib.rs 注释「数据库数据源管理」）。

| 命令 | 说明 |
|------|------|
| `datasource_list` / `datasource_add` / `datasource_update` / `datasource_delete` | 数据源 CRUD（凭证经 AES-256-GCM 加密存 `ops_datasource.credential_encrypted`，主密钥 `{data_dir}/secret.key` 不落库，见 [03-后端模块设计](03-后端模块设计.md) §4.12） |
| `datasource_export` | 数据源资产导出（**含凭据明文**，刻意不脱敏，供前端导出 JSON；单条解密失败该条 credential 置空不中断；前端封装于 `datasource.ts`，当前无页面调用） |
| `datasource_test_connection` | 连接测试（超时 `opsDbTestTimeoutSec`，默认 10s） |
| `datasource_exec_sql` | SQL 控制台执行（Redis 为命令执行）：只读/低危直跑，中危及以上走确认流（`needConfirm=true` + `ops_db_command_pending` 事件，终态经 `ops_db_command_finished` 下发）；结果按 `opsDbQueryMaxRows` 截断；每次执行写 `ops_sql_exec_record` 审计 |
| `datasource_sql_confirm` / `datasource_sql_cancel` | 待确认 SQL 的确认 / 取消（仿 `ops_chat_confirm` / `ops_chat_cancel`） |
| `datasource_sql_list` | SQL 执行记录分页查询（仿 `ops_audit_list`） |
| `datasource_table_list` / `datasource_table_desc` | 表/视图清单 / 表结构（列定义） |
| `datasource_refresh` | 手动触发单台（id 提供时）或全部数据源立即采集一次（仿 `ops_server_refresh`） |
| `datasource_metric_latest` | 全部数据源最新水位（仪表盘数据源块用） |
| `datasource_metric_series` | 指定数据源近 N 分钟指标明细序列（默认 60 分钟，升序，仿 `ops_metric_series`） |
| `datasource_metric_agg_series` | 聚合序列：`level="hourly"` 查小时聚合表，`"day"`（默认）查日聚合表 |
| `datasource_master_key_status` / `datasource_reset_master_key` | 主密钥状态查询 / 重置（删除 secret.key 并重新生成；重置后所有已存加密凭证无法解密，需逐个重新录入，前端有二次确认弹窗） |

> 前端封装集中在 `front/src/api/moudels/datasource.ts`（含 `ops_db_command_*` 事件 payload 类型），页面与组件见 §7.4/§7.6。

### 6.25 授权认证（10 个，commands/server_auth.rs，lib.rs:1168-1178）

| 命令 | 说明 |
|------|------|
| `get_server_auth_status` / `get_bootstrap_status` / `get_token_status` | 登录态聚合查询（`get_bootstrap_status` 由 `front/src/utils/bootstrap.ts` 在启动时拉取） |
| `create_auth_session` / `get_auth_session` / `cancel_auth_session` | 认证会话（设置-模型页点击「登录 Person-AI」直接拉起浏览器网页登录，前端后台轮询会话） |
| `save_auth_result` / `logout_server_auth` / `refresh_auth_token` | 登录结果保存 / 登出 / token 刷新（`refresh_auth_token` 前端未调用） |
| `get_account_info` | 账户信息 |

### 6.26 语音转写（4 个，commands/voice.rs，lib.rs:1179-1184）

| 命令 | 说明 |
|------|------|
| `voice_transcribe_start` / `voice_transcribe_send` / `voice_transcribe_stop` | 实时语音转写会话 |
| `transcribe_audio_file` | 音频文件转写 |

> 前端未调用（保留能力）。

### 6.27 渠道（2 个，commands/channel.rs，lib.rs:1185-1187）

| 命令 | 说明 |
|------|------|
| `get_channel_by_id` / `list_channels` | 渠道查询 |

> 前端未调用；设置页"通道配置"面板实际走 6.5 的 wecom/feishu/weixin 配置命令。

### 6.28 本地备份管理（5 个，commands/backup.rs，lib.rs:1188-1193）

| 命令 | 说明 |
|------|------|
| `list_backup_conversations` / `list_backup_files` / `list_backup_versions` | 本地文件备份浏览（对应 `src-tauri/src/config/file_backup.rs` 的 FileBackupManager） |
| `get_backup_content` / `restore_backup` | 备份内容 / 恢复 |

> 前端未调用。前端"文件备份"页（BackupPage）用的是 6.17 的 `ops_backup_*` 远程备份命令。

### 6.29 皮肤管理（17 个，commands/skin.rs，lib.rs:1194-1211）

| 命令 | 说明 |
|------|------|
| `list_skins` / `get_skin` / `get_active_skin` / `activate_skin` | 列表 / 详情 / 激活 |
| `install_skin` / `import_skin` / `install_skin_files` | ZIP 安装 / 路径导入 / 文件直装 |
| `save_skin` / `create_skin` / `uninstall_skin` / `export_skin` | 编辑 / 新建 / 卸载 / 导出 |
| `read_skin_resource` / `write_skin_resource` | 资源读写 |
| `list_market_skins` / `get_market_skin` / `download_market_skin` | 皮肤市场 |
| `ai_generate_skin` | AI 生成皮肤 |

> 皮肤变更后后端发射 `skin-changed` 事件（如 `commands/skin.rs:182`），前端 `front/src/config/pinia/skin.ts:154` 监听并热更新。

> 原「移动端中继」命令组（`get_relay_config` / `update_relay_config` / `get_relay_status`）已从后端整体移除，`src-tauri/src` 中已无 relay 相关代码与注册项。

### 6.30 检查更新（4 个，commands/updater.rs，lib.rs:1212-1216）

| 命令 | 说明 |
|------|------|
| `get_app_version` / `check_update` / `start_download_update` / `get_update_status` | 版本检查与更新（"关于"面板使用；进度经 `update:status-changed` 事件推送） |

> **无需登录**：版本/下载接口是服务端公开接口（白名单放行 `GET /api/v1/versions/**`），`check_update` 与 `start_download_update` 只依赖 `serverurl`，不再要求 `serverAuthToken`；未登录时启动静默检查即可发现新版本。

> **注**：本地文件操作、本地脚本执行等为智能体工具，由 src-tauri 侧 handler（`src-tauri/src/config/handler_context/`）内部处理，不暴露独立 Tauri 命令。

## 7. 前端对接设计

### 7.1 IPC 适配层

前端不直接裸调 `invoke`，统一走 `front/src/utils/invoke.ts`：

- `invokeCommand<T>(command, args)`（`invoke.ts:46`）：调用 Tauri command 并解包 `Res<T>`——`code === 200` 返回 `data`，否则弹错误提示并抛出；Tauri 层错误尝试按 `{"code":..,"msg":..}` JSON 解析（`invoke.ts:139`）。`code === 501`（未授权）弹提示框。
- `invokeRaw<T>`（`invoke.ts:91`）：返回完整 `Res<T>`，用于需要检查 code/msg 的场景。
- Mock 模式：`VITE_MOCK=true` 时所有调用被拦截到 `front/src/mock/mockInvoke.ts` 返回静态数据，mock 数据不进生产包。

### 7.2 API 模块

`front/src/api/apiList.ts` 用 `import.meta.glob` 自动收集 `api/moudels/*.ts`，挂到 `$api`。实际模块：

| 模块 | 路径 | 覆盖命令 |
|------|------|----------|
| ops | `api/moudels/ops.ts` | 运维全部命令：资产/指标/告警/对话/子智能体历史/审计/远程备份/网关/通知/快捷操作/分组/知识图谱/预测（日月年序列）/报表（含告警分析报告） |
| datasource | `api/moudels/datasource.ts` | 数据源全部 17 个命令（与 6.24b 一一对应），并定义 `ops_db_command_*` 事件 payload 类型（仿 ops_command_*） |
| opsScan | `api/moudels/opsScan.ts` | 自动扫描全部 9 个命令：规则列表/启停、任务列表/保存/删除/立即执行、隐患分页/状态更新/批量状态更新（与 6.24 一一对应） |
| config | `api/moudels/config.ts` | 系统配置 + 智能体配置 + 工具权限 + wecom/feishu/weixin 渠道配置 + 微信扫码登录 + 渠道通用消息展示（`get_channel_display_config` / `update_channel_display_config`） |
| mcp | `api/moudels/mcp.ts` | MCP 服务器全部 13 个命令 |
| schedule | `api/moudels/schedule.ts` | 定时任务命令 |
| secretKey | `api/moudels/secretKey.ts` | 密钥管理命令 |
| serverAuth | `api/moudels/serverAuth.ts` | 授权认证命令（缺 `get_bootstrap_status`，其在 `utils/bootstrap.ts` 中单独调用；缺 `refresh_auth_token`） |
| skill | `api/moudels/skill.ts` | 技能命令（含 3 个后端已删除的死封装，见 6.6） |
| skin | `api/moudels/skin.ts` | 皮肤管理全部命令 |
| updater | `api/moudels/updater.ts` | 版本更新命令 |

无对应前端模块的命令组：通用对话（chat）、记忆（memory）、工作空间（workspace）、待办（todo_item）、文件（file）、语音（voice）、渠道（channel）、本地备份（backup）——均为后端已注册、前端未使用的保留能力（原移动端中继 relay 命令组已从后端移除，见第 6 节末注）。

### 7.3 运维类型与元数据

`front/src/views/ops/types.ts` 与 `front/src/views/ops/meta.ts`：

- `RiskLevel`：五档（`safe / low / medium / high / critical`）
- `riskMeta`（`meta.ts:13-19`）：五档中文标签与语义色调（safe=ok、low=info、medium=warn、high/critical=danger），组件直接引用 `--app-*` 皮肤变量
- `execMeta`（`meta.ts:21-27`）：`success / failed / blocked / cancelled / pending`
- `serverStatusMeta`：`online / warning / offline`；`backupChangeMeta`：`added / modified / deleted`

### 7.4 路由与页面

路由（`front/src/config/router/moudels/globalRouter.ts`）：应用默认进入 `/ops`（重定向 `/ops/dashboard`），无独立登录门禁页；Person-AI 云端能力在「设置 → 模型」中按需启用并直接打开浏览器登录。`/ops` 下 14 个子路由：

| 页面 | 形态 | Store | 说明 |
|------|------|-------|------|
| 对话运维 | `/ops/chat` 路由 | `stores/chat/`（index/session/history/events/sub_agent） | 消息列表、快捷指令、输入框、Quest 会话侧栏、收藏/归档/导出；数据源 SQL 确认卡（`ops_db_command_*` 事件，复用消息级命令卡按 messageId 路由，`stores/chat/events.ts:235,847-858`） |
| 运维仪表盘 | `/ops/dashboard` 路由 | `stores/servers.ts` + `stores/datasources.ts` | 服务器统计、告警列表（60s 定时刷新；监听 `ops_alert_analyzed` 即时刷新）、数据源统计卡与数据源水位块（`datasource_metric_latest`，连接使用率降序前 20，点击行弹近 60 分钟趋势，`DashboardPage.vue:306-323`）；server_id → 名称映射同时覆盖数据源（数据源告警的 server_id 存 datasource_id） |
| 服务器管理 | `/ops/servers` 路由 | `stores/servers.ts` | 资产列表、分组树、SSH 凭证、连接测试、详情抽屉、导入/导出（ServerImportDialog） |
| 数据源管理 | `/ops/datasources` 路由 | `stores/datasources.ts` | 数据源列表、新增/编辑（DatasourceAddDialog，凭证加密落库）、连接测试、SQL 控制台（SqlConsoleDialog，写操作渲染确认卡走 `ops_db_command_*` 事件流）、详情抽屉（DatasourceDetailDrawer）+ 指标趋势图（DbMetricTrends，明细/小时/日聚合序列） |
| 自动化 | `/ops/schedule` 路由 | `stores/schedule.ts` | 巡检任务 CRUD |
| 自动扫描 | `/ops/scan` 路由（name `ops-scan`） | `stores/scan.ts` | 三分区 Tab：规则 / 扫描任务 / 隐患列表（`ScanPage.vue:63-65`）；规则含数据库安全巡检 `db_sec_*` / `db_redis_*`（probe=Sql） |
| 文件备份 | `/ops/backup` 路由 | `stores/backup.ts` | 远程备份列表/预览/恢复 |
| 审计日志 | `/ops/audit` 路由 | `stores/audit.ts` | 服务端分页查询，风险/状态过滤 |
| 全部告警 | `/ops/alerts` 路由（AlertsPage） | - | 全量告警列表（含数据源告警，其 server_id 即 datasource_id） |
| 趋势分析 | `/ops/trends` 路由（TrendsPage） | - | 日/月/年聚合序列、预测结果、容量建议 |
| 报表中心 | `/ops/reports` 路由（ReportsPage） | - | daily/weekly/monthly/alert/db_alert 五类报表（「数据源告警分析」页签为 db_alert，与服务器 alert 同款展示：原始告警卡 + Markdown 正文 + 导出 Markdown，`ReportsPage.vue:32-56`），Excel 导出（alert/db_alert 除外） |
| 技能与工具 | `/ops/skill-tools` 路由（SkillToolsPage） | - | 页内 Tab 切换 MCP 服务 / 技能管理（SkillPage 卡片式列表，含「远程技能」入口） |
| 系统配置 | `/ops/settings` 路由（SettingsPage） | - | 见 7.5 |
| 图谱记忆 | `/ops/graph` 路由（GraphPage） | `stores/kg.ts` | 自绘 SVG 力导向图谱（`composables/useForceLayout.ts`），走 `ops_kg_graph`；导航直达路由页（原 KnowledgeGraphDialog 弹窗组件已删除） |

导航壳 `OpsShell.vue` 定义全部导航项：主菜单 4 项（仪表盘/服务器/数据源/自动化）+ 更多菜单 10 项（看板管理/技能与工具/危险扫描/文件备份/审计日志/全部告警/趋势分析/报表中心/图谱记忆/采集日志），系统配置经用户卡片进入 `/ops/settings`。更多菜单项支持 hover 后点击右侧钉子固定到「自动化」之后（状态由 `stores/pinnedMenu.ts` 维护、localStorage 持久化，`OpsShell.vue` 渲染），可再次点击钉子取消固定。

### 7.5 设置面板

系统配置页 `front/src/views/ops/setting/SettingsPage.vue` 为左侧边栏布局，共 **10 个面板**（`SettingsPage.vue:333-399`）：

| 面板 | 组件 | 说明 |
|------|------|------|
| 系统配置 | SystemSettingsPanel | System ID、ReAct 参数、会话窗口等 |
| 运维配置 | OpsSettingsPanel | 采集间隔、确认阈值、CPU/内存/磁盘阈值、失联判定、「自动处理告警」开关（`opsAlertAutoHandle`，默认 true，关闭则定时报表仅分析不处理，`OpsSettingsPanel.vue:131-143`）等；含「数据库指标采集」区块（数据源采集间隔/保留、SQL 执行确认等级 `opsDbConfirmLevel`、只读模式 `opsDbReadOnlyEnabled`、主密钥状态与重置——重置后已加密凭证不可解密需重新录入，`OpsSettingsPanel.vue:454-528`） |
| 通知设置 | NotifySettingsPanel | 通知渠道管理 |
| 通道配置 | ChannelSettingsPanel（+ ChannelDisplayPanel / WeixinChannelPanel） | 顶部「消息展示」小节（`ChannelDisplayPanel.vue`，**所有渠道通用**、两开关默认关闭，并入页面既有保存流程、无独立保存按钮）+ 企业微信/飞书/微信渠道，微信扫码登录 |
| 密钥配置 | SecretKeySettingsPanel | 密钥 CRUD |
| 工具权限 | ToolPermissionPanel | 工具分类与按工具授权开关；脚本执行类工具（remoteRunCommand / localRunCommand / execSql，`ToolPermissionPanel.vue:47-48`）选「每次询问」时展示二级确认等级下拉（safe/low/medium/high/critical，不含 auto），存 `toolPermissions` 复合格式 |
| 灵魂内容 | SoulSettingsPanel | 运维助手提示词（`soulContent`） |
| 模型配置 | ModelSettingsPanel | 对话模型/嵌入模型 |
| 皮肤 | SkinSettingsPanel（+ SkinMarketPanel + SkinEditorDialog） | 皮肤列表/市场/编辑器 |
| 关于 | AboutPanel | 版本信息、检查更新、登出 |

> **注**：MCP 服务器管理（McpSettingsPanel）已移至「技能与工具」路由页的 Tab 中（`SkillToolsPage.vue:33`），不再是设置面板。原"移动端中继（relay）"渠道选项已随后端 relay 命令组一并移除，NotifySettingsPanel 渠道类型下拉仅剩 desktop/webhook/email（`NotifySettingsPanel.vue:29-31`），与后端校验（`ops_notify.rs:77-80`）一致；仅 `ops.ts:247` 的注释残留 relay 字样。

### 7.6 运维组件

`front/src/views/ops/components/`：

| 组件 | 说明 |
|------|------|
| OpsShell | 运维主壳：导航栏、网关状态卡（60s 刷新，`OpsShell.vue:162`）、Quest 会话侧栏、快捷指令 |
| ChatMessage | 对话消息渲染：命令审查卡、执行结果、工具调用 |
| SubAgentCard | 子智能体执行卡片（历史经 `ops_sub_agent_history` 分页加载） |
| Badge | 通用徽标（status/exec/risk） |
| Sparkline / StatCard / ResourceBar | 迷你图表 / 统计卡片 / 资源条 |
| ServerMultiSelect / ServerAddDialog / ServerImportDialog / ServerDetailDrawer / ServerQuickActionDialog | 服务器多选 / 新增 / 导入 / 详情 / 快捷操作；详情抽屉新增服务状态与容器卡片区块（`ServerDetailDrawer.vue:141-169`，数据来自 `ops_service_list`） |
| DatasourceAddDialog / DatasourceDetailDrawer / DbMetricTrends | 数据源新增/编辑（连接参数 + 凭证，测试连接）/ 详情抽屉 / 指标趋势图（明细与 hourly/daily 聚合序列切换） |
| SqlConsoleDialog | 数据源 SQL 控制台：只读直跑、写/DDL 渲染确认卡走 `ops_db_command_*` 事件流（`SqlConsoleDialog.vue:79-187`），执行记录可查 |
| RemoteSkillDialog | 远程技能仓库检索与安装（经 `search_remote_skills` / `install_remote_skill`），由 SkillPage 卡片式列表的「远程技能」按钮打开（`SkillPage.vue:107-111`） |
| MarkdownContent | 流式 Markdown 渲染 |
| Drawer / Modal / PageHeader | 布局容器 |

### 7.7 事件订阅（后端 → 前端）

前端通过 `@tauri-apps/api/event` 的 `listen` 订阅，与后端 `app.emit` 对应：

| 事件名 | 后端发射位置 | 前端订阅位置 | 说明 |
|--------|--------------|--------------|------|
| `agui-event` | `commands/ops/chat_commands.rs:379`、`commands/chat/` | `stores/chat/events.ts:829` | 对话流事件（文本/推理/工具调用/子智能体），按 conversationId/messageId/toolCallId 路由 |
| `ops_command_pending` | `config/handler_context/ops_handlers/shared.rs:64`（发射见 `shared.rs:836`） | `events.ts:835` | 命令待确认（审查卡） |
| `ops_command_confirmed` | `shared.rs:65`（发射见 `shared.rs:845-846`） | `events.ts:838` | 命令已确认，开始执行 |
| `ops_command_cancelled` | `shared.rs:66`（发射见 `shared.rs:857-858,871-872`） | `events.ts:841` | 命令已取消 |
| `ops_command_finished` | `shared.rs:67` | `events.ts:844` | 执行完成；output 缺失时前端调 `ops_get_exec_output` 补拉 |
| `ops_db_command_pending` | `config/db_confirm.rs:25`（sink 注入见 `lib.rs:845-855`） | `events.ts:847` | 数据源 SQL 待确认（确认卡，payload 带 datasourceId / sql / risk / messageId） |
| `ops_db_command_confirmed` / `ops_db_command_cancelled` | `db_confirm.rs:26-27` | `events.ts:850,853` | SQL 确认 / 取消（含超时与重启自动取消） |
| `ops_db_command_finished` | `db_confirm.rs:28`（执行层调用 `emit_finished`） | `events.ts:856` | SQL 执行终态（含结果/错误），SQL 控制台据此补结果 |
| `ops_session_title_updated` | `commands/ops/mod.rs:346` | `events.ts:859` | 会话标题自动生成后更新侧栏 |
| `ops_alert_analyzed` | `config/ops_alert_analyzer.rs:308` | `DashboardPage.vue:148` | 告警分析完成后刷新仪表盘 |
| `ops_alert_report_generated` | `config/ops_alert_report.rs:140` | `ReportsPage.vue:204` | 告警分析报告生成完成（每条排查成功一份），payload 带 `type` 字段（`alert` 服务器 / `db_alert` 数据源），ReportsPage 监听并自动刷新报表列表 |
| `ops_scan_progress` | `config/ops_scan_engine.rs:213`（AppHandle 注入见 `lib.rs:805-818`） | `stores/scan.ts:117` | 「立即扫描」进度（已执行规则数 / 规则总数） |
| `ops_desktop_notify` | `config/notify/channel.rs:179` | **前端无订阅** | 桌面通知渠道事件，前端未监听，桌面通知实际不可见（已知缺口） |
| `skin-changed` | `commands/skin.rs` 多处、`handler/skin_event.rs:23` | `config/pinia/skin.ts:154` | 皮肤热更新 |
| `mcp-oauth-authorize` / `mcp-tools-changed` | MCP 授权/工具刷新 | `McpSettingsPanel.vue:225,229` | 打开授权 URL / 刷新工具列表 |
| `update:status-changed` | 更新器 | `AboutPanel.vue:32` | 下载进度 |

> `ops_command_blocked` / `ops_command_risk` / `ops_command_progress` 三个预留常量（从未推送）已从 `shared.rs` 删除，前端对应监听同步移除（如实标注）。

### 7.8 关键交互

- **命令确认流**：智能体识别到需确认的运维命令 → 后端发 `ops_command_pending`（携带 messageId/intent/risk）→ 前端渲染审查卡 → 用户点确认/取消 → 调 `ops_chat_confirm` / `ops_chat_cancel` → 后端发 `confirmed`/`cancelled`/`finished` 更新卡片。critical 级命令在后端直接拦截（走审计 `blocked`），前端 `blocked` 事件监听为预留。
- **事件路由**：`stores/chat/events.ts` 维护 `byConfirmId` / `byExecutorId` / `byToolCallId` / `bySubAgentInvocation` 等索引 Map，把事件定位到具体消息节点。
- **审计查询**：kw/risk/status 变更 200ms 防抖重新查询（`stores/audit.ts:47-50`）。
- **网关状态卡 / 仪表盘**：均 60s 定时刷新；仪表盘另监听 `ops_alert_analyzed` 即时刷新。
- **皮肤热更新**：`skin-changed` 事件触发前端重新加载激活皮肤的 CSS 变量，无需重启。
- **微信会话失效可见性**：网关 `errcode=-14` 且有限恢复失败后，渠道置类型化 `sessionExpired` 标志并退出长轮询；通道配置页据此把状态显示为「会话已失效」并提示重新扫码，后端另每 10s 轮询该标志、由可用变失效时弹一次桌面通知（见 03 篇 §4.14）。
- **告警分析报告**：ReportsPage 的第 4 种报表类型 `alert`（`ReportsPage.vue:27`）——**无手动生成入口**，报告由后端在每条告警排查成功（done）后即时生成（正文=智能体最终回答），完成经 `ops_alert_report_generated` 事件自动刷新列表；列表项以生成时间（createdAt）为主标题，一天可有多份；正文 Markdown 渲染（MarkdownContent），不显示统计摘要，不提供 Excel 导出（导出按钮仅 `type !== 'alert'` 时显示，`ReportsPage.vue:308`）。
