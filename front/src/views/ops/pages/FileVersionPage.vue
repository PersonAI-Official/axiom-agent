<script setup lang="ts">
import { ref, computed, onMounted, onBeforeUnmount, watch } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import {
    FileClock,
    GitCompare,
    RotateCcw,
    Camera,
    Search,
    Server as ServerIcon,
    FileText,
    History,
    Folder,
    ChevronDown,
    ChevronRight,
} from 'lucide-vue-next'
import PageHeader from '../components/PageHeader.vue'
import Modal from '../components/Modal.vue'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type { FileVersionVo, OpsRemoteDirEntryVo } from '@/api/moudels/ops'
import { useOpsServersStore } from '../stores/servers'

const $api = apiList as { ops: typeof opsApi }
const servers = useOpsServersStore()

const selectedServerId = ref('')
const filePath = ref('/etc/nginx/nginx.conf')
const versions = ref<FileVersionVo[]>([])
const loading = ref(false)

/* ---------- 文件路径下拉（懒加载） ---------- */
const dropdownOpen = ref(false)
const currentDir = ref('/')
const dirEntries = ref<OpsRemoteDirEntryVo[]>([])
const dirLoading = ref(false)
const dropdownRef = ref<HTMLElement>()

const pathSegments = computed(() => {
    const parts = currentDir.value.split('/').filter(Boolean)
    const segments: { name: string; path: string }[] = []
    let acc = ''
    for (const part of parts) {
        acc += '/' + part
        segments.push({ name: part, path: acc })
    }
    return segments
})

function deriveDirFromPath(path: string): string {
    if (!path) return '/'
    const lastSlash = path.lastIndexOf('/')
    if (lastSlash === 0) return '/'
    return path.substring(0, lastSlash)
}

function toggleDropdown() {
    if (!selectedServerId.value) {
        ElMessage.warning('请先选择服务器')
        return
    }
    dropdownOpen.value = !dropdownOpen.value
    if (dropdownOpen.value) {
        currentDir.value = deriveDirFromPath(filePath.value)
        loadDirEntries()
    }
}

async function loadDirEntries() {
    if (!selectedServerId.value) return
    dirLoading.value = true
    try {
        dirEntries.value = await $api.ops.listRemoteDir(selectedServerId.value, currentDir.value)
    } catch {
        dirEntries.value = []
    } finally {
        dirLoading.value = false
    }
}

function navigateTo(path: string) {
    currentDir.value = path || '/'
    loadDirEntries()
}

function onEntryClick(entry: OpsRemoteDirEntryVo) {
    const fullPath = currentDir.value === '/'
        ? '/' + entry.name
        : currentDir.value + '/' + entry.name
    if (entry.entryType === 'dir') {
        navigateTo(fullPath)
    } else {
        filePath.value = fullPath
        dropdownOpen.value = false
    }
}

function handleClickOutside(e: MouseEvent) {
    if (dropdownRef.value && !dropdownRef.value.contains(e.target as Node)) {
        dropdownOpen.value = false
    }
}

watch(selectedServerId, () => {
    dropdownOpen.value = false
    dirEntries.value = []
    currentDir.value = '/'
})

/** 服务器名称映射 */
const serverNameMap = computed(() => new Map(servers.servers.map((s) => [s.id, s.name])))

async function loadHistory() {
    if (!selectedServerId.value || !filePath.value.trim()) {
        versions.value = []
        return
    }
    loading.value = true
    try {
        versions.value = await $api.ops.fileHistory(selectedServerId.value, filePath.value.trim(), 50)
    } catch {
        versions.value = []
    } finally {
        loading.value = false
    }
}

/* ---------- diff 对比 ---------- */
const diffOpen = ref(false)
const diffVersionA = ref<number>(0)
const diffVersionB = ref<number>(0)
const diffText = ref('')
const diffLoading = ref(false)
const diffChanged = ref(false)

