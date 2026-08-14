<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { ElMessage } from 'element-plus'
import { Download, Search } from 'lucide-vue-next'
import skillApi from '@/api/moudels/skill'
import type { RemoteSkillItem } from '@/api/moudels/skill'

const props = defineProps<{
    modelValue: boolean
}>()

const emit = defineEmits<{
    (e: 'update:modelValue', value: boolean): void
    (e: 'installed'): void
}>()

const loading = ref(false)
const keyword = ref('')
const list = ref<RemoteSkillItem[]>([])
const pageNum = ref(1)
const pageSize = ref(12)
const total = ref(0)
const installingId = ref('')
const detailVisible = ref(false)
const detailItem = ref<RemoteSkillItem | null>(null)

const emptyText = computed(() => {
    if (loading.value) {
        return '加载中...'
    }
    return keyword.value.trim() ? '未检索到匹配的远程技能' : '远程技能仓库暂无技能'
})

const tagList = (tags?: string) => {
    if (!tags) {
        return [] as string[]
    }
    return tags.split(/[,，]/).map((tag) => tag.trim()).filter(Boolean).slice(0, 4)
}

const loadPage = async ({ resetPage = false }: { resetPage?: boolean } = {}) => {
    if (loading.value) {
        return
    }
    if (resetPage) {
        pageNum.value = 1
    }

    loading.value = true
    try {
        const res = await skillApi.searchRemote({
            keyword: keyword.value.trim() || undefined,
            page: pageNum.value,
            size: pageSize.value,
        })
        list.value = Array.isArray(res?.records) ? res.records : []
        total.value = res?.total ?? 0
        pageNum.value = Math.max(1, res?.page ?? pageNum.value)
        pageSize.value = Math.max(1, res?.size ?? pageSize.value)
    } catch {
        // invokeCommand 已处理错误提示
        list.value = []
        total.value = 0
    } finally {
        loading.value = false
    }
}

const handleSearch = async () => {
    await loadPage({ resetPage: true })
}

const handleCurrentChange = async (current: number) => {
    pageNum.value = current
    await loadPage()
}

const handleInstall = async (item: RemoteSkillItem) => {
    if (installingId.value || item.installed) {
        return
    }
    installingId.value = item.id
    try {
        const message = await skillApi.installRemote(item.id)
        item.installed = true
        ElMessage.success(String(message || `技能「${item.skillName}」安装成功`))
        emit('installed')
    } catch {
        // invokeCommand 已处理错误提示
    } finally {
        installingId.value = ''
    }
}

const updateVisible = (value: boolean) => {
    emit('update:modelValue', value)
}

const handleViewDetail = (item: RemoteSkillItem) => {
    detailItem.value = item
    detailVisible.value = true
}

watch(() => props.modelValue, async (visible) => {
    if (visible) {
        keyword.value = ''
        pageNum.value = 1
        await loadPage()
    }
}, { immediate: true })
</script>

