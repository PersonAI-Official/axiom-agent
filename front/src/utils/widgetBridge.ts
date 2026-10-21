/**
 * 看板组件数据桥
 *
 * 组件为自包含 HTML，运行在 sandbox="allow-scripts"（无 allow-same-origin）的
 * iframe 中——组件无法访问 Tauri IPC，只能通过 postMessage 向宿主要数据。
 *
 * 职责：
 * 1. 注入 SDK：把 window.axiom（getData/onPush）bootstrap 脚本拼进组件 HTML
 * 2. 白名单转发：组件请求的 source 白名单映射到现有 Tauri 命令，多余参数丢弃；
 *    特殊 source `http` 走 widget_http_fetch 受控外网取数代理（主机不限制；SSRF/内网与请求头放行在 Rust 侧）
 *    （可观测桥 `metricSources`/`traceSources`/`promql`/`traces` 不走看板 http 桥：
 *     它们走指标源/链路源自己的出网白名单与 http_egress 校验）
 * 3. 限流与缓存：同一数据源的「同一参数」最小间隔内复用上次结果（http 按 URL，
 *    内置源按 source + 实际请求参数指纹），防止组件刷爆 IPC，同时避免同源不同参数串数据
 * 4. Mock 兼容：白名单函数统一走 invokeCommand，VITE_MOCK=true 时自动回 mock 数据
 */

import { invokeCommand } from '@/utils/invoke'

/**
 * 数据请求执行器（可注入）。
 * 主应用默认走 invokeCommand（含错误弹窗与 Mock 兼容）；
 * 桌面组件独立窗口（widget-host）注入轻量裸 invoke，避免引入 UI 依赖。
 */
type BridgeInvoker = (command: string, args?: Record<string, unknown>) => Promise<unknown>
let invoker: BridgeInvoker = invokeCommand

/** 注入自定义执行器（widget-host 入口调用；须在 mountWidget 之前） */
export function setBridgeInvoker(fn: BridgeInvoker): void {
    invoker = fn
}

/** 组件请求消息（iframe → 宿主） */
interface WidgetRequest {
    channel: 'axiom-widget'
    type: 'getData'
    reqId: string
    source: string
    params?: Record<string, unknown>
}

/** 宿主响应消息（宿主 → iframe） */
interface WidgetResponse {
    channel: 'axiom-widget'
    reqId: string
    data?: unknown
    error?: string
}

/** 同一数据源「同一参数」的最小取数间隔（ms），窗口内直接复用缓存 */
const RATE_LIMIT_MS = 3000

/** http 数据源按 URL 的最小取数间隔（ms）：实时看板轮询外部接口用，比内置数据源更宽松 */
const HTTP_RATE_LIMIT_MS = 1000

// ─── 白名单：source → 后端命令（参数只取固定形状，多余丢弃） ──

/**
 * 取数计划：把组件参数一次性归一成实际请求（纯函数，不发 IPC）。
 * 缓存键直接取自 `args`，因此「归一后的参数」与「缓存指纹」天然一致：
 * 缺省值与显式默认值命中同一键；同一 source 的不同参数（如同一组件里两个 promql 面板的不同 query）
 * 各自独立限流缓存，不会在限流窗口内互相串数据。
 */
type SourcePlan = { command: string; args: Record<string, unknown> }
type SourcePlanner = (params: Record<string, unknown>) => SourcePlan

const num = (v: unknown, fallback: number): number => (typeof v === 'number' && v > 0 ? v : fallback)
const str = (v: unknown): string | undefined => (typeof v === 'string' && v ? v : undefined)

