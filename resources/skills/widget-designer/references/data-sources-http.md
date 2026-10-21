# 数据源契约 · HTTP 分组（受控外网取数）

看板需要展示内置数据源之外的外部数据（自建 Prometheus、业务系统接口、任意业务封装接口）时，使用 `http` 数据源经宿主代理取数。**看板代码自身仍禁止任何网络访问**（无 `fetch`/`XMLHttpRequest` 直连外部、无外链资源），一切外部数据走本数据源。

## http — 受控 HTTP 取数代理

- 调用：`await window.axiom.getData('http', { url, method?, headers?, body?, timeoutMs? })`
- **主机不限制**：任意 http/https 主机都可以请求（不需要事先登记）。只有一处开关在 **设置 → 运维配置 → 看板 → 请求头白名单**：

| 开关 | 配置项 | 作用 | 未配置/未命中时 |
|------|--------|------|----------------|
| 请求头白名单 | `widgetHttpHeaderAllowlist` | 在**内置放行**的 `authorization` / `content-type` / `accept` 之外**追加**放行的请求头名（每行一个，大小写不敏感） | 空清单 = 只有内置三头；不在放行集合内的头名**明确拒绝并报错**（不再静默丢弃） |

- 参数：
  - `url`（必填）：仅 http/https；内网/回环地址在「允许访问内网地址」开启时放行（默认开启），关闭后一律拒绝
  - `method`：仅 `GET`（默认）/ `POST`
  - `headers`：头名必须在放行集合内——**内置三头（`authorization` / `content-type` / `accept`）始终放行**，其余靠请求头白名单**追加**登记（空清单 = 只有内置三头）；未放行的头名会让请求直接失败并报错，**把错误显示给用户**，不要静默降级
  - `body`：POST 请求体字符串（≤ 64KB）
  - `timeoutMs`：超时毫秒，默认与上限 10000
- 返回：`{ status: number, body: string }`——`status` 为 HTTP 状态码，`body` 为响应文本（JSON 接口需自行 `JSON.parse`）；非 2xx 不 reject，由看板按 `status` 判断
- 跨 origin 重定向会剥离凭据类请求头（不把 `Authorization` 带给被重定向到的另一台主机）

### 密钥占位符 `${secretName}`（凭据不落看板）

接口需要鉴权（业务平台的 ACCESS TOKEN / API Key 等）时，**绝不要把真实凭据写进看板 HTML**——看板内容会被存储、可能被导出。在 `url` / `headers` 值 / `body` 中写占位符 `${密钥名}`（名称限英文字母数字下划线），宿主发请求时自动从 **设置 → 密钥管理** 取值替换：

```js
const res = await window.axiom.getData('http', {
  url: 'https://<host>/api/v1/<resource>?page=1&pageSize=10',
  headers: { Authorization: 'Bearer ${secretName}' },
})
```

- 密钥名须先在密钥管理中登记；未登记时按占位符名报错（逐字：`密钥占位符 ${密钥名} 未在密钥管理中登记，请先在 设置-密钥管理 中添加`），看板把该错误显示给用户并引导他去添加；名字里的 `${...}` 只按字母数字下划线解析，其它形态按普通文本原样发出
- 真实值只存在于密钥管理与请求内存中，不出现在看板 HTML、数据库或导出内容里；密钥更新后无需改看板，下次请求自动生效
- 创建带鉴权接口的看板前，提醒用户在密钥管理中添加对应密钥

## 桥接任意业务封装接口（通用做法）

各公司自有的业务封装接口**不进产品**（没有专用协议支持）：用本 `http` 数据源桥接即可。两步走：

1. **直接写目标地址**：主机不受限，把接口主机（如 `https://<host>/…`）写进 `url` 即可，**不需要用户事先登记主机**；
2. **登记自定义请求头**：接口若要求业务作用域/租户类请求头（如 `x-<vendor>-project`、`x-tenant-id`），让用户把这些头名逐行加进 请求头白名单（`authorization` / `content-type` / `accept` 内置始终放行，名单是**追加**）；否则宿主会明确拒绝，不要试图绕过；
3. **组件里按需取数**：URL/请求头/请求体里只写占位符，凭据走 `${secretName}`。

```js
// 通用示例：任意业务封装查询接口（只读），带业务作用域头 + 密钥占位符
async function loadBusinessData() {
  try {
    const res = await window.axiom.getData('http', {
      url: 'https://<host>/api/monitor/<domain>/query/?metric=<metric>&page=1&page_size=20',
      method: 'GET',
      headers: {
        Accept: 'application/json',
        'x-<vendor>-project': '${projectName}',   // 业务作用域：值也可以是密钥名
        Authorization: 'Bearer ${secretName}',
      },
    })
    if (res.status !== 200) throw new Error('HTTP ' + res.status)
    const payload = JSON.parse(res.body)
    render(payload?.data ?? [])
  } catch (err) {
    // 未登记主机 / 未放行请求头 / 未登记密钥都会 reject：显示原因，不要空数据占位
    showError(err.message)
  }
}
```

- 占位符写法只允许 `<host>`、`${secretName}`、`x-<vendor>-project`、`${projectName}` 这类通用形式；**不要在组件或文档里写死任何具体公司域名、系统 ID、服务名**
- 业务接口的字段结构各不相同：响应路径、条数、时间单位都按接口实际契约解析，不要假设与内置数据源一致
- 写操作（下单、发布、删除等）**不要**用看板桥接，引导用户回对话由智能体执行

## 刷新与配额

- 限制：响应 ≤ 1MB；同一 URL 最小取数间隔 1 秒（间隔内复用缓存）；只读查询语义
- 刷新间隔：建议 ≥ 15s（与内置数据源一致）；宿主按 URL 限流 1s，看板刷得再快也只命中缓存
- 注意：请求头白名单是用户机器上的配置，你（模型）无法代为修改；用户提出外部接口需求时，先让其确认需要的自定义请求头都已加入白名单，或先创建看板、数据区显示占位，待用户配置后自动恢复

## 示例（标准 Prometheus 即时查询）

```js
async function loadCpu() {
  try {
    const res = await window.axiom.getData('http', {
      url: 'https://<host>/api/v1/query?query=avg(node_load1)/count(node_cpu_seconds_total{mode="system"})',
      headers: { Accept: 'application/json' },
    })
    if (res.status !== 200) throw new Error('HTTP ' + res.status)
    const data = JSON.parse(res.body)
    const v = data?.data?.result?.[0]?.value?.[1]
    document.getElementById('load').textContent = v ? Number(v).toFixed(2) : '--'
  } catch (err) {
    document.getElementById('load').textContent = err.message || '--'  // 显示原因，不留空白
  }
}
loadCpu(); setInterval(loadCpu, 15000)
```