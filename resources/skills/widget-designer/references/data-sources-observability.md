# 数据源契约 · 可观测分组

promql、traces。全部只读；调用方式统一为 `await window.axiom.getData(source, params)`。

两者均**仅高级使用等级可用**，且需先在 设置 → 运维配置 配置来源：`promql` 需外部指标源（Prometheus 原生 / 业务封装），`traces` 需标准协议链路源（Jaeger HTTP API）。未配置或等级不足时 Promise reject，看板须 catch 并显示占位文案。

刷新语义为**近实时（秒级轮询）**：宿主按「数据源 + 参数」分键做 3 秒限流缓存——参数相同才复用上次结果，参数不同（如同一看板里不同 query 的多个 promql 面板）各自独立取数、互不串数据。看板轮询间隔取 5~15 秒即可，不要低于 3 秒。

## promql — PromQL 指标查询

- 参数：`{ query: string, rangeMinutes?: number, stepSecs?: number, limit?: number }`

| 参数 | 类型 | 缺省 | 说明 |
|------|------|------|------|
| query | string | 必填 | PromQL 原文，直接交给已配置的指标源执行 |
| rangeMinutes | number | 5 | 查询时间范围（分钟），按范围查询时返回多采样点 |
| stepSecs | number | 15 | 采样步长（秒） |
| limit | number | 20 | 序列条数上限（宿主强制 ≤ 100） |

- 返回 `OpsMetricSeries[]`，每条字段：

| 字段 | 类型 | 说明 |
|------|------|------|
| labels | `[string, string][]` | 序列标签键值对（按 key 排序），如 `[["instance","10.0.0.1:9100"],["job","node-exporter"]]` |
| points | `[number, number][]` | 采样点 `[Unix 毫秒, 值]`，按时间升序 |

- 示例：

```js
const series = await window.axiom.getData('promql', {
  query: 'sum(rate(node_cpu_seconds_total{mode="idle"}[5m])) by (instance)',
  rangeMinutes: 5, stepSecs: 15, limit: 20,
})
// 单序列最新值：series[0]?.points?.at(-1)?.[1]
// 序列名：按 labels 中的 instance / job / application 归并展示
```

- 用途：近实时指标卡、多序列趋势、TOP N 排行（sparkline 用内联 canvas/polyline 绘制，禁止外部图表库）
- 注意：序列可能为空数组（选择器不匹配）→ 显示「暂无数据」占位；`__name__` 也可能出现在 labels 中

## traces — 链路查询

- 参数：`{ traceId?, service?, operation?, state?, minDurationMs?, startMs?, endMs?, lookbackMinutes?, limit? }`

| 参数 | 类型 | 缺省 | 说明 |
|------|------|------|------|
| traceId | string | - | 有值时按 TraceID 精确查询（优先于其他条件） |
| service / operation | string | - | 服务名 / 操作名过滤 |
| state | string | `all` | `all` / `error` / `success` |
| minDurationMs | number | - | 最小耗时（毫秒） |
| startMs / endMs | number | - | 时间范围（Unix 毫秒）；二者齐备时优先于 lookbackMinutes |
| lookbackMinutes | number | 30 | 回看窗口（分钟） |
| limit | number | 15 | 条数上限（宿主强制 ≤ 100） |

- 返回 `{ raw: string, truncated: boolean, elapsedMs: number, authScheme: string, requestUrl: string }`：`raw` 为链路源原始响应文本（超长会截断），需自行 `JSON.parse`
- 标准 Jaeger HTTP API 响应形状（`GET /api/traces`）：`{ "data": [ { "traceID": "...", "spans": [ ... ], "processes": { ... } } ] }`；span 常用字段 `operationName`、`duration`（微秒）、`startTime`（微秒）、`tags`（数组，含 `error=true` 等）
- 示例：

```js
const res = await window.axiom.getData('traces', {
  service: 'order-service', state: 'error', minDurationMs: 500, lookbackMinutes: 30, limit: 15,
})
const traces = JSON.parse(res.raw || '{}').data || []
// 每条：traceID、spans[].operationName、spans[].duration（微秒 → ms 除以 1000）
```

- 示例（按 TraceID 精确查询）：

```js
const one = await window.axiom.getData('traces', { traceId: 'a1b2c3d4e5f6', limit: 1 })
```

- 用途：近实时链路流水（服务、操作、耗时、错误标记）
- 注意：链路源只支持标准协议（Jaeger HTTP API），不支持业务封装 / 自定义端点；`JSON.parse` 失败或 `data` 为空时显示「暂无链路」占位，不要整卡空白