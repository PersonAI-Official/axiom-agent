# 数据源契约 · 监控分组

servers、metricLatest、metricSeries、services、alerts、alertStats、gatewayStatus。
全部只读；调用方式统一为 `await window.axiom.getData(source, params)`。

## servers — 服务器资产列表

- 参数：无
- 返回 `OpsServer[]`，每条字段：

| 字段 | 类型 | 说明 |
|------|------|------|
| id | string | 服务器 ID（metricSeries/services 等按此关联） |
| name | string | 名称 |
| host / port | string/number | 地址与端口 |
| distro | string | 操作系统发行版 |
| tags | string | 标签，逗号分隔 |
| location | string | 位置 |
| status | string | `online` / `warning` / `offline` |
| lastConnectedAt | string? | 最近连接时间 |
| groupId | string | 所属分组 ID（空 = 未分组） |

- 示例：`const servers = await window.axiom.getData('servers')`
- 注意：凭证字段不会返回；组件只展示，不拼接连接信息

## metricLatest — 全部服务器最新采样

- 参数：无
- 返回 `OpsMetricPoint[]`，每条字段：

| 字段 | 类型 | 说明 |
|------|------|------|
| serverId | string | 服务器 ID，与 servers 关联 |
| cpu / memory / disk | number | CPU / 内存 / 根分区磁盘使用率 % |
| netIn / netOut | number | 网络出入速率 KB/s |
| diskRead / diskWrite | number | 磁盘读写速率 KB/s |
| netLatency | number | 网络延迟 ms |
| netLoss | number | 丢包率 % |
| loadAvg | string | 负载，如 `"0.42, 0.58, 0.71"` |
| uptimeSeconds | number | 运行秒数 |
| cpuCores | number | CPU 核心数 |
| memoryTotalMb / diskTotalMb | number | 内存 / 磁盘总量 MB |
| connections | number | TCP 连接总数 |
| tcpTimeWait | number | TIME_WAIT 连接数 |
| maxConns | number | ulimit 最大连接数（0 = 不可用） |
| maxBandwidth | number | 网络最大带宽 KB/s（0 = 不可用） |

- 示例：`const pts = await window.axiom.getData('metricLatest')`
- 注意：离线服务器可能没有最新采样点，展示占比类数据前先与 servers 的 status 比对

## metricSeries — 指标趋势序列

- 参数：`{ serverId: string, minutes?: number }`（minutes 缺省 60）
- 返回 `OpsMetricPoint[]`，字段同 metricLatest，按时间升序
- 示例：`const series = await window.axiom.getData('metricSeries', { serverId: servers[0].id, minutes: 60 })`
- 用途：sparkline 迷你趋势；组件内用内联 canvas/polyline 绘制，禁止引入外部图表库

## services — 服务/容器状态基线

- 参数：`{ serverId: string }`
- 返回 `OpsServerService[]`：

| 字段 | 类型 | 说明 |
|------|------|------|
| id / serverId | string | 记录与服务器 ID |
| name | string | 服务名/容器名 |
| installType | string | `direct` / `docker` / `podman` |
| status | string | `running` / `failed` / `stopped` |
| statusText | string | 原始状态文案（如 `Up 2 hours`） |
| probeUrl | string? | 绑定的 HTTP 探测 URL（空 = 未绑定） |
| lastChangeAt | string? | 最近状态变更时间 |

- 示例：`const svcs = await window.axiom.getData('services', { serverId: id })`

## alerts — 告警列表

- 参数：`{ serverId?: string, limit?: number }`（limit 缺省 20，宿主强制上限）
- 返回 `OpsAlert[]`：

| 字段 | 类型 | 说明 |
|------|------|------|
| id / serverId | string | 告警与服务器 ID |
| level | string | `critical` / `warning` / `info` |
| message | string | 告警内容 |
| resolved | number | 0 未恢复 / 1 已恢复 |
| analyzeStatus | string | `pending` / `analyzing` / `done` / `failed` / `skipped` |
| analysis | string? | 智能体排查结论 |
| createTime / updateTime | string? | 触发 / 更新时间 |

- 示例：`const alerts = await window.axiom.getData('alerts', { limit: 5 })`
- 注意：默认返回未恢复优先；critical 用醒目色，info 用弱化色

## alertStats — 告警统计

- 参数：`{ serverId?: string }`
- 返回 `{ total: number, done: number }`（未恢复总数与已排查数）
- 用途：统计环/角标；未排查数 = total - done

## gatewayStatus — 采集器状态

- 参数：无
- 返回 `{ online: number, total: number, lastSampleAt: string }` 语义字段（在线数/总数/最近采样时间）
- 用途：数据心跳卡，判断监控数据是否新鲜