const IPC_SOURCES: Record<string, SourcePlanner> = {
    // ── 监控分组 ──
    servers: () => ({ command: 'ops_server_list', args: { keyword: undefined } }),
    metricLatest: () => ({ command: 'ops_metric_latest', args: {} }),
    metricSeries: (p) => ({
        command: 'ops_metric_series',
        args: { serverId: str(p.serverId) ?? '', minutes: num(p.minutes, 60) },
    }),
    services: (p) => ({ command: 'ops_service_list', args: { serverId: str(p.serverId) ?? '' } }),
    alerts: (p) => ({
        command: 'ops_alert_list',
        args: { serverId: str(p.serverId), includeResolved: false, limit: Math.min(num(p.limit, 20), 50) },
    }),
    alertStats: (p) => ({ command: 'ops_alert_stats', args: { serverId: str(p.serverId) } }),
    gatewayStatus: () => ({ command: 'ops_gateway_status', args: {} }),
    // ── 数据库分组 ──
    datasources: () => ({ command: 'datasource_list', args: { keyword: undefined } }),
    dbMetricLatest: () => ({ command: 'datasource_metric_latest', args: {} }),
    dbMetricSeries: (p) => ({
        command: 'datasource_metric_series',
        args: { datasourceId: str(p.datasourceId) ?? '', minutes: num(p.minutes, 60) },
    }),
    // ── 历史与分析分组 ──
    metricDailySeries: (p) => ({
        command: 'ops_metric_daily_series',
        args: {
            serverId: str(p.serverId) ?? '',
            metric: str(p.metric) ?? 'cpu',
            fromDay: str(p.fromDay) ?? '',
            toDay: str(p.toDay) ?? '',
        },
    }),
    predictions: () => ({ command: 'ops_prediction_all', args: {} }),
    capacity: () => ({ command: 'ops_analysis_capacity', args: {} }),
    // ── 工作流分组 ──
    serverGroups: () => ({ command: 'ops_group_tree', args: {} }),
    findings: (p) => ({
        command: 'ops_finding_list',
        args: { page: num(p.page, 1), pageSize: num(p.pageSize, 50) },
    }),
    scanTasks: () => ({ command: 'ops_scan_task_list', args: {} }),
    reports: (p) => ({
        command: 'ops_report_list',
        args: { reportType: str(p.reportType) ?? 'daily', limit: Math.min(num(p.limit, 5), 20) },
    }),
    auditLogs: (p) => ({
        command: 'ops_audit_list',
        args: {
            filter: {
                keyword: undefined,
                page: num(p.page, 1),
                size: Math.min(num(p.size, 10), 50),
            },
        },
    }),
    backups: (p) => ({
        command: 'ops_backup_list',
        args: { serverId: str(p.serverId), filePath: undefined },
    }),
    schedules: (p) => ({
        command: 'page_schedule_tasks',
        args: { page: num(p.page, 1), size: Math.min(num(p.size, 20), 50) },
    }),
    todos: (p) => ({
        command: 'page_todo_items',
        args: { keyword: undefined, page: num(p.page, 1), size: Math.min(num(p.size, 20), 50) },
    }),
    notifications: () => ({ command: 'notification_unread', args: {} }),
    // ── 可观测分组（高级模式：指标 / 链路近实时看板；秒级轮询，按参数指纹独立限流缓存） ──
    // 源编码 `code` 由组件传入（通常来自 metricSources / traceSources 清单桥的选择器）：
    // 这里**不猜、不注入缺省源**——缺省交给后端（= 默认源，控制台行为一致），
    // 未知编码由后端报错（错误串含可用编码），原样抛给组件渲染，避免静默空数据。
    // 出网安全：指标/链路源走该源自己的 allowlist + Rust 侧 http_egress，
    // **不经过**看板 HTTP 白名单（那道白名单只约束 `http` 源）。
    metricSources: () => ({ command: 'ops_obs_source_list', args: { kind: 'metric' } }),
    traceSources: () => ({ command: 'ops_obs_source_list', args: { kind: 'trace' } }),
    // 链路服务清单：`traces` 条件检索要求 `service`（后端缺省会报
    // 「标准 Jaeger 查询需要服务名（service）」），组件靠这个桥拿到服务名再查询——
    // 否则「源清单 → 选择器 → 按源查询」在链路侧断掉。参数 `{ code }` 可选（缺省 = 默认链路源）。
    traceServices: (p) => ({ command: 'ops_trace_services', args: { code: str(p.code) } }),
    // 指标标签深钻（标签名 + 全部取值）：组件用它自动生成 PromQL 过滤维度。
    // `refresh` 缺省 false = 命中后端缓存；true = 强制重新发现（会真打该源，轮询间隔别低于 60s）。
    metricTags: (p) => ({
        command: 'ops_metric_tags',
        args: { refresh: p.refresh === true, code: str(p.code) },
    }),
    promql: (p) => ({
        command: 'ops_metric_query',
        args: {
            query: str(p.query) ?? '',
            code: str(p.code),
            rangeMinutes: num(p.rangeMinutes, 5),
            stepSecs: num(p.stepSecs, 15),
            limit: Math.min(num(p.limit, 20), 100),
        },
    }),
    traces: (p) => ({
        command: 'ops_trace_search',
        args: {
            // `code` 是 `ops_trace_search` 的**顶层**可选参数（`OpsTraceSearchParams` 内无 code 字段，
            // 该结构体还被 tools 侧穷举字面量构造）
            code: str(p.code),
            req: {
                traceId: str(p.traceId),
                service: str(p.service),
                operation: str(p.operation),
                // state 仅支持 'all' / 'error'（**不支持 success**：Jaeger 无服务端「非 error」过滤）；
                // 这里原样透传、由后端明确报错，前端**不**把它静默降级成 'all'
                state: str(p.state),
                minDurationMs: typeof p.minDurationMs === 'number' ? p.minDurationMs : undefined,
                limit: Math.min(num(p.limit, 15), 100),
                lookbackMinutes: num(p.lookbackMinutes, 30),
                startMs: typeof p.startMs === 'number' ? p.startMs : undefined,
                endMs: typeof p.endMs === 'number' ? p.endMs : undefined,
            },
        },
    }),
}

