<script setup lang="ts">
import { ref, computed, onMounted } from 'vue'
import { ElMessage } from 'element-plus'
import {
    Search,
    Filter,
    Eye,
    ArchiveRestore,
    FileClock,
} from 'lucide-vue-next'
import PageHeader from '../components/PageHeader.vue'
import Modal from '../components/Modal.vue'
import { useOpsBackupStore } from '../stores/backup'
import { backupChangeMeta, formatFullTime } from '../meta'
import type { BackupChangeType, BackupEntry } from '../types'

const store = useOpsBackupStore()
const detailOpen = ref(false)
const activeId = ref<string | null>(null)
const previewContent = ref('')
const previewLoading = ref(false)

const active = computed<BackupEntry | undefined>(() =>
    activeId.value ? store.entries.find((e) => e.id === activeId.value) : undefined
)

const changeOptions: BackupChangeType[] = ['added', 'modified', 'deleted']

onMounted(() => {
    store.load().catch(() => {})
})

function openDetail(id: string) {
    activeId.value = id
    detailOpen.value = true
    const e = store.entries.find((x) => x.id === id)
    if (!e) return
    previewContent.value = ''
    previewLoading.value = true
    store
        .content(e)
        .then((text) => {
            previewContent.value = text
        })
        .catch(() => {
            previewContent.value = '（备份内容加载失败）'
        })
        .finally(() => {
            previewLoading.value = false
        })
}

async function restore(e: BackupEntry) {
    try {
        const ok = await store.restore(e.id)
        if (ok) {
            ElMessage.success(`已恢复 ${e.filePath} 至 ${e.server}（恢复前已再备份当前内容）`)
            await store.load().catch(() => {})
        }
    } catch {
        // invoke 层已弹出错误提示
    }
}
</script>

<template>
  <div>
    <PageHeader
      eyebrow="// backup"
      title="文件备份"
      subtitle="远程文件写前快照——新增 / 修改 / 删除均可回溯恢复"
    >
      <template #actions>
        <span class="ops-mono-tag ops-text-faint">共 {{ store.entries.length }} 条</span>
      </template>
    </PageHeader>

    <!-- 过滤栏 -->
    <div class="ops-card filter-bar">
      <div class="search-box">
        <Search :size="14" class="search-icon" />
        <input
          v-model="store.keyword"
          class="ops-input ops-mono search-input"
          placeholder="搜索文件路径 / 服务器…"
        />
      </div>
      <div class="filter-group">
        <Filter :size="13" class="ops-text-faint" />
        <button
          class="filter-chip"
          :class="!store.changeType ? 'filter-chip--active' : ''"
          @click="store.changeType = null"
        >全部类型</button>
        <button
          v-for="c in changeOptions"
          :key="c"
          class="filter-chip"
          :class="store.changeType === c ? 'filter-chip--active' : ''"
          @click="store.changeType = store.changeType === c ? null : c"
        >
          <span class="ops-dot" :class="`ops-dot--${backupChangeMeta[c].tone}`" />
          {{ backupChangeMeta[c].label }}
        </button>
      </div>
    </div>

    <!-- 备份表格 -->
    <div class="ops-card table-card">
      <table class="backup-table">
        <thead>
          <tr>
            <th class="ops-mono-tag">备份时间</th>
            <th class="ops-mono-tag">服务器</th>
            <th class="ops-mono-tag">文件路径</th>
            <th class="ops-mono-tag">变更</th>
            <th class="ops-mono-tag">次数</th>
            <th class="ops-mono-tag th-right">操作</th>
          </tr>
        </thead>
        <tbody>
          <tr
            v-for="e in store.filtered"
            :key="e.id"
            class="backup-row"
            @click="openDetail(e.id)"
          >
            <td class="ops-mono cell-nowrap cell-soft">{{ formatFullTime(e.lastBackupTime) }}</td>
            <td class="ops-mono cell-soft">{{ e.server }}</td>
            <td class="path-cell">
              <code class="ops-mono path-text">{{ e.filePath }}</code>
            </td>
            <td>
              <span class="change-chip">
                <span class="ops-dot" :class="`ops-dot--${backupChangeMeta[e.changeType].tone}`" />
                {{ backupChangeMeta[e.changeType].label }}
              </span>
            </td>
            <td class="ops-mono cell-muted">{{ e.modifyCount }}</td>
            <td class="td-right" @click.stop>
              <div class="row-actions">
                <button class="icon-btn" title="查看内容" @click="openDetail(e.id)">
                  <Eye :size="14" />
                </button>
                <button class="icon-btn icon-btn--accent" title="恢复" @click="restore(e)">
                  <ArchiveRestore :size="14" />
                </button>
              </div>
            </td>
          </tr>
        </tbody>
      </table>
      <div v-if="!store.filtered.length" class="empty-row">
        无匹配的备份记录
      </div>
      <div class="table-foot">
        <span>显示 {{ store.filtered.length }} / {{ store.entries.length }} 条</span>
        <span class="ops-mono-tag">click row → 内容预览</span>
      </div>
    </div>

    <!-- 内容预览 -->
    <Modal :open="detailOpen" title="备份内容预览" width="620px" @close="detailOpen = false">
      <div v-if="active" class="detail-stack">
        <div class="ops-card detail-card">
          <div class="detail-card-head">
            <span class="change-chip">
              <span class="ops-dot" :class="`ops-dot--${backupChangeMeta[active.changeType].tone}`" />
              {{ backupChangeMeta[active.changeType].label }}
            </span>
            <span class="ops-mono-tag ops-text-faint">{{ active.id }}</span>
          </div>
          <div class="ops-mono detail-grid">
            <div>
              <div class="detail-label">服务器</div>
              <div class="detail-value">{{ active.server }}</div>
            </div>
            <div>
              <div class="detail-label">备份时间</div>
              <div class="detail-value">{{ formatFullTime(active.lastBackupTime) }}</div>
            </div>
            <div>
              <div class="detail-label">文件路径</div>
              <div class="detail-value">{{ active.filePath }}</div>
            </div>
            <div>
              <div class="detail-label">修改次数</div>
              <div class="detail-value">{{ active.modifyCount }}</div>
            </div>
          </div>
        </div>

        <div class="content-panel">
          <div class="content-panel-head">
            <FileClock :size="13" class="ops-tone-accent" />
            <span class="ops-mono-tag ops-text-muted">备份内容</span>
          </div>
          <pre class="ops-mono cmd-content">{{ previewLoading ? '加载中…' : previewContent || '（无内容预览）' }}</pre>
        </div>

        <div class="form-tip">
          <ArchiveRestore :size="13" class="tip-icon" />
          {{ backupChangeMeta[active.changeType].desc }}；恢复会写回 {{ active.server }} 原路径，恢复前自动再备份当前内容。
        </div>
      </div>
    </Modal>
  </div>
