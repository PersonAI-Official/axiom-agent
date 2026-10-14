/**
 * 对话评论（annotation）：用户在消息正文上选中文字、撰写评论，随下一条用户消息发送。
 *
 * 移植自 Tron（@eliteforge/agent-ui-chat-core/annotations.ts），适配本项目：
 * - 纯 vanilla DOM（气泡/编辑器/预览均挂 body，不侵入 Vue 组件树）
 * - 评论随 content 拼接发送（与「引用回答」同模式）：落库/回放/模型上下文自包含，
 *   回放时用 stripAnnotatedContent 恢复原文与评论元数据
 * - 正文容器约定：data-annotation-source="true" + data-message-id（流式中置
 *   data-streaming="true" 禁止评论）；评论 chip：data-annotation-source-id +
 *   data-annotation-tooltip（预览与跳转由 mountChatAnnotationPreviews 事件委托处理）
 */

export interface ChatAnnotation {
    /** 评论 id（a-<uuid>） */
    id: string
    /** 被评论消息的 id（agent 消息 id 持久，跨回放稳定；用户消息 id 回放会重建，跳转可能失效） */
    messageId: string
    /** 被选中的原文 */
    selectedText: string
    /** 用户评论 */
    comment: string
}

// ─── content 拼接/拆解（落库自包含） ─────────────────────────

/** 评论块起始标记（含固定前缀，拼接在用户消息原文之后） */
const BLOCK_LEAD = '\n\n【用户评论】以下为用户对会话历史消息的评论，请重点回应：\n'
/** 机器可解析标记：HTML 注释 + base64(JSON)，markdown 渲染时不可见 */
const MARKER_START = '<!--axiom-annotations:'
const MARKER_END = '-->'

function b64Encode(text: string): string {
    const bytes = new TextEncoder().encode(text)
    let binary = ''
    for (const b of bytes) binary += String.fromCharCode(b)
    return btoa(binary)
}

function b64Decode(b64: string): string {
    const binary = atob(b64)
    const bytes = Uint8Array.from(binary, (c) => c.charCodeAt(0))
    return new TextDecoder().decode(bytes)
}

/** 把评论列表拼进用户消息文本：人可读列表 + 机器可解析的 HTML 注释（模型与落库同一份） */
export function composeAnnotatedContent(content: string, annotations: ChatAnnotation[]): string {
    if (!annotations.length) return content
    const lines = annotations.map(
        (a, i) => `${i + 1}. 针对消息中「${a.selectedText.replace(/\s+/g, ' ').slice(0, 120)}」的评论：${a.comment}`
    )
    const payload = b64Encode(JSON.stringify({ items: annotations }))
    return `${content}${BLOCK_LEAD}${MARKER_START}${payload}${MARKER_END}\n${lines.join('\n')}\n`
}

/** 从（回放/落库的）用户消息文本中恢复原文与评论元数据；无标记时原样返回 */
export function stripAnnotatedContent(content: string): { content: string; annotations: ChatAnnotation[] } {
    const leadIdx = content.indexOf(BLOCK_LEAD)
    if (leadIdx < 0) return { content, annotations: [] }
    const markerIdx = content.indexOf(MARKER_START, leadIdx)
    if (markerIdx < 0) return { content, annotations: [] }
    const markerEnd = content.indexOf(MARKER_END, markerIdx + MARKER_START.length)
    if (markerEnd < 0) return { content, annotations: [] }
    const payload = content.slice(markerIdx + MARKER_START.length, markerEnd)
    try {
        const parsed = JSON.parse(b64Decode(payload)) as { items?: ChatAnnotation[] }
        const items = Array.isArray(parsed.items) ? parsed.items : []
        const valid = items.filter(
            (a) => a && typeof a.id === 'string' && typeof a.messageId === 'string' && typeof a.selectedText === 'string' && typeof a.comment === 'string'
        )
        if (!valid.length) return { content, annotations: [] }
        return { content: content.slice(0, leadIdx), annotations: valid }
    } catch {
        // 标记损坏（手工伪造等）：按普通文本处理，不拆解
        return { content, annotations: [] }
    }
}

// ─── 选中提取（限定单条消息正文内，禁止流式/控件区） ──────────

