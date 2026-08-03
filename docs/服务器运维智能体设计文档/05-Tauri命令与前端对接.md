# 05. Tauri 命令清单与前端对接

> 上级文档：[服务器运维模式实施方案](README.md)

## 6. Tauri 命令清单

命令统一 `Res<T>` 响应包装，命名 snake_case，在 `lib.rs` 的 `generate_handler!` 宏中注册（共 138 个命令）。按功能分组如下：

### 6.1 系统配置（8 命令，commands/config.rs）

| 命令 | 说明 |
|------|------|
| `get_initialized_status` | 模型 + 嵌入模型是否已配置 |
| `get_system_id` | 系统唯一标识 |
| `get_config_list` | 全量列出配置，敏感值掩码 |
| `update_system_config` | 逐项 upsert（通用写入口） |
| `update_model_config` / `update_embedding_config` | 模型/嵌入模型专用写入口（含连通性校验） |
| `get_chat_models` / `get_embedding_vendors` | 可选模型与厂商列表 |

### 6.2 智能体配置（6 命令，commands/agent_config.rs）

| 命令 | 说明 |
|------|------|
| `get_agent_initialized_status` / `set_agent_initialized` | 运维助手初始化状态 |
| `update_workspace_config` / `get_workspace_config` | 工作空间路径 |
| `get_agent_soul_content` / `update_agent_soul_content` | 运维助手灵魂内容（`soulContent` 配置项） |

### 6.3 服务器资产与 SSH（5 命令，commands/ops.rs）

| 命令 | 说明 |
|------|------|
| `ops_server_list` / `ops_server_add` / `ops_server_update` / `ops_server_delete` | 资产 CRUD（`add` 携带 `authType`/`credential`，凭证直接存 `ops_server.credential`） |
| `ops_server_test_connection` | SSH 连接测试（新增/编辑时） |

### 6.4 指标采集与告警（4 命令，commands/ops.rs）

| 命令 | 说明 |
|------|------|
| `ops_server_refresh` | 手动触发单台/全部指标刷新 |
| `ops_metric_series` | 仪表盘监控序列（近 N 分钟） |
| `ops_metric_latest` | 全部服务器最新采样 |
| `ops_alert_list` | 告警列表（未恢复优先） |

### 6.5 运维助手与对话（14 命令，commands/ops.rs）

| 命令 | 说明 |
|------|------|
| `ops_agent_ensure` | 确保运维助手已初始化 |
| `ops_chat_session_list` / `ops_chat_session_create` / `ops_chat_session_delete` | 会话管理 |
| `ops_chat_session_archive` | 会话归档 |
| `ops_chat_session_bind_servers` | 绑定目标服务器 |
| `ops_chat_session_search` | 会话搜索 |
| `ops_session_set_favorite` | 会话收藏 |
| `ops_chat_session_export` | 导出会话 |
| `ops_chat_history` | 加载历史消息 |
| `ops_chat_send` | 发送消息（驱动运维智能体，AGUI 事件流回推） |
| `ops_chat_confirm` / `ops_chat_cancel` | 待执行命令确认/取消 |
| `ops_chat_stop` | 停止当前会话执行 |

### 6.6 执行输出与审计（3 命令，commands/ops.rs）

| 命令 | 说明 |
|------|------|
| `ops_get_exec_output` | 后台执行输出/退出码补拉 |
| `ops_audit_list` | 审计多条件分页查询 |
| `ops_gateway_status` | 网关状态卡（在线数/总数 + 最近采样时间） |

### 6.7 远程备份（3 命令，commands/ops.rs）

| 命令 | 说明 |
|------|------|
| `ops_backup_list` / `ops_backup_content` / `ops_backup_restore` | 远程备份列表/版本内容/恢复（restore 走直连执行通道） |

### 6.8 通知渠道（9 命令，commands/ops_notify.rs）

| 命令 | 说明 |
|------|------|
| `ops_notify_channel_list` / `ops_notify_channel_create` / `ops_notify_channel_update` / `ops_notify_channel_delete` | 渠道 CRUD |
| `ops_notify_channel_set_enabled` | 启用/停用 |
| `ops_notify_channel_test` | 测试发送 |
| `ops_notify_log_list` / `ops_notify_log_by_alert` | 通知日志查询 |
| `ops_server_update_notify_channels` | 服务器绑定通知渠道 |

### 6.9 快捷操作（5 命令，commands/ops_quick_action.rs）

| 命令 | 说明 |
|------|------|
| `ops_quick_action_list` / `ops_quick_action_save` / `ops_quick_action_delete` | 快捷指令模板 CRUD |
| `ops_quick_action_run` | 执行快捷指令 |
| `ops_quick_diagnose` | 一键诊断 |

### 6.10 服务器分组（9 命令，commands/ops_server_group.rs）

