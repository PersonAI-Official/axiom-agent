<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import { Delete, Edit, Key, Plus, RefreshRight } from '@element-plus/icons-vue'
import apiList from '@/api/apiList'

const props = defineProps<{
    visible: boolean
    active: boolean
}>()

const $api = apiList as any

type SecretKeyItem = {
    id: string
    name: string
    content: string
    description?: string
}

const loading = ref(false)
const saving = ref(false)
const loaded = ref(false)
const list = ref<SecretKeyItem[]>([])

const createDialogVisible = ref(false)
const basicDialogVisible = ref(false)
const contentDialogVisible = ref(false)

const createForm = reactive({
    name: '',
    content: '',
    description: ''
})

const basicForm = reactive({
    id: '',
    name: '',
    description: ''
})

const contentForm = reactive({
    id: '',
    name: '',
    content: ''
})

const emptyText = computed(() => loading.value ? '加载中...' : '暂无密钥')
const tableLoading = computed(() => loading.value && !loaded.value)

const getErrorMessage = (error: any, fallback: string) => {
    return error?.msg || error?.message || fallback
}

const isSecretKeyNameValid = (name: string) => /^[A-Za-z_]+$/.test(name)

const resetCreateForm = () => {
    createForm.name = ''
    createForm.content = ''
    createForm.description = ''
}

const resetBasicForm = () => {
    basicForm.id = ''
    basicForm.name = ''
    basicForm.description = ''
}

const resetContentForm = () => {
    contentForm.id = ''
    contentForm.name = ''
    contentForm.content = ''
}

const ensureCreateValid = () => {
    const normalizedName = createForm.name.trim()
    if (!normalizedName) {
        ElMessage.warning('请输入密钥名称')
        return false
    }
    if (!isSecretKeyNameValid(normalizedName)) {
        ElMessage.warning('密钥名称只能包含英文字母和下划线')
        return false
    }
    if (!createForm.content.trim()) {
        ElMessage.warning('请输入密钥内容')
        return false
    }
    return true
}

const ensureBasicValid = () => {
    const normalizedName = basicForm.name.trim()
    if (!normalizedName) {
        ElMessage.warning('请输入密钥名称')
        return false
    }
    if (!isSecretKeyNameValid(normalizedName)) {
        ElMessage.warning('密钥名称只能包含英文字母和下划线')
        return false
    }
    return true
}

const ensureContentValid = () => {
    if (!contentForm.content.trim()) {
        ElMessage.warning('请输入密钥内容')
        return false
    }
    return true
}

const loadList = async (force = false) => {
    if (loading.value) {
        return
    }
    if (!force && loaded.value) {
        return
    }
    loading.value = true
    try {
        const res = await $api.secretKey.list()
        list.value = Array.isArray(res) ? res.map((item: any) => ({
            id: String(item.id || ''),
            name: String(item.name || ''),
            content: String(item.content || ''),
            description: item.description ? String(item.description) : ''
        })) : []
        loaded.value = true
    } catch (error: any) {
        ElMessage.error(getErrorMessage(error, '加载密钥列表失败'))
    } finally {
        loading.value = false
    }
}

const openCreateDialog = () => {
    resetCreateForm()
    createDialogVisible.value = true
}

const openBasicDialog = (row: SecretKeyItem) => {
    basicForm.id = row.id
    basicForm.name = row.name
    basicForm.description = row.description || ''
    basicDialogVisible.value = true
}

const openContentDialog = (row: SecretKeyItem) => {
    contentForm.id = row.id
    contentForm.name = row.name
    contentForm.content = row.content || ''
    contentDialogVisible.value = true
}

const submitCreate = async () => {
    if (saving.value || !ensureCreateValid()) {
        return
    }
    saving.value = true
    try {
        await $api.secretKey.add({
            name: createForm.name.trim(),
            content: createForm.content,
            description: createForm.description.trim()
        })
        ElMessage.success('密钥新增成功')
        createDialogVisible.value = false
        resetCreateForm()
        await loadList(true)
    } catch (error: any) {
        ElMessage.error(getErrorMessage(error, '新增密钥失败'))
    } finally {
        saving.value = false
    }
}

const submitBasic = async () => {
    if (saving.value || !ensureBasicValid()) {
        return
    }
    saving.value = true
    try {
        await $api.secretKey.updateBasicInfo({
            id: basicForm.id,
            name: basicForm.name.trim(),
            description: basicForm.description.trim()
        })
        ElMessage.success('基础信息已更新')
        basicDialogVisible.value = false
        resetBasicForm()
        await loadList(true)
    } catch (error: any) {
        ElMessage.error(getErrorMessage(error, '更新基础信息失败'))
    } finally {
        saving.value = false
    }
}

