# 数据源契约 · 可观测分组

`metricSources`、`traceSources`（来源清单）、`traceServices`（链路服务清单）、`metricTags`（指标标签深钻）、`promql`（指标查询）、`traces`（链路查询）。全部只读；调用方式统一为 `await window.axiom.getData(source, params)`。

**指标源 / 链路源供智能体工具与看板查询使用，不参与服务器采集**（服务器指标采集恒为 SSH 脚本）。两者均**仅高级使用等级可用**：等级不足时 Promise reject，看板须 catch 并显示错误文案。

## 错误契约（先读这一节）

`getData` 失败时 **reject 的是 `Error`**，`err.message` 就是**后端原始中文文案**（例如 `未找到编码为 nope-invalid 的指标源；可用编码：default`、`标准 Jaeger 查询需要服务名（service）`、`指标源 default 未填写地址，请先保存配置`）。看板组件必须把这句话显示出来：

```js
try {
  const series = await window.axiom.getData('promql', { code, query: 'up' })
  render(series)
} catch (err) {
  showError(err.message)   // ✅ 后端原始文案，用户能看懂「哪里配错了」
}
```

- **不要**显示空数据 / 空占位来掩盖失败（「不静默」是硬要求）：数据源出错时显示错误原因，而不是画一张空图。
- **不要**依赖 `err.msg`（历史写法，仍兼容，但新代码一律用 `err.message`）。
- 常见失败原因都有明确文案：编码不存在（含可用编码列表）、该分组一个源都没配置、源未填写地址、出网白名单未放行、目标不可达 / 超时 / 返回非预期结构。

## 多源与源编码（先读这一节）

用户在 设置 → 运维配置 → 采集 里可以配置**多个**源（开发 / 测试 / 正式各一个），每个源有**唯一编码 `code`**（字母、数字、下划线、短横线，1-64 字符）。**编码在各自分组内唯一**：指标源与链路源的编码空间互相独立（同一个 `dev` 可以同时是指标源与链路源）。

因此看板组件**不要硬编码任何源或地址**，按这个四步走：

1. **读清单**：`getData('metricSources')` / `getData('traceSources')` 拿源清单；
2. **渲染选择器**：组件的下拉/标签页等选择器选项来自清单（`code` 作为值、`name` + `tags` 作为展示），用户切换后记住选中的 `code`；
3. **按编码取上下文**：链路查询还要先 `getData('traceServices', { code })` 拿服务名列表（`traces` 条件检索要求 `service`）；指标侧可 `getData('metricTags', { code })` 拿标签维度；
4. **按编码查询**：把选中的 `code`（链路再加 `service`）传给 `promql` / `traces`，不同选择各自取数（缓存按 `数据源 + 参数` 分键，含 `code`，切换编码会立即重新取数，不会读到上一个源的数据）。

**`code` 必填**（组件视角）：

- 组件**必须**显式传 `code`（来自清单桥的选择器）。不传 `code` 时后端按「默认源」处理——这**只**为兼容控制台，多源环境下会静默查到错误的源，视为组件 bug。
- 传了**不存在**的编码、或该分组**一个源都没有**时，Promise reject，错误文案里带可用编码；看板须把错误显示出来（如「数据源错误：未找到编码为 prod 的指标源；可用编码：default, dev」），**不要显示空数据占位**。
- 不要为组件注入缺省编码：用户选错源时应当看到明确错误，而不是看到别的源的数据。

### metricSources — 指标源清单

- 参数：无（固定查 `kind='metric'`）
- 返回 `ObsSourceVo[]`（**不含 token**），字段：

| 字段 | 类型 | 说明 |
|------|------|------|
| id | number | 内部 ID，仅用于展示排序，不要当作编码用 |
| code | string | **唯一编码**（传给 `promql` / `metricTags` 的值） |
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

### traceServices — 链路服务清单

