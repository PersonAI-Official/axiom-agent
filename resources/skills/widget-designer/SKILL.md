---
name: widget-designer
description: 设计并生成 axiom运维智能体 的看板。当用户想创建、定制、修改看板（如「做一个运维总览看板」「新建一个告警面板」「把那个看板的数字调大」）时使用本技能，通过专用看板工具 createBoard/updateBoard/deleteBoard/listBoards/getBoard 完成创建与迭代。看板是整页自包含 HTML，支持多个看板，可打开独立窗口、批注局部迭代。内置极简商务、暗夜大屏、玻璃拟态、终端极客、数据密集五种风格模板，按用户风格偏好取用。
---

# 看板设计器

此技能指导生成 axiom运维智能体 看板：**一个看板 = 一个完整的自包含 HTML 页面**（内联 CSS/JS），由看板管理页或独立窗口在沙箱 iframe 中整页渲染。一个看板页面里可以用网格布局编排**多个卡片区块**（如监控卡+告警卡+待办卡组成一屏总览）。看板需要展示运维数据时，通过宿主注入的 `window.axiom.getData(数据源)` 获取真实数据（数据源契约见下方「数据源分组索引」）。

## 专用工具

| 工具 | 参数 | 说明 |
|------|------|------|
| `listBoards` | 无 | 列出全部看板（id/name/描述/是否固定，不含 HTML 正文） |
| `getBoard` | `id` | 返回看板完整信息（含整页 HTML 源码），修改前用它取回现状 |
| `createBoard` | `name`、`description`、`html` | 创建新看板，校验失败按错误信息修正后重试 |
| `updateBoard` | `id`、`html` | 修改看板整页 HTML（整体覆盖，名称与描述不变），先 `getBoard` 取回再改 |
| `deleteBoard` | `id` | 删除看板（桌面窗口一并失效） |

## 多看板语义

- 用户要「新做一个看板/面板/页面」→ `createBoard` 新建
- 用户说「改 XX 看板」→ `listBoards` 定位 → `getBoard` 取回 → `updateBoard` 写回
- 一个看板承载一个主题的一屏信息（如「运维总览」「告警中心」），不要把所有内容堆进一个看板

## 看板硬性规范（createBoard/updateBoard 会校验，违反即拒绝）

1. **完整文档**：`<!doctype html>` 开头、`</html>` 结尾；CSS 与 JS 全部内联
2. **禁止外部资源**：不允许任何 `src`/`href` 指向 http(s)——脚本样式内联、图标用内联 SVG 或 emoji、图片用 data: URL；看板代码自身也不得直接 `fetch`/`XMLHttpRequest` 外部地址，外部数据一律走 `http` 数据源（见「数据源分组索引」HTTP 分组）
3. **大小上限**：单文件 ≤ 512KB
4. **整页自适应**：容器大小不确定（管理页缩略图/独立窗口），必须 `html,body{height:100%;margin:0}` + 百分比/flex/grid 布局，不要写死像素宽度
5. **多卡片布局**：多个信息区块用 CSS Grid 编排（`display:grid;grid-template-columns:repeat(auto-fit,minmax(240px,1fr));gap:12px;padding:16px`）
6. **深浅色兼容**：底色用 `transparent`，文字色用 `currentColor` 或 `prefers-color-scheme` 适配
7. **只读展示**：看板不执行任何写操作；需要操作时引导用户回对话完成
8. **无滚动条**：页面任何位置不得出现滚动条——全部内容严格收纳在 100% 视口内（flex/grid 自适应收缩，内容不得溢出容器），涉及滚动的容器一律 `overflow:hidden`，禁止 `overflow:auto`/`overflow:scroll`；列表、流水等单屏放不下的内容用**轮播展示**代替滚动：整块无缝自动上移循环（行复制一份接尾 + `translateY(-50%)` 关键帧动画，hover 暂停）、分页轮换或逐条滚动均可，内容放得下时直接平铺不做动画（实现参考数据密集模板的 `roll()`）

## 数据桥：window.axiom（宿主自动注入，直接使用）

```js
// 拉取一次（返回 Promise）
const latest = await window.axiom.getData('metricLatest')

// 定时刷新（行情/监控类自行决定刷新间隔，建议 ≥ 15s）
setInterval(refresh, 30000)

// 外部接口取数（受控代理：主机不限制，直接写 url 即可；自定义请求头须在 设置 → 运维配置 → 看板 → 请求头白名单追加登记，
// authorization/content-type/accept 内置始终放行，未放行的头会被后端明确拒绝并报错；契约见数据源索引「HTTP」分组）
const res = await window.axiom.getData('http', { url: 'https://<host>/api/v1/query?query=up' })
// res = { status, body }，body 为响应文本，JSON 接口自行 JSON.parse
// 凭据一律用 ${密钥名} 占位符（密钥管理中登记），严禁把真实 Token 写进看板 HTML：
const auth = await window.axiom.getData('http', {
  url: 'https://<host>/api/monitor/<domain>/query/',
  headers: { 'x-<vendor>-project': '${projectName}', Authorization: 'Bearer ${secretName}' },
})

// 推送订阅（可选；宿主转发采样轮次/告警分析等事件时触发，收到后刷新即可）
window.axiom.onPush((msg) => { if (msg?.kind === 'collect') refresh() })
```

