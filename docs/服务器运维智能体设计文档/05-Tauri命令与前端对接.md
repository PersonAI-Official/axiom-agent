# 05. Tauri 命令清单与前端对接

> 上级文档：[服务器运维模式实施方案](README.md)

## 6. Tauri 命令清单

新增运维命令模块（Tauri 命令层，`Res<T>` 统一响应包装，命令命名采用 snake_case）：

| 命令 | 说明 |
|------|------|
| `ops_server_list` / `ops_server_add` / `ops_server_update` / `ops_server_delete` | 资产 CRUD（`add` 携带 `authType`/`credential`，凭证写入密钥表后只留 `secret_key_id`） |
| `ops_server_test_connection` | SSH 连接测试（新增/编辑时） |
| `ops_server_refresh` | 手动触发单台/全部指标刷新 |
| `ops_metric_series` | 仪表盘监控序列（近 60 分钟聚合） |
| `ops_alert_list` | 告警列表（未恢复优先） |
| `ops_chat_session_list` / `ops_chat_session_create` / `ops_chat_session_delete` / `ops_chat_session_bind_servers` | 会话管理 |
| `ops_chat_send` | 发送消息（驱动运维智能体，AGUI 事件流回推） |
| `ops_chat_confirm` / `ops_chat_cancel` | 待执行命令确认/取消（所有等级命令均需确认） |
| `ops_get_exec_output` | 后台执行输出/退出码补拉（`ops_command_finished` 事件 output 缺失时前端调用） |
| `ops_audit_list` | 审计多条件分页查询（`OpsAuditQueryFilter`：keyword/risk/status/serverId/时间范围 + page/size → `OpsAuditLogPage`） |
| `ops_backup_list` / `ops_backup_content` / `ops_backup_restore` | 远程备份列表/版本内容/恢复（委托 `ops_handlers.backup_handler()`；restore 走「直连执行」通道 `restore_remote_backup_direct`，跳过对话确认流，仍保留恢复前再备份与审计，confirmed_by='user'） |
| `get_scene_mode` / `set_scene_mode` | 场景模式配置（读写 `system_config.sceneMode`，默认 `free`，校验值 ∈ free/ops，同步刷 `system_config_cache`） |
| `ops_gateway_status` | 网关状态卡（在线数 online+warning / 总数 + 最近采样时间） |
| 定时任务命令（schedule 模块） | 巡检任务 CRUD，前端按运维助手（`role_name='ops-assistant'`）过滤 |

## 7. 前端对接设计

| 位置 | 设计 |
|------|------|
| 新增 API 封装 ops 模块 | 上述命令的 `invokeCommand` 封装，注册进 `apiList` |
| 运维前端类型与元数据 | `RiskLevel` 采用五档（`safe / low / medium / high / critical`，对应 无风险/低/中/高/非常危险），`riskMeta` 提供五档标签与色调（very-high 用 danger、medium 用 warn）；快捷指令模板的风险标注同步采用五档 |
| 服务器 store | 数据源接入 `ops_server_*` 命令；`detail` 指标来自 `ops_metric_series`，最近操作来自 `ops_audit_list`（按 serverId 取前 5 条，action=command / user=operator / ts=createTime） |
| 对话 store | 消息经 `ops_chat_send` 发送并监听 AGUI 事件（TEXT_MESSAGE_* 按 messageId upsert，ops_command_* 按 messageId/executorId 路由）；命令审查卡提供确认/取消按钮（`pending` 状态的命令一律显示，critical 拦截除外），风险徽标颜色随等级区分，供用户确认决策参考 |
| 审计 store + 审计页 | 经 `ops_audit_list` 服务端分页查询（kw/risk/status 变更 200ms 防抖重新查询，单页 limit 100）；风险筛选五档；列表不设「用户」列、设「解释」列（`explanation` 字段），详情弹窗同步 |
| 仪表盘页 | 告警/指标数据接入 `ops_alert_list` / `ops_metric_series`；告警项展示「智能体分析」摘要（`analysis` 字段），点击可进入自动排查会话 |
| 场景模式 store | 启动时 `get_scene_mode` 读后端（localStorage 降级为启动缓存）；`setMode` 时 `set_scene_mode` 写后端，失败保留本地并 ElMessage 提示 |
| 系统设置面板 | 新增「运维助手提示词」多行编辑项：经 `get_config_list` / `update_system_config` 读写 `opsAgentSoul`，保存后刷新配置缓存即时生效（见 §5.1） |
| 运维外壳（OpsShell）网关状态卡 | 数据接入 `ops_gateway_status`（在线数/总数 + 最近采样时间，60s 定时刷新） |
| 新增定时任务页 + 任务 store | 定时任务页：任务列表/cron/内容/启删，数据走 schedule 命令（按运维助手过滤），页面与导航/路由一并交付 |
| 新增文件备份页 + 备份 store | 文件备份页接入 `ops_backup_*` 命令：列表本地过滤（量小）、内容预览按需拉取（modified/deleted 取 old 版本，added 取 new）、恢复走直连通道（回滚 old 版本，恢复前后端自动再备份） |

页面 UI 布局保持不变，仅接入数据源并提供确认按钮与告警分析展示；新增服务器弹窗提供「认证方式 + 密码/私钥」字段（密码用 password 输入框，私钥用多行文本域），凭证仅存密钥表、前端不回显。
