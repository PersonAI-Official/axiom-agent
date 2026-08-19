<script setup lang="ts">
import { ref, computed, watch } from 'vue'
import {
    Bot,
    Brain,
    Loader2,
    ChevronRight,
    ChevronDown,
    Wrench,
    CheckCircle2,
    XCircle,
    Copy,
    Check,
    UserRound,
    AlertTriangle,
} from 'lucide-vue-next'
import MarkdownContent from './MarkdownContent.vue'
import { formatTime, type OpsTone } from '../meta'
import type { SubAgentExecution, ToolCallStatus } from '../types'

const props = defineProps<{
  execution: SubAgentExecution
}>()

// ---- 卡片展开/折叠：运行中默认展开，结束/出错后自动折叠，用户可手动切换 ----
const expanded = ref(!!props.execution.running)
watch(
    () => props.execution.running,
    (running) => {
        expanded.value = !!running
    }
)
function toggleExpanded() {
    expanded.value = !expanded.value
}

/** 折叠时摘要：最后回答前 60 字 > 最后工具名/结果 > 思考占位 */
const summary = computed(() => {
    const content = props.execution.content.replace(/\s+/g, ' ').trim()
    if (content) return content.length > 60 ? `${content.slice(0, 60)}…` : content
    const tools = props.execution.toolCalls
    if (tools.length) {
        const last = tools[tools.length - 1]
        if (last.status === 'running') return `正在执行 ${last.name}…`
        const result = (last.result ?? '').replace(/\s+/g, ' ').trim()
        return `${last.name} → ${result ? result.slice(0, 40) : '完成'}`
    }
    return '正在思考…'
})

// ---- 工具状态元数据（与 ChatMessage.vue 一致） ----
const toolStatusMeta: Record<ToolCallStatus, { label: string; tone: OpsTone }> = {
    running: { label: '执行中', tone: 'info' },
    success: { label: '成功', tone: 'ok' },
    failed: { label: '失败', tone: 'danger' },
    detached_running: { label: '后台运行', tone: 'warn' },
}

/** 卡片整体状态：错误 > 挂起等待 > 运行中 > 已完成 */
const cardStatus = computed(() => {
    if (props.execution.error) return { label: '执行失败', tone: 'danger' as OpsTone }
    if (props.execution.suspended) return { label: '等待确认', tone: 'warn' as OpsTone }
    if (props.execution.running) return { label: '执行中', tone: 'info' as OpsTone }
    return { label: '已完成', tone: 'ok' as OpsTone }
})

// ---- 思考过程（展示区 1：思考） ----
const reasoningExpanded = ref(false)
const showReasoning = computed(() => !!props.execution.reasoning)
const reasoningOpen = computed(
    () => !!props.execution.reasoningStreaming || reasoningExpanded.value
)
function toggleReasoning() {
    if (props.execution.reasoningStreaming) return
    reasoningExpanded.value = !reasoningExpanded.value
}

// ---- 工具执行（展示区 2：执行；区 3：执行结果） ----
const expandedTools = ref<number[]>([])
function toggleTool(idx: number) {
    const tool = props.execution.toolCalls[idx]
    if (tool?.status === 'running') return
    const i = expandedTools.value.indexOf(idx)
    if (i >= 0) expandedTools.value.splice(i, 1)
    else expandedTools.value.push(idx)
}
function isToolExpanded(idx: number) {
    const tool = props.execution.toolCalls[idx]
    if (tool?.status === 'running') return true
    return expandedTools.value.includes(idx)
}

const copiedTool = ref<number>(-1)
async function copyToolResult(idx: number, text: string) {
    if (!text) return
    try {
        await navigator.clipboard.writeText(text)
        copiedTool.value = idx
        setTimeout(() => (copiedTool.value = -1), 1500)
    } catch {
    /* ignore */
    }
}
</script>

