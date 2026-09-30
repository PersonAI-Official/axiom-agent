<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import { useSkinStore } from '@/config/pinia/skin'
import { SkinExistsError } from '@/api/moudels/skin'
import type { MarketSkin } from '@/api/moudels/skin'
import { Back, Download } from '@element-plus/icons-vue'

const emit = defineEmits<{
    (e: 'back'): void
    (e: 'installed'): void
}>()

const skinStore = useSkinStore()

const keyword = ref('')
const activeTag = ref('')
const page = ref(1)
const size = ref(12)
const installingId = ref('')

let searchTimer: ReturnType<typeof setTimeout> | undefined

watch(keyword, () => {
    clearTimeout(searchTimer)
    searchTimer = setTimeout(() => {
        page.value = 1
        fetchPage()
    }, 300)
})

onUnmounted(() => clearTimeout(searchTimer))

const tagOptions = computed(() => {
    const set = new Set<string>()
    skinStore.marketList.forEach((item) => (item.tags || []).forEach((tag) => set.add(tag)))
    return Array.from(set)
})

const fetchPage = async () => {
    await skinStore.fetchMarket({
        tags: activeTag.value ? [activeTag.value] : undefined,
        keyword: keyword.value.trim() || undefined,
        page: page.value,
        size: size.value
    })
}

const handleSelectTag = (tag: string) => {
    activeTag.value = tag
    page.value = 1
    fetchPage()
}

const handlePageChange = (target: number) => {
    page.value = target
    fetchPage()
}

const formatSize = (bytes: number) => {
    if (!bytes) return ''
    if (bytes < 1024) return `${bytes} B`
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`
    return `${(bytes / 1024 / 1024).toFixed(1)} MB`
}

const handleInstall = async (item: MarketSkin) => {
    if (installingId.value) return
    installingId.value = item.id
    try {
        const info = await installWithOverwriteConfirm(item.id)
        if (info) {
            ElMessage.success(`皮肤「${info.name}」已安装`)
            emit('installed')
        }
    } catch {
        // invokeCommand 已弹出错误提示
    } finally {
        installingId.value = ''
    }
}

const installWithOverwriteConfirm = async (id: string) => {
    try {
        return await skinStore.downloadAndInstall(id)
    } catch (e) {
        if (!(e instanceof SkinExistsError)) throw e
        try {
            await ElMessageBox.confirm(`${e.message}，是否覆盖安装？`, '提示', {
                confirmButtonText: '覆盖',
                cancelButtonText: '取消',
                type: 'warning'
            })
        } catch {
            return null
        }
        return await skinStore.downloadAndInstall(id, true)
    }
}

onMounted(fetchPage)
</script>

<template>
    <div class="skin-market-panel">
        <div class="panel-toolbar">
            <div class="panel-title">
                <el-button size="small" text :icon="Back" @click="emit('back')">返回</el-button>
                <span>皮肤市场</span>
            </div>
            <el-input
                v-model="keyword"
                size="small"
                clearable
                placeholder="搜索名称 / 作者 / 描述"
                class="market-search"
            />
        </div>
        <div v-if="tagOptions.length" class="market-tags">
            <el-tag
                class="market-tag"
                :effect="activeTag === '' ? 'dark' : 'plain'"
                @click="handleSelectTag('')"
            >
                全部
            </el-tag>
            <el-tag
                v-for="tag in tagOptions"
                :key="tag"
                class="market-tag"
                :effect="activeTag === tag ? 'dark' : 'plain'"
                @click="handleSelectTag(tag)"
            >
                {{ tag }}
            </el-tag>
        </div>
        <div v-loading="skinStore.isLoading" class="market-grid">
            <div v-for="item in skinStore.marketList" :key="item.id" class="market-card">
                <div class="market-preview">
                    <img v-if="item.previewUrl" :src="item.previewUrl" :alt="item.name" />
                    <div v-else class="market-preview-placeholder" />
                </div>
                <div class="market-meta">
                    <div class="market-name" :title="item.name">{{ item.name }}</div>
                    <div class="market-author">{{ item.author || '未知作者' }}</div>
                </div>
                <div class="market-stats">
                    <span>下载 {{ item.downloadCount }}</span>
                    <span v-if="formatSize(item.fileSize)">{{ formatSize(item.fileSize) }}</span>
                </div>
                <div class="market-ops">
                    <el-button
                        size="small"
                        type="primary"
                        :icon="Download"
                        :loading="installingId === item.id"
                        :disabled="!!installingId && installingId !== item.id"
                        @click="handleInstall(item)"
                    >
                        下载并安装
                    </el-button>
                </div>
            </div>
            <el-empty v-if="!skinStore.isLoading && !skinStore.marketList.length" description="暂无匹配的皮肤" />
        </div>
        <div v-if="skinStore.marketTotal > size" class="market-pagination">
            <el-pagination
                layout="prev, pager, next"
                :total="skinStore.marketTotal"
                :page-size="size"
                :current-page="page"
                @current-change="handlePageChange"
            />
        </div>
    </div>
</template>

<style lang="scss" scoped>
.skin-market-panel {
    display: flex;
    flex-direction: column;
    min-height: 0;
}

.panel-toolbar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 12px;
}

.panel-title {
    display: flex;
    align-items: center;
    gap: 4px;
    font-size: var(--app-font-size-lg);
    font-weight: 700;
    color: var(--el-text-color-primary);
}

.market-search {
    width: 220px;
}

.market-tags {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-bottom: 12px;
}

.market-tag {
    cursor: pointer;
}

.market-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(240px, 1fr));
    gap: 14px;
}

.market-card {
    border: 1px solid var(--app-line);
    border-radius: var(--app-radius-card);
    overflow: hidden;
    background: var(--el-fill-color-blank);
    transition: border-color 0.18s ease;

    &:hover {
        border-color: var(--app-line-dark);
    }
}

.market-preview {
    height: 110px;
    background: var(--el-fill-color-light);

    img {
        width: 100%;
        height: 100%;
        object-fit: cover;
        display: block;
    }
}

.market-preview-placeholder {
    width: 100%;
    height: 100%;
}

.market-meta {
    padding: 10px 12px 2px;
}

.market-name {
    font-size: var(--app-font-size-base);
    font-weight: 600;
    color: var(--el-text-color-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
}

.market-author {
    font-size: var(--app-font-size-xs);
    color: var(--el-text-color-secondary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
}

.market-stats {
    display: flex;
    gap: 12px;
    padding: 4px 12px 0;
    font-size: var(--app-font-size-xs);
    color: var(--el-text-color-secondary);
}

.market-ops {
    display: flex;
    padding: 8px 12px 12px;
}

.market-pagination {
    display: flex;
    justify-content: center;
    margin-top: 14px;
}
</style>