const submitContent = async () => {
    if (saving.value || !ensureContentValid()) {
        return
    }
    saving.value = true
    try {
        await $api.secretKey.updateContent({
            id: contentForm.id,
            content: contentForm.content
        })
        ElMessage.success('密钥内容已更新')
        contentDialogVisible.value = false
        resetContentForm()
        await loadList(true)
    } catch (error: any) {
        ElMessage.error(getErrorMessage(error, '更新密钥内容失败'))
    } finally {
        saving.value = false
    }
}

const removeItem = async (row: SecretKeyItem) => {
    try {
        await ElMessageBox.confirm(`确认删除密钥“${row.name}”吗？`, '删除确认', {
            confirmButtonText: '删除',
            cancelButtonText: '取消',
            type: 'warning',
            lockScroll: false
        })
        await $api.secretKey.deleteById({ id: row.id })
        ElMessage.success('密钥已删除')
        await loadList(true)
    } catch (error: any) {
        if (error === 'cancel' || error === 'close') {
            return
        }
        ElMessage.error(getErrorMessage(error, '删除密钥失败'))
    }
}

watch(() => [props.visible, props.active], async ([visible, active]) => {
    if (visible && active) {
        await loadList()
    } else if (!visible) {
        loaded.value = false
    }
}, { immediate: true })
</script>

<template>
    <div class="secret-key-panel">
        <section class="section-card">
            <div class="panel-header">
                <div>
                    <div class="section-title">密钥配置</div>
                    <div class="hint">用于维护可在系统内引用的密钥内容，支持新增、编辑基础信息、单独更新内容和删除。</div>
                    <div class="hint">Linux 本机命令以 sudo 开头时，可新增名称为 SUDO_PASSWORD 的密钥用于验证；不适用于远程服务器和 sudo -n。</div>
                </div>
                <div class="panel-actions">
                    <el-button :icon="RefreshRight" :loading="loading" :disabled="loading || saving" @click="loadList(true)">刷新</el-button>
                    <el-button type="primary" :icon="Plus" :disabled="saving" @click="openCreateDialog">新增密钥</el-button>
                </div>
            </div>

            <div class="table-card">
                <el-table v-loading="tableLoading" :data="list" row-key="id" empty-text=" ">
                    <el-table-column prop="name" label="名称" min-width="180" />
                    <el-table-column prop="description" label="描述" min-width="220" show-overflow-tooltip>
                        <template #default="{ row }">
                            {{ row.description || '-' }}
                        </template>
                    </el-table-column>
                    <el-table-column label="操作" width="140">
                        <template #default="{ row }">
                            <div class="row-actions">
                                <el-tooltip content="编辑信息" placement="top">
                                    <el-button class="action-icon-btn action-icon-btn--edit" circle plain :icon="Edit" @click="openBasicDialog(row)" />
                                </el-tooltip>
                                <el-tooltip content="编辑内容" placement="top">
                                    <el-button class="action-icon-btn action-icon-btn--content" circle plain :icon="Key" @click="openContentDialog(row)" />
                                </el-tooltip>
                                <el-tooltip content="删除" placement="top">
                                    <el-button class="action-icon-btn action-icon-btn--danger" circle plain :icon="Delete" @click="removeItem(row)" />
                                </el-tooltip>
                            </div>
                        </template>
                    </el-table-column>
                </el-table>
                <el-empty v-if="!loading && !list.length" :description="emptyText" />
            </div>
        </section>
    </div>

    <el-dialog
        v-model="createDialogVisible"
        title="新增密钥"
        width="620px"
        append-to-body
        :lock-scroll="false"
        :close-on-click-modal="!saving"
        :close-on-press-escape="!saving"
        :show-close="!saving"
    >
        <el-form label-position="top">
            <el-form-item label="名称" required>
                <el-input v-model="createForm.name" maxlength="100" placeholder="请输入密钥名称" />
            </el-form-item>
            <el-form-item label="描述">
                <el-input v-model="createForm.description" maxlength="200" placeholder="可选，补充密钥用途说明" />
            </el-form-item>
            <el-form-item label="内容" required>
                <el-input
                    v-model="createForm.content"
                    type="textarea"
                    :rows="8"
                    resize="vertical"
                    placeholder="请输入密钥内容"
                />
            </el-form-item>
        </el-form>
        <template #footer>
            <div class="dialog-footer">
                <el-button :disabled="saving" @click="createDialogVisible = false">取消</el-button>
                <el-button type="primary" :loading="saving" :disabled="saving" @click="submitCreate">保存</el-button>
            </div>
        </template>
    </el-dialog>

    <el-dialog
        v-model="basicDialogVisible"
        title="编辑密钥信息"
        width="560px"
        append-to-body
        :lock-scroll="false"
        :close-on-click-modal="!saving"
        :close-on-press-escape="!saving"
        :show-close="!saving"
    >
        <el-form label-position="top">
            <el-form-item label="名称" required>
                <el-input v-model="basicForm.name" maxlength="100" placeholder="请输入密钥名称" />
            </el-form-item>
            <el-form-item label="描述">
                <el-input v-model="basicForm.description" maxlength="200" placeholder="可选，补充密钥用途说明" />
            </el-form-item>
        </el-form>
        <template #footer>
            <div class="dialog-footer">
                <el-button :disabled="saving" @click="basicDialogVisible = false">取消</el-button>
                <el-button type="primary" :loading="saving" :disabled="saving" @click="submitBasic">保存</el-button>
            </div>
        </template>
    </el-dialog>

    <el-dialog
        v-model="contentDialogVisible"
        title="编辑密钥内容"
        width="620px"
        append-to-body
        :lock-scroll="false"
        :close-on-click-modal="!saving"
        :close-on-press-escape="!saving"
        :show-close="!saving"
    >
        <el-form label-position="top">
            <el-form-item label="名称">
                <el-input :model-value="contentForm.name" readonly />
            </el-form-item>
            <el-form-item label="内容" required>
                <el-input
                    v-model="contentForm.content"
                    type="textarea"
                    :rows="10"
                    resize="vertical"
                    placeholder="请输入密钥内容"
                />
            </el-form-item>
        </el-form>
        <template #footer>
            <div class="dialog-footer">
                <el-button :disabled="saving" @click="contentDialogVisible = false">取消</el-button>
                <el-button type="primary" :loading="saving" :disabled="saving" @click="submitContent">保存</el-button>
            </div>
        </template>
    </el-dialog>
