<script setup lang="ts">
/**
 * 看板工具卡片（createBoard / updateBoard 专用）
 *
 * 生成/修改看板时在消息流中实时预览渲染效果，并展示保存结果；
 * 避免 HTML 参数原文刷屏（通用工具卡会展示完整参数 JSON）。
 */
import { computed } from 'vue'
import { LayoutGrid } from 'lucide-vue-next'
import WidgetFrame from './WidgetFrame.vue'
import { useOpsNavStore } from '../stores/nav'
import type { ToolCallInfo } from '../types'

const props = defineProps<{
    tool: ToolCallInfo
}>()

const opsNav = useOpsNavStore()

const isUpdate = computed(() => props.tool.name === 'updateBoard')
const widgetName = computed(() => String((props.tool.args as Record<string, unknown>)?.name ?? ''))
const widgetId = computed(() => String((props.tool.args as Record<string, unknown>)?.id ?? ''))
const widgetDesc = computed(
    () => String((props.tool.args as Record<string, unknown>)?.description ?? '')
)
/** 待预览的看板 HTML（createBoard/updateBoard 的 args.html；END 前流式期间可能不完整） */
const widgetHtml = computed(
    () => String((props.tool.args as Record<string, unknown>)?.html ?? '')
)
const statusLabel = computed(
    () =>
        ({
            running: '生成中',
            success: isUpdate.value ? '已更新' : '已保存',
            failed: '失败',
            detached_running: '后台运行',
        })[props.tool.status] ?? props.tool.status
)
</script>

<template>
    <div class="widget-tool-card" :class="`widget-tool-card--${tool.status}`">
        <div class="wtc-head">
            <LayoutGrid :size="13" class="wtc-icon" />
            <span class="wtc-title">{{ isUpdate ? '修改看板' : '创建看板' }}</span>
            <span v-if="widgetName" class="wtc-name">{{ widgetName }}</span>
            <span v-if="widgetId" class="wtc-id">#{{ widgetId.slice(0, 8) }}</span>
            <span class="wtc-status" :class="`wtc-status--${tool.status}`">{{ statusLabel }}</span>
        </div>
        <p v-if="widgetDesc && !isUpdate" class="wtc-desc">{{ widgetDesc }}</p>
        <div v-if="widgetHtml" class="wtc-preview">
            <WidgetFrame :html="widgetHtml" />
        </div>
        <div v-if="tool.status === 'success'" class="wtc-foot">
            <button class="wtc-btn" @click="opsNav.go('board')">去看板查看</button>
        </div>
        <p v-else-if="tool.status === 'failed' && tool.result" class="wtc-error">{{ tool.result }}</p>
    </div>
</template>

<style scoped lang="scss">
.widget-tool-card {
    border: 1px solid var(--app-border);
    border-radius: 10px;
    padding: 10px 12px;
    display: flex;
    flex-direction: column;
    gap: 8px;
    background: var(--app-bg-muted, transparent);
}

.wtc-head {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
}

.wtc-icon {
    color: var(--app-accent);
    flex-shrink: 0;
}

.wtc-title {
    font-size: 12px;
    font-weight: 600;
    color: var(--app-text);
    flex-shrink: 0;
}

.wtc-name {
    font-size: 12px;
    color: var(--app-text);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
}

.wtc-id {
    font-size: 10px;
    color: var(--app-text-secondary);
    flex-shrink: 0;
}

.wtc-status {
    margin-left: auto;
    flex-shrink: 0;
    font-size: 10px;
    padding: 1px 6px;
    border-radius: 4px;
    border: 1px solid var(--app-border);
    color: var(--app-text-secondary);

    &--running {
        color: var(--app-info);
        border-color: var(--app-info);
    }

    &--success {
        color: var(--app-success);
        border-color: var(--app-success);
    }

    &--failed {
        color: var(--app-danger);
        border-color: var(--app-danger);
    }
}

.wtc-desc {
    margin: 0;
    font-size: 11px;
    color: var(--app-text-secondary);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
}

.wtc-preview {
    height: 180px;
    border: 1px dashed var(--app-border);
    border-radius: 8px;
    overflow: hidden;
}

.wtc-foot {
    display: flex;
    justify-content: flex-end;
}

.wtc-btn {
    border: 1px solid var(--app-accent);
    background: transparent;
    color: var(--app-accent);
    font-size: 11px;
    border-radius: 6px;
    padding: 3px 10px;
    cursor: pointer;

    &:hover {
        opacity: 0.85;
    }
}

.wtc-error {
    margin: 0;
    font-size: 11px;
    color: var(--app-danger);
    word-break: break-all;
}
</style>
