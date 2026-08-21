<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted, nextTick, watch } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { Pause, Play, Trash2, ArrowDownToLine } from 'lucide-vue-next'
import PageHeader from '../components/PageHeader.vue'
import Modal from '../components/Modal.vue'
import { isMock } from '@/mock'

interface LogLine {
    id: number
    /** 采集时间（HH:MM:SS.mmm） */
    ts: string
    /** 告警等级：INFO / WARN / ERROR */
    level: string
    /** 来源模块：指标采集 / 数据源采集 / 危险扫描 */
    source: string
    /** 采集名称（服务器名 / 数据源名 / 扫描任务或目标） */
    name: string
    /** 采集方式（定时任务 / SSH 命令 / SQL 查询 / SQL 巡检） */
    method: string
    /** 采集结果 */
    result: string
}

type SourceFilter = 'all' | '指标采集' | '数据源采集' | '危险扫描'
type LevelFilter = 'all' | 'INFO' | 'WARN' | 'ERROR'

const MAX_LINES = 2000

const lines = ref<LogLine[]>([])
/** 暂停期间缓存的日志，恢复时一次性补齐 */
const pendingLines: LogLine[] = []
const paused = ref(false)
const autoScroll = ref(true)
const sourceFilter = ref<SourceFilter>('all')
const levelFilter = ref<LevelFilter>('all')
const termBody = ref<HTMLElement | null>(null)
/** 点击查看详情的日志行 */
const detailLine = ref<LogLine | null>(null)

let nextId = 0
let unlisten: UnlistenFn | undefined

const sourceOptions: { key: SourceFilter; label: string }[] = [
    { key: 'all', label: '全部来源' },
    { key: '指标采集', label: '指标采集' },
    { key: '数据源采集', label: '数据源采集' },
    { key: '危险扫描', label: '危险扫描' },
]
const levelOptions: { key: LevelFilter; label: string }[] = [
    { key: 'all', label: '全部级别' },
    { key: 'INFO', label: '提示' },
    { key: 'WARN', label: '警告' },
    { key: 'ERROR', label: '严重' },
]

const levelLabel: Record<string, string> = {
    INFO: '提示',
    WARN: '警告',
    ERROR: '严重',
}

const filteredLines = computed(() =>
    lines.value.filter((l) => {
        if (sourceFilter.value !== 'all' && l.source !== sourceFilter.value) return false
        if (levelFilter.value !== 'all' && l.level !== levelFilter.value) return false
        return true
    })
)

function appendLine(line: LogLine) {
    if (paused.value) {
        pendingLines.push(line)
        return
    }
    lines.value = [...lines.value, line]
    if (lines.value.length > MAX_LINES) {
        lines.value = lines.value.slice(-MAX_LINES)
    }
}

function togglePause() {
    paused.value = !paused.value
    if (!paused.value && pendingLines.length) {
        lines.value = [...lines.value, ...pendingLines].slice(-MAX_LINES)
        pendingLines.length = 0
    }
}

function clearLines() {
    lines.value = []
    pendingLines.length = 0
}

// 新日志到达后滚到底部（仅当开启自动滚动）
watch(lines, async () => {
    if (!autoScroll.value) return
    await nextTick()
    const el = termBody.value
    if (el) el.scrollTop = el.scrollHeight
})

// 用户手动上翻时关闭自动滚动，滚回底部时恢复
function onBodyScroll() {
    const el = termBody.value
    if (!el) return
    autoScroll.value = el.scrollHeight - el.scrollTop - el.clientHeight < 24
}

function sourceClass(source: string) {
    if (source === '指标采集') return 'log-source--metric'
    if (source === '数据源采集') return 'log-source--db'
    return 'log-source--scan'
}

