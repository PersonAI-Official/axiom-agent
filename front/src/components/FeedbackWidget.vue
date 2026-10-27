<script setup lang="ts">
/**
 * 右下角反馈入口：悬浮按钮 + 聊天式反馈面板
 *
 * 数据走 crab-serverapi FeedbackClient（后端 feedback_* 命令）：
 * - 打开面板拉取最新一页历史（查看即已读，红点清零）；
 * - 存在更早历史时「查看更早消息」递增页码加载并前插；
 * - 关闭面板后每 60s 轮询未读回复数，>0 时按钮显示红点；
 * - 支持附带图片（单条最多 9 张，本地压缩到单张 base64 ≤50KB 后上传）；
 * - 收起判定：页面登记的避让目标（对话输入框）或按钮下方压着页面内容时，
 *   按钮收起为右侧窄把手，避免遮挡任意页面的内容（见 utils/feedbackCrowding.ts）。
 */
import { computed, nextTick, onMounted, onUnmounted, ref } from 'vue'
import { ElMessage } from 'element-plus'
import { useElementBounding, useWindowSize } from '@vueuse/core'
import { feedbackAvoidanceTarget } from '@/utils/feedbackAvoidance'
import { useFeedbackCrowding } from '@/utils/feedbackCrowding'
import { ChevronUp, ImagePlus, MessageSquareText, Plus, Send, X } from 'lucide-vue-next'
import feedbackApi, { type FeedbackMessage } from '@/api/moudels/feedback'
import serverAuthApi from '@/api/moudels/serverAuth'

const PAGE_SIZE = 20
/** 与 SDK 限制一致：单条消息最多图片数、单张 base64 最大字符数（服务端超限返回 422） */
const MAX_IMAGES = 9
const MAX_IMAGE_CHARS = 50 * 1024

const visible = ref(false)
const dockRef = ref<HTMLElement | null>(null)
const inputBounds = useElementBounding(feedbackAvoidanceTarget)
const viewport = useWindowSize()
// 按完整按钮的位置测距，避免收起后距离变远又立即展开。
const targetCrowded = computed(() => {
    if (!feedbackAvoidanceTarget.value || !inputBounds.width.value || !inputBounds.height.value) return false
    const gapX = Math.max(inputBounds.left.value - (viewport.width.value - 20), viewport.width.value - 66 - inputBounds.right.value, 0)
    const gapY = Math.max(inputBounds.top.value - (viewport.height.value - 20), viewport.height.value - 66 - inputBounds.bottom.value, 0)
    return Math.hypot(gapX, gapY) < 24
})
// 未登记避让目标的页面统一探测按钮下方是否压着页面内容
const contentCrowded = useFeedbackCrowding(dockRef)
const crowded = computed(() => targetCrowded.value || contentCrowded.value)
const loggedIn = ref(true)
const loading = ref(false)
const loadingMore = ref(false)
const sending = ref(false)
const messages = ref<FeedbackMessage[]>([])
const hasMore = ref(false)
/** 下一个更早历史的页码（初始加载第 1 页后从 2 开始） */
const nextPage = ref(2)
const unread = ref(0)
const draft = ref('')
const listRef = ref<HTMLElement | null>(null)

/** 待发送图片（附加后在气泡上方预览，可删除） */
interface PendingImage { key: number; dataUrl: string; loading: boolean }
const pendingImages = ref<PendingImage[]>([])
const fileRef = ref<HTMLInputElement | null>(null)
let imgKeySeq = 0

const canAddMore = computed(() => pendingImages.value.length < MAX_IMAGES)

/** 未读轮询失败后暂停轮询（token 失效等），重新打开面板时恢复 */
let pollFailed = false
let pollTimer: number | null = null

onMounted(() => {
    refreshUnread()
    pollTimer = window.setInterval(refreshUnread, 60_000)
})
onUnmounted(() => {
    if (pollTimer !== null) window.clearInterval(pollTimer)
})

function toggle() {
    if (visible.value) {
        visible.value = false
        return
    }
    visible.value = true
    pollFailed = false
    loadLatest()
}

/** 未登录时按钮提示，登录后拉未读数（>0 显示红点） */
async function refreshUnread() {
    if (visible.value || pollFailed) return
    try {
        const status = await serverAuthApi.getStatus()
        loggedIn.value = Boolean(status?.loggedIn)
        if (!loggedIn.value) {
            unread.value = 0
            return
        }
        unread.value = (await feedbackApi.unreadCount()) || 0
    } catch {
        pollFailed = true
    }
}

