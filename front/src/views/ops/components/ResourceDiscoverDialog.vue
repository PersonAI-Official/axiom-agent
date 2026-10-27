<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { Search, Download } from 'lucide-vue-next'
import Modal from './Modal.vue'
import resourceApi, { type ResourceDiscoverItem } from '@/api/moudels/resource'
import opsApi, { type OpsServer } from '@/api/moudels/ops'

/**
 * 自动发现：从已纳管主机的服务基线里识别可纳管的中间件
 *
 * 只做「候选 + 依据 + 置信度」，最终是否纳管由用户勾选决定；
 * 未勾选或已纳管的条目跳过，不做静默导入。
 */
const props = defineProps<{ open: boolean }>()
const emit = defineEmits<{ close: []; imported: [] }>()

const servers = ref<OpsServer[]>([])
const serverId = ref('')
const items = ref<ResourceDiscoverItem[]>([])
const selected = ref<Record<string, boolean>>({})
const loading = ref(false)
const importing = ref(false)
const errorText = ref('')
const message = ref('')

watch(
    () => props.open,
    async (open) => {
        if (!open) return
        message.value = ''
        errorText.value = ''
        selected.value = {}
        items.value = []
        if (!servers.value.length) {
            try {
                servers.value = await opsApi.serverList()
            } catch {
                servers.value = []
            }
        }
        await scan()
    },
    { immediate: true }
)

async function scan() {
    loading.value = true
    errorText.value = ''
    try {
        items.value = await resourceApi.discover(serverId.value || undefined)
        // 默认只勾高置信度：低/中置信度（java 进程、名字带关键字的容器）交给人工判断
        selected.value = Object.fromEntries(
            items.value
                .filter((item) => !item.managed && item.confidence === 'high')
                .map((item) => [itemKey(item), true])
        )
    } catch (e) {
        errorText.value = String((e as Error)?.message ?? e)
        items.value = []
    } finally {
        loading.value = false
    }
}

function itemKey(item: ResourceDiscoverItem) {
    return `${item.serverId}::${item.typeCode}::${item.name}`
}

const selectable = computed(() => items.value.filter((item) => !item.managed))
const selectedCount = computed(() => selectable.value.filter((item) => selected.value[itemKey(item)]).length)
const allSelected = computed(() => selectable.value.length > 0 && selectedCount.value === selectable.value.length)

function toggleAll() {
    const next = !allSelected.value
    const map: Record<string, boolean> = {}
    for (const item of selectable.value) map[itemKey(item)] = next
    selected.value = map
}

async function runImport() {
    const chosen = selectable.value.filter((item) => selected.value[itemKey(item)])
    if (!chosen.length) {
        message.value = '请至少勾选一条候选'
        return
    }
    importing.value = true
    errorText.value = ''
    try {
        const byServer = new Map<string, ResourceDiscoverItem[]>()
        for (const item of chosen) {
            const list = byServer.get(item.serverId) ?? []
            list.push(item)
            byServer.set(item.serverId, list)
        }
        let created = 0
        let skipped = 0
        for (const [sid, list] of byServer) {
            const result = await resourceApi.importItems(sid, list)
            created += result.created
            skipped += result.skipped
        }
        message.value = `导入完成：新增 ${created} 个，跳过 ${skipped} 个`
        emit('imported')
        await scan()
    } catch (e) {
        errorText.value = String((e as Error)?.message ?? e)
    } finally {
        importing.value = false
    }
}

const confidenceLabel: Record<string, string> = {
    high: '高',
    medium: '中',
    low: '低',
}
</script>