function openDiff(v: FileVersionVo) {
    // 默认与上一版本对比
    const idx = versions.value.findIndex((x) => x.id === v.id)
    const prev = idx >= 0 && idx < versions.value.length - 1 ? versions.value[idx + 1] : null
    diffVersionA.value = prev ? prev.version : v.version
    diffVersionB.value = v.version
    diffOpen.value = true
    loadDiff()
}

async function loadDiff() {
    if (!selectedServerId.value || !filePath.value.trim()) return
    if (diffVersionA.value === diffVersionB.value) {
        diffText.value = '（相同版本，无差异）'
        diffChanged.value = false
        return
    }
    diffLoading.value = true
    try {
        const res = await $api.ops.fileDiff({
            serverId: selectedServerId.value,
            filePath: filePath.value.trim(),
            versionA: diffVersionA.value,
            versionB: diffVersionB.value,
        })
        diffText.value = res.diff || '（无差异）'
        diffChanged.value = res.changed
    } catch {
        diffText.value = '（差异加载失败）'
        diffChanged.value = false
    } finally {
        diffLoading.value = false
    }
}

/* ---------- 回滚 ---------- */
async function rollback(v: FileVersionVo) {
    try {
        await ElMessageBox.confirm(
            `确认将「${filePath.value}」回滚到 v${v.version} 吗？回滚会生成一个新版本记录，原版本历史保留。`,
            '回滚版本',
            { confirmButtonText: '回滚', cancelButtonText: '取消', type: 'warning' }
        )
    } catch {
        return
    }
    try {
        await $api.ops.fileRollback(v.id, `回滚到 v${v.version}`)
        ElMessage.success(`已回滚到 v${v.version}（生成新版本）`)
        await loadHistory()
    } catch {
        /* invokeCommand 已统一弹错 */
    }
}

/* ---------- 手动快照 ---------- */
const snapshotOpen = ref(false)
const snapshotContent = ref('')
const snapshotMessage = ref('')
const snapshotLoading = ref(false)

function openSnapshot() {
    if (!selectedServerId.value || !filePath.value.trim()) {
        ElMessage.warning('请先选择服务器并填写文件路径')
        return
    }
    snapshotContent.value = ''
    snapshotMessage.value = ''
    snapshotOpen.value = true
}

async function submitSnapshot() {
    if (!snapshotContent.value.trim()) {
        ElMessage.warning('请填写文件内容')
        return
    }
    snapshotLoading.value = true
    try {
        // Base64 编码（UTF-8 安全）
        const contentBase64 = btoa(unescape(encodeURIComponent(snapshotContent.value)))
        const v = await $api.ops.fileSnapshot({
            serverId: selectedServerId.value,
            filePath: filePath.value.trim(),
            contentBase64,
            message: snapshotMessage.value || undefined,
            createdBy: 'manual',
        })
        ElMessage.success(`已创建版本 v${v.version}`)
        snapshotOpen.value = false
        await loadHistory()
    } catch {
        /* invokeCommand 已统一弹错 */
    } finally {
        snapshotLoading.value = false
    }
}

