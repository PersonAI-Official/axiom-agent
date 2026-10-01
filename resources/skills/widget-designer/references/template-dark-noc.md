# 风格模板 · 暗夜监控大屏（dark-noc）

- **适用场景**：独立窗口/投屏的监控大屏、告警中心；用户说「暗黑科技风」「大屏」「NOC」「赛博感」时选它
- **视觉特征**：深蓝黑卡片表面（深浅色宿主下都成立）、霓虹青强调、重点数字微光（告警强光）、脉冲状态点；数字一律等宽字体
- **深浅色策略**：卡片自带深色表面与浅色文字，对比在卡片内部闭合，浅色宿主下呈现「深色仪表卡」效果；页面底色保持 `transparent`
- **演示数据源**：`gatewayStatus`（采集器心跳）、`metricLatest`（全服均值）、`alertStats`（告警）

```html
<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><style>
html,body{margin:0;height:100%;overflow:hidden}
body{font:14px/1.5 system-ui,sans-serif;color:#dbe7ff;background:transparent;font-variant-numeric:tabular-nums}
:root{--surface:rgba(13,20,40,.92);--surface-2:rgba(20,30,58,.92);--cyan:#22d3ee;--lime:#a3e635;--amber:#fbbf24;--red:#fb7185;--bright:#e6edff;--dim:rgba(158,176,212,.85);--edge:rgba(34,211,238,.22)}
@media (prefers-color-scheme:dark){:root{--surface:rgba(8,15,34,.82);--surface-2:rgba(13,22,46,.8);--edge:rgba(34,211,238,.18)}}
@media (prefers-reduced-motion:reduce){*{animation:none!important;transition:none!important}}
.wrap{height:100%;box-sizing:border-box;padding:16px;display:flex;flex-direction:column;gap:12px}
.top{display:flex;align-items:center;gap:10px;padding:10px 14px;border-radius:12px;background:linear-gradient(90deg,var(--surface),transparent);border-left:3px solid var(--cyan)}
.top .sys{font-weight:700;letter-spacing:2px}
.top .meta{margin-left:auto;font-size:12px;color:var(--dim);font-family:ui-monospace,Consolas,monospace}
.dot{width:8px;height:8px;border-radius:50%;background:var(--lime);animation:pulse 2s infinite}
@keyframes pulse{0%{box-shadow:0 0 0 0 rgba(163,230,53,.5)}70%{box-shadow:0 0 0 8px rgba(163,230,53,0)}100%{box-shadow:0 0 0 0 rgba(163,230,53,0)}}
.grid{flex:1;display:grid;gap:12px;grid-template-columns:repeat(auto-fit,minmax(200px,1fr))}
.card{background:var(--surface);border:1px solid var(--edge);border-radius:12px;padding:16px;display:flex;flex-direction:column;gap:6px;justify-content:center;min-width:0}
.k{font-size:11px;letter-spacing:1px;color:var(--dim);text-transform:uppercase}
.v{font:700 34px/1.1 ui-monospace,"Cascadia Mono",Consolas,monospace;color:var(--cyan);text-shadow:0 0 12px rgba(34,211,238,.25)}
.v small{font-size:13px;color:var(--dim);text-shadow:none}
.v.warn{color:var(--amber);text-shadow:0 0 12px rgba(251,191,36,.25)}
.v.bad{color:var(--red);text-shadow:0 0 14px rgba(251,113,133,.5)}
.strip{display:flex;gap:12px;flex-wrap:wrap}
.strip .card{flex:1;min-width:180px;flex-direction:row;align-items:center;gap:12px;background:var(--surface-2)}
.strip .v{font-size:24px;color:var(--bright);text-shadow:none}
.strip .v small{color:var(--dim)}
.strip .v.bad{color:var(--red);text-shadow:0 0 14px rgba(251,113,133,.5)}
</style></head><body>
<div class="wrap">
  <div class="top"><span class="dot" id="gwDot"></span><span class="sys">AXIOM NOC</span>
    <span class="meta" id="gw">采集器 --/-- · 采样 --</span></div>
  <div class="grid">
    <div class="card"><div class="k">CPU · 全服平均</div><div class="v" id="cpu">--<small>%</small></div></div>
    <div class="card"><div class="k">内存 · 全服平均</div><div class="v" id="mem">--<small>%</small></div></div>
    <div class="card"><div class="k">磁盘 · 全服平均</div><div class="v" id="disk">--<small>%</small></div></div>
    <div class="card"><div class="k">在线服务器</div><div class="v" id="online">--<small>台</small></div></div>
  </div>
  <div class="strip">
    <div class="card"><div class="k">未恢复告警</div><div class="v" id="alerts">--</div></div>
    <div class="card"><div class="k">已排查</div><div class="v" id="done">--</div></div>
  </div>
</div>
<script>
const $=id=>document.getElementById(id)
function setBig(id,v){const el=$(id);el.innerHTML=v.toFixed(1)+'<small>%</small>';el.className='v'+(v>=90?' bad':v>=80?' warn':'')}
async function refresh(){
  try{
    const [gw,pts,servers,stats]=await Promise.all([
      window.axiom.getData('gatewayStatus'),
      window.axiom.getData('metricLatest'),
      window.axiom.getData('servers'),
      window.axiom.getData('alertStats')
    ])
    const avg=k=>pts.length?pts.reduce((s,p)=>s+(p[k]||0),0)/pts.length:0
    setBig('cpu',avg('cpu'));setBig('mem',avg('memory'));setBig('disk',avg('disk'))
    const online=servers.filter(s=>s.status==='online').length
    $('online').innerHTML=online+'<small> / '+servers.length+' 台</small>'
    const total=stats?.total??0
    const ae=$('alerts');ae.textContent=total;ae.className='v'+(total>0?' bad':'')
    $('done').textContent=stats?.done??0
    $('gw').textContent='采集器 '+(gw?.online??0)+'/'+(gw?.total??0)+' · 采样 '+(gw?.lastSampleAt||'--')
    $('gwDot').style.background=(gw?.total&&gw.online>=gw.total)?'var(--lime)':'var(--amber)'
  }catch(e){/* 保留占位 */}
}
refresh();setInterval(refresh,30000)
</script></body></html>
```

## 改造要点

- 换强调色：主色改 `--cyan`，并同步 `--edge` 与 `.v` 微光 shadow 的 rgba（取同色透明度）；辉光分层——常规指标微光、告警 `.v.bad` 强光、其余文字不发光
- 想要「霓虹紫/绿」变体：`--cyan→#a78bfa`、`--edge` 同步、微光 shadow 同步即可
- 未恢复告警数是全屏唯一强语义位：总数 >0 自动转红并带强光，=0 回落中性亮色（`--bright`），不要把红色当装饰铺开
- 大屏投屏建议：独立窗口全屏打开；卡片最小宽 200px，auto-fit 在宽屏自动铺 4~6 列
- 脉冲点 `pulse` 动画保留一个即可，多个会闪；心跳点放在顶部状态条