<template>
    <el-dialog
        :model-value="modelValue"
        title="安装远程技能"
        width="780px"
        class="remote-skill-dialog"
        :append-to-body="true"
        :close-on-click-modal="false"
        @update:model-value="updateVisible"
    >
        <div class="remote-skill-panel">
            <div class="panel-header">
                <div class="hint">从远程技能仓库检索并安装技能，安装后将出现在本地技能列表中。</div>
                <div class="panel-actions">
                    <el-input
                        v-model="keyword"
                        class="search-input"
                        placeholder="输入技能名称或描述"
                        clearable
                        :disabled="loading"
                        @keyup.enter="handleSearch"
                        @clear="handleSearch"
                    />
                    <el-button :disabled="loading" @click="handleSearch">
                        <el-icon><Search :size="14" /></el-icon>
                        查询
                    </el-button>
                </div>
            </div>

            <div v-loading="loading" class="skill-grid-wrap">
                <div v-if="list.length" class="skill-grid">
                    <div v-for="item in list" :key="item.id" class="skill-card">
                        <div class="skill-card-body">
                            <div class="skill-name" :title="item.skillName">{{ item.skillName }}</div>
                            <div class="skill-desc" :title="item.description">
                                {{ item.description || '暂无描述' }}
                            </div>
                            <div v-if="tagList(item.tags).length" class="skill-tags">
                                <span v-for="tag in tagList(item.tags)" :key="tag" class="skill-tag">
                                    {{ tag }}
                                </span>
                            </div>
                        </div>
                        <div class="skill-card-footer">
                            <span class="skill-downloads" :title="`累计下载 ${item.downloadCount ?? 0} 次`">
                                <Download :size="12" />
                                {{ item.downloadCount ?? 0 }}
                            </span>
                            <el-button size="small" text @click="handleViewDetail(item)">
                                详情
                            </el-button>
                            <el-button
                                size="small"
                                :disabled="item.installed"
                                :loading="installingId === item.id"
                                @click="handleInstall(item)"
                            >
                                {{ item.installed ? '已安装' : '安装' }}
                            </el-button>
                        </div>
                    </div>
                </div>
                <el-empty v-if="!loading && !list.length" :description="emptyText" />
            </div>

            <div class="pagination-wrap">
                <el-pagination
                    v-model:current-page="pageNum"
                    small
                    background
                    layout="total, prev, pager, next"
                    :total="total"
                    :page-size="pageSize"
                    :disabled="loading"
                    @current-change="handleCurrentChange"
                />
            </div>
        </div>
    </el-dialog>

    <el-dialog
        v-model="detailVisible"
        :title="detailItem?.skillName ? `远程技能详情 - ${detailItem.skillName}` : '远程技能详情'"
        width="640px"
        :append-to-body="true"
    >
        <div v-if="detailItem" class="remote-skill-detail">
            <div class="detail-block">
                <div class="detail-label">描述</div>
                <div class="detail-text">{{ detailItem.description || '暂无描述' }}</div>
            </div>
            <div v-if="tagList(detailItem.tags).length" class="detail-block">
                <div class="detail-label">标签</div>
                <div class="skill-tags">
                    <span v-for="tag in tagList(detailItem.tags)" :key="tag" class="skill-tag">
                        {{ tag }}
                    </span>
                </div>
            </div>
            <div class="detail-block">
                <div class="detail-label">下载数量</div>
                <div class="detail-text">{{ detailItem.downloadCount ?? 0 }}</div>
            </div>
            <div class="detail-block">
                <div class="detail-label">来源类型</div>
                <div class="detail-text">{{ detailItem.sourceType || '-' }}</div>
            </div>
            <div v-if="detailItem.sourceGitUrl" class="detail-block">
                <div class="detail-label">来源地址</div>
                <div class="detail-text">{{ detailItem.sourceGitUrl }}</div>
            </div>
        </div>
    </el-dialog>
</template>

<style scoped lang="scss">
.remote-skill-panel {
    .panel-header {
        display: flex;
        align-items: flex-start;
        justify-content: space-between;
        gap: 16px;
        margin-bottom: 16px;

        @media (max-width: 720px) {
            flex-direction: column;
        }
    }

    .hint {
        font-size: 12px;
        line-height: 1.5;
        color: var(--app-text-tertiary);
        max-width: 320px;
    }

    .panel-actions {
        display: flex;
        align-items: center;
        gap: 10px;
        flex-shrink: 0;
        flex-wrap: wrap;
    }

    .search-input {
        width: 240px;
        max-width: 100%;
    }

    .skill-grid-wrap {
        min-height: 240px;
    }

    .skill-grid {
        display: grid;
        grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
        gap: 12px;
    }

    .skill-card {
        display: flex;
        flex-direction: column;
        border-radius: var(--app-radius-card);
        border: 1px solid var(--app-line);
        background: var(--app-white);
        padding: 14px;
    }

    .skill-card-body {
        flex: 1;
        display: flex;
        flex-direction: column;
        gap: 6px;
        min-width: 0;
    }

    .skill-name {
        font-size: 14px;
        font-weight: 600;
        color: var(--app-text);
        line-height: 1.4;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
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

    .skill-card-footer {
        display: flex;
        justify-content: flex-end;
        align-items: center;
        gap: 8px;
        margin-top: 12px;
    }

    .skill-downloads {
        margin-right: auto;
        display: inline-flex;
        align-items: center;
        gap: 4px;
        font-size: 12px;
        color: var(--app-text-tertiary);
    }

    .pagination-wrap {
        margin-top: 16px;
        display: flex;
        justify-content: flex-end;
    }

    :deep(.el-pagination) {
        flex-wrap: wrap;
        row-gap: 6px;
    }

    :deep(.el-empty) {
        padding: 36px 0;
    }

    @media (max-width: 720px) {
        .search-input {
            width: 100%;
        }

        .pagination-wrap {
            justify-content: flex-start;
        }
    }
}

/* 弹窗 append-to-body 后会脱离 .remote-skill-panel 子树，相关样式需放在顶层 */
.skill-tags {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
}

.skill-tag {
    font-size: 11px;
    line-height: 1;
    color: var(--app-text-secondary);
    border: 1px solid var(--app-line);
    border-radius: var(--app-radius-xs);
    background: var(--app-bg-subtle);
    padding: 3px 6px;
}

.remote-skill-detail {
    display: flex;
    flex-direction: column;
    gap: 14px;
    max-height: 400px;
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
    flex-shrink: 0;
}

.detail-text {
    font-size: 13px;
    line-height: 1.7;
    color: var(--app-text);
    min-width: 0;
    white-space: pre-wrap;
    word-break: break-word;
    overflow-wrap: anywhere;
}
</style>
