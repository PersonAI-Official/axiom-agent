<script setup lang="ts">
/**
 * 看板组件渲染容器
 *
 * 将组件自包含 HTML 挂载到沙箱 iframe（widgetBridge 注入数据桥 SDK），
 * html 变化时重建 iframe（对话迭代 updateWidget 后即时刷新）。
 * 批注选择模式：selectMode 置真后组件内点选元素，经 selected 事件上报宿主。
 */
import { onMounted, onUnmounted, ref, watch } from 'vue'
import { mountWidget, type WidgetHandle, type WidgetSelection } from '@/utils/widgetBridge'

const props = defineProps<{
    /** 组件自包含 HTML（内联 CSS/JS） */
    html: string
    /** 进入批注选择模式（组件内 hover 高亮、点选元素） */
    selectMode?: boolean
}>()

const emit = defineEmits<{
    /** 用户在组件内点选了一个元素（选择模式下） */
    (e: 'selected', selection: WidgetSelection): void
}>()

const container = ref<HTMLElement | null>(null)
let handle: WidgetHandle | null = null

function remount() {
    handle?.destroy()
    handle = null
    if (container.value) {
        handle = mountWidget(container.value, props.html, {
            onSelect: (selection) => emit('selected', selection),
        })
    }
}

onMounted(remount)
watch(() => props.html, remount)
watch(
    () => props.selectMode,
    (enabled) => {
        handle?.setSelectMode(enabled === true)
    }
)
onUnmounted(() => {
    handle?.destroy()
    handle = null
})
</script>

<template>
    <div ref="container" class="widget-frame" :class="{ 'widget-frame--selecting': selectMode }" />
</template>

<style scoped lang="scss">
.widget-frame {
    width: 100%;
    height: 100%;
    overflow: hidden;

    &--selecting {
        cursor: crosshair;
    }
}
</style>