<template>
  <div class="sub-card" :class="`sub-card--${cardStatus.tone}`">
    <!-- 卡片头部：子智能体名称 + 运行状态（点击展开/折叠） -->
    <button class="sub-head" type="button" @click="toggleExpanded">
      <div class="sub-head-left">
        <component
          :is="expanded ? ChevronDown : ChevronRight"
          :size="12"
          class="ops-text-tertiary sub-head-chev"
        />
        <Bot :size="13" class="ops-tone-accent sub-head-icon" />
        <span class="ops-mono sub-name">{{ execution.subAgentName }}</span>
        <span class="ops-mono-tag ops-text-faint">{{ formatTime(execution.ts) }}</span>
      </div>
      <div class="sub-status">
        <Loader2
          v-if="execution.running && !execution.suspended"
          :size="11"
          class="ops-animate-spin ops-tone-info"
        />
        <span
          v-else-if="execution.suspended"
          class="ops-dot ops-dot--warn ops-animate-breathe"
        />
        <component
          v-else-if="execution.error"
          :is="XCircle"
          :size="11"
          class="ops-tone-danger"
        />
        <component v-else :is="CheckCircle2" :size="11" class="ops-tone-ok" />
        <span class="ops-mono-tag" :class="`ops-tone-${cardStatus.tone}`">
          {{ cardStatus.label }}
        </span>
      </div>
    </button>

    <!-- 折叠时的摘要 -->
    <div v-if="!expanded" class="sub-summary">{{ summary }}</div>

    <template v-if="expanded">
    <!-- 任务输入（RUN_STARTED.input.question） -->
    <div v-if="execution.question" class="sub-question">
      <UserRound :size="11" class="ops-tone-info" />
      <span>{{ execution.question }}</span>
    </div>

    <!-- 区 1：思考（REASONING_* 聚合，可折叠） -->
    <div
      v-if="showReasoning"
      class="sub-reasoning"
      :class="{ 'sub-reasoning--streaming': execution.reasoningStreaming }"
    >
      <button class="sub-reasoning-head" type="button" @click="toggleReasoning">
        <component
          :is="reasoningOpen ? ChevronDown : ChevronRight"
          :size="12"
          class="ops-text-tertiary"
        />
        <Brain :size="12" class="ops-tone-info" />
        <span class="ops-mono-tag sub-reasoning-label">思考</span>
        <Loader2
          v-if="execution.reasoningStreaming"
          :size="11"
          class="ops-animate-spin ops-tone-info"
        />
      </button>
      <div v-if="reasoningOpen" class="sub-reasoning-body">
        <MarkdownContent
          :markdown="execution.reasoning"
          :animate="!!execution.reasoningStreaming"
        />
      </div>
    </div>

    <!-- 区 2+3：工具执行与执行结果（TOOL_CALL_* 聚合） -->
    <div v-if="execution.toolCalls.length" class="sub-tools">
      <!-- key 追加序号后缀：回放/重发可能出现重复 toolCallId，避免重复 key 触发 Vue 卸载崩溃 -->
      <div
        v-for="(tool, idx) in execution.toolCalls"
        :key="`${tool.id}#${idx}`"
        class="sub-tool"
        :class="`sub-tool--${tool.status}`"
      >
        <button class="sub-tool-head" type="button" @click="toggleTool(idx)">
          <component
            :is="isToolExpanded(idx) ? ChevronDown : ChevronRight"
            :size="12"
            class="ops-text-tertiary"
          />
          <Wrench :size="12" class="ops-tone-accent" />
          <span class="ops-mono sub-tool-name">{{ tool.name }}</span>
          <span
            class="ops-dot"
            :class="[
              `ops-dot--${toolStatusMeta[tool.status].tone}`,
              { 'ops-animate-breathe': tool.status === 'running' },
            ]"
          />
          <span class="ops-mono-tag" :class="`ops-tone-${toolStatusMeta[tool.status].tone}`">
            {{ toolStatusMeta[tool.status].label }}
          </span>
        </button>
        <div v-if="isToolExpanded(idx)" class="sub-tool-body">
          <!-- 执行参数 -->
          <div v-if="tool.argsText" class="sub-tool-section">
            <div class="ops-mono-tag ops-text-faint sub-tool-label">执行参数</div>
            <pre class="ops-mono sub-tool-pre sub-tool-pre--args">{{ tool.argsText }}</pre>
          </div>
          <!-- 执行结果 -->
          <div v-if="tool.result" class="sub-tool-section">
            <div class="sub-tool-section-head">
              <span class="ops-mono-tag ops-text-faint sub-tool-label">执行结果</span>
              <button
                class="sub-copy-btn"
                type="button"
                @click="copyToolResult(idx, tool.result ?? '')"
              >
                <component :is="copiedTool === idx ? Check : Copy" :size="11" />
                {{ copiedTool === idx ? '已复制' : '复制' }}
              </button>
            </div>
            <pre class="ops-mono sub-tool-pre">{{ tool.result }}</pre>
          </div>
          <!-- 流式输出（END 之前展示） -->
          <div v-if="!tool.result && tool.stream" class="sub-tool-section">
            <div class="ops-mono-tag ops-text-faint sub-tool-label">输出</div>
            <pre class="ops-mono sub-tool-pre sub-tool-stream">{{ tool.stream }}</pre>
          </div>
          <div
            v-if="tool.status === 'running' && !tool.stream && !tool.result"
            class="sub-tool-running"
          >
            <Loader2 :size="12" class="ops-animate-spin" />
            正在执行…
          </div>
        </div>
      </div>
    </div>

    <!-- 区 4：最终回答（TEXT_MESSAGE_* 聚合） -->
    <div
      v-if="execution.content"
      class="sub-answer"
      :class="{ 'sub-answer--streaming': execution.streaming }"
    >
      <MarkdownContent :markdown="execution.content" :animate="!!execution.streaming" />
    </div>

    <!-- 执行失败信息 -->
    <div v-if="execution.error" class="sub-error">
      <AlertTriangle :size="12" class="ops-tone-danger" />
      <span class="ops-mono">{{ execution.error }}</span>
    </div>

    <!-- 等待首个事件（仅有头部的运行占位） -->
    <div
      v-if="execution.running && !execution.reasoning && !execution.toolCalls.length && !execution.content"
      class="sub-waiting"
    >
      <Loader2 :size="12" class="ops-animate-spin" />
      正在思考并执行…
    </div>

    <!-- 下级子智能体卡片（多级委派，递归渲染） -->
    <div v-if="execution.children.length" class="sub-children">
      <!-- key 追加序号后缀：回放/重发可能出现重复 invocationId，避免重复 key 触发 Vue 卸载崩溃 -->
      <SubAgentCard v-for="(child, ci) in execution.children" :key="`${child.invocationId}#${ci}`" :execution="child" />
    </div>
    </template>
  </div>
