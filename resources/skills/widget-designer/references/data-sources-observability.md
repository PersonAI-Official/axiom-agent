# 数据源契约 · 可观测分组

`metricSources`、`traceSources`（来源清单）、`promql`（指标查询）、`traces`（链路查询）。全部只读；调用方式统一为 `await window.axiom.getData(source, params)`。

**指标源 / 链路源供智能体工具与看板查询使用，不参与服务器采集**（服务器指标采集恒为 SSH 脚本）。两者均**仅高级使用等级可用**：等级不足时 Promise reject，看板须 catch 并显示占位文案。

## 多源与源编码（先读这一节）

用户在 设置 → 运维配置 → 采集 里可以配置**多个**源（开发 / 测试 / 正式各一个），每个源有**唯一编码 `code`**（字母、数字、下划线、短横线，1-64 字符）。**编码在各自分组内唯一**：指标源与链路源的编码空间互相独立（同一个 `dev` 可以同时是指标源与链路源）。

因此看板组件**不要硬编码任何源或地址**，按这个三步走：

1. **读清单**：`getData('metricSources')` / `getData('traceSources')` 拿源清单；
2. **渲染选择器**：组件的下拉/标签页等选择器选项来自清单（`code` 作为值、`name` + `tags` 作为展示），用户切换后记住选中的 `code`；
3. **按编码查询**：把选中的 `code` 传给 `promql` / `traces`，不同选择各自取数（缓存按 `数据源 + 参数` 分键，含 `code`，切换编码会立即重新取数，不会读到上一个源的数据）。

**`code` 必填**（组件视角）：

- 组件**必须**显式传 `code`（来自清单桥的选择器）。不传 `code` 时后端按「默认源」处理——这**只**为兼容控制台，多源环境下会静默查到错误的源，视为组件 bug。
- 传了**不存在**的编码、或该分组**一个源都没有**时，Promise reject，错误文案里带可用编码；看板须把错误显示出来（如「数据源错误：未找到编码为 prod 的指标源（可用编码：default、dev）」），**不要显示空数据占位**。
- 不要为组件注入缺省编码：用户选错源时应当看到明确错误，而不是看到别的源的数据。

### metricSources — 指标源清单

- 参数：无（固定查 `kind='metric'`）
- 返回 `ObsSourceVo[]`（**不含 token**），字段：

| 字段 | 类型 | 说明 |
|------|------|------|
| id | number | 内部 ID，仅用于展示排序，不要当作编码用 |
| code | string | **唯一编码**（传给 `promql` 的值） |
| kind | string | 固定 `metric` |
| name | string | 展示名（可为空串） |
| tags | string[] | 标签（可空数组），可用于筛选/分组展示 |
| apiType | string | `prometheus`（Prometheus 原生）/ `custom`（业务封装自定义端点） |
| baseUrl | string | API 地址，可展示为「数据来源」小字 |
| seriesPath | string | 业务封装信封路径，可空 |
| authScheme | string | `none` / `bearer`（用于展示「鉴权」状态） |
| hasToken | boolean | 是否已配置 Token（**明文永远不下发**） |
| allowlist | string | 出网白名单（每行一条），可空 |
| tagQueries | string | 标签发现查询，可空 |
| allowIntranet | boolean | 是否允许访问内网地址 |
| remark | string | 备注，可空 |
| createTime / updatedAt | string \| 缺失 | 展示「更新于」用，可能缺省，做好空值兜底 |

### traceSources — 链路源清单

- 参数：无（固定查 `kind='trace'`）；返回结构与 `metricSources` 相同，`kind` 为 `trace`，`apiType` 固定 `jaeger`

### 选择器示例（清单 → 查询）

