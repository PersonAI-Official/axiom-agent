<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import { Search, Plus, Trash2, Pencil, Sparkles, FileText } from 'lucide-vue-next'
import PageHeader from '../components/PageHeader.vue'
import Modal from '../components/Modal.vue'
import skillApi from '@/api/moudels/skill'
import type { SkillListItem, SkillDetail } from '@/api/moudels/skill'

// 列表数据
const skills = ref<SkillListItem[]>([])
const total = ref(0)
const keyword = ref('')
const page = ref(1)
const size = ref(20)
const loading = ref(false)

// 弹窗状态
const createOpen = ref(false)
const editOpen = ref(false)
const editLoading = ref(false)
const saving = ref(false)

// 表单
const createForm = ref({ name: '', description: '', content: '' })
const editDetail = ref<SkillDetail | null>(null)

async function loadList() {
    loading.value = true
    try {
        const res = await skillApi.page({
            keyword: keyword.value || undefined,
            page: page.value,
            size: size.value,
        })
        skills.value = res.records
        total.value = res.total
    } catch {
        // invokeCommand 已处理错误提示
    } finally {
        loading.value = false
    }
}

function handleSearch() {
    page.value = 1
    loadList()
}

async function openEdit(s: SkillListItem) {
    editOpen.value = true
    editLoading.value = true
    try {
        editDetail.value = await skillApi.getById(s.id)
    } catch {
        editOpen.value = false
    } finally {
        editLoading.value = false
    }
}

async function submitCreate() {
    if (!createForm.value.name.trim()) {
        ElMessage.warning('请填写技能名称')
        return
    }
    saving.value = true
    try {
        await skillApi.create({
            name: createForm.value.name.trim(),
            description: createForm.value.description.trim() || undefined,
            content: createForm.value.content.trim() || undefined,
        })
        ElMessage.success('技能创建成功')
        createOpen.value = false
        createForm.value = { name: '', description: '', content: '' }
        await loadList()
    } catch {
        // invokeCommand 已处理错误提示
    } finally {
        saving.value = false
    }
}

async function submitEdit() {
    if (!editDetail.value) return
    if (!editDetail.value.name.trim()) {
        ElMessage.warning('请填写技能名称')
        return
    }
    saving.value = true
    try {
        const d = editDetail.value
        await skillApi.update({
            id: d.id,
            name: d.name.trim(),
            description: d.description.trim(),
        })
        await skillApi.updateContent({ id: d.id, content: d.content })
        ElMessage.success('技能更新成功')
        editOpen.value = false
        editDetail.value = null
        await loadList()
    } catch {
        // invokeCommand 已处理错误提示
    } finally {
        saving.value = false
    }
}

async function removeSkill(s: SkillListItem) {
    try {
        await ElMessageBox.confirm(
            `确定删除技能「${s.name}」吗？此操作不可恢复。`,
            '删除确认',
            { type: 'warning', confirmButtonText: '删除', cancelButtonText: '取消' },
        )
    } catch {
        return // 用户取消
    }
    try {
        await skillApi.remove(s.id)
        ElMessage.success('技能已删除')
        // 如果当前页删空了且不是第一页，回退一页
        if (skills.value.length === 1 && page.value > 1) {
            page.value--
        }
        await loadList()
    } catch {
        // invokeCommand 已处理错误提示
    }
}

onMounted(() => {
    loadList()
})
</script>