/** 打开面板：拉最新一页（服务端将管理员回复自动置为已读） */
async function loadLatest() {
    try {
        const status = await serverAuthApi.getStatus()
        loggedIn.value = Boolean(status?.loggedIn)
    } catch {
        loggedIn.value = false
    }
    if (!loggedIn.value) return

    loading.value = true
    try {
        const page = await feedbackApi.messages(1, PAGE_SIZE)
        messages.value = page.items
        hasMore.value = page.hasMore
        nextPage.value = 2
        unread.value = 0
        await nextTick()
        scrollToBottom()
    } catch {
        /* invokeCommand 已弹出错误提示 */
    } finally {
        loading.value = false
    }
}

/** 加载更早历史并前插，保持当前视口位置 */
async function loadEarlier() {
    if (!hasMore.value || loadingMore.value) return
    loadingMore.value = true
    const el = listRef.value
    const prevHeight = el?.scrollHeight ?? 0
    try {
        const page = await feedbackApi.messages(nextPage.value, PAGE_SIZE)
        messages.value = [...page.items, ...messages.value]
        hasMore.value = page.hasMore
        nextPage.value += 1
        await nextTick()
        if (el) el.scrollTop = el.scrollHeight - prevHeight
    } catch {
        /* invokeCommand 已弹出错误提示 */
    } finally {
        loadingMore.value = false
    }
}

async function send() {
    const content = draft.value.trim()
    if (!content || sending.value) return
    if (pendingImages.value.some((img) => img.loading || !img.dataUrl)) {
        ElMessage.warning('图片处理中，请稍候')
        return
    }
    sending.value = true
    try {
        const images = pendingImages.value.map((img) => img.dataUrl)
        const saved = await feedbackApi.sendMessage(content, images)
        messages.value.push({ ...saved, images: saved.images || [] })
        draft.value = ''
        pendingImages.value = []
        await nextTick()
        scrollToBottom()
    } catch {
        /* invokeCommand 已弹出错误提示 */
    } finally {
        sending.value = false
    }
}

// ─── 图片附加：选择/粘贴 → 本地压缩到单张 base64 ≤50KB → 预览 ───

function pickImages() {
    fileRef.value?.click()
}

function onFilesPicked(e: Event) {
    const input = e.target as HTMLInputElement
    addImageFiles(Array.from(input.files || []))
    input.value = ''
}

/** 输入框粘贴截图直接附加 */
function onPaste(e: ClipboardEvent) {
    const files = Array.from(e.clipboardData?.files || []).filter((f) => f.type.startsWith('image/'))
    if (files.length) {
        e.preventDefault()
        addImageFiles(files)
    }
}

function addImageFiles(files: File[]) {
    for (const file of files) {
        if (!canAddMore.value) {
            ElMessage.warning(`单条消息最多 ${MAX_IMAGES} 张图片`)
            break
        }
        const item: PendingImage = { key: ++imgKeySeq, dataUrl: '', loading: true }
        pendingImages.value.push(item)
        compressImage(file)
            .then((dataUrl) => {
                item.dataUrl = dataUrl
            })
            .catch(() => {
                ElMessage.error('图片处理失败，已移除')
                const idx = pendingImages.value.indexOf(item)
                if (idx >= 0) pendingImages.value.splice(idx, 1)
            })
            .finally(() => {
                item.loading = false
            })
    }
}

function removePending(index: number) {
    pendingImages.value.splice(index, 1)
}

function readAsDataURL(file: File): Promise<string> {
    return new Promise((resolve, reject) => {
        const reader = new FileReader()
        reader.onload = () => resolve(String(reader.result))
        reader.onerror = () => reject(reader.error)
        reader.readAsDataURL(file)
    })
}

function loadImage(src: string): Promise<HTMLImageElement> {
    return new Promise((resolve, reject) => {
        const img = new Image()
        img.onload = () => resolve(img)
        img.onerror = reject
        img.src = src
    })
}

/**
 * 压缩图片直到 base64 长度 ≤ MAX_IMAGE_CHARS：
 * 原图已足够小则直接用原图（保留 PNG 透明度）；
 * 否则按最长边 1600px 缩放 + JPEG 质量递减，仍超限则继续缩小尺寸
 */
async function compressImage(file: File): Promise<string> {
    const raw = await readAsDataURL(file)
    if (raw.length <= MAX_IMAGE_CHARS) return raw

    const img = await loadImage(raw)
    let maxDim = 1600
    for (let round = 0; round < 6; round++) {
        const scale = Math.min(1, maxDim / Math.max(img.width, img.height))
        const canvas = document.createElement('canvas')
        canvas.width = Math.max(1, Math.round(img.width * scale))
        canvas.height = Math.max(1, Math.round(img.height * scale))
        canvas.getContext('2d')?.drawImage(img, 0, 0, canvas.width, canvas.height)
        for (const quality of [0.9, 0.75, 0.6, 0.5]) {
            const out = canvas.toDataURL('image/jpeg', quality)
            if (out.length <= MAX_IMAGE_CHARS) return out
        }
        maxDim = Math.round(maxDim * 0.7)
    }
    throw new Error('图片压缩后仍超过大小限制')
}

