<script setup lang="ts">
import { onMounted, onUnmounted, ref, watch } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { ElMessage, ElMessageBox } from 'element-plus'
import {
    LayoutGrid,
    Pin,
    PinOff,
    MessageSquarePlus,
    ArrowUpToLine,
    ArrowDownToLine,
    Trash2,
    RefreshCw,
    Edit3,
    ExternalLink,
    Link,
} from 'lucide-vue-next'
import PageHeader from '../components/PageHeader.vue'
import WidgetFrame from '../components/WidgetFrame.vue'
import { useOpsNavStore } from '../stores/nav'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type widgetApi from '@/api/moudels/widget'
import type { OpsWidget } from '@/api/moudels/widget'

const $api = apiList as {
    ops: typeof opsApi
    widget: typeof widgetApi
}

const opsNav = useOpsNavStore()

const widgets = ref<OpsWidget[]>([])
const loading = ref(false)

// ---- 看板本地顺序（拖拽重排的可变副本；服务端列表变化时重建） ----
/** 拖拽中的看板 ID */
const dragId = ref<string | null>(null)
/** 拖拽悬停目标卡 ID（高亮） */
const dragOverId = ref<string | null>(null)

function sortWidgets(list: OpsWidget[]): OpsWidget[] {
    return [...list].sort((a, b) => {
        if (a.pinned !== b.pinned) return a.pinned - b.pinned
        if (a.sortOrder !== b.sortOrder) return a.sortOrder - b.sortOrder
        return (b.createTime ?? '').localeCompare(a.createTime ?? '')
    })
}

const boardList = ref<OpsWidget[]>([])
watch(widgets, (list) => {
    // 拖拽进行中不覆盖本地顺序，避免预览被服务端数据打断
    if (dragId.value) return
    boardList.value = sortWidgets(list)
}, { immediate: true })

// ---- 拖拽排序（HTML5 DnD；从卡片头拖动，预览区不响应拖拽） ----
function onDragStart(w: OpsWidget, e: DragEvent) {
    dragId.value = w.id
    if (e.dataTransfer) {
        e.dataTransfer.effectAllowed = 'move'
        e.dataTransfer.setData('text/plain', w.id)
    }
}

function onDragOver(w: OpsWidget, e: DragEvent) {
    if (!dragId.value || dragId.value === w.id) return
    e.preventDefault()
    if (e.dataTransfer) e.dataTransfer.dropEffect = 'move'
    dragOverId.value = w.id
    const list = boardList.value
    const from = list.findIndex((x) => x.id === dragId.value)
    const to = list.findIndex((x) => x.id === w.id)
    if (from < 0 || to < 0 || from === to) return
    const [moved] = list.splice(from, 1)
    list.splice(to, 0, moved)
}

async function onDragEnd() {
    const wasDragging = dragId.value !== null
    dragOverId.value = null
    dragId.value = null
    if (!wasDragging) return
    try {
        await $api.widget.reorder(boardList.value.map((w) => w.id))
    } catch {
        // 错误提示由 invoke 层统一处理；顺序在下次刷新时回退
    }
}

// ---- 打开详情窗口（独立窗口，只读展示） ----
async function openDetail(w: OpsWidget) {
    try {
        await $api.widget.openDesktopWindow(w.id)
    } catch {
        // 错误提示由 invoke 层统一处理
    }
}

// ---- 编辑：跳转编辑页（整页预览 + 批注） ----
function openEditor(w: OpsWidget) {
    opsNav.goEdit(w.id)
}

// ---- 桌面快捷方式：双击直达看板窗口 ----
async function createShortcut(w: OpsWidget) {
    try {
        const msg = await $api.widget.createDesktopShortcut(w.id)
        ElMessage.success(msg || '已在桌面创建快捷方式')
    } catch {
        // 错误提示由 invoke 层统一处理
    }
}

// ---- 桌面固定（悬浮窗口） ----
async function togglePin(w: OpsWidget) {
    const pinning = w.pinned === 0
    try {
        await $api.widget.setPinned(w.id, pinning)
        if (pinning) {
            await $api.widget.openDesktopWindow(w.id)
            ElMessage.success('已固定到桌面')
        } else {
            await $api.widget.closeDesktopWindow(w.id)
            ElMessage.success('已取消固定')
        }
        w.pinned = pinning ? 1 : 0
    } catch {
        // 开窗失败时回滚固定状态
        if (pinning) {
            try {
                await $api.widget.setPinned(w.id, false)
            } catch {
                /* ignore */
            }
        }
    }
}

