# 数据源契约 · HTTP 分组（受控外网取数）

看板需要展示内置数据源之外的外部数据（如自建 Prometheus、第三方监控 API、业务系统接口）时，使用 `http` 数据源经宿主代理取数。**看板代码自身仍禁止任何网络访问**（无 `fetch`/`XMLHttpRequest` 直连外部、无外链资源），一切外部数据走本数据源。

## http — 受控 HTTP 取数代理

- 前提：目标域名必须已在 **设置 → 运维配置 → 看板 HTTP 数据源 → 域名白名单** 中登记。未登记时 Promise reject（错误信息含目标域名），看板须 catch 并显示占位（如「域名未加入白名单」），不要空白。创建引用 http 数据源的看板前，先向用户确认目标接口域名并提醒去设置页添加。
- 内网服务（域名解析到 10.x / 192.168.x 等保留地址，如内网部署的波塞冬、Prometheus）：默认允许，白名单内目标可直接访问；仅当用户在设置中关闭「允许访问内网地址」时才会被拒绝（错误文案含指引），此时提示用户重新开启即可。
- 参数：`{ url, method?, headers?, body?, timeoutMs? }`
  - `url`（必填）：仅 http/https；内网/回环地址在「允许访问内网地址」开启时放行（默认开启），关闭后一律拒绝
  - `method`：仅 `GET`（默认）/ `POST`
  - `headers`：仅透传 `Authorization` / `Content-Type` / `Accept`，其余丢弃
  - `body`：POST 请求体字符串（≤ 64KB）
  - `timeoutMs`：超时毫秒，默认与上限 10000

### 密钥占位符 `${name}`（鉴权 Token 不落看板）

接口需要鉴权（如波塞冬等平台的 ACCESS TOKEN）时，**绝不要把真实 Token 写进看板 HTML**——看板内容会被存储、可能被导出。在 `url` / `headers` 值 / `body` 中写占位符 `${密钥名}`（名称限英文字母数字下划线），宿主发请求时自动从 **设置 → 密钥管理** 取值替换：

```js
const res = await window.axiom.getData('http', {
  url: 'https://poseidon.example.com/api/v1/apps?pageNum=1&pageSize=10',
  headers: { Authorization: 'Bearer ${poseidon_token}' },
})
```

- 密钥名须先在密钥管理中登记，未登记时报错「密钥占位符 ${...} 未在密钥管理中登记」，看板显示占位并提示用户去添加
- Token 真实值只存在于密钥管理与请求内存中，不出现在看板 HTML、数据库或导出内容里；密钥更新后无需改看板，下次请求自动生效
- 创建带鉴权接口的看板前，提醒用户在密钥管理中添加对应密钥

- 返回：`{ status: number, body: string }`——`status` 为 HTTP 状态码，`body` 为响应文本（JSON 接口需自行 `JSON.parse`）；非 2xx 不 reject，由看板按 `status` 判断
- 限制：响应 ≤ 1MB；同一 URL 最小取数间隔 1 秒（间隔内复用缓存）；只读查询语义，不要用它调用任何有副作用的接口（写操作一律引导回对话）
- 示例（Prometheus 即时查询）：
  ```js
  async function loadCpu() {
    try {
      const res = await window.axiom.getData('http', {
        url: 'https://prom.example.com/api/v1/query?query=avg(node_load1)/count(node_cpu_seconds_total{mode="system"})',
        headers: { Accept: 'application/json' },
      })
      if (res.status !== 200) throw new Error('HTTP ' + res.status)
      const data = JSON.parse(res.body)
      const v = data?.data?.result?.[0]?.value?.[1]
      document.getElementById('load').textContent = v ? Number(v).toFixed(2) : '--'
    } catch (e) {
      document.getElementById('load').textContent = '--'  // 占位，不留空白
    }
  }
  loadCpu(); setInterval(loadCpu, 15000)
  ```
- 刷新间隔：建议 ≥ 15s（与内置数据源一致）；宿主按 URL 限流 1s，看板刷得再快也只命中缓存
- 注意：白名单是用户机器上的配置，你（模型）无法代为修改；用户提出外部接口需求时，先让其确认接口域名已加入白名单并重启应用生效后再创建看板，或先创建、数据区显示占位，待用户配置后自动恢复