function onEnter(e: KeyboardEvent) {
    if (e.shiftKey) return
    e.preventDefault()
    send()
}

function isMine(msg: FeedbackMessage) {
    return msg.messageType === 0
}

/** 用户消息是否来自官网（本端发送的消息不标注） */
function isFromWebsite(msg: FeedbackMessage) {
    return msg.source === 'public'
}

function toImgSrc(img: string) {
    return img.startsWith('data:') ? img : `data:image/png;base64,${img}`
}

function formatTime(iso: string) {
    const d = new Date(iso)
    if (Number.isNaN(d.getTime())) return ''
    const pad = (n: number) => String(n).padStart(2, '0')
    return `${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`
}

function scrollToBottom() {
    const el = listRef.value
    if (el) el.scrollTop = el.scrollHeight
}
</script>

<template>
    <!-- 与页面内容（对话输入框、表格、表单等）不足安全间距时收起，悬停、聚焦或打开面板时展开。 -->
    <div
        ref="dockRef"
        class="feedback-dock"
        :class="{ 'is-open': visible, 'is-crowded': crowded, 'has-unread': !visible && unread > 0 }"
    >
        <button
            class="feedback-fab"
            :title="visible ? '收起反馈' : '意见反馈'"
            :aria-label="visible ? '收起反馈' : '意见反馈'"
            :aria-expanded="visible"
            @click="toggle"
        >
            <X v-if="visible" :size="20" />
            <MessageSquareText v-else :size="20" />
            <span v-if="!visible && unread > 0" class="feedback-badge">{{ unread > 99 ? '99+' : unread }}</span>
        </button>
    </div>

    <!-- 聊天式反馈面板 -->
    <Transition name="feedback-pop">
        <div v-if="visible" class="feedback-panel">
            <div class="feedback-header">
                <div class="feedback-title">
                    <span class="feedback-title-main">意见反馈</span>
                    <span class="feedback-title-sub">问题与建议直达官方</span>
                </div>
                <button class="feedback-close" title="收起" @click="visible = false">
                    <X :size="15" />
                </button>
            </div>

            <div v-if="!loggedIn" class="feedback-empty">
                <MessageSquareText :size="28" />
                <p>未登录服务端账号，暂时无法使用反馈</p>
            </div>
            <template v-else>
                <div ref="listRef" class="feedback-list">
                    <button v-if="hasMore" class="feedback-earlier" :disabled="loadingMore" @click="loadEarlier">
                        <ChevronUp v-if="!loadingMore" :size="13" />
                        {{ loadingMore ? '加载中…' : '查看更早消息' }}
                    </button>
                    <div v-if="loading" class="feedback-empty">
                        <p>加载中…</p>
                    </div>
                    <div v-else-if="messages.length === 0" class="feedback-empty">
                        <MessageSquareText :size="28" />
                        <p>有问题或建议？告诉我们吧</p>
                    </div>
                    <div
                        v-for="(msg, i) in messages"
                        :key="msg.id || `fb-${i}`"
                        class="feedback-msg"
                        :class="{ mine: isMine(msg) }"
                    >
                        <div class="feedback-bubble">
                            <p class="feedback-content">{{ msg.content }}</p>
                            <div v-if="msg.images.length" class="feedback-images">
                                <img v-for="(img, j) in msg.images" :key="j" :src="toImgSrc(img)" alt="反馈图片" />
                            </div>
                        </div>
                        <span v-if="msg.createdAt" class="feedback-time">
                            <span v-if="isFromWebsite(msg)" class="feedback-origin">来自官网</span>
                            {{ formatTime(msg.createdAt) }}
                        </span>
                    </div>
                </div>

                <div class="feedback-input">
                    <!-- 待发送图片预览 -->
                    <div v-if="pendingImages.length" class="feedback-pending">
                        <div v-for="(img, i) in pendingImages" :key="img.key" class="feedback-pending-item">
                            <img v-if="img.dataUrl" :src="img.dataUrl" alt="待发送图片" />
                            <span v-else class="feedback-pending-loading">…</span>
                            <button class="feedback-pending-remove" title="移除" @click="removePending(i)">
                                <X :size="11" />
                            </button>
                        </div>
                        <button v-if="canAddMore" class="feedback-pending-add" title="继续添加" @click="pickImages">
                            <Plus :size="15" />
                        </button>
                    </div>
                    <el-input
                        v-model="draft"
                        type="textarea"
                        :rows="3"
                        resize="none"
                        maxlength="500"
                        placeholder="请描述您的问题或建议（Enter 发送，Shift+Enter 换行）"
                        @keydown.enter="onEnter"
                        @paste="onPaste"
                    />
                    <div class="feedback-input-foot">
                        <div class="feedback-input-left">
                            <button
                                class="feedback-tool"
                                :title="canAddMore ? '添加图片' : `单条消息最多 ${MAX_IMAGES} 张图片`"
                                :disabled="!canAddMore"
                                @click="pickImages"
                            >
                                <ImagePlus :size="15" />
                            </button>
                            <span class="feedback-count">{{ draft.length }}/500</span>
                        </div>
                        <el-button type="primary" size="small" :loading="sending" :disabled="!draft.trim()" @click="send">
                            <Send v-if="!sending" :size="13" class="feedback-send-icon" />
                            发送
                        </el-button>
                    </div>
                    <input ref="fileRef" type="file" accept="image/*" multiple hidden @change="onFilesPicked" />
                </div>
            </template>
        </div>
    </Transition>
