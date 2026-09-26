---
name: widget-designer
description: 设计并生成 axiom运维智能体 的看板。当用户想创建、定制、修改看板（如「做一个运维总览看板」「新建一个告警面板」「把那个看板的数字调大」）时使用本技能，通过专用看板工具 createBoard/updateBoard/deleteBoard/listBoards/getBoard 完成创建与迭代。看板是整页自包含 HTML，支持多个看板，可打开独立窗口、固定桌面快捷方式、批注局部迭代。
---

# 看板设计器

此技能指导生成 axiom运维智能体 看板：**一个看板 = 一个完整的自包含 HTML 页面**（内联 CSS/JS），由看板管理页、独立窗口或桌面快捷方式在沙箱 iframe 中整页渲染。一个看板页面里可以用网格布局编排**多个卡片区块**（如监控卡+告警卡+待办卡组成一屏总览）。看板需要展示运维数据时，通过宿主注入的 `window.axiom.getData(数据源)` 获取真实数据（数据源契约见下方「数据源分组索引」）。

## 专用工具

| 工具 | 参数 | 说明 |
|------|------|------|
| `listBoards` | 无 | 列出全部看板（id/name/描述/是否固定，不含 HTML 正文） |
| `getBoard` | `id` | 返回看板完整信息（含整页 HTML 源码），修改前用它取回现状 |
| `createBoard` | `name`、`description`、`html` | 创建新看板，校验失败按错误信息修正后重试 |
| `updateBoard` | `id`、`html` | 修改看板整页 HTML（整体覆盖，名称与描述不变），先 `getBoard` 取回再改 |
| `deleteBoard` | `id` | 删除看板（桌面窗口与快捷方式一并失效） |

## 多看板语义

- 用户要「新做一个看板/面板/页面」→ `createBoard` 新建
- 用户说「改 XX 看板」→ `listBoards` 定位 → `getBoard` 取回 → `updateBoard` 写回
- 一个看板承载一个主题的一屏信息（如「运维总览」「告警中心」），不要把所有内容堆进一个看板

## 看板硬性规范（createBoard/updateBoard 会校验，违反即拒绝）

1. **完整文档**：`<!doctype html>` 开头、`</html>` 结尾；CSS 与 JS 全部内联
2. **禁止外部资源**：不允许任何 `src`/`href` 指向 http(s)——脚本样式内联、图标用内联 SVG 或 emoji、图片用 data: URL
3. **大小上限**：单文件 ≤ 512KB
4. **整页自适应**：容器大小不确定（管理页缩略图/独立窗口），必须 `html,body{height:100%;margin:0}` + 百分比/flex/grid 布局，不要写死像素宽度
5. **多卡片布局**：多个信息区块用 CSS Grid 编排（`display:grid;grid-template-columns:repeat(auto-fit,minmax(240px,1fr));gap:12px;padding:16px`）
6. **深浅色兼容**：底色用 `transparent`，文字色用 `currentColor` 或 `prefers-color-scheme` 适配
7. **只读展示**：看板不执行任何写操作；需要操作时引导用户回对话完成

## 数据桥：window.axiom（宿主自动注入，直接使用）

```js
// 拉取一次（返回 Promise）
const latest = await window.axiom.getData('metricLatest')

// 定时刷新（行情/监控类自行决定刷新间隔，建议 ≥ 15s）
setInterval(refresh, 30000)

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

用 `getSkillResource`（技能名 widget-designer，资源名即上表文件名）读取所需分组的契约。**一个看板通常只需要 1~2 组**，按需求取用。

## 工作流

1. 明确看板用途与要展示的信息区块；先 `listBoards` 避免重复创建
2. 按需 `getSkillResource` 读取数据源分组契约
3. 编写完整整页 HTML（自查：内联、无外链、整页自适应、多卡片网格、含 `</html>`）
4. `createBoard` 创建；校验失败按错误修正重试
5. 用户要调整时：收到批注消息只改选中区域；整体调整则 `getBoard` 取回 → `updateBoard` 写回
6. 告知用户：看板已保存，可在看板管理页打开窗口、编辑或固定为桌面快捷方式

## 示例：多卡片运维总览看板（整页）

```html
<!doctype html><html><head><meta charset="utf-8"><style>
html,body{margin:0;height:100%;font:14px/1.4 system-ui,sans-serif;color:inherit}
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
