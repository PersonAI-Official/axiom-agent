/**
 * 看板组件数据桥
 *
 * 组件为自包含 HTML，运行在 sandbox="allow-scripts"（无 allow-same-origin）的
 * iframe 中——组件无法访问 Tauri IPC，只能通过 postMessage 向宿主要数据。
 *
 * 职责：
 * 1. 注入 SDK：把 window.axiom（getData/onPush）bootstrap 脚本拼进组件 HTML
 * 2. 白名单转发：组件请求的 source 白名单映射到现有 Tauri 命令，多余参数丢弃；
 *    特殊 source `http` 走 widget_http_fetch 受控外网代理（域名白名单 + SSRF 校验在 Rust 侧）
 * 3. 限流与缓存：同一数据源（http 按 URL）最小间隔内复用上次结果，防止组件刷爆 IPC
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

/** 同一 source 的最小取数间隔（ms），窗口内直接复用缓存 */
const RATE_LIMIT_MS = 3000

/** http 数据源按 URL 的最小取数间隔（ms）：实时看板轮询外部接口用，比内置数据源更宽松 */
const HTTP_RATE_LIMIT_MS = 1000

// ─── 白名单：source → 后端命令（参数只取固定形状，多余丢弃） ──

type SourceHandler = (params: Record<string, unknown>) => Promise<unknown>

const num = (v: unknown, fallback: number): number => (typeof v === 'number' && v > 0 ? v : fallback)
const str = (v: unknown): string | undefined => (typeof v === 'string' && v ? v : undefined)

const ALLOWED_SOURCES: Record<string, SourceHandler> = {
    // ── 监控分组 ──
    servers: () => invoker('ops_server_list', { keyword: undefined }),
    metricLatest: () => invoker('ops_metric_latest'),
    metricSeries: (p) =>
        invoker('ops_metric_series', {
            serverId: str(p.serverId) ?? '',
            minutes: num(p.minutes, 60),
        }),
    services: (p) => invoker('ops_service_list', { serverId: str(p.serverId) ?? '' }),
    alerts: (p) =>
        invoker('ops_alert_list', {
            serverId: str(p.serverId),
            includeResolved: false,
            limit: Math.min(num(p.limit, 20), 50),
        }),
    alertStats: (p) => invoker('ops_alert_stats', { serverId: str(p.serverId) }),
    gatewayStatus: () => invoker('ops_gateway_status'),
    // ── 数据库分组 ──
    datasources: () => invoker('datasource_list', { keyword: undefined }),
    dbMetricLatest: () => invoker('datasource_metric_latest'),
    dbMetricSeries: (p) =>
        invoker('datasource_metric_series', {
            datasourceId: str(p.datasourceId) ?? '',
            minutes: num(p.minutes, 60),
        }),
    // ── 历史与分析分组 ──
    metricDailySeries: (p) =>
        invoker('ops_metric_daily_series', {
            serverId: str(p.serverId) ?? '',
            metric: str(p.metric) ?? 'cpu',
            fromDay: str(p.fromDay) ?? '',
            toDay: str(p.toDay) ?? '',
        }),
    predictions: () => invoker('ops_prediction_all'),
    capacity: () => invoker('ops_analysis_capacity'),
    // ── 工作流分组 ──
    serverGroups: () => invoker('ops_group_tree'),
    findings: (p) =>
        invoker('ops_finding_list', { page: num(p.page, 1), pageSize: num(p.pageSize, 50) }),
    scanTasks: () => invoker('ops_scan_task_list'),
    reports: (p) =>
        invoker('ops_report_list', { reportType: str(p.reportType) ?? 'daily', limit: Math.min(num(p.limit, 5), 20) }),
    auditLogs: (p) =>
        invoker('ops_audit_list', {
            filter: {
                keyword: undefined,
                page: num(p.page, 1),
                size: Math.min(num(p.size, 10), 50),
            },
        }),
    backups: (p) =>
        invoker('ops_backup_list', { serverId: str(p.serverId), filePath: undefined }),
    schedules: (p) =>
        invoker('page_schedule_tasks', {
            page: num(p.page, 1),
            size: Math.min(num(p.size, 20), 50),
        }),
    todos: (p) =>
        invoker('page_todo_items', {
            keyword: undefined,
            page: num(p.page, 1),
            size: Math.min(num(p.size, 20), 50),
        }),
    notifications: () => invoker('notification_unread', {}),
    // ── 本地分组（宿主直接计算，不走后端） ──
    theme: () =>
        Promise.resolve({
            dark: window.matchMedia('(prefers-color-scheme: dark)').matches,
            colors: collectAppColors(),
        }),
    clock: () => Promise.resolve({ now: new Date().toISOString(), timestamp: Date.now() }),
}

/**
 * HTTP 数据源（特殊 source）：受控外网取数代理，走 widget_http_fetch 命令。
 * 域名白名单在 设置-看板 HTTP 白名单 维护（system_config.widgetHttpAllowlist）；
 * 参数在此白名单化（形状固定），headers 仅透传 Authorization/Content-Type/Accept（Rust 侧再过滤）。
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
            const key = k.toLowerCase()
            if ((key === 'authorization' || key === 'content-type' || key === 'accept') && typeof v === 'string') {
                headers[key] = v
            }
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
        if (!isHttp && !ALLOWED_SOURCES[source]) throw new Error(`未知数据源：${source}`)
        // http 数据源按 URL 分别限流缓存（同一看板可能轮询多个接口）；其余 source 按名缓存
        const cacheKey = isHttp ? `http:${String(params.url ?? '')}` : source
        const limitMs = isHttp ? HTTP_RATE_LIMIT_MS : RATE_LIMIT_MS
        const cached = cache.get(cacheKey)
        if (cached && Date.now() - cached.at < limitMs) return cached.data
        const running = inflight.get(cacheKey)
        if (running) return running
        const task = (isHttp ? fetchHttpSource(params) : ALLOWED_SOURCES[source](params))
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
            res.error = err instanceof Error ? err.message : String(err)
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
