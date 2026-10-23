<script setup lang="ts">
// 流式 Markdown 渲染：x-markdown-vue + 打字机增量层（移植自 person-ai-rust MarkdownContent）
import { computed, onActivated, onBeforeUnmount, onDeactivated, ref, watch } from 'vue'
import { MarkdownRenderer } from 'x-markdown-vue'
import { skinState } from '@/utils/skinEngine'
import MermaidBlock from './MermaidBlock.vue'
import 'x-markdown-vue/style'
import 'katex/dist/katex.min.css'

/**
 * mermaid 代码块走自研渲染器（Codex ELK 布局 + 主题适配 + 流式/错误兜底），
 * 其余语言仍由 x-markdown-vue 处理。别名兼容智能体偶尔输出的大小写/简写围栏。
 */
const codeXRender = {
    mermaid: MermaidBlock,
    Mermaid: MermaidBlock,
    mmd: MermaidBlock
}

const props = defineProps<{
    markdown: string
    animate?: boolean
    streamChunkSize?: number
    streamIntervalMs?: number
}>()

const sourceMarkdown = ref('')
const renderedMarkdown = ref('')
const isStreaming = ref(false)

const chunkSize = computed(() => {
    const value = Number(props.streamChunkSize)
    if (!Number.isFinite(value) || value <= 0) return 12
    return Math.floor(value)
})

const intervalMs = computed(() => {
    const value = Number(props.streamIntervalMs)
    if (!Number.isFinite(value) || value <= 0) return 60
    return Math.floor(value)
})

let cursor = 0
let timer: number | undefined
let lastSourceMarkdown = ''
// keep-alive 失活期间为 false：暂停打字机定时器，避免对已卸载/失活子树持续触发重渲染
let isActive = true

const stopStreaming = () => {
    if (timer != null) {
        window.clearInterval(timer)
        timer = undefined
    }
    isStreaming.value = false
}

const resetStreaming = () => {
    stopStreaming()
    cursor = 0
    renderedMarkdown.value = ''
}

const appendNextChunk = () => {
    if (cursor >= sourceMarkdown.value.length) {
        stopStreaming()
        return
    }
    const nextCursor = Math.min(cursor + chunkSize.value, sourceMarkdown.value.length)
    renderedMarkdown.value += sourceMarkdown.value.slice(cursor, nextCursor)
    cursor = nextCursor
    if (cursor >= sourceMarkdown.value.length) {
        stopStreaming()
    }
}

const startStreaming = () => {
    if (isStreaming.value || !isActive) return
    if (cursor >= sourceMarkdown.value.length) resetStreaming()
    isStreaming.value = true
    timer = window.setInterval(appendNextChunk, intervalMs.value)
}

const applyStaticMarkdown = (value: string) => {
    stopStreaming()
    sourceMarkdown.value = value
    lastSourceMarkdown = value
    renderedMarkdown.value = value
    cursor = value.length
}

const syncAnimatedMarkdown = (next: string) => {
    const normalized = next || ''
    const previous = lastSourceMarkdown
    const isAppendOnlyUpdate = normalized.startsWith(previous) && cursor <= previous.length

    sourceMarkdown.value = normalized
    lastSourceMarkdown = normalized

    if (!normalized) {
        resetStreaming()
        return
    }
    if (!isAppendOnlyUpdate) {
        // 非追加更新（如全量快照替换）：直接展示完整内容，避免重置动画导致闪烁
        stopStreaming()
        renderedMarkdown.value = normalized
        cursor = normalized.length
        return
    }
    if (cursor >= sourceMarkdown.value.length) {
        renderedMarkdown.value = sourceMarkdown.value
        stopStreaming()
        return
    }
    startStreaming()
}

watch(
    () => props.markdown,
    (next) => {
        if (!props.animate) {
            applyStaticMarkdown(next || '')
            return
        }
        syncAnimatedMarkdown(next || '')
    },
    { immediate: true }
)

watch(
    () => props.animate,
    (next) => {
        if (!next) {
            applyStaticMarkdown(sourceMarkdown.value)
            return
        }
        syncAnimatedMarkdown(sourceMarkdown.value)
    }
)

onDeactivated(() => {
    // 页面被 keep-alive 缓存（如切走聊天页）：挂起定时器，cursor 保留，激活后续播
    isActive = false
    stopStreaming()
})

onActivated(() => {
    isActive = true
    if (props.animate && cursor < sourceMarkdown.value.length) {
        startStreaming()
    }
})

onBeforeUnmount(() => {
    stopStreaming()
})
</script>

<template>
  <div class="markdown-content" :class="{ 'is-dark': skinState.isDark }">
    <MarkdownRenderer
      class="markdown-body"
      :markdown="animate ? renderedMarkdown : (markdown || '')"
      :allow-html="false"
      :enable-latex="true"
      :sanitize="true"
      :enable-breaks="true"
      :enable-animate="Boolean(animate)"
      :show-code-block-header="true"
      :enable-shiki="true"
      :is-dark="skinState.isDark"
      :shiki-theme="['github-light-default', 'github-dark-default']"
      :code-x-render="codeXRender"
      :enable-mermaid="true"
    />
  </div>
</template>

<style scoped lang="scss">
.markdown-content {
  // 高亮主题需要与不透明代码底色配对，避免皮肤底图或气泡颜色削弱语法对比度。
  --md-code-bg: #ffffff;
  color-scheme: light;
  width: 100%;
  font-size: 13px;
  line-height: 1.6;

  &.is-dark {
    --md-code-bg: #0d1117;
    color-scheme: dark;
  }

  :deep(.markdown-body) {
    background: transparent;
    color: inherit;
    font-size: inherit;

    pre,
    code {
      font-family: var(--app-code-font-family);
    }

    > :first-child {
      margin-top: 0;
    }

    > :last-child {
      margin-bottom: 0;
    }
  }
}
</style>