onMounted(async () => {
    if (isMock) {
        // mock 模式无后端事件，输出演示数据便于预览样式
        const demo: Array<Omit<LogLine, 'id'>> = [
            { ts: '07:40:01.012', level: 'INFO', source: '指标采集', name: '服务器指标采集器', method: '定时任务', result: '已启动' },
            { ts: '07:40:05.331', level: 'INFO', source: '指标采集', name: 'prod-web-01', method: 'echo \'@@CPU@@\'; top -bn1 | grep \'Cpu(s)\'; echo \'@@MEM@@\'; free -m; echo \'@@DISK@@\'; df -h / …', result: 'CPU 12.3% · 内存 45.6% · 磁盘 67.2% · 网络入 820KB/s · 网络出 340KB/s · 连接数 231 · 线程数 1084' },
            { ts: '07:40:05.892', level: 'INFO', source: '数据源采集', name: 'prod-mysql-01', method: 'SHOW GLOBAL STATUS\nSHOW GLOBAL VARIABLES\nSELECT SUM(CASE WHEN COMMAND = \'Sleep\' THEN 1 ELSE 0 END) AS sleep_conns FROM information_schema.processlist', result: 'qps=128 · tps=36 · connections=45 · slow_queries=2 · latency_ms=3.2' },
            { ts: '07:40:10.802', level: 'WARN', source: '数据源采集', name: 'prod-redis-01', method: 'INFO all\nCLIENT LIST\nSLOWLOG LEN', result: '采样失败：连接超时' },
            { ts: '07:40:15.107', level: 'INFO', source: '危险扫描', name: '中级危险扫描', method: '定时任务', result: '开始扫描：12 条规则 × 3 个目标' },
            { ts: '07:40:16.543', level: 'WARN', source: '危险扫描', name: '存在多次失败登录', method: 'lastb -n 20 | wc -l', result: '命中：18' },
            { ts: '07:40:16.601', level: 'INFO', source: '危险扫描', name: '临时目录存在 SUID 文件', method: 'find /tmp -perm -4000 -type f 2>/dev/null', result: '未命中，目标正常' },
            { ts: '07:40:17.020', level: 'ERROR', source: '危险扫描', name: '存在弱口令账号', method: 'SELECT user, host FROM mysql.user WHERE authentication_string = \'\'', result: '命中：backup@%' },
        ]
        demo.forEach((d) => appendLine({ ...d, id: nextId++ }))
        return
    }
    unlisten = await listen<Omit<LogLine, 'id'>>('ops_collect_log', (e) => {
        appendLine({ ...e.payload, id: nextId++ })
    })
})

onUnmounted(() => {
    unlisten?.()
})
</script>