// ---- 桌面窗口置顶 ----
async function toggleAlwaysOnTop(w: OpsWidget) {
    const on = w.alwaysOnTop === 0
    try {
        await $api.widget.setAlwaysOnTop(w.id, on)
        w.alwaysOnTop = on ? 1 : 0
        ElMessage.success(on ? '窗口已置顶' : '已取消置顶')
    } catch {
        // 错误提示由 invoke 层统一处理
    }
}

// ---- 删除 ----
async function removeBoard(w: OpsWidget) {
    try {
        await ElMessageBox.confirm(`删除看板「${w.name}」？其桌面窗口与快捷方式将一并失效，且不可恢复。`, '删除看板', {
            confirmButtonText: '删除',
            cancelButtonText: '取消',
            type: 'warning',
        })
    } catch {
        return
    }
    try {
        await $api.widget.remove(w.id)
        widgets.value = widgets.value.filter((item) => item.id !== w.id)
        ElMessage.success('看板已删除')
    } catch {
        // 错误提示由 invoke 层统一处理
    }
}

async function load() {
    loading.value = true
    try {
        widgets.value = (await $api.widget.list()) ?? []
    } catch {
        // 查询失败保留上一次列表
    } finally {
        loading.value = false
    }
}

// 智能体创建/修改/删除看板（createBoard/updateBoard/deleteBoard）后事件刷新
let unlisten: UnlistenFn | undefined
onMounted(async () => {
    await load()
    try {
        unlisten = await listen('ops-widget-changed', () => {
            load()
        })
    } catch {
        // 纯浏览器 mock 模式无 Tauri event，忽略
    }
})
onUnmounted(() => {
    unlisten?.()
})
</script>

<template>
    <div class="board-page">
        <PageHeader
            eyebrow="AI BOARD"
            title="看板管理"
            subtitle="对话创建的整页看板，跨会话保存与迭代；可打开独立窗口、固定桌面快捷方式"
        >
            <template #actions>
                <button class="ops-btn-ghost board-btn" :disabled="loading" @click="load">
                    <RefreshCw :size="13" />
                    刷新
                </button>
                <button class="ops-btn-primary board-btn" @click="opsNav.go('chat')">
                    <MessageSquarePlus :size="13" />
                    对话新建看板
                </button>
            </template>
        </PageHeader>

        <!-- 空状态：引导去对话创建 -->
        <div v-if="!loading && !boardList.length" class="board-empty">
            <LayoutGrid :size="40" class="ops-tone-faint" />
            <p class="board-empty-title">还没有看板</p>
            <p class="board-empty-desc">
                去对话里描述你想要的看板，例如「做一个运维总览看板：CPU、内存、最近告警三张卡」，
                创建后会自动出现在这里
            </p>
            <button class="ops-btn-primary board-btn" @click="opsNav.go('chat')">开始对话创建</button>
        </div>

        <!-- 看板网格 -->
        <div v-else class="board-grid">
            <div
                v-for="w in boardList"
                :key="w.id"
                class="board-card"
                :class="{
                    'board-card--pinned': w.pinned === 1,
                    'board-card--dragging': dragId === w.id,
                    'board-card--drag-over': dragOverId === w.id && dragId !== w.id,
                }"
                @dragover="onDragOver(w, $event)"
                @drop.prevent="onDragEnd"
                @dragend="onDragEnd"
            >
                <div
                    class="board-card-head"
                    draggable="true"
                    title="拖动调整顺序"
                    @dragstart="onDragStart(w, $event)"
                >
                    <div class="board-card-meta">
                        <span class="board-card-name" :title="w.name">{{ w.name }}</span>
                        <span v-if="w.pinned === 1" class="board-card-pin-tag">
                            <Pin :size="10" />
                            已固定
                        </span>
                    </div>
                    <div class="board-card-actions">
                        <button class="board-card-btn" title="编辑（整页预览 + 批注）" @click="openEditor(w)">
                            <Edit3 :size="13" />
                        </button>
                        <button class="board-card-btn" title="创建桌面快捷方式" @click="createShortcut(w)">
                            <Link :size="13" />
                        </button>
                        <button
                            v-if="w.pinned === 1"
                            class="board-card-btn"
                            :class="{ 'board-card-btn--active': w.alwaysOnTop === 1 }"
                            :title="w.alwaysOnTop === 1 ? '取消窗口置顶' : '窗口置顶'"
                            @click="toggleAlwaysOnTop(w)"
                        >
                            <ArrowDownToLine v-if="w.alwaysOnTop === 1" :size="13" />
                            <ArrowUpToLine v-else :size="13" />
                        </button>
                        <button class="board-card-btn" title="固定/取消固定桌面窗口" @click="togglePin(w)">
                            <PinOff v-if="w.pinned === 1" :size="13" />
                            <Pin v-else :size="13" />
                        </button>
                        <button class="board-card-btn" title="删除看板" @click="removeBoard(w)">
                            <Trash2 :size="13" />
                        </button>
                    </div>
                </div>
                <p v-if="w.description" class="board-card-desc" :title="w.description">
                    {{ w.description }}
                </p>
                <!-- 缩略预览：点击打开详情窗口（只读） -->
                <button class="board-thumb" title="点击打开看板窗口（只读）" @click="openDetail(w)">
                    <div class="board-thumb-scale">
                        <WidgetFrame :html="w.html" />
                    </div>
                    <span class="board-thumb-mask">
                        <ExternalLink :size="14" />
                        打开窗口
                    </span>
                </button>
            </div>
        </div>
    </div>