// ── 本地分组（宿主直接计算，不走后端；无参数，按 source 名缓存） ──
const LOCAL_SOURCES: Record<string, () => Promise<unknown>> = {
    theme: () =>
        Promise.resolve({
            dark: window.matchMedia('(prefers-color-scheme: dark)').matches,
            colors: collectAppColors(),
        }),
    clock: () => Promise.resolve({ now: new Date().toISOString(), timestamp: Date.now() }),
}

/**
 * 稳定序列化（对象键排序 + 丢弃 undefined）：把实际请求参数指纹化成缓存键的一部分。
 * 丢弃 undefined 使「未传参数」与「显式 undefined」同键；排序保证参数书写顺序不影响键。
 */
function stableKey(value: unknown): string {
    if (value === undefined) return ''
    if (value === null || typeof value !== 'object') return JSON.stringify(value) ?? ''
    if (Array.isArray(value)) return `[${value.map(stableKey).join(',')}]`
    const entries = Object.entries(value as Record<string, unknown>)
        .filter(([, v]) => v !== undefined)
        .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
    return `{${entries.map(([k, v]) => `${JSON.stringify(k)}:${stableKey(v)}`).join(',')}}`
}

/**
 * HTTP 数据源（特殊 source）：受控外网取数代理，走 widget_http_fetch 命令。
 * **主机不限制**（任意 http/https；内网/保留地址由「允许访问内网地址」开关控制，Rust 侧校验）；
 * 请求头白名单在 设置 → 运维配置 → 看板 → 请求头白名单 维护（system_config.widgetHttpHeaderAllowlist）；
 * 参数在此白名单化（形状固定），headers 全量透传（仅做字符串值过滤，**头名原样透传**），
 * 放行/拒绝一律由 Rust 侧按请求头白名单判定（大小写不敏感匹配，未放行的头名按调用方原始写法点名报错）。
 */