```js
// 1) 清单桥渲染选择器（同一组件内两个 kind 各拉一次即可）
const metricSources = await window.axiom.getData('metricSources')
const select = document.createElement('select')
metricSources.forEach((s) => {
  const opt = document.createElement('option')
  opt.value = s.code
  opt.textContent = s.tags.length ? `${s.code} · ${s.name}（${s.tags.join('/')}）` : `${s.code} · ${s.name}`
  select.appendChild(opt)
})

// 2) 用户选择后按编码查询；错误必须显示出来，不能吞成空数据
async function refresh(code) {
  try {
    const series = await window.axiom.getData('promql', { code, query: 'up', rangeMinutes: 5, stepSecs: 15, limit: 20 })
    render(series)
  } catch (err) {
    showError(err.message)   // 例如「未找到编码为 prod 的指标源（可用编码：default、dev）」
  }
}
select.addEventListener('change', () => refresh(select.value))
```

## promql — PromQL 指标查询

- 参数：`{ code: string, query: string, rangeMinutes?: number, stepSecs?: number, limit?: number }`

| 参数 | 类型 | 缺省 | 说明 |
|------|------|------|------|
| code | string | 必填（见上） | 目标指标源编码，来自 `metricSources` 清单 |
| query | string | 必填 | PromQL 原文，直接交给该指标源执行 |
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
  code: 'default',
  query: 'sum(rate(node_cpu_seconds_total{mode="idle"}[5m])) by (instance)',
  rangeMinutes: 5, stepSecs: 15, limit: 20,
})
// 单序列最新值：series[0]?.points?.at(-1)?.[1]
// 序列名：按 labels 中的 instance / job / application 归并展示
```

- 用途：近实时指标卡、多序列趋势、TOP N 排行（sparkline 用内联 canvas/polyline 绘制，禁止外部图表库）
- 注意：序列可能为空数组（选择器不匹配）→ 显示「暂无数据」占位；`__name__` 也可能出现在 labels 中

## traces — 链路查询

- 参数：`{ code: string, traceId?, service?, operation?, state?, minDurationMs?, startMs?, endMs?, lookbackMinutes?, limit? }`

| 参数 | 类型 | 缺省 | 说明 |
|------|------|------|------|
| code | string | 必填（见上） | 目标链路源编码，来自 `traceSources` 清单 |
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
  code: 'default',
  service: 'order-service', state: 'error', minDurationMs: 500, lookbackMinutes: 30, limit: 15,
})
const traces = JSON.parse(res.raw || '{}').data || []
// 每条：traceID、spans[].operationName、spans[].duration（微秒 → ms 除以 1000）
```

- 示例（按 TraceID 精确查询）：

```js
const one = await window.axiom.getData('traces', { code: 'dev', traceId: 'a1b2c3d4e5f6', limit: 1 })
```

- 用途：近实时链路流水（服务、操作、耗时、错误标记）
- 注意：链路源只支持标准协议（Jaeger HTTP API），不支持业务封装 / 自定义端点；`JSON.parse` 失败或 `data` 为空时显示「暂无链路」占位，不要整卡空白

## 刷新与限流

秒级轮询（近实时）：宿主按「数据源 + 参数」分键做 3 秒限流缓存——参数相同才复用上次结果，参数不同（如同一看板里不同 `code` 或不同 query 的多个面板）各自独立取数、互不串数据。看板轮询间隔取 5~15 秒即可，不要低于 3 秒。

## 出网安全（与 `http` 源的区别）

`promql` / `traces` **不经过**看板 HTTP 白名单（`http` 源专用的那道域名白名单）：它们走**该源自己在 设置 → 运维配置 → 采集 里配置的出网白名单**与服务端 `http_egress` 校验（内网/明文等策略）。

- 该源白名单为空或目标域名不在其中 → 出网被拒，`getData` reject，错误原因原样透出给组件；
- 组件要把这类错误显示出来（「数据源错误：…」），**不要静默显示空数据**；
- 组件无法、也不需要知道源里的 Token：清单桥不下发 Token，鉴权由宿主侧按 `code` 处理。