</template>

<style scoped lang="scss">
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
  min-width: 240px;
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

.filter-group {
  display: flex;
  align-items: center;
  gap: 6px;
}

.filter-chip {
  display: flex;
  align-items: center;
  gap: 6px;
  border-radius: var(--app-radius-xs);
  border: 1px solid var(--app-line-dark);
  background: transparent;
  padding: 6px 10px;
  font-family: var(--app-code-font-family);
  font-size: 11px;
  color: var(--app-text-secondary);
  cursor: pointer;
  transition: color 0.2s, border-color 0.2s, background 0.2s;

  &:hover {
    color: var(--app-text);
  }

  &--active {
    border-color: rgba(var(--app-accent-rgb), 0.4);
    background: rgba(var(--app-accent-rgb), 0.1);
    color: var(--app-accent);
  }
}

.table-card {
  overflow: hidden;
}

.backup-table {
  width: 100%;
  font-size: 14px;
  border-collapse: collapse;

  th {
    border-bottom: 1px solid var(--app-line-dark);
    padding: 12px 16px;
    text-align: left;
    font-weight: 500;
    color: var(--app-text-secondary);
  }

  td {
    padding: 12px 16px;
    border-bottom: 1px solid var(--app-line);
  }

  tbody tr:last-child td {
    border-bottom: none;
  }
}

.th-right {
  text-align: right !important;
}

.td-right {
  text-align: right;
}

.backup-row {
  cursor: pointer;
  transition: background 0.2s;

  &:hover {
    background: var(--app-bg-hover);
  }
}

.cell-nowrap {
  white-space: nowrap;
}

.cell-soft {
  font-size: 12px;
  color: var(--app-text-soft);
}

.cell-muted {
  font-size: 12px;
  color: var(--app-text-secondary);
}

.path-cell {
  max-width: 320px;
}

.path-text {
  display: block;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 12px;
  color: var(--app-accent);
}

.change-chip {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  color: var(--app-text-soft);
}

.row-actions {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: 4px;
}

.icon-btn {
  display: inline-grid;
  place-items: center;
  width: 28px;
  height: 28px;
  border: none;
  border-radius: var(--app-radius-xs);
  background: transparent;
  color: var(--app-text-secondary);
  cursor: pointer;

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-text);
  }

  &--accent:hover {
    color: var(--app-accent);
  }
}

.empty-row {
  padding: 48px 16px;
  text-align: center;
  font-size: 14px;
  color: var(--app-text-secondary);
}

.table-foot {
  display: flex;
  align-items: center;
  justify-content: space-between;
  border-top: 1px solid var(--app-line-dark);
  padding: 12px 16px;
  font-size: 12px;
  color: var(--app-text-secondary);
}

.detail-stack {
  display: flex;
  flex-direction: column;
  gap: 20px;
}

.detail-card {
  padding: 16px;
}

.detail-card-head {
  margin-bottom: 12px;
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.detail-grid {
  display: grid;
  grid-template-columns: repeat(2, 1fr);
  gap: 12px;
  font-size: 12px;
}

.detail-label {
  color: var(--app-text-tertiary);
}

.detail-value {
  color: var(--app-text);
}

.content-panel {
  overflow: hidden;
  border-radius: var(--app-radius-sm);
  border: 1px solid var(--app-line-dark);
  background: var(--app-bg-muted);
}

.content-panel-head {
  display: flex;
  align-items: center;
  gap: 8px;
  border-bottom: 1px solid var(--app-line-dark);
  padding: 8px 12px;
}

.cmd-content {
  overflow-x: auto;
  padding: 10px 12px;
  font-size: 13px;
  line-height: 1.6;
  color: var(--app-accent);
  margin: 0;
  white-space: pre-wrap;
  word-break: break-all;
}

.form-tip {
  border-radius: var(--app-radius-xs);
  border: 1px solid rgba(var(--app-info-rgb), 0.3);
  background: rgba(var(--app-info-rgb), 0.06);
  padding: 8px 12px;
  font-size: 12px;
  color: var(--app-info);
}

.tip-icon {
  margin-right: 6px;
  vertical-align: -2px;
}
</style>