async function fetchHttpSource(params: Record<string, unknown>): Promise<unknown> {
    const url = str(params.url)
    if (!url) throw new Error('http 数据源缺少 url 参数')
    const method = (str(params.method) ?? 'GET').toUpperCase()
    if (method !== 'GET' && method !== 'POST') throw new Error('http 数据源仅支持 GET/POST')
    const headers: Record<string, string> = {}
    const rawHeaders = params.headers
    if (rawHeaders && typeof rawHeaders === 'object') {
        for (const [k, v] of Object.entries(rawHeaders as Record<string, unknown>)) {
            // 只做字符串值过滤，头名**原样透传**（保留作者写法）——放行判定与大小写不敏感匹配都在 Rust 侧。
            // 两点都不要在这里做：① 静默丢弃未放行的头会让白名单配置永远不生效（后端也报不出错）；
            // ② toLowerCase 会把后端错误文案里的头名永远变成小写，与后端「按调用方原始大小写点名」的口径不一致。
            if (typeof v === 'string') headers[k] = v
        }
    }
    return invoker('widget_http_fetch', {
        req: {
            url,
            method,
            headers,
            body: typeof params.body === 'string' ? params.body : undefined,
            timeoutMs: typeof params.timeoutMs === 'number' ? params.timeoutMs : undefined,
        },
    })
}

/** 采集应用皮肤关键变量（组件主题对齐用，取不到时返回空表） */
function collectAppColors(): Record<string, string> {
    const keys = [
        '--el-color-primary',
        '--el-text-color-primary',
        '--el-bg-color',
        '--el-border-radius-base',
    ]
    const style = getComputedStyle(document.body)
    const colors: Record<string, string> = {}
    for (const key of keys) {
        const value = style.getPropertyValue(key).trim()
        if (value) colors[key] = value
    }
    return colors
}

// ─── SDK：注入 iframe 的 bootstrap 脚本 ──────────────────────

const SDK_SCRIPT = `<script>(function(){
  var pending = {}
  var pushCbs = []
  var selectMode = false, overlay = null, lastHit = null
  function post(msg){ window.parent.postMessage(msg, '*') }
  window.addEventListener('message', function(e){
    var d = e.data
    if (!d || d.channel !== 'axiom-widget') return
    if (d.type === 'axiom:push') { pushCbs.forEach(function(cb){ try{ cb(d.data) }catch(_){} }); return }
    if (d.type === 'axiom:select-mode') { d.enabled ? startSelect() : stopSelect(); return }
    var p = pending[d.reqId]
    if (!p) return
    delete pending[d.reqId]
    if (d.error) { p.reject(new Error(d.error)) } else { p.resolve(d.data) }
  })
  // ── 批注选择模式：hover 高亮 + 点击取元素 → 上报宿主 ──
  function buildSelector(el){
    var parts = [], node = el, depth = 0
    while (node && node.nodeType === 1 && node.tagName !== 'BODY' && depth < 6) {
      if (node.id) { parts.unshift('#' + node.id); break }
      var part = node.tagName.toLowerCase(), i = 1, sib = node
      while (sib.previousElementSibling) { sib = sib.previousElementSibling; i++ }
      parts.unshift(part + ':nth-of-type(' + i + ')')
      node = node.parentNode; depth++
    }
    return parts.join(' > ') || el.tagName.toLowerCase()
  }
  function highlight(el){
    if (!overlay) {
      overlay = document.createElement('div')
      overlay.style.cssText = 'position:fixed;pointer-events:none;z-index:2147483647;display:none;border:2px solid #7c3aed;background:rgba(124,58,237,.12);border-radius:2px'
      document.body.appendChild(overlay)
    }
    var r = el.getBoundingClientRect()
    overlay.style.display = 'block'
    overlay.style.left = r.left + 'px'
    overlay.style.top = r.top + 'px'
    overlay.style.width = r.width + 'px'
    overlay.style.height = r.height + 'px'
  }
  function onMove(e){
    if (!selectMode) return
    var el = document.elementFromPoint(e.clientX, e.clientY)
    if (!el || el === overlay || el === document.body) return
    highlight(el); lastHit = el
  }
  function onClick(e){
    if (!selectMode) return
    e.preventDefault(); e.stopPropagation()
    var el = lastHit || e.target
    stopSelect()
    if (!el || el === document.body) return
    post({
      channel: 'axiom-widget', type: 'axiom:selected',
      selection: {
        selector: buildSelector(el),
        tag: el.tagName.toLowerCase(),
        className: typeof el.className === 'string' ? el.className : '',
        text: (el.textContent || '').trim().slice(0, 50),
        html: (el.outerHTML || '').slice(0, 400),
      },
    })
  }
  function onKey(e){ if (e.key === 'Escape') stopSelect() }
  function startSelect(){
    if (selectMode) return
    selectMode = true
    document.addEventListener('mousemove', onMove, true)
    document.addEventListener('click', onClick, true)
    document.addEventListener('keydown', onKey, true)
  }
  function stopSelect(){
    selectMode = false
    document.removeEventListener('mousemove', onMove, true)
    document.removeEventListener('click', onClick, true)
    document.removeEventListener('keydown', onKey, true)
    if (overlay) { overlay.remove(); overlay = null }
    lastHit = null
  }
  window.axiom = {
    getData: function(source, params){
      return new Promise(function(resolve, reject){
        var reqId = 'r' + Date.now() + '-' + Math.random().toString(36).slice(2, 8)
        pending[reqId] = { resolve: resolve, reject: reject }
        post({ channel: 'axiom-widget', type: 'getData', reqId: reqId, source: source, params: params || {} })
        setTimeout(function(){
          if (pending[reqId]) { delete pending[reqId]; reject(new Error('数据请求超时：' + source)) }
        }, 10000)
      })
    },
    onPush: function(cb){ pushCbs.push(cb) },
    startSelect: startSelect,
    stopSelect: stopSelect
  }
})()</script>`

