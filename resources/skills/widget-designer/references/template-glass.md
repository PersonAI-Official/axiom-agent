# 风格模板 · 玻璃拟态（glass）

- **适用场景**：轻量状态卡、桌面常驻小部件、个人首页看板；用户说「毛玻璃」「macOS 风」「通透一点」时选它
- **视觉特征**：半透明磨砂卡片（`backdrop-filter: blur`）、渐变强调色（紫→青）、大圆角 18px、CSS 圆环进度
- **深浅色策略**：卡片用白色/黑色半透明表面 + `prefers-color-scheme` 切换；blur 在不支持时退化为半透明色块，仍然可读
- **演示数据源**：`metricLatest`（首台服务器 CPU/内存/磁盘圆环）、`alerts`（最新告警列表）

```html
<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><style>
html,body{margin:0;height:100%}
body{font:14px/1.5 system-ui,-apple-system,"Segoe UI",sans-serif;color:inherit;background:transparent;font-variant-numeric:tabular-nums}
:root{--glass:rgba(255,255,255,.5);--glass-line:rgba(255,255,255,.65);--grad:linear-gradient(135deg,#8b5cf6,#06b6d4);--muted:rgba(100,100,110,.8);--track:rgba(128,128,128,.18);--warn:#d97706;--bad:#dc2626}
@media (prefers-color-scheme:dark){:root{--glass:rgba(255,255,255,.07);--glass-line:rgba(255,255,255,.14);--muted:rgba(170,170,180,.8);--track:rgba(200,200,220,.15);--warn:#fbbf24;--bad:#f87171}}
.wrap{height:100%;box-sizing:border-box;padding:16px;display:grid;gap:14px;grid-template-columns:repeat(auto-fit,minmax(230px,1fr));grid-auto-rows:min-content;align-content:start}
.card{background:var(--glass);border:1px solid var(--glass-line);border-radius:18px;padding:18px;backdrop-filter:blur(16px) saturate(1.4);-webkit-backdrop-filter:blur(16px) saturate(1.4);min-width:0}
.ring{--v:0;--c:var(--grad);width:120px;height:120px;border-radius:50%;margin:6px auto;position:relative;
  background:conic-gradient(from -90deg,var(--c) calc(var(--v)*1%),var(--track) 0)}
.ring::before{content:"";position:absolute;inset:12px;border-radius:50%;background:var(--glass)}
.ring b{position:absolute;inset:0;display:flex;align-items:center;justify-content:center;font-size:24px;background:var(--grad);-webkit-background-clip:text;background-clip:text;color:transparent}
.ring b.warn{background:var(--warn);-webkit-background-clip:text;background-clip:text}
.ring b.bad{background:var(--bad);-webkit-background-clip:text;background-clip:text}
.title{text-align:center;font-size:13px;color:var(--muted)}
.list{display:flex;flex-direction:column;gap:8px;min-width:0}
.item{display:flex;gap:8px;align-items:baseline;font-size:13px;min-width:0}
.item .lv{flex:none;width:8px;height:8px;border-radius:50%;align-self:center}
.item .msg{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.critical{background:#ef4444}.warning{background:#f59e0b}.info{background:#6b7280}
.empty{color:var(--muted);text-align:center;padding:12px 0}
.card.wide{grid-column:1/-1}
</style></head><body>
<div class="wrap">
  <div class="card"><div class="title">CPU · <span id="host1">--</span></div><div class="ring" id="cpuRing"><b id="cpu">--%</b></div></div>
  <div class="card"><div class="title">内存</div><div class="ring" id="memRing"><b id="mem">--%</b></div></div>
  <div class="card"><div class="title">磁盘</div><div class="ring" id="diskRing"><b id="disk">--%</b></div></div>
  <div class="card wide"><div class="title" style="text-align:left">最新告警</div><div class="list" id="list"><div class="empty">加载中…</div></div></div>
</div>
<script>
const $=id=>document.getElementById(id)
function setRing(ringId,vId,v){const p=Math.max(0,Math.min(100,v));$(ringId).style.setProperty('--v',p)
  const b=$(vId);b.textContent=p.toFixed(1)+'%';b.className=p>=90?'bad':p>=80?'warn':''}
async function refresh(){
  try{
    const [pts,alerts]=await Promise.all([
      window.axiom.getData('metricLatest'),
      window.axiom.getData('alerts',{limit:5})
    ])
    const p=pts[0]||{}
    $('host1').textContent=p.serverId||'--'
    setRing('cpuRing','cpu',p.cpu??0);setRing('memRing','mem',p.memory??0);setRing('diskRing','disk',p.disk??0)
    const box=$('list')
    if(!alerts||!alerts.length){box.innerHTML='<div class="empty">暂无告警 ✨</div>'}
    else box.innerHTML=alerts.map(a=>'<div class="item"><i class="lv '+(a.level||'info')+'"></i><span class="msg">'+(a.message||'').replace(/</g,'&lt;')+'</span></div>').join('')
  }catch(e){$('list').innerHTML='<div class="empty">数据暂不可用</div>'}
}
refresh();setInterval(refresh,30000)
</script></body></html>
```

## 改造要点

- 圆环卡是原子单元：复制 `.card`（含 `.ring`）放入 `.wrap` 即可增减指标；`--v` 由 JS 写入 0~100
- 列表卡（`.card.wide`）横跨整行，可换成 `todos`/`notifications` 等任意列表源，行结构「圆点 + 单行截断文本」
- 渐变主色：改 `--grad` 一处即可（数字、圆环同步变化）
- 文本插值前先 `replace(/</g,'&lt;')` 转义，防止数据内容破坏页面结构