- 参数：`{ code?: string }`（`code` 缺省 = 默认链路源；组件应始终传清单里选中的编码）
- 返回 `{ services: string[], supported: boolean, elapsedMs: number, authScheme: string, requestUrl: string }`
  - `services`：该链路源已知的服务名列表（标准 Jaeger `/api/services`）
  - `supported: false`：该链路源不支持服务列表查询（此时 `traces` 仍需手工填 `service`，或改用 `traceId` 精确查询）
- 用途：**渲染「服务」选择器**。`traces` 做条件检索时 `service` 必填（不填后端 reject：`标准 Jaeger 查询需要服务名（service）`），所以链路面板的标准链路是 **选源 → 拉服务列表 → 选服务 → 查链路**。

### metricTags — 指标标签深钻

- 参数：`{ code?: string, refresh?: boolean }`
  - `code` 缺省 = 默认指标源；组件应始终传清单里选中的编码
  - `refresh` 缺省 `false` = **命中后端 30 分钟 TTL 缓存**（推荐）；`true` = 强制重新发现（会真实请求该源，轮询间隔别低于 60s）
- 返回 `{ refreshedAt: string, totalLabels: number, labels: [{ name: string, values: string[], totalValues: number }] }`（全量返回，不截断）
- 用途：让用户点选标签维度、拼 `{job="…"}` 这类选择器，再交给 `promql`
- 该源**未配置** `tagQueries` **不是错误**：后端始终会执行内置默认查询（`up`）再合并配置的查询，因此仍可能返回标签。真正的错误来自源解析与出网：编码不存在、该分组无源、源未填写地址、白名单未放行、目标不可达 / 超时、响应非预期结构——这些都会 reject，**把 `err.message` 显示出来**（例如 `未配置指标源：请先在「系统配置 → 运维配置 → 采集」中添加并保存`、`指标源 dev 未填写地址，请先保存配置`）。
- 查询成功但确实没有标签时返回 `labels: []`（`totalLabels: 0`）——这是「查到了，只是没有」，可以显示「未发现标签」，与「查询失败」区分开。

## 完整示例：链路面板（选源 → 服务 → 查询）

```js
// 1) 链路源清单 → 源选择器
const sources = await window.axiom.getData('traceSources')
const sourceSel = document.createElement('select')
sources.forEach((s) => {
  const o = document.createElement('option')
  o.value = s.code
  o.textContent = s.tags.length ? `${s.code} · ${s.name}（${s.tags.join('/')}）` : `${s.code} · ${s.name}`
  sourceSel.appendChild(o)
})

// 2) 服务选择器：换了源必须重拉服务列表
const serviceSel = document.createElement('select')
async function loadServices(code) {
  serviceSel.innerHTML = ''
  try {
    const r = await window.axiom.getData('traceServices', { code })
    if (r.supported === false) { showError('该链路源不支持服务列表'); return }
    r.services.forEach((name) => {
      const o = document.createElement('option')
      o.value = name; o.textContent = name; serviceSel.appendChild(o)
    })
  } catch (err) {
    showError(err.message)   // 例：未找到编码为 prod 的链路源；可用编码：default
  }
}

// 3) 按「源 + 服务」查链路
async function loadTraces() {
  try {
    const res = await window.axiom.getData('traces', {
      code: sourceSel.value,
      service: serviceSel.value,   // 条件检索必填
      state: 'all', lookbackMinutes: 30, limit: 15,
    })
    const traces = JSON.parse(res.raw || '{}').data || []
    render(traces)
  } catch (err) {
    showError(err.message)
  }
}

sourceSel.addEventListener('change', () => { loadServices(sourceSel.value); loadTraces() })
serviceSel.addEventListener('change', loadTraces)
```

## 完整示例：指标面板（选源 → 标签维度 → 查询）

