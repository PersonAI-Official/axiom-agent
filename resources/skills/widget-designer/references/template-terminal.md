# 风格模板 · 终端极客（terminal）

- **适用场景**：个人运维工作台、命令行爱好者的常驻小窗；用户说「终端风」「黑客风」「命令行味道」时选它
- **视觉特征**：全局等宽字体、荧光绿前景、`$` 提示符标题、`[ OK ]` 文本徽章、闪烁光标；深色是 CRT 荧光屏，浅色是纸质终端
- **深浅色策略**：深色 = 近黑底 + 荧光绿；浅色 = 米白纸面 + 深绿墨色；均由 `prefers-color-scheme` 切换，底色 `transparent`
- **演示数据源**：`metricLatest`（负载/运行时长/连接数）、`alertStats`（告警徽章）

```html
<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><style>
html,body{margin:0;height:100%;overflow:hidden}
body{font:13px/1.6 ui-monospace,"Cascadia Mono",Consolas,"Courier New",monospace;color:inherit;background:transparent;font-variant-numeric:tabular-nums}
:root{--fg:#166534;--panel:#f6f2e3;--line:#c9c2a9;--dim:#6b664d;--alert:#b45309;--crit:#b91c1c}
@media (prefers-color-scheme:dark){:root{--fg:#4ade80;--panel:rgba(3,12,6,.88);--line:rgba(74,222,128,.35);--dim:rgba(110,200,140,.6);--alert:#fbbf24;--crit:#f87171}}
@media (prefers-reduced-motion:reduce){*{animation:none!important;transition:none!important}}
.wrap{height:100%;box-sizing:border-box;padding:14px;display:grid;gap:12px;grid-template-columns:repeat(auto-fit,minmax(240px,1fr));grid-auto-rows:min-content;align-content:start}
.panel{background:var(--panel);border:1px solid var(--line);border-radius:6px;padding:12px 14px;color:var(--fg);min-width:0}
.panel h3{margin:0 0 8px;font-size:12px;font-weight:400;color:var(--dim)}
.panel h3::before{content:"$ "}
.row{display:flex;justify-content:space-between;gap:10px}
.row .k{color:var(--dim)}
.row .v{font-weight:700}
.v.warn{color:var(--alert)}.v.bad{color:var(--crit)}
.tag{font-weight:700}
.tag.ok::before{content:"[ OK ]";color:var(--fg)}
.tag.warn::before{content:"[WARN]";color:var(--alert)}
.tag.bad::before{content:"[FAIL]";color:var(--crit)}
.cursor::after{content:"▊";animation:blink 1.1s steps(1) infinite;margin-left:2px}
@keyframes blink{50%{opacity:0}}
.foot{grid-column:1/-1;color:var(--dim);font-size:12px}
</style></head><body>
<div class="wrap">
  <div class="panel"><h3>uptime --live</h3>
    <div class="row"><span class="k">load_avg</span><span class="v" id="load">--</span></div>
    <div class="row"><span class="k">uptime</span><span class="v" id="up">--</span></div>
    <div class="row"><span class="k">cpu</span><span class="v" id="cpu">--</span></div>
  </div>
  <div class="panel"><h3>ss --summary</h3>
    <div class="row"><span class="k">estab</span><span class="v" id="conn">--</span></div>
    <div class="row"><span class="k">timewait</span><span class="v" id="tw">--</span></div>
    <div class="row"><span class="k">mem</span><span class="v" id="mem">--</span></div>
  </div>
  <div class="panel"><h3>axiom alerts --stat</h3>
    <div class="row"><span class="k">unresolved</span><span class="v" id="alerts">--</span></div>
    <div class="row"><span class="k">analyzed</span><span class="v" id="done">--</span></div>
    <div class="row"><span class="k">state</span><span class="tag ok" id="state"></span></div>
  </div>
  <div class="foot">axiom@ops:~$ watch -n 30<span class="cursor"></span></div>
</div>
<script>
const $=id=>document.getElementById(id)
function fmtUp(s){s=s||0;const d=Math.floor(s/86400),h=Math.floor(s%86400/3600);return d>0?d+'d '+h+'h':h+'h'}
async function refresh(){
  try{
    const [pts,stats]=await Promise.all([
      window.axiom.getData('metricLatest'),
      window.axiom.getData('alertStats')
    ])
    const p=pts[0]||{}
    $('load').textContent=p.loadAvg||'--'
    $('up').textContent=fmtUp(p.uptimeSeconds)
    const cpu=p.cpu??0,el=$('cpu');el.textContent=cpu.toFixed(1)+'%';el.className='v'+(cpu>=90?' bad':cpu>=80?' warn':'')
    $('conn').textContent=p.connections??'--'
    $('tw').textContent=p.tcpTimeWait??'--'
    const mem=p.memory??0,m=$('mem');m.textContent=mem.toFixed(1)+'%';m.className='v'+(mem>=90?' bad':mem>=80?' warn':'')
    const t=stats?.total??0,d=stats?.done??0
    $('alerts').textContent=t;$('done').textContent=d
    const st=$('state');st.className='tag '+(t===0?'ok':t-d>3?'bad':'warn')
  }catch(e){/* 保留占位 */}
}
refresh();setInterval(refresh,30000)
</script></body></html>
```

## 改造要点

- 面板是原子单元：每个 `.panel` = `h3`（命令名标题）+ 若干 `.row`（键值行）；复制即加卡
- 状态一律用文本徽章 `.tag ok/warn/bad`（渲染成 `[ OK ]` 等），不要引入图形图标，保持终端感
- 命令名标题按真实语义命名（`df -h`、`docker ps`），比「磁盘卡」更有味道
- 变体：荧光青把 `--fg` 换 `#22d3ee` 系；琥珀屏换 `#fbbf24` 系（深浅两组同步，浅色侧按 AA 对比度取深色值）
- 光标闪烁已配 `prefers-reduced-motion` 降级；浅色下前景 `--fg`/弱化 `--dim` 已按 ≥4.5:1 对比度取值，调色时保持