</template>

<style scoped lang="scss">
.secret-key-panel {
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

    .panel-actions {
        display: flex;
        align-items: center;
        gap: 10px;
        flex-shrink: 0;
    }

    .section-title {
        color: var(--app-text);
        font-size: 16px;
        font-weight: 700;
        margin: 0 0 6px;
    }

    .hint {
        font-size: 12px;
        line-height: 1.5;
        color: var(--app-text-tertiary);
    }

    .table-card {
        border-radius: var(--app-radius-card);
        border: 1px solid var(--app-line);
        background: var(--app-white);
        overflow-x: auto;
        overflow-y: hidden;
        position: relative;
    }

    .content-preview {
        font-family: ui-monospace, SFMono-Regular, SFMono-Regular, Menlo, Consolas, 'Liberation Mono', monospace;
        color: rgba(var(--app-text-rgb), 0.72);
    }

    :deep(.el-table) {
        min-width: 560px;
    }

    .row-actions {
        display: flex;
        align-items: center;
        gap: 8px;
        justify-content: flex-start;
    }

    :deep(.action-icon-btn) {
        width: 32px;
        height: 32px;
        padding: 0;
        border-width: 1px;
        transition: border-color 0.18s ease, background-color 0.18s ease, color 0.18s ease;
    }

    :deep(.action-icon-btn .el-icon) {
        font-size: 15px;
    }

    :deep(.action-icon-btn--edit),
    :deep(.action-icon-btn--content) {
        color: var(--app-text-secondary);
        border-color: var(--app-line);
        background: var(--app-white);
    }

    :deep(.action-icon-btn--edit:hover),
    :deep(.action-icon-btn--content:hover) {
        color: var(--app-text);
        border-color: var(--app-line-dark);
        background: var(--app-bg-hover);
    }

    :deep(.action-icon-btn--danger) {
        color: var(--app-danger);
        border-color: var(--app-line);
        background: var(--app-white);
    }

    :deep(.action-icon-btn--danger:hover) {
        color: var(--app-danger);
        border-color: rgba(var(--app-danger-rgb), 0.4);
        background: rgba(var(--app-danger-rgb), 0.06);
    }

    :deep(.el-table) {
        --el-table-bg-color: var(--app-white);
        --el-table-tr-bg-color: var(--app-white);
        --el-table-header-bg-color: var(--app-bg-subtle);
        --el-table-row-hover-bg-color: rgba(var(--app-text-rgb), 0.04);
    }

    :deep(.el-table td),
    :deep(.el-table th) {
        background: var(--app-white);
    }

    :deep(.el-table__header-wrapper),
    :deep(.el-table__body-wrapper),
    :deep(.el-table__inner-wrapper) {
        background: var(--app-white);
    }

    :deep(.el-empty) {
        padding: 36px 0;
    }
}

.dialog-footer {
    display: flex;
    justify-content: flex-end;
    gap: 12px;
}
</style>