<template>
  <div class="collect-log-page">
    <PageHeader
      title="采集日志"
      eyebrow="COLLECT LOG"
      subtitle="实时展示后台指标采集与危险扫描的运行日志"
    />

    <div class="terminal">
      <!-- 仿 Linux 终端标题栏 -->
      <div class="terminal-titlebar">
        <span class="dot dot--red" />
        <span class="dot dot--yellow" />
        <span class="dot dot--green" />
        <span class="terminal-title">axiom-agent@ops: ~/collect-log</span>
        <span class="terminal-count">{{ filteredLines.length }} 行</span>
      </div>

      <!-- 工具栏 -->
      <div class="terminal-toolbar">
        <div class="filter-group">
          <button
            v-for="opt in sourceOptions"
            :key="opt.key"
            class="filter-btn"
            :class="{ 'filter-btn--active': sourceFilter === opt.key }"
            @click="sourceFilter = opt.key"
          >
            {{ opt.label }}
          </button>
        </div>
        <div class="filter-group">
          <button
            v-for="opt in levelOptions"
            :key="opt.key"
            class="filter-btn"
            :class="{ 'filter-btn--active': levelFilter === opt.key }"
            @click="levelFilter = opt.key"
          >
            {{ opt.label }}
          </button>
        </div>
        <div class="toolbar-spacer" />
        <button
          class="tool-btn"
          :class="{ 'tool-btn--active': paused }"
          :title="paused ? '恢复滚动' : '暂停滚动'"
          @click="togglePause"
        >
          <component :is="paused ? Play : Pause" :size="13" />
          <span>{{ paused ? '恢复' : '暂停' }}</span>
        </button>
        <button
          class="tool-btn"
          :class="{ 'tool-btn--active': autoScroll }"
          title="自动滚动到底部"
          @click="autoScroll = !autoScroll"
        >
          <ArrowDownToLine :size="13" />
          <span>滚动</span>
        </button>
        <button class="tool-btn" title="清空日志" @click="clearLines">
          <Trash2 :size="13" />
          <span>清空</span>
        </button>
      </div>

      <!-- 列头 -->
      <div class="log-head log-grid">
        <span>采集时间</span>
        <span>告警等级</span>
        <span>来源</span>
        <span>采集名称</span>
        <span>采集方式</span>
        <span>采集结果</span>
      </div>

      <!-- 日志主体 -->
      <div ref="termBody" class="terminal-body" @scroll.passive="onBodyScroll">
        <div
          v-for="line in filteredLines"
          :key="line.id"
          class="log-line log-grid"
          title="点击查看详情"
          @click="detailLine = line"
        >
          <span class="log-ts">{{ line.ts }}</span>
          <span class="log-level" :class="`log-level--${line.level.toLowerCase()}`">
            {{ levelLabel[line.level] ?? line.level }}
          </span>
          <span class="log-source" :class="sourceClass(line.source)">{{ line.source }}</span>
          <span class="log-name" :title="line.name">{{ line.name }}</span>
          <span class="log-method" :title="line.method">{{ line.method }}</span>
          <span class="log-result">{{ line.result }}</span>
        </div>
        <div v-if="!filteredLines.length" class="log-empty">
          <span class="log-prompt">$</span> 等待日志输出<span class="log-cursor">▋</span>
        </div>
      </div>
    </div>

    <!-- 行详情：完整展示命令与结果 -->
    <Modal :open="!!detailLine" title="日志详情" width="680px" @close="detailLine = null">
      <div v-if="detailLine" class="log-detail">
        <div class="detail-row">
          <span class="detail-label">采集时间</span>
          <span class="detail-value detail-mono">{{ detailLine.ts }}</span>
        </div>
        <div class="detail-row">
          <span class="detail-label">告警等级</span>
          <span
            class="detail-value detail-mono log-level"
            :class="`log-level--${detailLine.level.toLowerCase()}`"
          >
            {{ levelLabel[detailLine.level] ?? detailLine.level }}
          </span>
        </div>
        <div class="detail-row">
          <span class="detail-label">来源</span>
          <span class="detail-value detail-mono" :class="sourceClass(detailLine.source)">
            {{ detailLine.source }}
          </span>
        </div>
        <div class="detail-row">
          <span class="detail-label">采集名称</span>
          <span class="detail-value detail-mono">{{ detailLine.name }}</span>
        </div>
        <div class="detail-block">
          <span class="detail-label">采集方式</span>
          <pre class="detail-pre">{{ detailLine.method }}</pre>
        </div>
        <div class="detail-block">
          <span class="detail-label">采集结果</span>
          <pre class="detail-pre">{{ detailLine.result }}</pre>
        </div>
      </div>
    </Modal>
  </div>
</template>

<style scoped lang="scss">
.collect-log-page {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
}

.terminal {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  border-radius: 8px;
  border: 1px solid #30363d;
  background: #0d1117;
  overflow: hidden;
  box-shadow: 0 8px 28px rgba(0, 0, 0, 0.35);
}

/* ─── 标题栏 ─── */
.terminal-titlebar {
  display: flex;
  align-items: center;
  gap: 7px;
  height: 34px;
  padding: 0 12px;
  background: #161b22;
  border-bottom: 1px solid #30363d;
  flex-shrink: 0;
}