/** 从当前选区提取可评论的 { messageId, selectedText, rect }；不满足约束返回 null */
export function selectedChatText(root: HTMLElement): { messageId: string; selectedText: string; rect: DOMRect } | null {
    const selection = root.ownerDocument.getSelection()
    if (!selection || selection.isCollapsed || !selection.rangeCount) return null
    const range = selection.getRangeAt(0)
    const element = (node: Node) => (node.nodeType === 1 ? (node as Element) : node.parentElement)
    const start = element(range.startContainer)?.closest<HTMLElement>('[data-annotation-source]')
    const end = element(range.endContainer)?.closest<HTMLElement>('[data-annotation-source]')
    if (!start || start !== end || !root.contains(start) || start.closest('[data-streaming="true"]')) return null
    const selectedText = selection.toString()
    if (!selectedText.trim()) return null
    const messageId = start.closest<HTMLElement>('[data-message-id]')?.dataset.messageId
    return messageId ? { messageId, selectedText, rect: range.getBoundingClientRect() } : null
}

// ─── 选中评论气泡（选择文字 → 「评论」按钮 → 编辑框 → 加入待发送） ──

/**
 * 在 root 上挂载选中评论气泡：选中正文文字出现「评论」按钮，点开编辑框，
 * 保存后回调 onAdd。返回销毁函数。
 */
export function mountChatAnnotationSelection(
    root: HTMLElement,
    onAdd: (annotation: ChatAnnotation) => void
): () => void {
    const doc = root.ownerDocument
    const panel = doc.createElement('div')
    panel.className = 'ax-annotation-popover'
    panel.dataset.mode = 'toolbar'
    panel.setAttribute('role', 'dialog')
    panel.setAttribute('aria-label', '评论')
    const trigger = doc.createElement('button')
    trigger.type = 'button'
    trigger.className = 'ax-annotation-trigger'
    const icon = doc.createElementNS('http://www.w3.org/2000/svg', 'svg')
    icon.setAttribute('viewBox', '0 0 24 24')
    icon.setAttribute('width', '14')
    icon.setAttribute('height', '14')
    icon.setAttribute('fill', 'none')
    icon.setAttribute('stroke', 'currentColor')
    icon.setAttribute('stroke-width', '1.7')
    icon.setAttribute('stroke-linecap', 'round')
    icon.setAttribute('stroke-linejoin', 'round')
    icon.setAttribute('aria-hidden', 'true')
    const path = doc.createElementNS('http://www.w3.org/2000/svg', 'path')
    path.setAttribute('d', 'M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z M7 7h10 M7 11h6')
    icon.append(path)
    trigger.append(icon, doc.createTextNode('评论'))
    const quote = doc.createElement('blockquote')
    const input = doc.createElement('textarea')
    input.placeholder = '添加评论'
    input.setAttribute('aria-label', input.placeholder)
    const save = doc.createElement('button')
    save.type = 'button'
    save.className = 'ax-annotation-save'
    save.textContent = '添加到消息'
    save.disabled = true
    const cancel = doc.createElement('button')
    cancel.type = 'button'
    cancel.className = 'ax-annotation-cancel'
    cancel.textContent = '取消'
    const actions = doc.createElement('div')
    actions.className = 'ax-annotation-actions'
    actions.append(cancel, save)
    panel.append(trigger)
    let selected: ReturnType<typeof selectedChatText> = null
    let editing = false
    const close = () => {
        panel.remove()
        editing = false
        selected = null
        input.value = ''
        save.disabled = true
    }
    const position = (rect: DOMRect) => {
        const width = panel.offsetWidth || (editing ? 320 : 84)
        const height = panel.offsetHeight || (editing ? 200 : 34)
        const left = editing ? rect.left : rect.left + (rect.width || 0) / 2 - width / 2
        panel.style.left = `${Math.max(8, Math.min(left, doc.documentElement.clientWidth - width - 8))}px`
        const below = rect.bottom + 8
        panel.style.top = `${Math.max(8, below + height < doc.documentElement.clientHeight ? below : rect.top - height - 8)}px`
    }
    const update = () => {
        if (editing) return
        selected = selectedChatText(root)
        if (!selected) {
            close()
            return
        }
        panel.dataset.mode = 'toolbar'
        panel.replaceChildren(trigger)
        doc.body.append(panel)
        position(selected.rect)
    }
    trigger.onpointerdown = (event) => event.preventDefault()
    trigger.onclick = () => {
        if (!selected) return
        editing = true
        quote.textContent = selected.selectedText
        panel.dataset.mode = 'editor'
        panel.replaceChildren(quote, input, actions)
        position(selected.rect)
        input.focus()
    }
    input.oninput = () => {
        save.disabled = !input.value.trim()
    }
    save.onclick = () => {
        if (!selected || !input.value.trim()) return
        onAdd({
            id: `a-${globalThis.crypto.randomUUID()}`,
            messageId: selected.messageId,
            selectedText: selected.selectedText,
            comment: input.value.trim(),
        })
        doc.getSelection()?.removeAllRanges()
        close()
    }
    cancel.onclick = close
    const keydown = (event: KeyboardEvent) => {
        if (event.key === 'Escape') close()
    }
    const outside = (event: PointerEvent) => {
        if (editing && !panel.contains(event.target as Node)) close()
    }
    const scroll = () => {
        if (!editing) close()
    }
    doc.addEventListener('selectionchange', update)
    doc.addEventListener('keydown', keydown)
    doc.addEventListener('pointerdown', outside)
    root.addEventListener('scroll', scroll, true)
    return () => {
        close()
        doc.removeEventListener('selectionchange', update)
        doc.removeEventListener('keydown', keydown)
        doc.removeEventListener('pointerdown', outside)
        root.removeEventListener('scroll', scroll, true)
    }
}

