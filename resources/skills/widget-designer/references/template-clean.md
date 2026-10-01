# 风格模板 · 极简商务（clean）

- **适用场景**：日常运维总览、汇报型看板；用户说「简洁一点」「办公风」「性冷淡风」时选它
- **视觉特征**：细边框卡片、大量留白、单一强调色、迷你进度条；无阴影无渐变，信息层级靠字号与字重
- **深浅色策略**：`:root` 定义浅色变量，`prefers-color-scheme: dark` 整组切换深色；底色始终 `transparent`，文字继承宿主
- **演示数据源**：`metricLatest`（全服平均 CPU/内存/磁盘）、`servers`（在线数）、`alertStats`（告警）

```html
<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><style>
html,body{margin:0;height:100%}
body{font:14px/1.5 system-ui,-apple-system,"Segoe UI",sans-serif;color:inherit;background:transparent;font-variant-numeric:tabular-nums}
:root{--line:rgba(128,128,128,.22);--muted:rgba(85,85,92,.92);--accent:#2563eb;--warn:#d97706;--bad:#dc2626;--ok:#16a34a;--fill:rgba(128,128,128,.1)}
@media (prefers-color-scheme:dark){:root{--accent:#60a5fa;--warn:#fbbf24;--bad:#f87171;--ok:#4ade80;--muted:rgba(160,160,170,.95);--fill:rgba(160,160,170,.12)}}
@media (prefers-reduced-motion:reduce){*{transition:none!important;animation:none!important}}
.wrap{height:100%;box-sizing:border-box;padding:16px;display:flex;flex-direction:column;gap:12px}
.grid{flex:1;display:grid;gap:12px;grid-template-columns:repeat(auto-fit,minmax(220px,1fr))}
.card{border:1px solid var(--line);border-radius:14px;padding:16px;display:flex;flex-direction:column;gap:8px;min-width:0}
.label{font-size:12px;color:var(--muted)}
.value{font-size:32px;font-weight:700;letter-spacing:-.5px}
.value small{font-size:14px;font-weight:400;color:var(--muted)}
.bar{height:4px;border-radius:2px;background:var(--fill);overflow:hidden}
.bar i{display:block;height:100%;border-radius:2px;background:var(--accent);transition:width .6s}
.bar i.warn{background:var(--warn)}.bar i.bad{background:var(--bad)}
.foot{display:flex;justify-content:space-between;align-items:center;font-size:12px;color:var(--muted)}
.headline{display:flex;gap:16px;align-items:baseline;font-size:13px;color:var(--muted)}
.headline b{font-size:16px;color:inherit}
.headline .num{color:var(--accent)}
.netstate{color:var(--warn);font-size:12px}
</style></head><body>
<div class="wrap">
  <div class="headline">
    <b>运维总览</b><span>在线 <span class="num" id="online">--</span>/<span id="total">--</span> 台</span>
    <span>未恢复告警 <span class="num" id="alerts">--</span></span>
    <span class="netstate" id="netState" hidden>数据暂不可用，稍后自动重试</span>
  </div>
  <div class="grid">
    <div class="card"><div class="label">CPU 使用率 · 全服平均</div><div class="value" id="cpu">--</div><div class="bar"><i id="cpuBar" style="width:0"></i></div></div>
    <div class="card"><div class="label">内存使用率 · 全服平均</div><div class="value" id="mem">--</div><div class="bar"><i id="memBar" style="width:0"></i></div></div>
    <div class="card"><div class="label">根分区磁盘 · 全服平均</div><div class="value" id="disk">--</div><div class="bar"><i id="diskBar" style="width:0"></i></div></div>
    <div class="card"><div class="label">告警处理</div><div class="value" id="alertDone">--</div><div class="foot"><span>已排查 / 未恢复</span><span id="alertRatio">--</span></div></div>
  </div>
</div>
<script>
const $=id=>document.getElementById(id)
function tone(v){return v>=90?'bad':v>=80?'warn':''}
function setGauge(id,v){const p=Math.max(0,Math.min(100,v));$(id).textContent=p.toFixed(1)+'%';const b=$(id+'Bar');b.style.width=p+'%';b.className=tone(p)}
async function refresh(){
  try{
    const [pts,servers,stats]=await Promise.all([
      window.axiom.getData('metricLatest'),
      window.axiom.getData('servers'),
      window.axiom.getData('alertStats')
    ])
    const avg=k=>pts.length?pts.reduce((s,p)=>s+(p[k]||0),0)/pts.length:0
    setGauge('cpu',avg('cpu'));setGauge('mem',avg('memory'));setGauge('disk',avg('disk'))
    $('online').textContent=servers.filter(s=>s.status==='online').length
    $('total').textContent=servers.length
    const t=stats?.total??0,d=stats?.done??0
    $('alerts').textContent=t
    $('alertDone').innerHTML=d+' <small>/ '+t+'</small>'
    $('alertRatio').textContent=t?Math.round(d/t*100)+'%':'--'
    $('netState').hidden=true
  }catch(e){$('netState').hidden=false/* 拉取失败保留占位，不抛错 */}
}
refresh();setInterval(refresh,30000)
</script></body></html>
```

## 改造要点

- 换数据源：改 `refresh()` 里的 `getData` 调用与卡片 DOM；每张卡固定为「label + value + bar」三段结构
- 加卡片：复制一个 `.card` 块放进 `.grid`，auto-fit 网格自动重排，不用改布局
- 换强调色：只改 `--accent`（及深色组里的对应值），状态色 `--warn/--bad/--ok` 保持语义不变
- 阈值：`tone()` 里 80/90 是默认水位，按业务调整