```js
const sources = await window.axiom.getData('metricSources')
// …渲染源选择器（同上，code 作为 value）…

try {
  const tags = await window.axiom.getData('metricTags', { code: selectedCode })   // 默认命中缓存
  // tags.labels: [{ name: 'job', values: ['node-exporter', ...], totalValues: 2 }, ...]
  renderTagPicker(tags.labels)
} catch (err) {
  showError(err.message)   // 源没配好 / 出网被拒 / 不可达：原样显示
}

const series = await window.axiom.getData('promql', {
  code: selectedCode,
  query: 'sum(rate(node_cpu_seconds_total{mode="idle"}[5m])) by (instance)',
  rangeMinutes: 5, stepSecs: 15, limit: 20,
})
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
| service | string | 条件检索必填 | 服务名；**先经 `traceServices` 取列表**。缺失时后端 reject：`标准 Jaeger 查询需要服务名（service）` |
| traceId | string | - | 有值时按 TraceID 精确查询（优先于其他条件，可不填 service） |
| operation | string | - | 操作名过滤 |
| state | string | `all` | `all` / `error`；**不支持 `success`**（Jaeger 只能按标签正向匹配，无法表达「非 error」。传 `success` 后端会明确报错并给出替代：看失败用 `error`，看全部省略本参数） |
| minDurationMs | number | - | 最小耗时（毫秒） |
| startMs / endMs | number | - | 时间范围（Unix 毫秒）；二者齐备时优先于 lookbackMinutes |
| lookbackMinutes | number | 30 | 回看窗口（分钟） |
| limit | number | 15 | 条数上限（宿主强制 ≤ 100） |

- 返回 `{ raw: string, truncated: boolean, elapsedMs: number, authScheme: string, requestUrl: string }`：`raw` 为链路源原始响应文本（超长会截断），需自行 `JSON.parse`
- 标准 Jaeger HTTP API 响应形状（`GET /api/traces`）：`{ "data": [ { "traceID": "...", "spans": [ ... ], "processes": { ... } } ] }`；span 常用字段 `operationName`、`duration`（微秒）、`startTime`（微秒）、`tags`（数组，含 `error=true` 等）
- 示例：

```js
const res = await window.axiom.getData('traces', {
  code: 'default', service: 'order-service',
  state: 'error', minDurationMs: 500, lookbackMinutes: 30, limit: 15,
})
const traces = JSON.parse(res.raw || '{}').data || []
// 每条：traceID、spans[].operationName、spans[].duration（微秒 → ms 除以 1000）
```

- 示例（按 TraceID 精确查询，不需要 service）：

```js
const one = await window.axiom.getData('traces', { code: 'dev', traceId: 'a1b2c3d4e5f6', limit: 1 })
```

- 用途：近实时链路流水（服务、操作、耗时、错误标记）
- 注意：链路源只支持标准协议（Jaeger HTTP API），不支持业务封装 / 自定义端点；`JSON.parse` 失败或 `data` 为空时显示「暂无链路」占位，不要整卡空白

## 刷新与限流

秒级轮询（近实时）：宿主按「数据源 + 参数」分键做 3 秒限流缓存——参数相同才复用上次结果，参数不同（如同一看板里不同 `code`、不同 `service` 或不同 query 的多个面板）各自独立取数、互不串数据。看板轮询间隔取 5~15 秒即可，不要低于 3 秒；`metricTags` 带 `refresh: true` 时后端会真打指标源，轮询间隔请 ≥ 60 秒。

## 出网安全（与 `http` 源的区别）

`promql` / `traces` / `traceServices` / `metricTags` **不经过** `http` 源那条通道：它们走**该源自己在 设置 → 运维配置 → 采集 里配置的出网白名单**与服务端 `http_egress` 校验（内网/明文等策略）。

- 该源白名单为空或目标域名不在其中 → 出网被拒，`getData` reject，错误原因原样透出给组件；
- 组件要把这类错误显示出来（「数据源错误：…」），**不要静默显示空数据**；
- 组件无法、也不需要知道源里的 Token：清单桥不下发 Token，鉴权由宿主侧按 `code` 处理。