// ─── 已发送评论的预览与跳转（事件委托：tooltip + 点击高亮原消息） ──

/**
 * 在 root 上挂载评论 chip 的交互：hover/聚焦显示 tooltip（data-annotation-tooltip），
 * 点击跳转并高亮目标消息（data-annotation-source-id → [data-message-id]）。返回销毁函数。
 */
export function mountChatAnnotationPreviews(root: HTMLElement): () => void {
    const doc = root.ownerDocument
    const tooltip = doc.createElement('div')
    tooltip.className = 'ax-annotation-tooltip'
    tooltip.setAttribute('role', 'tooltip')
    let active: HTMLElement | null = null
    let hideTimer: ReturnType<typeof setTimeout> | undefined
    let highlightTimer: ReturnType<typeof setTimeout> | undefined
    let highlighted: HTMLElement | null = null
    let previousTabIndex: string | null = null
    const clearHighlight = () => {
        clearTimeout(highlightTimer)
        if (highlighted) {
            highlighted.classList.remove('ax-annotation-highlight')
            if (previousTabIndex === null) highlighted.removeAttribute('tabindex')
            else highlighted.setAttribute('tabindex', previousTabIndex)
        }
        highlighted = null
    }
    const navigate = (event: Event) => {
        const chip = (event.target as Element).closest<HTMLElement>('[data-annotation-source-id]')
        if (!chip || !root.contains(chip)) return
        event.preventDefault()
        const source = Array.from(root.querySelectorAll<HTMLElement>('[data-message-id]')).find(
            (element) => element.dataset.messageId === chip.dataset.annotationSourceId
        )
        if (!source) return
        hide()
        clearHighlight()
        highlighted = source
        previousTabIndex = source.getAttribute('tabindex')
        source.classList.add('ax-annotation-highlight')
        source.tabIndex = -1
        source.focus({ preventScroll: true })
        const reduced = doc.defaultView?.matchMedia?.('(prefers-reduced-motion: reduce)').matches
        source.scrollIntoView({ behavior: reduced ? 'auto' : 'smooth', block: 'center', inline: 'nearest' })
        highlightTimer = setTimeout(clearHighlight, 1800)
    }
    const navigateKey = (event: KeyboardEvent) => {
        if (event.key === 'Enter' || event.key === ' ') navigate(event)
    }
    const hide = () => {
        clearTimeout(hideTimer)
        active?.removeAttribute('aria-describedby')
        active = null
        tooltip.remove()
    }
    const show = (event: Event) => {
        clearTimeout(hideTimer)
        const target = (event.target as Element).closest<HTMLElement>('[data-annotation-tooltip]')
        if (!target || !root.contains(target)) return
        if (active === target) return
        hide()
        active = target
        tooltip.textContent = target.dataset.annotationTooltip ?? ''
        target.setAttribute('aria-describedby', 'ax-annotation-tooltip')
        doc.body.append(tooltip)
        const rect = target.getBoundingClientRect()
        tooltip.style.left = `${Math.max(8, Math.min(rect.left, doc.documentElement.clientWidth - tooltip.offsetWidth - 8))}px`
        const below = rect.bottom + 8
        tooltip.style.top = `${Math.max(8, below + tooltip.offsetHeight < doc.documentElement.clientHeight ? below : rect.top - tooltip.offsetHeight - 8)}px`
    }
    const leave = (event: Event) => {
        const next = (event as MouseEvent).relatedTarget as Node | null
        if (active?.contains(next) || tooltip.contains(next)) return
        if (event.type === 'focusout') {
            hide()
            return
        }
        clearTimeout(hideTimer)
        hideTimer = setTimeout(hide, 120)
    }
    const escape = (event: KeyboardEvent) => {
        if (event.key === 'Escape') hide()
    }
    root.addEventListener('click', navigate)
    root.addEventListener('keydown', navigateKey)
    root.addEventListener('mouseover', show)
    root.addEventListener('focusin', show)
    root.addEventListener('mouseout', leave)
    root.addEventListener('focusout', leave)
    root.addEventListener('scroll', hide, { capture: true })
    tooltip.addEventListener('mouseenter', () => clearTimeout(hideTimer))
    tooltip.addEventListener('mouseleave', hide)
    doc.addEventListener('keydown', escape)
    return () => {
        hide()
        clearHighlight()
        root.removeEventListener('click', navigate)
        root.removeEventListener('keydown', navigateKey)
        root.removeEventListener('mouseover', show)
        root.removeEventListener('focusin', show)
        root.removeEventListener('mouseout', leave)
        root.removeEventListener('focusout', leave)
        root.removeEventListener('scroll', hide, { capture: true })
        doc.removeEventListener('keydown', escape)
    }
}