<template>
  <div>
    <PageHeader
      eyebrow="// skill"
      title="技能管理"
      subtitle="管理智能体技能，包括创建、编辑、删除技能及其正文内容"
    >
      <template #actions>
        <span class="ops-mono-tag ops-text-faint">共 {{ total }} 项</span>
        <button class="ops-btn-primary header-btn" @click="createOpen = true">
          <Plus :size="14" />
          新增技能
        </button>
      </template>
    </PageHeader>

    <!-- 过滤栏 -->
    <div class="ops-card filter-bar">
      <div class="search-box">
        <Search :size="14" class="search-icon" />
        <input
          v-model="keyword"
          class="ops-input ops-mono search-input"
          placeholder="搜索技能名称 / 描述…"
          @keyup.enter="handleSearch"
        />
      </div>
      <button class="ops-btn-ghost header-btn" @click="handleSearch">
        <Search :size="14" />
        搜索
      </button>
    </div>

    <!-- 技能表格 -->
    <div class="ops-card table-card">
      <table class="skill-table">
        <thead>
          <tr>
            <th class="ops-mono-tag">技能名称</th>
            <th class="ops-mono-tag">描述</th>
            <th class="ops-mono-tag">创建时间</th>
            <th class="ops-mono-tag">更新时间</th>
            <th class="ops-mono-tag th-right">操作</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="s in skills" :key="s.id" class="skill-row">
            <td>
              <div class="name-cell">
                <Sparkles :size="14" class="ops-tone-accent" />
                <span class="skill-name">{{ s.name }}</span>
              </div>
            </td>
            <td class="desc-cell">
              <span class="desc-text">{{ s.description || '—' }}</span>
            </td>
            <td class="ops-mono cell-nowrap cell-soft">{{ s.createTime || '—' }}</td>
            <td class="ops-mono cell-nowrap cell-soft">{{ s.updateTime || '—' }}</td>
            <td class="td-right">
              <button class="icon-btn" title="编辑" @click="openEdit(s)">
                <Pencil :size="14" />
              </button>
              <button class="icon-btn icon-btn--danger" title="删除" @click="removeSkill(s)">
                <Trash2 :size="14" />
              </button>
            </td>
          </tr>
        </tbody>
      </table>
      <div v-if="!skills.length && !loading" class="empty-row">
        {{ keyword ? '无匹配的技能' : '暂无技能，点击「新增技能」创建' }}
      </div>
      <div class="table-foot">
        <span>显示 {{ skills.length }} / {{ total }} 项</span>
        <div class="pager" v-if="total > size">
          <button
            class="pager-btn"
            :disabled="page <= 1"
            @click="page--; loadList()"
          >上一页</button>
          <span class="ops-mono-tag">第 {{ page }} 页</span>
          <button
            class="pager-btn"
            :disabled="skills.length < size"
            @click="page++; loadList()"
          >下一页</button>
        </div>
      </div>
    </div>

    <!-- 新增弹窗 -->
    <Modal :open="createOpen" title="新增技能" width="640px" @close="createOpen = false">
      <div class="form-stack">
        <div>
          <label class="ops-mono-tag form-label">技能名称 *</label>
          <input
            v-model="createForm.name"
            class="ops-input ops-mono form-input"
            placeholder="例如：服务器巡检技能"
          />
        </div>
        <div>
          <label class="ops-mono-tag form-label">技能描述</label>
          <input
            v-model="createForm.description"
            class="ops-input ops-mono form-input"
            placeholder="简要描述技能的用途和适用场景"
          />
        </div>
        <div>
          <label class="ops-mono-tag form-label">
            <FileText :size="13" class="form-label-icon" />
            技能正文（SKILL.md）
          </label>
          <textarea
            v-model="createForm.content"
            class="ops-input ops-mono form-input form-textarea"
            placeholder="编写技能的详细指令内容，智能体将按此内容执行任务…"
          />
        </div>
        <div class="form-actions">
          <button class="ops-btn-ghost header-btn" @click="createOpen = false">取消</button>
          <button class="ops-btn-primary header-btn" :disabled="saving" @click="submitCreate">
            {{ saving ? '保存中…' : '保存' }}
          </button>
        </div>
      </div>
    </Modal>

    <!-- 编辑弹窗 -->
    <Modal :open="editOpen" title="编辑技能" width="640px" @close="editOpen = false">
      <div v-if="editLoading" class="loading-row">加载中…</div>
      <div v-else-if="editDetail" class="form-stack">
        <div>
          <label class="ops-mono-tag form-label">技能名称 *</label>
          <input
            v-model="editDetail.name"
            class="ops-input ops-mono form-input"
            placeholder="技能名称"
          />
        </div>
        <div>
          <label class="ops-mono-tag form-label">技能描述</label>
          <input
            v-model="editDetail.description"
            class="ops-input ops-mono form-input"
            placeholder="技能描述"
          />
        </div>
        <div v-if="editDetail.resources.length" class="resource-list">
          <label class="ops-mono-tag form-label">资源文件</label>
          <div class="resource-items">
            <span v-for="r in editDetail.resources" :key="r" class="resource-tag">
              <FileText :size="12" />
              {{ r }}
            </span>
          </div>
        </div>
        <div>
          <label class="ops-mono-tag form-label">
            <FileText :size="13" class="form-label-icon" />
            技能正文（SKILL.md）
          </label>
          <textarea
            v-model="editDetail.content"
            class="ops-input ops-mono form-input form-textarea form-textarea--tall"
            placeholder="技能正文内容"
          />
        </div>
        <div class="form-actions">
          <button class="ops-btn-ghost header-btn" @click="editOpen = false">取消</button>
          <button class="ops-btn-primary header-btn" :disabled="saving" @click="submitEdit">
            {{ saving ? '保存中…' : '保存' }}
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

.skill-table {
  width: 100%;
  font-size: 14px;
  border-collapse: collapse;

  th {
    border-bottom: 1px solid var(--app-line-dark);
    padding: 12px 16px;
    text-align: left;
    font-weight: 500;
    color: var(--app-text-secondary);
  white-space: nowrap;
  }

  td {
    padding: 12px 16px;
    border-bottom: 1px solid var(--app-line);
    vertical-align: middle;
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
  white-space: nowrap;
}

.skill-row {
  transition: background 0.2s;

  &:hover {
    background: var(--app-bg-hover);
  }
}

.name-cell {
  display: flex;
  align-items: center;
  gap: 8px;
}

.skill-name {
  font-size: 14px;
  color: var(--app-text);
  font-weight: 500;
}

.desc-cell {
  max-width: 360px;
}

.desc-text {
  display: block;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 13px;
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
  margin-left: 4px;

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

.loading-row {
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

.pager {
  display: flex;
  align-items: center;
  gap: 8px;
}

.pager-btn {
  height: 26px;
  padding: 0 10px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  background: transparent;
  font-size: 12px;
  color: var(--app-text-soft);
  cursor: pointer;

  &:hover:not(:disabled) {
    border-color: rgba(var(--app-accent-rgb), 0.4);
    color: var(--app-accent);
  }

  &:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }
}

.form-stack {
  display: flex;
  flex-direction: column;
  gap: 16px;
}

.form-label {
  margin-bottom: 6px;
  display: inline-flex;
  align-items: center;
  gap: 4px;
  color: var(--app-text-secondary);
}

.form-label-icon {
  vertical-align: -2px;
}

.form-input {
  font-size: 14px;
}

.form-textarea {
  width: 100%;
  min-height: 120px;
  padding: 10px 12px;
  resize: vertical;
  line-height: 1.6;
}

.form-textarea--tall {
  min-height: 200px;
}

.resource-list {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.resource-items {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.resource-tag {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  border-radius: 4px;
  border: 1px solid var(--app-line-dark);
  background: var(--app-bg-muted);
  padding: 4px 8px;
  font-family: var(--app-code-font-family);
  font-size: 11px;
  color: var(--app-text-soft);
}

.form-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  border-top: 1px solid var(--app-line-dark);
  padding-top: 16px;
}
</style>
