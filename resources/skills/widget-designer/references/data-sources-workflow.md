# 数据源契约 · 工作流分组

findings、scanTasks、reports、auditLogs、backups、schedules、todos、notifications。全部只读。

## findings — 安全扫描隐患

- 参数：`{ page?: number, size?: number, status?: string }`（宿主强制 size 上限）
- 返回 `FindingPage`：`{ records: Finding[], total: number }`
- Finding 常用字段：`id`、`serverId`、`ruleName`（规则名）、`level`（隐患等级）、`status`（`open`/`resolved`/`ignored`）、`detail`、`createTime`
- 用途：安全隐患统计卡（未处理数 + 高危列表）

## scanTasks — 扫描任务状态

- 参数：无
- 返回 `ScanTaskVo[]`：`id`、`name`、`enabled`、`cron`、`lastRunTime`、`nextRunTime`
- 用途：巡检任务节奏卡

## reports — 巡检/告警报告

- 参数：`{ reportType: string, limit?: number }`（`reportType` 如 `daily` 巡检 / `alert` 告警分析）
- 返回 `ReportVo[]`：`id`、`reportType`、`title`、`summary`（摘要）、`createTime`
- 用途：最新报告卡；需要正文时引导用户在报告页查看，组件只展示摘要

## auditLogs — 审计流水

- 参数：`{ page?: number, size?: number }`（宿主强制 size ≤ 50）
- 返回 `OpsAuditLogPage`：`{ records: OpsAuditLog[], total: number }`
- OpsAuditLog 常用字段：`serverName`、`command`、`risk`（`safe`/`low`/`medium`/`high`/`critical`）、`status`（`success`/`failed`/`blocked`）、`createTime`
- 用途：最近操作流水卡；risk 高的行用警示色

## backups — 远程备份记录

- 参数：`{ serverId?: string, filePath?: string }`
- 返回 `OpsRemoteBackupEntry[]`：`fileUuid`、`serverId`、`filePath`、`changeType`（`added`/`modified`/`deleted`）、`createTime`
- 用途：最近文件变更卡；恢复操作引导用户回对话完成

## schedules — 定时任务

- 参数：`{ page?: number, size?: number }`
- 返回 `ScheduleTask` 分页：`records` 内常用 `id`、`name`、`cronExpression`、`taskContent`、`enabled`
- 用途：定时任务看板卡；增删改引导用户回对话完成

## todos — 待办清单

- 参数：`{ page?: number, size?: number }`
- 返回分页 `{ records: TodoItemPo[], total: number }`
- TodoItemPo：`id`、`title`、`description`、`status`（`pending`/`in_progress`/`completed`）、`sortOrder`
- 用途：今日待办卡；完成状态用删除线/对勾区分

## notifications — 未读应用通知

- 参数：无
- 返回 `NotificationItem[]`：`id`、`title`、`content`、`createTime`
- 用途：未读通知滚动卡
