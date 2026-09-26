# 风格模板 · 数据密集表格（dense）

- **适用场景**：隐患清单、审计流水、待办、报告索引等列表型看板；用户说「列表」「表格」「信息密一点」「一屏看全」时选它
- **视觉特征**：12px 紧凑字号、斑马纹、卡片内滚动、行内状态圆点、右对齐时间；牺牲留白换信息量
- **深浅色策略**：表面/斑马纹/边框全部走变量，`prefers-color-scheme` 整组切换；底色 `transparent`
- **演示数据源**：`findings`（未处理隐患表）、`auditLogs`（最近操作流水）、`metricLatest`（顶部统计条）

```html
<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><style>
html,body{margin:0;height:100%}
body{font:12px/1.5 system-ui,-apple-system,"Segoe UI",sans-serif;color:inherit;background:transparent;font-variant-numeric:tabular-nums}
:root{--line:rgba(128,128,128,.2);--muted:rgba(128,128,128,.95);--zebra:rgba(128,128,128,.06);--hover:rgba(128,128,128,.12);--accent:#2563eb;--warn:#d97706;--bad:#dc2626;--ok:#16a34a}
@media (prefers-color-scheme:dark){:root{--accent:#60a5fa;--warn:#fbbf24;--bad:#f87171;--ok:#4ade80;--muted:rgba(165,165,175,.95);--zebra:rgba(160,160,175,.07);--hover:rgba(160,160,175,.14)}}
.wrap{height:100%;box-sizing:border-box;padding:12px;display:flex;flex-direction:column;gap:10px}
.stats{display:flex;gap:10px;flex-wrap:wrap}
.stat{border:1px solid var(--line);border-radius:8px;padding:6px 12px;display:flex;gap:8px;align-items:baseline}
.stat b{font-size:18px;color:var(--accent)}
.stat span{color:var(--muted)}
.grid{flex:1;min-height:0;display:grid;gap:10px;grid-template-columns:repeat(auto-fit,minmax(320px,1fr))}
.card{border:1px solid var(--line);border-radius:10px;display:flex;flex-direction:column;min-width:0;min-height:0}
.card h3{margin:0;padding:8px 12px;font-size:12px;font-weight:600;border-bottom:1px solid var(--line);display:flex;justify-content:space-between}
.card h3 em{font-style:normal;color:var(--muted);font-weight:400}
.scroll{flex:1;min-height:0;overflow:auto}
table{width:100%;border-collapse:collapse}
th{position:sticky;top:0;text-align:left;font-weight:500;color:var(--muted);padding:6px 12px;background:rgba(128,128,128,.04);backdrop-filter:blur(4px)}
td{padding:5px 12px;border-top:1px solid var(--line);white-space:nowrap;overflow:hidden;text-overflow:ellipsis;max-width:220px}
tbody tr:hover{background:var(--hover)}
tr.zebra:nth-child(even){background:var(--zebra)}
tr.risk-high td,tr.risk-critical td{color:var(--bad)}
.num{text-align:right}
.dot{display:inline-block;width:6px;height:6px;border-radius:50%;margin-right:6px;vertical-align:1px}
.d-high,.d-critical{background:var(--bad)}.d-medium{background:var(--warn)}.d-low,.d-info{background:var(--muted)}.d-open{background:var(--bad)}.d-resolved{background:var(--ok)}.d-ignored{background:var(--muted)}
.empty{color:var(--muted);text-align:center;padding:18px 0}
</style></head><body>
<div class="wrap">
  <div class="stats">
    <div class="stat"><b id="fOpen">--</b><span>未处理隐患</span></div>
    <div class="stat"><b id="aTotal">--</b><span>审计记录</span></div>
    <div class="stat"><b id="online">--</b><span>服务器在线</span></div>
  </div>
  <div class="grid">
    <div class="card"><h3>安全隐患 <em>top 20</em></h3><div class="scroll"><table>
      <thead><tr><th>规则</th><th>等级</th><th>状态</th><th class="num">发现时间</th></tr></thead>
      <tbody id="fBody"><tr><td colspan="4" class="empty">加载中…</td></tr></tbody>
    </table></div></div>
    <div class="card"><h3>最近操作 <em>audit</em></h3><div class="scroll"><table>
      <thead><tr><th>服务器</th><th>命令</th><th>风险</th><th class="num">时间</th></tr></thead>
      <tbody id="aBody"><tr><td colspan="4" class="empty">加载中…</td></tr></tbody>
    </table></div></div>
  </div>
</div>
<script>
const $=id=>document.getElementById(id)
const esc=s=>String(s??'').replace(/</g,'&lt;')
const hhmm=t=>t?String(t).slice(11,19):'--'
const dot=(cls,txt)=>'<i class="dot d-'+cls+'"></i>'+txt
async function refresh(){
  try{
    const [f,a,pts,servers]=await Promise.all([
      window.axiom.getData('findings',{page:1,size:20,status:'open'}),
      window.axiom.getData('auditLogs',{page:1,size:20}),
      window.axiom.getData('metricLatest'),
      window.axiom.getData('servers')
    ])
    const fr=f?.records||[]
    $('fOpen').textContent=f?.total??fr.length
    $('fBody').innerHTML=fr.length?fr.map(r=>'<tr class="zebra risk-'+esc(r.level)+'"><td>'+esc(r.ruleName)+'</td><td>'+dot(esc(r.level),esc(r.level))+'</td><td>'+dot(esc(r.status),esc(r.status))+'</td><td class="num">'+hhmm(r.createTime)+'</td></tr>').join(''):'<tr><td colspan="4" class="empty">无未处理隐患 ✓</td></tr>'
    const ar=a?.records||[]
    $('aTotal').textContent=a?.total??ar.length
    $('aBody').innerHTML=ar.length?ar.map(r=>'<tr class="zebra risk-'+esc(r.risk)+'"><td>'+esc(r.serverName)+'</td><td>'+esc(r.command)+'</td><td>'+dot(esc(r.risk),esc(r.risk))+'</td><td class="num">'+hhmm(r.createTime)+'</td></tr>').join(''):'<tr><td colspan="4" class="empty">暂无记录</td></tr>'
    $('online').textContent=servers.filter(s=>s.status==='online').length+'/'+servers.length
  }catch(e){
    $('fBody').innerHTML='<tr><td colspan="4" class="empty">数据暂不可用</td></tr>'
    $('aBody').innerHTML='<tr><td colspan="4" class="empty">数据暂不可用</td></tr>'
  }
}
refresh();setInterval(refresh,30000)
</script></body></html>
```

## 改造要点

- 表卡是原子单元：`.card > h3 + .scroll > table`；换数据源只改 `refresh()` 里对应段落与列定义
- 常见替换：`todos`（标题/状态/时间）、`reports`（标题/摘要/时间）、`backups`（文件路径/变更类型/时间）
- 分页参数 `size` 按宿主上限设置（auditLogs ≤ 50），表卡内滚动，不要一次拉全量
- 风险行整行着色（`risk-high/critical`）仅用于需要一眼定位的场景，颜色别超过两种语义
- 状态圆点 class 规约：`d-<level>`（d-high/d-open/d-resolved…），新增状态在 CSS 补一条 `.d-xxx`
