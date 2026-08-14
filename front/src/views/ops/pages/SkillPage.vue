<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import { Search, Trash2, Sparkles } from 'lucide-vue-next'
import PageHeader from '../components/PageHeader.vue'
import skillApi from '@/api/moudels/skill'
import type { SkillListItem } from '@/api/moudels/skill'

// 列表数据
const skills = ref<SkillListItem[]>([])
const total = ref(0)
const keyword = ref('')
const page = ref(1)
const size = ref(20)
const loading = ref(false)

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
      subtitle="查看和删除智能体技能"
    >
      <template #actions>
        <span class="ops-mono-tag ops-text-faint">共 {{ total }} 项</span>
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
              <button class="icon-btn icon-btn--danger" title="删除" @click="removeSkill(s)">
                <Trash2 :size="14" />
              </button>
            </td>
          </tr>
        </tbody>
      </table>
      <div v-if="!skills.length && !loading" class="empty-row">
        {{ keyword ? '无匹配的技能' : '暂无技能' }}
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
</style>