/** 把 SDK 脚本注入组件 HTML（插进 <head> 后；无 head 时整体前置） */
export function injectBridgeSdk(html: string): string {
    const headIndex = html.search(/<head[\s>]/i)
    if (headIndex >= 0) {
        const tagEnd = html.indexOf('>', headIndex)
        if (tagEnd >= 0) {
            return html.slice(0, tagEnd + 1) + SDK_SCRIPT + html.slice(tagEnd + 1)
        }
    }
    return SDK_SCRIPT + html
}

// ─── 推送广播：宿主事件 → 全部已挂载组件 ────────────────────

/** 转发给组件的宿主事件（按需扩充：后续采集器新增事件时在此登记） */
const PUSH_EVENT_NAMES = ['ops-widget-data', 'ops_alert_analyzed', 'ops-widget-changed']

const mountedWidgets = new Set<WidgetHandle>()
let pushListening = false

/** 广播一条推送（宿主事件回调或手动调用均可） */
export function broadcastPush(data: unknown): void {
    for (const handle of mountedWidgets) {
        handle.iframe.contentWindow?.postMessage(
            { channel: 'axiom-widget', type: 'axiom:push', data },
            '*'
        )
    }
}

/** 首次挂载组件时订阅宿主事件；非 Tauri 环境（浏览器预览）静默跳过 */
async function ensurePushListener(): Promise<void> {
    if (pushListening) return
    pushListening = true
    try {
        const { listen } = await import('@tauri-apps/api/event')
        for (const name of PUSH_EVENT_NAMES) {
            try {
                await listen(name, (event) => {
                    broadcastPush(event.payload)
                })
            } catch {
                // 单个事件订阅失败不影响其余
            }
        }
    } catch {
        pushListening = false
    }
}

// ─── 组件挂载 ────────────────────────────────────────────────

/** 组件内选中元素信息（批注选择模式，SDK 上报） */
export interface WidgetSelection {
    /** 自动生成的 CSS selector（body 内最多 6 级） */
    selector: string
    /** 标签名（小写） */
    tag: string
    /** class 字符串（原生 className，可能为空） */
    className: string
    /** 元素文本摘要（≤50 字符） */
    text: string
    /** outerHTML 片段（≤400 字符） */
    html: string
}

export interface WidgetHandle {
    /** 组件 iframe 元素 */
    iframe: HTMLIFrameElement
    /** 进入/退出批注选择模式（选中一次后组件自动退出） */
    setSelectMode: (enabled: boolean) => void
    /** 卸载组件并解除消息监听 */
    destroy: () => void
}

export interface MountWidgetOptions {
    /** 批注选择模式下用户点选元素的回调 */
    onSelect?: (selection: WidgetSelection) => void
}

/**
 * 挂载看板组件：创建沙箱 iframe（srcdoc 注入 SDK），接管数据请求
 *
 * @param container 挂载容器（组件铺满容器）
 * @param html 组件自包含 HTML
 * @param opts 可选回调（批注选择）
 */