| 命令 | 说明 |
|------|------|
| `ops_group_tree` / `ops_group_save` / `ops_group_delete` | 分组树 CRUD |
| `ops_server_move_group` | 服务器移动分组 |
| `ops_server_update_env` | 更新环境标签 |
| `ops_dynamic_rule_list` / `ops_dynamic_rule_save` / `ops_dynamic_rule_delete` / `ops_dynamic_rule_refresh` | 动态分组规则 |

### 6.11 预测分析（8 命令，commands/ops_prediction.rs）

| 命令 | 说明 |
|------|------|
| `ops_prediction_list_by_metric` / `ops_prediction_get` / `ops_prediction_all` | 预测结果查询 |
| `ops_metric_hourly_series` / `ops_metric_daily_series` | 小时级/日级聚合序列 |
| `ops_prediction_run` | 触发预测 |
| `ops_metric_aggregate_now` | 当前聚合快照 |
| `ops_analysis_capacity` | 容量建议分析 |

### 6.12 文件版本控制（5 命令，commands/ops_file_version.rs）

| 命令 | 说明 |
|------|------|
| `ops_file_snapshot` | 创建文件快照 |
| `ops_file_history` | 文件版本历史 |
| `ops_file_version_content` | 版本内容 |
| `ops_file_diff` | 版本间 diff |
| `ops_file_rollback` | 回滚到指定版本 |

### 6.13 运维报表（4 命令，commands/ops_report.rs）

| 命令 | 说明 |
|------|------|
| `ops_report_list` / `ops_report_get` | 报表列表/详情 |
| `ops_report_generate` | 手动生成报表（daily/weekly/monthly） |
| `ops_report_export_excel` | 导出 Excel |

### 6.14 定时任务（6 命令，commands/schedule.rs）

| 命令 | 说明 |
|------|------|
| `list_schedule_tasks` / `page_schedule_tasks` / `get_schedule_task_by_id` | 任务列表/分页/详情 |
| `create_schedule_task` / `update_schedule_task` / `delete_schedule_task` | 任务 CRUD |

### 6.15 授权认证（10 命令，commands/server_auth.rs）

| 命令 | 说明 |
|------|------|
| `get_server_auth_status` / `get_bootstrap_status` / `get_token_status` | 登录态聚合查询 |
| `create_auth_session` / `get_auth_session` / `cancel_auth_session` | 认证会话 |
| `save_auth_result` / `logout_server_auth` / `refresh_auth_token` | 登录结果保存/登出/token 刷新 |
| `get_account_info` | 账户信息 |

### 6.16 本地备份管理（5 命令，commands/backup.rs）

| 命令 | 说明 |
|------|------|
| `list_backup_conversations` / `list_backup_files` / `list_backup_versions` | 备份浏览 |
| `get_backup_content` | 备份内容 |
| `restore_backup` | 恢复备份 |

### 6.17 皮肤管理（17 命令，commands/skin.rs）

| 命令 | 说明 |
|------|------|
| `list_skins` / `get_skin` / `get_active_skin` / `activate_skin` | 列表/详情/激活 |
| `install_skin` / `import_skin` / `install_skin_files` | ZIP 安装/路径导入/文件直装 |
| `save_skin` / `create_skin` / `uninstall_skin` / `export_skin` | 编辑/新建/卸载/导出 |
| `read_skin_resource` / `write_skin_resource` | 资源读写 |
| `list_market_skins` / `get_market_skin` / `download_market_skin` | 皮肤市场 |
| `ai_generate_skin` | AI 生成皮肤 |

### 6.18 移动端中继（3 命令，commands/relay.rs）

| 命令 | 说明 |
|------|------|
| `get_relay_config` / `update_relay_config` | 中继配置读写 |
| `get_relay_status` | 连接状态 |

### 6.19 检查更新（4 命令，commands/updater.rs）

| 命令 | 说明 |
|------|------|
| `get_app_version` / `check_update` / `start_download_update` / `get_update_status` | 版本检查与更新 |

### 6.20 基础命令（3 命令，lib.rs）

| 命令 | 说明 |
|------|------|
| `select_directory` | 选择目录 |
| `write_app_log` / `read_desktop_log` | 应用日志 |

### 6.21 技能管理（7 命令，commands/skill.rs）

| 命令 | 说明 |
|------|------|
| `page_skills` | 技能分页查询 |
| `list_skills` | 全量技能列表（名称 + 描述） |
| `get_skill_by_id` | 技能详情（含正文 SKILL.md 与资源文件清单） |
| `create_skill` | 创建技能（名称 + 描述） |
| `update_skill` | 更新技能基本信息 |
| `update_skill_content` | 更新技能正文内容（SKILL.md） |
| `delete_skill` | 删除技能及其资源 |