</template>

<script lang="ts">
// 递归组件自引用声明（与 ChatMessage.vue 无冲突，独立组件）
export default {
    name: 'SubAgentCard',
}
</script>

<style scoped lang="scss">
.sub-card {
  overflow: hidden;
  border-radius: var(--app-radius-sm);
  border: 1px solid var(--app-line-dark);
  border-left: 3px solid var(--app-text-tertiary);
  background: var(--app-white);

  &--info {
    border-left-color: var(--app-info);
  }

  &--ok {
    border-left-color: var(--app-success, var(--app-accent));
  }

  &--warn {
    border-left-color: var(--app-warning);
  }

  &--danger {
    border-left-color: var(--app-danger);
  }
}

.sub-head {
  display: flex;
  width: 100%;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  border: none;
  border-bottom: 1px solid var(--app-line);
  background: var(--app-bg-muted);
  padding: 7px 12px;
  text-align: left;
  cursor: pointer;
  transition: background 0.2s;

  &:hover {
    background: var(--app-bg-hover);
  }
}

.sub-head-chev {
  flex-shrink: 0;
}

.sub-summary {
  padding: 6px 12px;
  font-size: 12px;
  color: var(--app-text-tertiary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.sub-head-left {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
}

.sub-head-icon {
  flex-shrink: 0;
}

.sub-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 12px;
  font-weight: 600;
  color: var(--app-accent);
}

.sub-status {
  display: flex;
  align-items: center;
  gap: 5px;
  flex-shrink: 0;
  font-size: 12px;
}

.sub-question {
  display: flex;
  align-items: flex-start;
  gap: 6px;
  padding: 8px 12px;
  font-size: 12px;
  line-height: 1.6;
  color: var(--app-text-secondary);
}

.sub-reasoning {
  margin: 0 8px 8px;
  overflow: hidden;
  border-radius: var(--app-radius-xs);
  border: 1px solid var(--app-line-dark);
  border-left: 3px solid rgba(var(--app-info-rgb), 0.55);
  background: rgba(var(--app-info-rgb), 0.04);

  &--streaming {
    border-left-color: var(--app-info);
  }
}

.sub-reasoning-head {
  display: flex;
  width: 100%;
  align-items: center;
  gap: 6px;
  border: none;
  background: transparent;
  padding: 6px 10px;
  text-align: left;
  cursor: pointer;
  transition: background 0.2s;

  &:hover {
    background: var(--app-bg-hover);
  }
}

.sub-reasoning-label {
  flex: 1;
  font-size: 12px;
  font-weight: 600;
  color: var(--app-info);
}

.sub-reasoning-body {
  border-top: 1px solid var(--app-line);
  padding: 6px 10px 8px;
  font-size: 13px;
  line-height: 1.6;
  color: var(--app-text-tertiary);
}

.sub-tools {
  margin: 0 8px 8px;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.sub-tool {
  overflow: hidden;
  border-radius: var(--app-radius-xs);
  border: 1px solid var(--app-line-dark);
  border-left: 3px solid var(--app-text-tertiary);
  background: var(--app-bg-muted);

  &--running {
    border-left-color: var(--app-accent);
  }

  &--success {
    border-left-color: var(--app-success, var(--app-accent));
  }

  &--failed {
    border-left-color: var(--app-danger);
  }
}

.sub-tool-head {
  display: flex;
  width: 100%;
  align-items: center;
  gap: 6px;
  border: none;
  background: var(--app-bg-muted);
  padding: 6px 10px;
  text-align: left;
  cursor: pointer;
  transition: background 0.2s;

  &:hover {
    background: var(--app-bg-hover);
  }
}

.sub-tool-name {
  flex: 1;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 12px;
  font-weight: 600;
  color: var(--app-accent);
}

.sub-tool-body {
  border-top: 1px solid var(--app-line);
  padding: 8px 10px;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.sub-tool-section {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.sub-tool-section-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.sub-tool-label {
  font-size: 12px;
}

.sub-tool-pre {
  overflow-x: auto;
  margin: 0;
  border-radius: var(--app-radius-xs);
  background: var(--app-white);
  border: 1px solid var(--app-line-dark);
  padding: 6px 8px;
  font-size: 12px;
  line-height: 1.55;
  color: var(--app-text-soft);
  white-space: pre-wrap;
  word-break: break-all;

  &--args {
    color: var(--app-text-secondary);
  }
}

.sub-tool-stream {
  color: var(--app-text-tertiary);
}

.sub-tool-running {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  color: var(--app-text-tertiary);
}

.sub-copy-btn {
  display: flex;
  align-items: center;
  gap: 4px;
  border: none;
  border-radius: var(--app-radius-xs);
  background: transparent;
  padding: 2px 6px;
  font-family: var(--app-code-font-family);
  font-size: 12px;
  color: var(--app-text-secondary);
  cursor: pointer;

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-text);
  }
}

.sub-answer {
  margin: 0 8px 8px;
  border-radius: var(--app-radius-xs);
  border: 1px solid var(--app-line-dark);
  border-left: 3px solid rgba(var(--app-accent-rgb), 0.55);
  background: rgba(var(--app-accent-rgb), 0.04);
  padding: 8px 12px;
  font-size: 13px;
  line-height: 1.6;
  color: var(--app-text-soft);

  &--streaming {
    border-left-color: var(--app-accent);
  }
}

.sub-error {
  margin: 0 8px 8px;
  display: flex;
  align-items: flex-start;
  gap: 6px;
  border-radius: var(--app-radius-xs);
  border: 1px solid rgba(var(--app-danger-rgb), 0.35);
  background: rgba(var(--app-danger-rgb), 0.06);
  padding: 6px 10px;
  font-size: 12px;
  color: var(--app-danger);
}

.sub-waiting {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 0 12px 10px;
  font-size: 12px;
  color: var(--app-text-tertiary);
}

.sub-children {
  display: flex;
  flex-direction: column;
  gap: 8px;
  margin: 0 8px 8px;
  padding-left: 12px;
  border-left: 1px dashed var(--app-line-dark);
}
</style>