export function mountWidget(
    container: HTMLElement,
    html: string,
    opts?: MountWidgetOptions
): WidgetHandle {
    const iframe = document.createElement('iframe')
    iframe.setAttribute('sandbox', 'allow-scripts')
    iframe.style.cssText = 'width:100%;height:100%;border:0;display:block;background:transparent'
    iframe.srcdoc = injectBridgeSdk(html)
    container.appendChild(iframe)

    // 白名单转发 + 限流缓存
    const cache = new Map<string, { at: number; data: unknown }>()
    const inflight = new Map<string, Promise<unknown>>()

    async function resolveSource(source: string, params: Record<string, unknown>): Promise<unknown> {
        const isHttp = source === 'http'
        // 取数计划在这里一次性归一参数（缺省值填齐），缓存键直接取其 args
        const plan = IPC_SOURCES[source]?.(params)
        const local = LOCAL_SOURCES[source]
        let run: () => Promise<unknown>
        if (isHttp) run = () => fetchHttpSource(params)
        else if (plan) run = () => invoker(plan.command, plan.args)
        else if (local) run = local
        else throw new Error(`未知数据源：${source}`)
        // 缓存 / inflight 键：
        // - http 按 URL 分键（既有语义，1s 限流）
        // - 内置源按「source + 实际请求参数指纹」分键：同一组件内不同参数（如两个 promql 面板的不同 query）
        //   各自独立缓存，不会在 3s 限流窗口内互相串数据；缺省与显式默认值同键，不产生重复请求
        const cacheKey = isHttp
            ? `http:${String(params.url ?? '')}`
            : plan
                ? `${source}:${stableKey(plan.args)}`
                : source
        const limitMs = isHttp ? HTTP_RATE_LIMIT_MS : RATE_LIMIT_MS
        const cached = cache.get(cacheKey)
        if (cached && Date.now() - cached.at < limitMs) return cached.data
        const running = inflight.get(cacheKey)
        if (running) return running
        const task = run()
            .then((data) => {
                cache.set(cacheKey, { at: Date.now(), data })
                return data
            })
            .finally(() => inflight.delete(cacheKey))
        inflight.set(cacheKey, task)
        return task
    }

    function setSelectMode(enabled: boolean): void {
        iframe.contentWindow?.postMessage(
            { channel: 'axiom-widget', type: 'axiom:select-mode', enabled },
            '*'
        )
    }

    async function onMessage(event: MessageEvent) {
        if (event.source !== iframe.contentWindow) return
        const req = event.data as Omit<WidgetRequest, 'type'> & { type: string; selection?: WidgetSelection }
        if (!req || req.channel !== 'axiom-widget') return
        if (req.type === 'axiom:selected') {
            if (req.selection) opts?.onSelect?.(req.selection)
            return
        }
        if (req.type !== 'getData') return
        const res: WidgetResponse = { channel: 'axiom-widget', reqId: req.reqId }
        try {
            res.data = await resolveSource(String(req.source ?? ''), req.params ?? {})
        } catch (err) {
            // 组件侧只拿得到文案，这里必须统一取出可读错误：Error.message → 后端 `{ code, message }`
            // / `{ code, msg }` → 兜底字符串化；否则组件显示 `[object Object]`（后端文案被吃掉的假象）。
            const raw = err as { message?: unknown; msg?: unknown } | null | undefined
            let text = ''
            if (err instanceof Error) text = err.message
            else if (typeof raw?.message === 'string') text = raw.message
            else if (typeof raw?.msg === 'string') text = raw.msg
            else text = String(err)
            res.error = text
        }
        iframe.contentWindow?.postMessage(res, '*')
    }
    window.addEventListener('message', onMessage)

    const handle: WidgetHandle = {
        iframe,
        setSelectMode,
        destroy() {
            window.removeEventListener('message', onMessage)
            mountedWidgets.delete(handle)
            iframe.remove()
        },
    }
    mountedWidgets.add(handle)
    void ensurePushListener()
    return handle
}