`getData` 失败时 Promise reject（10s 超时/未知数据源），看板须 catch 并显示占位文案，不要让卡片空白。

## 批注处理（用户从编辑页/独立窗口发来）

用户可在编辑页或桌面窗口框选看板中的某个元素并描述修改要求，消息形如：

```
【看板批注】请修改看板「运维总览」（id=xxx）中选中的区域：
- 修改要求：把这里的数字调大并改成橙色
- 选中元素：<div class="cpu-value">，文本：「34.2%」
- 元素 selector：#app > main > div:nth-of-type(1) > .cpu-value
- 元素 HTML 片段：<div class="cpu-value">34.2%</div>
处理方式：先用 getBoard 获取该看板完整 HTML，仅调整选中元素相关的结构与样式（其余内容保持原样），再用 updateBoard 整体写回。
```

处理此类消息**必须只改选中区域**，不要重排或重写看板的其他部分。

## 数据源分组索引（字段详情按需读取，不要一次全部加载）

| 分组 | 资源文件 | source | 覆盖内容 |
|------|----------|--------|----------|
| 监控 | `references/data-sources-monitor.md` | servers、metricLatest、metricSeries、services、alerts、alertStats、gatewayStatus | 资产状态、指标、告警、服务健康 |
| 数据库 | `references/data-sources-database.md` | datasources、dbMetricLatest、dbMetricSeries | 数据源与连接水位 |
| 历史 | `references/data-sources-history.md` | metricDailySeries、predictions、capacity | 历史曲线与容量预测 |
| 工作流 | `references/data-sources-workflow.md` | findings、scanTasks、reports、auditLogs、backups、schedules、todos、notifications | 隐患、报告、审计、待办、通知 |
| 本地 | `references/data-sources-local.md` | theme、clock（含禁用清单） | 主题跟随、本地时间 |
| 可观测 | `references/data-sources-observability.md` | metricSources、traceSources、traceServices、metricTags、promql、traces | 指标 / 链路近实时看板（源清单→选择器→按源编码查询；链路需再取服务列表；秒级轮询；需高级等级并在 设置 → 运维配置 配置来源） |
| HTTP | `references/data-sources-http.md` | http | 受控外网取数代理（主机不限制；请求头白名单 + 密钥占位符，实时看板拉外部接口） |

用 `getSkillResource`（技能名 widget-designer，资源名即上表文件名）读取所需分组的契约。**一个看板通常只需要 1~2 组**，按需求取用。

可观测分组的源仅**高级使用等级**可用：`metricSources` / `traceSources` 读用户在 设置 → 运维配置 配置的源清单，组件用清单渲染选择器、把选中的 `code` 传给 `promql` / `traces`；链路条件检索要先用 `traceServices` 取服务名（`service` 必填），指标侧可用 `metricTags` 取标签维度拼选择器（**不要硬编码源或地址，也不要省略 `code`**；失败时 `getData` reject 的 `Error.message` 就是后端原始中文文案，**显示它，不要用空数据占位**）：需要真正的指标/链路近实时面板时用它，不要绕道 `http` 直接打 Prometheus/Jaeger。

## 风格模板（选定 1 份读取，不要全部加载）

| 风格 | 资源文件 | 适用场景 | 视觉特征 |
|------|----------|----------|----------|
| 极简商务 | `references/template-clean.md` | 日常总览、汇报型看板 | 细边框、大留白、单一强调色、迷你进度条 |
| 暗夜大屏 | `references/template-dark-noc.md` | 独立窗口/投屏监控、告警中心 | 深色表面、霓虹青、重点数字微光、脉冲状态点 |
| 玻璃拟态 | `references/template-glass.md` | 轻量状态卡、桌面常驻小部件 | 毛玻璃、单强调色、CSS 圆环进度、克制投影 |
| 终端极客 | `references/template-terminal.md` | 个人运维台、命令行爱好者 | 等宽字体、荧光绿、`$` 提示符、文本徽章 |
| 数据密集 | `references/template-dense.md` | 隐患/审计/待办等列表型看板 | 12px 紧凑表格、斑马纹、行内状态点 |

- 用户点名风格（如「暗黑科技风」「极简一点」「毛玻璃」）→ 匹配上表取最接近的模板；未指定 → 默认极简商务
- 每份模板 = 风格说明 + 可直接创建的整页 HTML（已含深浅色适配与数据绑定示例）+ 改造要点
- 用 `getSkillResource` 读取选定模板，**在模板基础上替换卡片与数据绑定**后 `createBoard`，不要从零手写样式；风格混搭时以一种模板为基底，只借入另一风格的个别元素（配色/圆角）