.dot {
  width: 11px;
  height: 11px;
  border-radius: 50%;

  &--red { background: #ff5f57; }
  &--yellow { background: #febc2e; }
  &--green { background: #28c840; }
}

.terminal-title {
  margin-left: 8px;
  font-family: 'Cascadia Mono', Consolas, 'JetBrains Mono', monospace;
  font-size: 12px;
  color: #8b949e;
}

.terminal-count {
  margin-left: auto;
  font-family: 'Cascadia Mono', Consolas, monospace;
  font-size: 11px;
  color: #6e7681;
}

/* ─── 工具栏 ─── */
.terminal-toolbar {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 6px 12px;
  background: #161b22;
  border-bottom: 1px solid #21262d;
  flex-shrink: 0;
  flex-wrap: wrap;
}

.filter-group {
  display: flex;
  gap: 2px;
  border: 1px solid #30363d;
  border-radius: 5px;
  padding: 2px;
}

.filter-btn {
  border: none;
  border-radius: 3px;
  background: transparent;
  color: #8b949e;
  font-size: 11px;
  padding: 3px 8px;
  cursor: pointer;
  font-family: inherit;

  &:hover {
    color: #c9d1d9;
  }

  &--active {
    background: #1f6feb33;
    color: #58a6ff;
  }
}

.toolbar-spacer {
  flex: 1;
}

.tool-btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  border: 1px solid #30363d;
  border-radius: 5px;
  background: transparent;
  color: #8b949e;
  font-size: 11px;
  padding: 4px 9px;
  cursor: pointer;
  font-family: inherit;

  &:hover {
    color: #c9d1d9;
    border-color: #8b949e;
  }

  &--active {
    color: #3fb950;
    border-color: #3fb95066;
  }
}

/* ─── 列布局：时间 / 等级 / 来源 / 名称 / 方式 / 结果 ─── */
.log-grid {
  display: grid;
  grid-template-columns: 96px 64px 76px minmax(110px, 1fr) minmax(180px, 1.6fr) minmax(200px, 2fr);
  gap: 12px;
  align-items: baseline;
}

.log-head {
  flex-shrink: 0;
  padding: 5px 14px;
  border-bottom: 1px solid #21262d;
  font-family: 'Cascadia Mono', Consolas, 'JetBrains Mono', monospace;
  font-size: 11px;
  color: #6e7681;
  user-select: none;
  white-space: nowrap;
}

/* ─── 日志主体 ─── */
.terminal-body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 8px 14px;
  font-family: 'Cascadia Mono', Consolas, 'JetBrains Mono', monospace;
  font-size: 12px;
  line-height: 1.7;

  &::-webkit-scrollbar {
    width: 8px;
  }
  &::-webkit-scrollbar-thumb {
    background: #30363d;
    border-radius: 4px;
  }
  &::-webkit-scrollbar-track {
    background: transparent;
  }
}

.log-line {
  padding: 1px 0;
  cursor: pointer;

  &:hover {
    background: #161b22;
  }
}

.log-ts {
  color: #6e7681;
}

.log-level {
  font-weight: 600;

  &--info { color: #3fb950; }
  &--warn { color: #d29922; }
  &--error { color: #f85149; }
}

.log-source {
  &--metric { color: #58a6ff; }
  &--db { color: #bc8cff; }
  &--scan { color: #f778ba; }
}

.log-name {
  color: #79c0ff;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.log-method {
  color: #8b949e;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.log-result {
  color: #c9d1d9;
  word-break: break-all;
}

.log-empty {
  color: #6e7681;
}

.log-prompt {
  color: #3fb950;
  font-weight: 700;
}

.log-cursor {
  animation: blink 1s step-end infinite;
  color: #3fb950;
}

@keyframes blink {
  50% {
    opacity: 0;
  }
}

/* ─── 行详情弹窗 ─── */
.log-detail {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.detail-row {
  display: flex;
  align-items: baseline;
  gap: 12px;
}

.detail-label {
  flex-shrink: 0;
  width: 64px;
  font-size: 12px;
  color: var(--app-text-tertiary);
}

.detail-value {
  font-size: 13px;
  color: var(--app-text);
}

.detail-mono {
  font-family: 'Cascadia Mono', Consolas, 'JetBrains Mono', monospace;
}

.detail-block {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.detail-pre {
  margin: 0;
  padding: 10px 12px;
  border-radius: 6px;
  border: 1px solid #30363d;
  background: #0d1117;
  color: #c9d1d9;
  font-family: 'Cascadia Mono', Consolas, 'JetBrains Mono', monospace;
  font-size: 12px;
  line-height: 1.7;
  white-space: pre-wrap;
  word-break: break-all;
  user-select: text;
}
</style>
