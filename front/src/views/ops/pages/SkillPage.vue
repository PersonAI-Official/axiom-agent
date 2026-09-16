<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import { Search, Trash2, Sparkles, Download, Upload } from 'lucide-vue-next'
import PageHeader from '../components/PageHeader.vue'
import RemoteSkillDialog from '../components/RemoteSkillDialog.vue'
import LocalSkillImportDialog from '../components/LocalSkillImportDialog.vue'
import skillApi from '@/api/moudels/skill'
import type { SkillListItem, SkillDetail } from '@/api/moudels/skill'
import MarkdownContent from '../components/MarkdownContent.vue'
import { formatFullTime } from '../meta'
import { parseMetricTime } from '../stores/servers'

/** 技能时间（后端 UTC 串）→ 本地完整时间 */
function fmtTime(v?: string): string {
    return v ? formatFullTime(parseMetricTime(v)) : '—'
}

// 列表数据
const skills = ref<SkillListItem[]>([])
const total = ref(0)
const keyword = ref('')
const page = ref(1)
const size = ref(20)
const loading = ref(false)
const remoteDialogVisible = ref(false)
const localImportDialogVisible = ref(false)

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

function openRemoteDialog() {
    remoteDialogVisible.value = true
}

function openLocalImportDialog() {
    localImportDialogVisible.value = true
}

async function handleRemoteInstalled() {
    // 远程安装成功后刷新本地列表
    await loadList()
}

async function handleLocalImported() {
    // 本地导入成功后刷新列表并回到第一页
    page.value = 1
    await loadList()
}

// ─── 技能详情 ────────────────────────────────────────────────
const detailVisible = ref(false)
const detailLoading = ref(false)
const detail = ref<SkillDetail | null>(null)

async function openDetail(s: SkillListItem) {
    detailVisible.value = true
    detailLoading.value = true
    detail.value = null
    try {
        detail.value = await skillApi.getById(s.id)
    } catch {
        // invokeCommand 已处理错误提示
    } finally {
        detailLoading.value = false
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
      <button class="ops-btn-ghost header-btn" @click="openRemoteDialog">
        <Download :size="14" />
        远程技能
      </button>
      <button class="ops-btn-ghost header-btn" @click="openLocalImportDialog">
        <Upload :size="14" />
        本地导入
      </button>
    </div>

    <RemoteSkillDialog v-model="remoteDialogVisible" @installed="handleRemoteInstalled" />
    <LocalSkillImportDialog v-model="localImportDialogVisible" @imported="handleLocalImported" />

    <!-- 技能详情弹窗 -->
    <el-dialog
      v-model="detailVisible"
      :title="detail?.name ? `技能详情 - ${detail.name}` : '技能详情'"
      width="720px"
    >
      <div v-loading="detailLoading" class="skill-detail">
        <template v-if="detail">
          <div class="detail-block">
            <div class="detail-label">描述</div>
            <div class="detail-text">{{ detail.description || '暂无描述' }}</div>
          </div>
          <div class="detail-block">
            <div class="detail-label ops-mono">创建 {{ fmtTime(detail.createTime) }} · 更新 {{ fmtTime(detail.updateTime) }}</div>
          </div>
          <div v-if="detail.resources?.length" class="detail-block">
            <div class="detail-label">资源文件</div>
            <div class="detail-resources">
              <span v-for="r in detail.resources" :key="r" class="ops-mono resource-tag">{{ r }}</span>
            </div>
          </div>
          <div class="detail-block">
            <div class="detail-label">内容</div>
            <MarkdownContent v-if="detail.content" :markdown="detail.content" class="detail-content" />
            <div v-else class="detail-text">暂无内容</div>
          </div>
        </template>
      </div>
    </el-dialog>

    <!-- 技能卡片（样式与远程技能弹窗一致，直接展示，无外层框） -->
    <div v-if="skills.length" class="card-grid">
      <div v-for="s in skills" :key="s.id" class="skill-card" @click="openDetail(s)">
        <div class="skill-card-body">
          <div class="skill-name" :title="s.name">
            <Sparkles :size="14" class="ops-tone-accent name-icon" />
            <span>{{ s.name }}</span>
          </div>
          <div class="skill-desc" :title="s.description || ''">{{ s.description || '暂无描述' }}</div>
          <div class="skill-meta ops-mono">
            <span>创建 {{ fmtTime(s.createTime) }}</span>
            <span>更新 {{ fmtTime(s.updateTime) }}</span>
          </div>
        </div>
        <div class="skill-card-footer">
          <button class="icon-btn icon-btn--danger" title="删除" @click.stop="removeSkill(s)">
            <Trash2 :size="14" />
          </button>
        </div>
      </div>
    </div>
    <el-empty
      v-if="!skills.length && !loading"
      :description="keyword ? '无匹配的技能' : '暂无技能，可点击「远程技能」安装或「本地导入」上传'"
    />
    <div v-if="skills.length" class="table-foot">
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

.search-box .search-input {
  padding-left: 36px;
  font-size: 14px;
}

.card-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(240px, 1fr));
  gap: 12px;
}

.skill-card {
  display: flex;
  flex-direction: column;
  border: 1px solid var(--app-line);
  border-radius: var(--app-radius-card);
  background: var(--app-white);
  padding: 14px;
  cursor: pointer;
  transition: border-color 0.2s;

  &:hover {
    border-color: rgba(var(--app-accent-rgb), 0.4);
  }
}

.skill-card-body {
  flex: 1;
  display: flex;
  flex-direction: column;
  gap: 6px;
  min-width: 0;
}

.skill-card-footer {
  display: flex;
  justify-content: flex-end;
  align-items: center;
  gap: 8px;
  margin-top: 12px;
}

.skill-name {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
  font-size: 14px;
  font-weight: 600;
  color: var(--app-text);
  line-height: 1.4;

  span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .name-icon {
    flex-shrink: 0;
  }
}

.skill-desc {
  font-size: 12px;
  color: var(--app-text-tertiary);
  line-height: 1.5;
  word-break: break-word;
  display: -webkit-box;
  -webkit-line-clamp: 3;
  -webkit-box-orient: vertical;
  overflow: hidden;
  min-height: 54px;
}

.skill-meta {
  display: flex;
  flex-direction: column;
  gap: 2px;
  font-size: 12px;
  color: var(--app-text-tertiary);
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

.table-foot {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-top: 12px;
  padding: 0 4px;
  font-size: 12px;
  color: var(--app-text-secondary);
}

.skill-detail {
  min-height: 120px;
  display: flex;
  flex-direction: column;
  gap: 14px;
  max-height: 60vh;
  overflow-y: auto;
  overflow-x: hidden;
  padding-right: 4px;
}

.detail-block {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.detail-label {
  font-size: 12px;
  color: var(--app-text-tertiary);
}

.detail-text {
  font-size: 13px;
  line-height: 1.7;
  color: var(--app-text);
  white-space: pre-wrap;
  word-break: break-word;
}

.detail-resources {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.resource-tag {
  font-size: 12px;
  color: var(--app-text-secondary);
  border: 1px solid var(--app-line);
  border-radius: var(--app-radius-xs);
  background: var(--app-bg-subtle);
  padding: 3px 6px;
}

.detail-content {
  font-size: 13px;
  line-height: 1.7;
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