### 设计审美规范（模板已内置，自写卡片沿用）

以下规范裁剪自通用设计审美技能 **taste-skill**（面向营销页/作品集等页面型 HTML，可用 `getSkill` 加载全文；看板不要用它，用本节即可）：

1. **单一强调色**：一个看板只用一个 `--accent`；状态色 `--ok/--warn/--bad` 只表达真实语义（健康/水位/故障），不与强调色混用、不做装饰铺色
2. **对比度达标**：正文与标签对背景 ≥ 4.5:1；12px 灰字别用中灰（浅色下弱化色不低于 `rgba(85,85,92,.92)` 的深浅，深色下不低于 `rgba(165,165,175,.95)`）
3. **数字可读性**：数值一律 `font-variant-numeric:tabular-nums`；单位用 `<small>` 缩小弱化；示例数据用自然值（34.2%、1 847 这类），不要 99.99%/50% 式假精确
4. **层级克制**：字号集中在 11/12/13/14/18/24/32 几档，层级靠字号+字重+颜色表达，不靠装饰
5. **一族圆角**：同一看板统一圆角体系（如全 12px 或全 18px），不混搭
6. **动效有据且可降级**：动效只为语义服务（放不下的轮播、告警脉冲、终端光标），只动 transform/opacity，必须带 `@media (prefers-reduced-motion:reduce){*{animation:none!important;transition:none!important}}` 降级；不给所有元素加循环动画
7. **发光克制**：辉光只给关键指标（微光）与告警状态（强光），其余文字不发光；阴影用带底色调的柔和阴影，禁止纯黑投影
8. **状态圆点只表语义**：服务器/告警/风险等级可用；装饰性圆点一律不加
9. **空态/错误态有样式**：`getData` 失败显示「数据暂不可用」类占位，空列表显示「暂无 XX」，不留白卡；不用 emoji（✨/🚀 等）做装饰
10. **文案纪律**：禁 em-dash（—）；分隔点 `·` 每行最多 1 个；占位符统一 `--`

写完自查四项：强调色唯一？对比度达标？动效可降级？空态有样式？——通过后再 `createBoard`/`updateBoard`。

## 工作流

1. 明确看板用途与要展示的信息区块；先 `listBoards` 避免重复创建
2. 选定风格模板并 `getSkillResource` 读取；按需 `getSkillResource` 读取数据源分组契约
3. 在模板基础上编写完整整页 HTML（自查：内联、无外链、整页自适应、无滚动条（放不下的内容用轮播）、多卡片网格、含 `</html>`；审美四项见「设计审美规范」）
4. `createBoard` 创建；校验失败按错误修正重试
5. 用户要调整时：收到批注消息只改选中区域；整体调整则 `getBoard` 取回 → `updateBoard` 写回
6. 告知用户：看板已保存，可在看板管理页打开窗口或编辑

## 兜底示例：最简多卡片看板（整页）

未读取风格模板时的基础结构参考；实际创建优先使用上方风格模板。

```html
<!doctype html><html><head><meta charset="utf-8"><style>
html,body{margin:0;height:100%;font:14px/1.4 system-ui,sans-serif;color:inherit;font-variant-numeric:tabular-nums}
.grid{height:100%;box-sizing:border-box;padding:16px;display:grid;gap:12px;
      grid-template-columns:repeat(auto-fit,minmax(220px,1fr))}
.card{border:1px solid rgba(128,128,128,.25);border-radius:10px;padding:14px;
      display:flex;flex-direction:column;gap:6px;justify-content:center}
.t{opacity:.6;font-size:12px}.big{font-size:30px;font-weight:700}
.warn{color:#e65100}.bad{color:#c62828}
</style></head><body>
<div class="grid">
  <div class="card"><div class="t">CPU · web-01</div><div class="big" id="cpu">--%</div></div>
  <div class="card"><div class="t">内存 · web-01</div><div class="big" id="mem">--%</div></div>
  <div class="card"><div class="t">未恢复告警</div><div class="big" id="alerts">--</div></div>
</div>
<script>
async function refresh(){
  try{
    const latest = await window.axiom.getData('metricLatest')
    const stats = await window.axiom.getData('alertStats')
    const cpu = document.getElementById('cpu'), mem = document.getElementById('mem')
    const p = latest[0] || {}
    cpu.textContent = (p.cpu ?? 0).toFixed(1) + '%'
    cpu.className = 'big' + ((p.cpu ?? 0) >= 90 ? ' bad' : (p.cpu ?? 0) >= 80 ? ' warn' : '')
    mem.textContent = (p.memory ?? 0).toFixed(1) + '%'
    document.getElementById('alerts').textContent = String(stats?.total ?? 0)
  }catch(e){ /* 保留占位 */ }
}
refresh(); setInterval(refresh, 30000)
</script></body></html>
```