> **注**：本地文件操作（`localFile` 分类）与本地脚本执行（`localExec` 分类）为智能体工具，由 src-tauri 侧 handler 内部处理，不暴露独立 Tauri 命令。

## 7. 前端对接设计

### 7.1 API 封装

| 模块 | 路径 | 说明 |
|------|------|------|
| ops | `api/moudels/ops.ts` | 运维全部命令封装（资产/指标/告警/对话/审计/备份/通知/快捷操作/分组/预测/文件版本/报表/网关） |
| config | `api/moudels/config.ts` | 系统配置 + 智能体配置命令 |
| skin | `api/moudels/skin.ts` | 皮肤管理全部命令 |
| schedule | `api/moudels/schedule.ts` | 定时任务命令 |
| serverAuth | `api/moudels/serverAuth.ts` | 服务端认证命令 |
| updater | `api/moudels/updater.ts` | 版本更新命令 |
| skill | `api/moudels/skill.ts` | 技能管理命令（分页/列表/详情/创建/更新/删除） |

### 7.2 运维类型与元数据

- `RiskLevel`：五档（`safe / low / medium / high / critical`）
- `riskMeta`：五档标签与色调（safe=ok、low=info、medium=warn、high/critical=danger）
- `ExecStatus`：`success / failed / blocked / cancelled / pending`
- `BackupChangeType`：`added / modified / deleted`

### 7.3 页面结构

路由（`/ops` 下子路由）+ 弹窗页面（PageDialog 全屏弹窗）：

| 页面 | 路由/弹窗 | Store | 说明 |
|------|-----------|-------|------|
| 对话运维 | `/ops/chat`（主区域） | `useOpsChatStore` | 消息列表、快捷指令、输入框、会话侧栏、收藏/归档/导出 |
| 运维仪表盘 | `/ops/dashboard` | `useOpsServersStore` | 服务器统计、告警列表、网关状态卡（60s 刷新） |
| 服务器管理 | `/ops/servers` | `useOpsServersStore` | 资产列表、标签过滤、SSH 凭证、连接测试、详情抽屉 |
| 定时任务 | `/ops/schedule` | `useOpsScheduleStore` | 巡检任务 CRUD |
| 文件备份 | `/ops/backup` | `useOpsBackupStore` | 远程备份列表/预览/直连恢复 |
| 审计日志 | `/ops/audit` | `useOpsAuditStore` | 服务端分页查询，风险/状态过滤 |
| 趋势分析 | 弹窗 | - | 小时级/日级聚合序列、预测结果、容量建议 |
| 配置版本 | 弹窗 | - | 文件快照历史、diff 对比、回滚 |
| 报表中心 | 弹窗 | - | daily/weekly/monthly 报表、Excel 导出 |

### 7.4 设置面板

设置对话框（SettingsDialog）含 6 个 Tab：

| Tab | 面板 | 说明 |
|-----|------|------|
| system | SystemSettingsPanel | System ID、Base URL、ReAct 参数、会话窗口 |
| ops | OpsSettingsPanel | 巡检开关/超时/自动告警、CPU/内存/磁盘阈值、失联判定 |
| soul | SoulSettingsPanel | 运维助手提示词编辑（`soulContent`） |
| model | ModelSettingsPanel | 对话模型/嵌入模型配置 |
| skin | SkinSettingsPanel + SkinMarketPanel + SkinEditorDialog | 皮肤列表/市场/编辑器 |
| about | AboutPanel | 版本信息、检查更新 |

通知渠道管理（NotifySettingsPanel）含 desktop/webhook/email/relay 四种渠道类型。

### 7.5 运维组件

| 组件 | 说明 |
|------|------|
| OpsShell | 运维主壳：导航栏、网关状态卡、会话侧栏 |
| ChatMessage | 对话消息渲染：命令审查卡（pending/confirmed/blocked/cancelled）、执行结果、工具调用 |
| Badge | 通用徽标（status/exec/risk） |
| Sparkline / StatCard / ResourceBar | 迷你图表/统计卡片/资源条 |
| ServerMultiSelect | 多选服务器下拉 |
| KnowledgeGraphDialog | 知识图谱可视化弹窗 |
| MarkdownContent | 流式 Markdown 渲染 |
| Drawer / Modal / PageDialog / PageHeader | 布局容器 |

### 7.6 关键交互

- 对话 store 监听 AGUI 事件（`agui-event`）和运维命令事件（`ops_command_pending`/`confirmed`/`cancelled`/`blocked`/`finished`），按 messageId/executorId 路由
- 命令审查卡：所有等级命令均显示确认/取消按钮，critical 拦截除外
- 审计 store：kw/risk/status 变更 200ms 防抖重新查询，单页 limit 100
- 网关状态卡：60s 定时刷新
- 桌面通知：监听 `ops_desktop_notify` 事件，通过 Tauri notification 展示