</template>

<style lang="scss" scoped>
.feedback-dock {
    position: fixed;
    right: 0;
    bottom: 0;
    z-index: 1400;
    width: 86px;
    height: 86px;
    overflow: hidden;
    pointer-events: none;

    // 探测按钮下方内容时让出命中测试（由 utils/feedbackCrowding.ts 同步增删，不会闪烁）
    &.is-probing .feedback-fab {
        pointer-events: none;
    }

    // 收起时只有露出的 6px 可交互，其余区域不拦截页面点击。
    &.is-crowded:hover {
        pointer-events: auto;
    }

    &:not(.is-crowded) .feedback-fab,
    &:hover .feedback-fab,
    &.is-open .feedback-fab,
    .feedback-fab:focus-visible {
        transform: translateX(0);
        box-shadow: 0 6px 20px rgba(var(--app-text-rgb), 0.22);

        > svg,
        .feedback-badge {
            opacity: 1;
        }

        &::after {
            opacity: 0;
        }
    }

    &.has-unread .feedback-fab::after {
        content: '';
        position: absolute;
        left: 1px;
        top: 21px;
        width: 4px;
        height: 4px;
        border-radius: 50%;
        background: var(--app-danger);
    }
}

.feedback-fab {
    position: absolute;
    right: 20px;
    bottom: 20px;
    display: flex;
    align-items: center;
    justify-content: center;
    width: 46px;
    height: 46px;
    border: none;
    border-radius: 50%;
    background: var(--app-primary);
    color: var(--app-white);
    cursor: pointer;
    pointer-events: auto;
    transform: translateX(60px);
    transition: transform 0.18s ease, box-shadow 0.18s ease;

    > svg,
    .feedback-badge {
        opacity: 0;
        transition: opacity 0.18s ease;
    }

    &:hover {
        box-shadow: 0 10px 26px rgba(var(--app-text-rgb), 0.28);
    }
}

@media (prefers-reduced-motion: reduce) {
    .feedback-fab,
    .feedback-fab > svg,
    .feedback-badge {
        transition: none;
    }
}

.feedback-badge {
    position: absolute;
    top: -4px;
    right: -4px;
    min-width: 17px;
    height: 17px;
    padding: 0 4px;
    box-sizing: border-box;
    border-radius: 9px;
    background: var(--app-danger);
    color: var(--app-white);
    font-size: 10px;
    font-weight: 600;
    line-height: 17px;
    text-align: center;
}

.feedback-panel {
    position: fixed;
    right: 20px;
    bottom: 80px;
    z-index: 1400;
    display: flex;
    flex-direction: column;
    width: 360px;
    height: min(480px, calc(100vh - 130px));
    box-sizing: border-box;
    border: 1px solid var(--app-line-dark);
    border-radius: var(--app-radius-card);
    background: var(--app-white);
    box-shadow: var(--app-shadow-card);
    overflow: hidden;
}

.feedback-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 12px 14px;
    border-bottom: 1px solid var(--app-divider);
}

.feedback-title {
    display: flex;
    flex-direction: column;
    gap: 2px;
}

.feedback-title-main {
    font-size: 14px;
    font-weight: 600;
    color: var(--app-text);
}

.feedback-title-sub {
    font-size: 11px;
    color: var(--app-text-tertiary);
}