<template>
  <Modal :open="open" title="自动发现中间件" width="900px" @close="emit('close')">
    <div class="discover">
      <div class="toolbar">
        <el-select v-model="serverId" size="small" clearable placeholder="全部主机" class="server-select" @change="scan">
          <el-option v-for="server in servers" :key="server.id" :label="`${server.name}（${server.host}）`" :value="server.id" />
        </el-select>
        <button class="ops-btn-ghost header-btn" :disabled="loading" @click="scan">
          <Search :size="13" /><span>{{ loading ? '扫描中…' : '重新扫描' }}</span>
        </button>
        <div class="spacer" />
        <span class="ops-mono-tag counter">候选 {{ items.length }} 条 · 已选 {{ selectedCount }}</span>
        <button class="ops-btn-primary header-btn" :disabled="importing || !selectedCount" @click="runImport">
          <Download :size="13" /><span>{{ importing ? '导入中…' : '导入所选' }}</span>
        </button>
      </div>

      <div v-if="message" class="msg ops-mono-tag">{{ message }}</div>
      <div v-if="errorText" class="msg err ops-mono-tag">{{ errorText }}</div>

      <table class="candidate-table">
        <thead>
          <tr>
            <th class="check col-check">
              <input type="checkbox" :checked="allSelected" aria-label="全选" @change="toggleAll" />
            </th>
            <th class="col-type">类型</th>
            <th class="col-name">名称</th>
            <th class="col-addr">地址</th>
            <th class="col-confidence">置信度</th>
            <th class="col-reason">识别依据</th>
            <th class="col-status">状态</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="item in items" :key="itemKey(item)">
            <td class="check">
              <input
                v-if="!item.managed"
                v-model="selected[itemKey(item)]"
                type="checkbox"
                :aria-label="`选择 ${item.name}`"
              />
              <span v-else class="ops-mono-tag ops-text-faint">—</span>
            </td>
            <td>{{ item.typeLabel }}</td>
            <td class="ops-mono">{{ item.name }}</td>
            <td class="ops-mono">{{ item.address || '—' }}</td>
            <td>
              <span class="confidence" :class="`confidence--${item.confidence}`">
                {{ confidenceLabel[item.confidence] ?? item.confidence }}
              </span>
            </td>
            <td class="reason ops-mono-tag">{{ item.reason }}</td>
            <td class="ops-mono-tag">
              <span v-if="item.managed" class="ops-text-faint">已纳管</span>
              <span v-else class="ops-tone-accent">可导入</span>
            </td>
          </tr>
          <tr v-if="!items.length">
            <td colspan="7" class="empty ops-mono-tag">
              {{ loading ? '扫描中…' : '没有识别到中间件：确认主机已采集服务基线，或手动新增' }}
            </td>
          </tr>
        </tbody>
      </table>
    </div>
  </Modal>
</template>

<style scoped lang="scss">
.discover {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.toolbar {
  display: flex;
  align-items: center;
  gap: 8px;

  .server-select { width: 260px; }
  .spacer { flex: 1; }
  .counter {
    color: var(--app-text-tertiary);
    font-size: 12px;
    white-space: nowrap;
    flex-shrink: 0;
  }
}

.msg {
  border-radius: var(--app-radius-xs);
  border: 1px solid rgba(var(--app-info-rgb), 0.3);
  background: rgba(var(--app-info-rgb), 0.06);
  padding: 8px 12px;
  font-size: 12px;
  color: var(--app-info);

  &.err {
    border-color: rgba(var(--app-danger-rgb), 0.35);
    background: rgba(var(--app-danger-rgb), 0.08);
    color: var(--app-danger);
  }
}

.candidate-table {
  width: 100%;
  table-layout: fixed;
  border-collapse: collapse;
  font-size: 13px;

  .col-check { width: 40px; }
  .col-type { width: 138px; }
  .col-name { width: 148px; }
  .col-addr { width: 168px; }
  .col-confidence { width: 80px; }
  .col-reason { width: auto; }
  .col-status { width: 76px; }

  td {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  td.reason {
    white-space: normal;
    word-break: break-word;
  }

  th,
  td {
    text-align: left;
    padding: 10px 12px;
    border-bottom: 1px solid var(--app-line);
  }

  th {
    border-bottom-color: var(--app-line-dark);
    font-weight: 500;
    color: var(--app-text-secondary);
    font-size: 12px;
    white-space: nowrap;
  }

  tbody tr:last-child td { border-bottom: none; }
  tbody tr:hover td { background: var(--app-bg-hover); }

  .check {
    width: 40px;
    padding-left: 12px;
  }

  input[type='checkbox'] {
    width: 14px;
    height: 14px;
    accent-color: var(--app-accent);
    cursor: pointer;
  }
  .reason { color: var(--app-text-tertiary); }
  .empty {
    padding: 40px 16px;
    text-align: center;
    color: var(--app-text-secondary);
    font-size: 14px;
  }
}

.confidence {
  padding: 1px 8px;
  border-radius: 999px;
  border: 1px solid var(--app-line-dark);
  font-size: 12px;

  &--high { color: var(--app-success); border-color: var(--app-success); }
  &--medium { color: var(--app-warning); border-color: var(--app-warning); }
  &--low { color: var(--app-text-tertiary); }
}
</style>