// ─── 待发送评论编辑器（不改变评论 id 与选中来源） ──────────────

/** 打开编辑器修改一条未发送的评论，保存回调 onSave；返回销毁函数 */
export function openChatAnnotationEditor(
    anchor: HTMLElement,
    annotation: ChatAnnotation,
    onSave: (annotation: ChatAnnotation) => void
): () => void {
    const doc = anchor.ownerDocument
    const panel = doc.createElement('div')
    panel.className = 'ax-annotation-popover'
    panel.dataset.mode = 'editor'
    panel.setAttribute('role', 'dialog')
    panel.setAttribute('aria-label', '编辑评论')
    const quote = doc.createElement('blockquote')
    quote.textContent = annotation.selectedText
    const input = doc.createElement('textarea')
    input.value = annotation.comment
    input.placeholder = '添加评论'
    input.setAttribute('aria-label', input.placeholder)
    const actions = doc.createElement('div')
    actions.className = 'ax-annotation-actions'
    const cancel = doc.createElement('button')
    cancel.type = 'button'
    cancel.className = 'ax-annotation-cancel'
    cancel.textContent = '取消'
    const save = doc.createElement('button')
    save.type = 'button'
    save.className = 'ax-annotation-save'
    save.textContent = '保存'
    save.disabled = !annotation.comment.trim()
    actions.append(cancel, save)
    panel.append(quote, input, actions)
    doc.body.append(panel)
    const rect = anchor.getBoundingClientRect()
    const width = panel.offsetWidth || 320
    const height = panel.offsetHeight || 200
    panel.style.left = `${Math.max(8, Math.min(rect.left, doc.documentElement.clientWidth - width - 8))}px`
    panel.style.top = `${Math.max(8, rect.bottom + height + 8 < doc.documentElement.clientHeight ? rect.bottom + 8 : rect.top - height - 8)}px`
    const dispose = () => {
        panel.remove()
        doc.removeEventListener('keydown', keydown)
        doc.removeEventListener('pointerdown', outside)
    }
    const dismiss = () => {
        dispose()
        if (anchor.isConnected) anchor.focus()
    }
    const keydown = (event: KeyboardEvent) => {
        if (event.key === 'Escape') dismiss()
    }
    const outside = (event: PointerEvent) => {
        if (!panel.contains(event.target as Node)) dispose()
    }
    cancel.onclick = dismiss
    input.oninput = () => {
        save.disabled = !input.value.trim()
    }
    save.onclick = () => {
        if (!input.value.trim()) return
        onSave({ ...annotation, comment: input.value.trim() })
        dismiss()
    }
    doc.addEventListener('keydown', keydown)
    doc.addEventListener('pointerdown', outside)
    input.focus()
    input.setSelectionRange(input.value.length, input.value.length)
    return dispose
}

/** tooltip 文本（选中文字 + 用户评论） */
export function annotationTooltip(annotation: ChatAnnotation): string {
    return `选中文字：\n${annotation.selectedText}\n\n用户评论：\n${annotation.comment}`
}