.feedback-close {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    border: none;
    border-radius: var(--app-radius-xs);
    background: transparent;
    color: var(--app-text-tertiary);
    cursor: pointer;

    &:hover {
        background: var(--app-bg-hover);
        color: var(--app-text);
    }
}

.feedback-list {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 14px;
    overflow-y: auto;
    background: var(--app-bg);
}

.feedback-earlier {
    align-self: center;
    display: inline-flex;
    align-items: center;
    gap: 3px;
    padding: 3px 10px;
    border: none;
    border-radius: var(--app-radius-pill);
    background: var(--app-bg-fill);
    color: var(--app-text-secondary);
    font-size: 11px;
    cursor: pointer;

    &:hover:not(:disabled) {
        color: var(--app-text);
        background: rgb(var(--app-fill-2-rgb));
    }

    &:disabled {
        cursor: default;
        opacity: 0.7;
    }
}

.feedback-empty {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    color: var(--app-text-tertiary);
    font-size: 13px;

    p {
        margin: 0;
    }
}

.feedback-msg {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    max-width: 82%;

    &.mine {
        align-self: flex-end;
        align-items: flex-end;

        .feedback-bubble {
            background: var(--app-primary);
            color: var(--app-white);
        }

        .feedback-time {
            text-align: right;
        }
    }
}

.feedback-bubble {
    padding: 8px 12px;
    border-radius: var(--app-radius-sm);
    background: var(--app-bubble-bg);
    color: var(--app-bubble-text);
    border: 1px solid var(--app-border-light);
    font-size: 13px;
    line-height: 1.55;
    word-break: break-word;
}

.feedback-content {
    margin: 0;
    white-space: pre-wrap;
}

.feedback-images {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 6px;

    img {
        max-width: 120px;
        max-height: 90px;
        border-radius: var(--app-radius-xs);
        object-fit: cover;
    }
}

.feedback-time {
    margin-top: 3px;
    font-size: 10px;
    color: var(--app-text-tertiary);
}

.feedback-origin {
    margin-right: 4px;
    padding: 0 4px;
    border: 1px solid var(--app-line);
    border-radius: var(--app-radius-xs);
    background: var(--app-bg-fill);
}

.feedback-input {
    padding: 10px 12px 12px;
    border-top: 1px solid var(--app-divider);
}

.feedback-pending {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    margin-bottom: 8px;
}

.feedback-pending-item {
    position: relative;
    width: 46px;
    height: 46px;
    border-radius: var(--app-radius-xs);
    overflow: hidden;
    border: 1px solid var(--app-line-dark);
    background: var(--app-bg-muted);

    img {
        width: 100%;
        height: 100%;
        object-fit: cover;
        display: block;
    }
}

.feedback-pending-loading {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 100%;
    height: 100%;
    color: var(--app-text-tertiary);
    font-size: 14px;
}

.feedback-pending-remove {
    position: absolute;
    top: 1px;
    right: 1px;
    display: flex;
    align-items: center;
    justify-content: center;
    width: 15px;
    height: 15px;
    padding: 0;
    border: none;
    border-radius: 50%;
    background: rgba(var(--app-black-rgb), 0.55);
    color: var(--app-white);
    cursor: pointer;

    &:hover {
        background: rgba(var(--app-black-rgb), 0.75);
    }
}

.feedback-pending-add {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 46px;
    height: 46px;
    border: 1px dashed var(--app-gray-8);
    border-radius: var(--app-radius-xs);
    background: transparent;
    color: var(--app-text-tertiary);
    cursor: pointer;

    &:hover {
        color: var(--app-text-secondary);
        border-color: var(--app-gray-6);
    }
}

.feedback-input-left {
    display: flex;
    align-items: center;
    gap: 8px;
}

.feedback-tool {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    padding: 0;
    border: none;
    border-radius: var(--app-radius-xs);
    background: transparent;
    color: var(--app-text-tertiary);
    cursor: pointer;

    &:hover:not(:disabled) {
        background: var(--app-bg-hover);
        color: var(--app-text);
    }

    &:disabled {
        cursor: default;
        opacity: 0.4;
    }
}

.feedback-input-foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-top: 8px;
}

.feedback-count {
    font-size: 11px;
    color: var(--app-text-placeholder);
}

.feedback-send-icon {
    margin-right: 4px;
}

.feedback-pop-enter-active,
.feedback-pop-leave-active {
    transition: opacity 0.18s ease, transform 0.18s ease;
}

.feedback-pop-enter-from,
.feedback-pop-leave-to {
    opacity: 0;
    transform: translateY(10px) scale(0.98);
}
</style>