</template>

<style scoped lang="scss">
.board-page {
    --board-card-min: 340px;
}

.board-btn {
    height: 32px;
    padding: 0 14px;
    font-size: 12px;
}

.board-empty {
    margin-top: 48px;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    text-align: center;
}

.board-empty-title {
    font-size: 16px;
    font-weight: 600;
    color: var(--app-text);
    margin: 8px 0 0;
}

.board-empty-desc {
    max-width: 440px;
    font-size: 13px;
    color: var(--app-text-secondary);
    margin: 0 0 8px;
}

.board-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(var(--board-card-min), 1fr));
    gap: 16px;
}

.board-card {
    display: flex;
    flex-direction: column;
    border: 1px solid var(--app-border);
    border-radius: var(--app-radius-sm, 10px);
    background: var(--app-bg-muted, transparent);
    overflow: hidden;
}

.board-card--pinned {
    border-color: var(--app-accent);
}

.board-card--dragging {
    opacity: 0.45;
}

.board-card--drag-over {
    border-color: var(--app-accent);
    box-shadow: 0 0 0 2px var(--app-accent) inset;
}

.board-card-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 10px 12px 0;
    cursor: grab;

    &:active {
        cursor: grabbing;
    }
}

.board-card-meta {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
}

.board-card-name {
    font-size: 13px;
    font-weight: 600;
    color: var(--app-text);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
}

.board-card-pin-tag {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    flex-shrink: 0;
    font-size: 10px;
    color: var(--app-accent);
    border: 1px solid var(--app-accent);
    border-radius: 4px;
    padding: 1px 5px;
}

.board-card-actions {
    display: flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
}

.board-card-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: var(--app-text-secondary);
    cursor: pointer;

    &:hover {
        background: var(--app-bg-hover, rgba(128, 128, 128, 0.15));
        color: var(--app-text);
    }
}

.board-card-btn--active {
    color: var(--app-accent);
}

.board-card-desc {
    margin: 4px 12px 0;
    font-size: 11px;
    color: var(--app-text-secondary);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
}

.board-thumb {
    position: relative;
    display: block;
    width: calc(100% - 24px);
    height: 180px;
    margin: 8px 12px 12px;
    padding: 0;
    border: 1px dashed var(--app-border);
    border-radius: 8px;
    overflow: hidden;
    cursor: pointer;
    background: var(--app-bg, #fff);
}

.board-thumb-scale {
    // 缩放 0.5 预览整页效果（组件 iframe 按 2 倍尺寸渲染再缩小）
    position: absolute;
    top: 0;
    left: 0;
    width: 200%;
    height: 200%;
    transform: scale(0.5);
    transform-origin: top left;
    pointer-events: none;
}

.board-thumb-mask {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    display: none;
    align-items: center;
    justify-content: center;
    gap: 6px;
    padding: 6px 0;
    font-size: 12px;
    color: #fff;
    background: rgba(0, 0, 0, 0.45);
}

.board-thumb:hover .board-thumb-mask {
    display: flex;
}
</style>