/** 版本大小格式化 */
function formatSize(bytes: number): string {
    if (bytes < 1024) return `${bytes} B`
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`
    return `${(bytes / 1024 / 1024).toFixed(1)} MB`
}

onMounted(async () => {
    if (!servers.servers.length) await servers.load().catch(() => {})
    if (servers.servers.length) selectedServerId.value = servers.servers[0].id
    document.addEventListener('click', handleClickOutside)
})

onBeforeUnmount(() => {
    document.removeEventListener('click', handleClickOutside)
})
</script>

<template>
  <div>
    <PageHeader
      eyebrow="// versioning"
      title="配置版本"
      subtitle="配置文件版本快照、差异对比与安全回滚"
    >
      <template #actions>
        <button class="ops-btn-ghost header-btn" @click="openSnapshot">
          <Camera :size="14" />
          创建快照
        </button>
        <button class="ops-btn-primary header-btn" :disabled="loading" @click="loadHistory">
          <History :size="14" />
          查询历史
        </button>
      </template>
    </PageHeader>

    <!-- 查询栏 -->
    <div class="ops-card filter-bar">
      <div class="search-box">
        <ServerIcon :size="14" class="search-icon" />
        <select v-model="selectedServerId" class="ops-input ops-mono search-input form-select">
          <option value="">选择服务器…</option>
          <option v-for="s in servers.servers" :key="s.id" :value="s.id">{{ s.name }}</option>
        </select>
      </div>
      <div ref="dropdownRef" class="search-box file-path-selector">
        <FileText :size="14" class="search-icon" />
        <input
          :value="filePath"
          class="ops-input ops-mono search-input path-display-input"
          placeholder="选择文件路径…"
          readonly
          @click="toggleDropdown"
        />
        <ChevronDown :size="14" class="path-arrow" :class="{ 'path-arrow--open': dropdownOpen }" />
        <div v-if="dropdownOpen" class="dir-dropdown">
          <div class="dir-breadcrumb">
            <span class="crumb" @click="navigateTo('/')">/</span>
            <template v-for="seg in pathSegments" :key="seg.path">
              <ChevronRight :size="11" class="crumb-sep" />
              <span class="crumb" @click="navigateTo(seg.path)">{{ seg.name }}</span>
            </template>
          </div>
          <div v-if="dirLoading" class="dir-status">加载中…</div>
          <div v-else class="dir-entries">
            <div
              v-for="entry in dirEntries"
              :key="entry.name"
              class="dir-entry"
              :class="{ 'is-dir': entry.entryType === 'dir' }"
              @click="onEntryClick(entry)"
            >
              <Folder v-if="entry.entryType === 'dir'" :size="14" class="entry-icon" />
              <FileText v-else :size="14" class="entry-icon" />
              <span class="entry-name ops-mono">{{ entry.name }}</span>
            </div>
            <div v-if="!dirEntries.length && !dirLoading" class="dir-status">空目录</div>
          </div>
        </div>
      </div>
      <button class="ops-btn-primary header-btn" @click="loadHistory">
        <Search :size="14" />
        查询
      </button>
    </div>

    <!-- 版本时间线 -->
    <div class="ops-card table-card">
      <div class="card-head">
        <div class="card-head-left">
          <FileClock :size="15" class="ops-tone-accent" />
          <span class="ops-mono card-title">版本历史</span>
          <span class="ops-mono-tag ops-text-faint">{{ versions.length }} 个版本</span>
        </div>
      </div>
      <div v-if="loading" class="empty-row">加载中…</div>
      <div v-else-if="!versions.length" class="empty-row">
        暂无版本记录——选择服务器与文件路径后查询，或在编辑前后创建快照
      </div>
      <div v-else class="version-list">
        <div v-for="(v, i) in versions" :key="v.id" class="version-item">
          <div class="version-rail">
            <span class="version-dot" :class="{ 'version-dot--latest': i === 0 }" />
            <span v-if="i < versions.length - 1" class="version-line" />
          </div>
          <div class="ops-card version-card">
            <div class="version-card-head">
              <span class="ops-mono version-no">v{{ v.version }}</span>
              <span v-if="i === 0" class="version-latest-tag">最新</span>
              <span class="ops-mono-tag ops-text-faint version-size">{{ formatSize(v.size) }}</span>
              <span class="ops-mono-tag ops-text-faint version-time">{{ v.createdAt || '-' }}</span>
              <span class="ops-mono-tag ops-text-faint version-by">{{ v.createdBy }}</span>
            </div>
            <div v-if="v.message" class="ops-mono version-message">{{ v.message }}</div>
            <div class="ops-mono-tag version-checksum">{{ v.checksum.slice(0, 16) }}…</div>
            <div class="version-actions">
              <button class="ops-btn-ghost version-btn" @click="openDiff(v)">
                <GitCompare :size="12" />
                对比上一版
              </button>
              <button
                v-if="i !== 0"
                class="ops-btn-ghost version-btn version-btn--accent"
                @click="rollback(v)"
              >
                <RotateCcw :size="12" />
                回滚到此版
              </button>
            </div>
          </div>
        </div>
      </div>
    </div>

    <!-- diff 对比弹窗 -->
    <Modal :open="diffOpen" title="版本差异对比" width="760px" @close="diffOpen = false">
      <div class="diff-panel">
        <div class="diff-controls">
          <div class="diff-version-pick">
            <span class="ops-mono-tag">版本 A</span>
            <select v-model.number="diffVersionA" class="ops-input ops-mono form-select diff-select" @change="loadDiff">
              <option v-for="v in versions" :key="v.id" :value="v.version">v{{ v.version }}</option>
            </select>
          </div>
          <GitCompare :size="16" class="ops-text-faint" />
          <div class="diff-version-pick">
            <span class="ops-mono-tag">版本 B</span>
            <select v-model.number="diffVersionB" class="ops-input ops-mono form-select diff-select" @change="loadDiff">
              <option v-for="v in versions" :key="v.id" :value="v.version">v{{ v.version }}</option>
            </select>
          </div>
          <span
            v-if="diffChanged"
            class="ops-mono-tag diff-changed-tag"
          >有差异</span>
        </div>
        <pre class="ops-mono diff-text">{{ diffLoading ? '加载中…' : diffText }}</pre>
      </div>
    </Modal>

    <!-- 创建快照弹窗 -->
    <Modal :open="snapshotOpen" title="创建版本快照" width="560px" @close="snapshotOpen = false">
      <div class="form-stack">
        <div class="ops-mono-tag ops-text-faint">
          将为「{{ serverNameMap.get(selectedServerId) ?? selectedServerId }}」的 {{ filePath }} 创建版本快照
        </div>
        <div>
          <label class="ops-mono-tag form-label">版本说明（可选）</label>
          <input v-model="snapshotMessage" class="ops-input ops-mono form-input" placeholder="如：调整 worker_connections" />
        </div>
        <div>
          <label class="ops-mono-tag form-label">文件内容</label>
          <textarea
            v-model="snapshotContent"
            class="ops-input ops-mono form-input form-textarea snapshot-textarea"
            rows="10"
            placeholder="粘贴文件当前内容"
          />
        </div>
        <div class="form-actions">
          <button class="ops-btn-ghost header-btn" @click="snapshotOpen = false">取消</button>
          <button class="ops-btn-primary header-btn" :disabled="snapshotLoading" @click="submitSnapshot">
            {{ snapshotLoading ? '创建中…' : '创建快照' }}
          </button>
        </div>
      </div>
    </Modal>
  </div>
</template>

<style scoped lang="scss">
.header-btn {
  height: 36px;
  padding: 0 12px;
  font-size: 12px;
}

.filter-bar {
  margin-bottom: 16px;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 12px;
  padding: 12px;
}

.search-box {
  position: relative;
  min-width: 220px;
  flex: 1;
}

.search-icon {
  position: absolute;
  left: 12px;
  top: 50%;
  transform: translateY(-50%);
  color: var(--app-text-tertiary);
  pointer-events: none;
}

.search-input {
  padding-left: 36px;
  font-size: 14px;
}

/* 文件路径下拉选择器 */
.file-path-selector {
  position: relative;
}

.path-arrow {
  position: absolute;
  right: 12px;
  top: 50%;
  transform: translateY(-50%);
  color: var(--app-text-tertiary);
  transition: transform 0.2s;
  pointer-events: none;

  &--open {
    transform: translateY(-50%) rotate(180deg);
  }
}

.path-display-input {
  cursor: pointer;
  padding-right: 36px;
}

.dir-dropdown {
  position: absolute;
  top: calc(100% + 4px);
  left: 0;
  right: 0;
  z-index: 100;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-sm);
  background: var(--app-white);
  box-shadow: var(--app-shadow-card);
  max-height: 320px;
  overflow: hidden;
  display: flex;
  flex-direction: column;
}

.dir-breadcrumb {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 2px;
  padding: 8px 12px;
  border-bottom: 1px solid var(--app-line-dark);
  font-size: 12px;
}

.crumb {
  color: var(--app-accent);
  cursor: pointer;

  &:hover {
    text-decoration: underline;
  }
}

.crumb-sep {
  color: var(--app-text-tertiary);
}

.dir-entries {
  overflow-y: auto;
  flex: 1;
}

.dir-entry {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 6px 12px;
  cursor: pointer;
  font-size: 13px;

  &:hover {
    background: var(--app-bg-muted);
  }

  &.is-dir .entry-icon {
    color: var(--app-accent);
  }
}

.entry-icon {
  flex-shrink: 0;
  color: var(--app-text-tertiary);
}

.entry-name {
  flex: 1;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.dir-status {
  padding: 16px;
  text-align: center;
  font-size: 13px;
  color: var(--app-text-secondary);
}

.card-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  border-bottom: 1px solid var(--app-line-dark);
  padding: 12px 20px;
}

.card-head-left {
  display: flex;
  align-items: center;
  gap: 8px;
}

.card-title {
  font-size: 14px;
  font-weight: 600;
  color: var(--app-text);
}

.empty-row {
  padding: 48px 16px;
  text-align: center;
  font-size: 14px;
  color: var(--app-text-secondary);
}

.version-list {
  padding: 16px 20px;
  display: flex;
  flex-direction: column;
}

.version-item {
  display: flex;
  gap: 16px;
}

.version-rail {
  display: flex;
  flex-direction: column;
  align-items: center;
  flex-shrink: 0;
  padding-top: 4px;
}

.version-dot {
  width: 12px;
  height: 12px;
  border-radius: 50%;
  border: 2px solid var(--app-line-dark);
  background: var(--app-white);
  flex-shrink: 0;

  &--latest {
    border-color: var(--app-accent);
    background: var(--app-accent);
  }
}

.version-line {
  width: 2px;
  flex: 1;
  background: var(--app-line-dark);
  margin-top: 4px;
  margin-bottom: 4px;
  min-height: 24px;
}

.version-card {
  flex: 1;
  padding: 12px 14px;
  margin-bottom: 12px;
}

.version-card-head {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

.version-no {
  font-size: 14px;
  font-weight: 700;
  color: var(--app-accent);
}

.version-latest-tag {
  display: inline-flex;
  align-items: center;
  padding: 1px 6px;
  border-radius: 3px;
  font-family: var(--app-code-font-family, monospace);
  font-size: 10px;
  font-weight: 600;
  background: rgba(var(--app-accent-rgb), 0.12);
  color: var(--app-accent);
}

.version-size,
.version-time,
.version-by {
  font-size: 11px;
}

.version-message {
  margin: 8px 0;
  font-size: 12px;
  color: var(--app-text-soft);
}

.version-checksum {
  color: var(--app-text-tertiary);
}

.version-actions {
  margin-top: 10px;
  display: flex;
  gap: 8px;
}

.version-btn {
  height: 28px;
  padding: 0 10px;
  font-size: 12px;

  &--accent {
    color: var(--app-accent);
  }
}

.diff-panel {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.diff-controls {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
}

.diff-version-pick {
  display: flex;
  align-items: center;
  gap: 6px;
}

.diff-select {
  height: 30px;
  width: auto;
  min-width: 90px;
  font-size: 12px;
}

.diff-changed-tag {
  color: var(--app-warning);
  border: 1px solid rgba(var(--app-warning-rgb), 0.3);
  border-radius: var(--app-radius-xs);
  padding: 2px 8px;
}

.diff-text {
  margin: 0;
  overflow-x: auto;
  max-height: 420px;
  border-radius: var(--app-radius-sm);
  border: 1px solid var(--app-line-dark);
  background: var(--app-bg-muted);
  padding: 12px;
  font-size: 12px;
  line-height: 1.6;
  color: var(--app-text-soft);
  white-space: pre-wrap;
  word-break: break-all;
}

.snapshot-textarea {
  font-size: 12px;
  line-height: 1.5;
}

.form-stack {
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.form-label {
  display: block;
  margin-bottom: 6px;
  color: var(--app-text-secondary);
}

.form-input {
  width: 100%;
}

.form-textarea {
  resize: vertical;
  min-height: 80px;
}

.form-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
}
</style>
