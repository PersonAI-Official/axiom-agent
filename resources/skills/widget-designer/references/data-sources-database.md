# 数据源契约 · 数据库分组

datasources、dbMetricLatest、dbMetricSeries。全部只读。

## datasources — 数据库数据源列表

- 参数：无
- 返回 `OpsDatasource[]`，每条字段：

| 字段 | 类型 | 说明 |
|------|------|------|
| id | string | 数据源 ID（dbMetric* 按此关联） |
| name | string | 名称 |
| dbType | string | `mysql` / `mariadb` / `postgresql` / `sqlite` / `mssql` / `redis` |
| host / port | string/number | 连接地址与端口（sqlite 为文件路径/0） |
| database | string | 库名 / 连接参数 |
| status | string | `online` / `warning` / `offline` |
| tags / location | string | 标签（逗号分隔）与位置 |
| sslMode | string | SSL 模式 |
| lastConnectedAt | string? | 最近连接时间 |
| groupId | string | 所属分组 ID |

- 示例：`const dss = await window.axiom.getData('datasources')`
- 注意：凭证字段不会返回

## dbMetricLatest — 全部数据源最新水位

- 参数：无
- 返回 `OpsDatasourceMetric[]`，常用字段：

| 字段 | 类型 | 说明 |
|------|------|------|
| datasourceId | string | 数据源 ID |
| connected | number | 1 连通 / 0 失败 |
| latencyMs | number | 探测延迟 ms |
| activeConns / maxConns | number | 当前连接数 / 上限 |
| connUsedPct | number | 连接使用率 % |
| threadsRunning | number | 活跃会话数 |
| qps / tps | number | 每秒查询 / 事务数 |
| slowQueries | number | 窗口内慢查询数 |
| deadlocks | number | 窗口内死锁数 |
| bufferPoolHitRatio | number | 缓冲池命中率 % |

- 示例：`const ms = await window.axiom.getData('dbMetricLatest')`

## dbMetricSeries — 数据源水位序列

- 参数：`{ datasourceId: string, minutes?: number }`（minutes 缺省 60）
- 返回 `OpsDatasourceMetric[]`，字段同 dbMetricLatest，按时间升序
- 用途：连接数/QPS 迷你趋势
