<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { useRoute } from 'vue-router'
import { ElMessage } from 'element-plus'
import { ArrowLeft, MessageSquareQuote, RefreshCw } from 'lucide-vue-next'
import WidgetFrame from '../components/WidgetFrame.vue'
import { useOpsNavStore } from '../stores/nav'
import { runWidgetAnnotate, type WidgetAnnotatePayload } from '../composables/useWidgetAnnotate'
import type { WidgetSelection } from '@/utils/widgetBridge'
import apiList from '@/api/apiList'
import type widgetApi from '@/api/moudels/widget'
import type { OpsWidget } from '@/api/moudels/widget'

const $api = apiList as { widget: typeof widgetApi }
const opsNav = useOpsNavStore()
const route = useRoute()

const boardId = computed(() => String(route.query.id ?? ''))
const board = ref<OpsWidget | null>(null)
const loading = ref(false)
/** 批注选择模式开关 */
const selecting = ref(false)

async function load() {
    if (!boardId.value) return
    loading.value = true
    try {
        board.value = await $api.widget.get(boardId.value)
    } catch {
        // 错误提示由 invoke 层统一处理
    } finally {
        loading.value = false
    }
}

// ---- 批注：进入选择模式 → 点选元素 → 组装上下文跳对话（对话改完事件回来刷新） ----
async function toggleSelectMode() {
    if (!board.value) return
    selecting.value = !selecting.value
}

async function onSelected(selection: WidgetSelection) {
    selecting.value = false
    if (!board.value) return
    const payload: WidgetAnnotatePayload = {
        widgetId: board.value.id,
        widgetName: board.value.name,
        selection,
    }
    await runWidgetAnnotate(payload)
}

// 对话改完（updateBoard）后事件刷新预览
let unlisten: UnlistenFn | undefined
onMounted(async () => {
    await load()
    try {
        unlisten = await listen('ops-widget-changed', () => {
            if (!selecting.value) load()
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
    <div class="board-edit">
        <div class="board-edit-head">
            <button class="ops-btn-ghost board-edit-back" @click="opsNav.go('board')">
                <ArrowLeft :size="13" />
                返回
            </button>
            <div class="board-edit-title">
                <span class="board-edit-name">{{ board?.name || '看板编辑' }}</span>
                <span class="ops-mono-tag board-edit-tag">编辑模式 · 批注后到对话中生效</span>
            </div>
            <div class="board-edit-actions">
                <button class="ops-btn-ghost board-edit-btn" :disabled="loading" @click="load">
                    <RefreshCw :size="13" />
                    刷新
                </button>
                <button
                    class="ops-btn-primary board-edit-btn"
                    :class="{ 'board-edit-btn--active': selecting }"
                    :disabled="!board"
                    @click="toggleSelectMode"
                >
                    <MessageSquareQuote :size="13" />
                    {{ selecting ? '点选要调整的区域…' : '批注' }}
                </button>
            </div>
        </div>

        <div v-if="!loading && !board" class="board-edit-empty">看板不存在或已被删除</div>

        <div v-else class="board-edit-body">
            <WidgetFrame
                v-if="board"
                :html="board.html"
                :select-mode="selecting"
                @selected="onSelected"
            />
        </div>
    </div>
</template>

<style scoped lang="scss">
.board-edit {
    height: 100%;
    display: flex;
    flex-direction: column;
    gap: 12px;
}

.board-edit-head {
    display: flex;
    align-items: center;
    gap: 12px;
}

.board-edit-back {
    height: 30px;
    padding: 0 12px;
    font-size: 12px;
    flex-shrink: 0;
}

.board-edit-title {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    flex: 1;
}

.board-edit-name {
    font-size: 15px;
    font-weight: 600;
    color: var(--app-text);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
}

.board-edit-tag {
    flex-shrink: 0;
    font-size: 10px;
}

.board-edit-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-shrink: 0;
}

.board-edit-btn {
    height: 30px;
    padding: 0 12px;
    font-size: 12px;
}

.board-edit-btn--active {
    outline: 2px solid var(--app-accent);
}

.board-edit-body {
    flex: 1;
    min-height: 0;
    border: 1px solid var(--app-border);
    border-radius: var(--app-radius-sm, 10px);
    overflow: hidden;
    background: var(--app-bg, #fff);
}

.board-edit-empty {
    flex: 1;
    display: flex;
    align-items: center;
    justify-content: center;
    color: var(--app-text-secondary);
    font-size: 13px;
}
</style>
