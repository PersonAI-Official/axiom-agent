<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { ElMessage } from 'element-plus'
import {
    Search,
    Plus,
    Trash2,
    CalendarClock,
} from 'lucide-vue-next'
import PageHeader from '../components/PageHeader.vue'
import Modal from '../components/Modal.vue'
import { useOpsScheduleStore } from '../stores/schedule'
import { formatTime, formatFullTime } from '../meta'
import type { ScheduleTask } from '../types'

const store = useOpsScheduleStore()
const modalOpen = ref(false)

onMounted(() => {
    store.init().catch(() => ElMessage.error('定时任务加载失败'))
})

const form = ref({
    name: '',
    description: '',
    cronExpression: '',
    taskContent: '',
})

async function submitAdd() {
    if (!form.value.name.trim() || !form.value.cronExpression.trim() || !form.value.taskContent.trim()) {
        ElMessage.warning('请填写任务名称、Cron 表达式与任务内容')
        return
    }
    try {
        await store.add({ ...form.value })
        modalOpen.value = false
        form.value = { name: '', description: '', cronExpression: '', taskContent: '' }
    } catch {
    /* 保存失败保持弹窗 */
    }
}

async function removeTask(t: ScheduleTask) {
    try {
        await store.remove(t.id)
    } catch {
    /* ignore */
    }
}
</script>

<template>
  <div>
    <PageHeader
      eyebrow="// schedule"
      title="定时任务"
      subtitle="Cron 驱动的周期巡检与自动化任务，异常服务自动写入告警"
    >
      <template #actions>
        <span class="ops-mono-tag ops-text-faint">共 {{ store.tasks.length }} 项</span>
        <button class="ops-btn-primary header-btn" @click="modalOpen = true">
          <Plus :size="14" />
          新增任务
        </button>
      </template>
    </PageHeader>

    <!-- 过滤栏 -->
    <div class="ops-card filter-bar">
      <div class="search-box">
        <Search :size="14" class="search-icon" />
        <input
          v-model="store.keyword"
          class="ops-input ops-mono search-input"
          placeholder="搜索任务名 / 内容 / Cron…"
        />
      </div>
    </div>

    <!-- 任务表格 -->
    <div class="ops-card table-card">
      <table class="task-table">
        <thead>
          <tr>
            <th class="ops-mono-tag">任务</th>
            <th class="ops-mono-tag">Cron</th>
            <th class="ops-mono-tag">任务内容</th>
            <th class="ops-mono-tag">最近执行</th>
            <th class="ops-mono-tag">创建时间</th>
            <th class="ops-mono-tag th-right">操作</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="t in store.filtered" :key="t.id" class="task-row">
            <td>
              <div class="name-cell">
                <CalendarClock :size="14" class="ops-tone-accent" />
                <div>
                  <div class="task-name">{{ t.name }}</div>
                  <div class="task-desc">{{ t.description }}</div>
                </div>
              </div>
            </td>
            <td class="ops-mono cron-cell">{{ t.cronExpression }}</td>
            <td class="content-cell">
              <span class="content-text">{{ t.taskContent }}</span>
            </td>
            <td class="ops-mono cell-nowrap cell-soft">
              {{ t.lastRunAt ? formatTime(t.lastRunAt) : '未执行' }}
            </td>
            <td class="ops-mono cell-nowrap cell-soft">{{ formatFullTime(t.createdAt) }}</td>
            <td class="td-right">
              <button class="icon-btn icon-btn--danger" title="删除" @click="removeTask(t)">
                <Trash2 :size="14" />
              </button>
            </td>
          </tr>
        </tbody>
      </table>
      <div v-if="!store.filtered.length" class="empty-row">
        无匹配的定时任务
      </div>
      <div class="table-foot">
        <span>显示 {{ store.filtered.length }} / {{ store.tasks.length }} 项</span>
        <span class="ops-mono-tag">cron → 巡检会话</span>
      </div>
    </div>

    <!-- 新增弹窗 -->
    <Modal :open="modalOpen" title="新增定时任务" width="520px" @close="modalOpen = false">
      <div class="form-stack">
        <div class="form-grid-2">
          <div>
            <label class="ops-mono-tag form-label">任务名称</label>
            <input v-model="form.name" class="ops-input ops-mono form-input" placeholder="凌晨服务巡检" />
          </div>
          <div>
            <label class="ops-mono-tag form-label">Cron 表达式</label>
            <input v-model="form.cronExpression" class="ops-input ops-mono form-input" placeholder="0 3 * * *" />
          </div>
        </div>
        <div>
          <label class="ops-mono-tag form-label">描述</label>
          <input v-model="form.description" class="ops-input ops-mono form-input" placeholder="每日 03:00 巡检生产服务器核心服务" />
        </div>
        <div>
          <label class="ops-mono-tag form-label">任务内容（巡检指令）</label>
          <textarea
            v-model="form.taskContent"
            class="ops-input ops-mono form-input form-textarea"
            placeholder="巡检「生产」标签服务器的 nginx、postgresql、redis 服务状态，发现异常写入告警"
          />
        </div>
        <div class="form-tip">
          <CalendarClock :size="13" class="tip-icon" />
          任务由运维智能体按时触发，巡检仅用只读工具；发现服务异常会自动写入告警并排查原因。
        </div>
        <div class="form-actions">
          <button class="ops-btn-ghost header-btn" @click="modalOpen = false">取消</button>
          <button class="ops-btn-primary header-btn" @click="submitAdd">保存</button>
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
  display: inline-flex;
  align-items: center;
  gap: 6px;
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

.table-card {
  overflow: hidden;
}

.task-table {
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
    vertical-align: top;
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

.task-row {
  transition: background 0.2s;

  &:hover {
    background: var(--app-bg-hover);
  }
}

.name-cell {
  display: flex;
  align-items: flex-start;
  gap: 8px;
}

.task-name {
  font-size: 14px;
  color: var(--app-text);
}

.task-desc {
  margin-top: 2px;
  font-size: 12px;
  color: var(--app-text-tertiary);
}

.cron-cell {
  font-size: 12px;
  color: var(--app-accent);
  white-space: nowrap;
}

.content-cell {
  max-width: 380px;
}

.content-text {
  display: block;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 12px;
  color: var(--app-text-soft);
}

.cell-nowrap {
  white-space: nowrap;
}

.cell-soft {
  font-size: 12px;
  color: var(--app-text-soft);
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

  &--danger:hover {
    color: var(--app-danger);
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

.form-stack {
  display: flex;
  flex-direction: column;
  gap: 16px;
}

.form-grid-2 {
  display: grid;
  grid-template-columns: repeat(2, 1fr);
  gap: 12px;
}

.form-label {
  margin-bottom: 6px;
  display: block;
  color: var(--app-text-secondary);
}

.form-input {
  font-size: 14px;
}

.form-textarea {
  width: 100%;
  min-height: 80px;
  padding: 8px 12px;
  resize: vertical;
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

.form-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  border-top: 1px solid var(--app-line-dark);
  padding-top: 16px;
}
</style>
