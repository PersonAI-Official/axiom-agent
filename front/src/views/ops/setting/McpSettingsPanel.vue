<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import apiList from '@/api/apiList'
import type { McpServerItem, McpServerSaveParams, McpToolItem } from '@/api/moudels/mcp'

const props = defineProps<{
    visible: boolean
    active: boolean
}>()

const $api = apiList as any

const loading = ref(false)
const loaded = ref(false)
const list = ref<McpServerItem[]>([])

const emptyText = computed(() => (loading.value ? '加载中...' : '暂无 MCP 服务器，点击右上角新增'))

const getErrorMessage = (error: any, fallback: string) => error?.msg || error?.message || fallback

const loadList = async (force = false) => {
    if (loading.value) return
    if (loaded.value && !force) return
    loading.value = true
    try {
        list.value = await $api.mcp.list()
        loaded.value = true
    } catch (error: any) {
        ElMessage.error(getErrorMessage(error, '加载 MCP 服务器列表失败'))
    } finally {
        loading.value = false
    }
}

watch(
    () => [props.visible, props.active],
    ([visible, active]) => {
        if (visible && active) {
            loadList(true)
        }
    },
    { immediate: true }
)

// ─── 编辑对话框 ──────────────────────────────────────────────

const dialogVisible = ref(false)
const dialogMode = ref<'add' | 'edit'>('add')
const saving = ref(false)
const testing = ref(false)
const editForm = ref({
    id: '',
    rawConfig: '',
    enabled: true
})

const jsonPlaceholder = `{
  "name": "filesystem",
  "command": "npx",
  "args": ["-y", "@modelcontextprotocol/server-filesystem"],
  "env": { "API_KEY": "xxx" }
}`

const openAddDialog = () => {
    dialogMode.value = 'add'
    editForm.value = {
        id: '',
        rawConfig: '',
        enabled: true
    }
    testResult.value = null
    dialogVisible.value = true
}

const openEditDialog = (item: McpServerItem) => {
    dialogMode.value = 'edit'
    editForm.value = {
        id: item.id,
        rawConfig: item.rawConfig,
        enabled: item.enabled
    }
    testResult.value = null
    dialogVisible.value = true
}

const buildSaveParams = (): McpServerSaveParams => ({
    id: editForm.value.id || undefined,
    rawConfig: editForm.value.rawConfig.trim(),
    enabled: editForm.value.enabled
})

const validateForm = () => {
    if (!editForm.value.rawConfig.trim()) return '请输入 JSON 配置'
    try {
        JSON.parse(editForm.value.rawConfig)
    } catch {
        return 'JSON 格式错误，请检查后重试'
    }
    return ''
}

const saveServer = async () => {
    const message = validateForm()
    if (message) {
        ElMessage.warning(message)
        return
    }
    saving.value = true
    try {
        const params = buildSaveParams()
        if (dialogMode.value === 'add') {
            await $api.mcp.add(params)
            ElMessage.success('MCP 服务器已添加')
        } else {
            await $api.mcp.update(params)
            ElMessage.success('MCP 服务器已更新')
        }
        dialogVisible.value = false
        await loadList(true)
    } catch (error: any) {
        ElMessage.error(getErrorMessage(error, '保存失败'))
    } finally {
        saving.value = false
    }
}

const testResult = ref<McpToolItem[] | null>(null)
const testConnection = async () => {
    const message = validateForm()
    if (message) {
        ElMessage.warning(message)
        return
    }
    testing.value = true
    testResult.value = null
    try {
        testResult.value = await $api.mcp.testConnection(editForm.value.rawConfig.trim())
        ElMessage.success(`连接成功，发现 ${testResult.value.length} 个工具`)
    } catch (error: any) {
        ElMessage.error(getErrorMessage(error, '连接失败'))
    } finally {
        testing.value = false
    }
}

// ─── 列表操作 ────────────────────────────────────────────────

const toggleEnabled = async (item: McpServerItem, enabled: boolean) => {
    try {
        await $api.mcp.setEnabled(item.id, enabled)
        ElMessage.success(enabled ? '已启用，正在后台连接' : '已禁用')
        await loadList(true)
    } catch (error: any) {
        ElMessage.error(getErrorMessage(error, '操作失败'))
    }
}

const refreshingId = ref('')
const refreshServer = async (item: McpServerItem) => {
    refreshingId.value = item.id
    try {
        const tools = await $api.mcp.refresh(item.id)
        ElMessage.success(`刷新成功，共 ${tools.length} 个工具`)
        await loadList(true)
    } catch (error: any) {
        ElMessage.error(getErrorMessage(error, '刷新失败'))
    } finally {
        refreshingId.value = ''
    }
}

// ─── OAuth 授权 ──────────────────────────────────────────────

const authorizingId = ref('')
const oauthDialogVisible = ref(false)
const oauthAuthorizeUrl = ref('')

const authorizeServer = async (item: McpServerItem) => {
    authorizingId.value = item.id
    try {
        const tools = await $api.mcp.authorize(item.id)
        oauthDialogVisible.value = false
        ElMessage.success(`授权成功，共 ${tools.length} 个工具`)
        await loadList(true)
    } catch (error: any) {
        const message = getErrorMessage(error, '授权失败')
        if (!message.includes('已取消')) {
            ElMessage.error(message)
        }
    } finally {
        authorizingId.value = ''
    }
}

const cancelAuthorize = async () => {
    oauthDialogVisible.value = false
    if (!authorizingId.value) return
    try {
        await $api.mcp.cancelAuthorize(authorizingId.value)
    } catch {
        // 授权流程可能已结束，忽略取消失败
    }
}

const onOauthDialogClose = () => {
    cancelAuthorize()
}

const openAuthorizeUrl = async () => {
    try {
        const { openUrl } = await import('@tauri-apps/plugin-opener')
        await openUrl(oauthAuthorizeUrl.value)
    } catch (error: any) {
        ElMessage.error(getErrorMessage(error, '打开浏览器失败'))
    }
}

const eventUnlistens: Array<() => void> = []

onMounted(async () => {
    try {
        const { listen } = await import('@tauri-apps/api/event')
        eventUnlistens.push(
            await listen<{ serverId: string; url: string }>('mcp-oauth-authorize', (event) => {
                oauthAuthorizeUrl.value = event.payload.url
                oauthDialogVisible.value = true
            }),
            await listen<{ serverId: string }>('mcp-tools-changed', () => {
                loadList(true)
            })
        )
    } catch {
        // 非 Tauri 环境（浏览器调试）下忽略
    }
})

onUnmounted(() => {
    eventUnlistens.forEach((unlisten) => unlisten())
    eventUnlistens.length = 0
})

const deleteServer = async (item: McpServerItem) => {
    try {
        await ElMessageBox.confirm(`确定删除 MCP 服务器「${item.name}」吗？`, '删除确认', {
            type: 'warning',
            confirmButtonText: '删除',
            cancelButtonText: '取消'
        })
    } catch {
        return
    }
    try {
        await $api.mcp.deleteById(item.id)
        ElMessage.success('已删除')
        await loadList(true)
    } catch (error: any) {
        ElMessage.error(getErrorMessage(error, '删除失败'))
    }
}

// ─── 工具列表对话框 ──────────────────────────────────────────

const toolsDialogVisible = ref(false)
const toolsLoading = ref(false)
const toolsList = ref<McpToolItem[]>([])
const toolsServerName = ref('')

const showTools = async (item: McpServerItem) => {
    toolsServerName.value = item.name
    toolsList.value = []
    toolsDialogVisible.value = true
    toolsLoading.value = true
    try {
        toolsList.value = await $api.mcp.listTools(item.id)
    } catch (error: any) {
        ElMessage.error(getErrorMessage(error, '获取工具列表失败'))
    } finally {
        toolsLoading.value = false
    }
}
</script>

<template>
    <section class="section-card">
        <div class="mcp-header">
            <div>
                <div class="section-title">MCP 服务</div>
                <div class="hint">连接外部 MCP (Model Context Protocol) 服务器，粘贴 JSON 配置将其工具接入智能体。</div>
            </div>
            <el-button type="primary" @click="openAddDialog">新增MCP服务</el-button>
        </div>

        <!-- 卡片样式与远程技能弹窗一致 -->
        <div v-loading="loading" class="mcp-grid-wrap">
            <div v-if="list.length" class="mcp-grid">
                <div v-for="row in list" :key="row.id" class="mcp-card">
                    <div class="mcp-card-body">
                        <div class="mcp-card-title">
                            <span class="server-name" :title="row.name">{{ row.name }}</span>
                            <el-tag size="small" :type="row.transportType === 'stdio' ? 'primary' : 'success'" effect="plain">
                                {{ row.transportType }}
                            </el-tag>
                        </div>
                        <div class="mcp-card-status">
                            <span class="status-dot" :class="{ connected: row.connected }" />
                            {{ row.connected ? `已连接 (${row.toolCount})` : '未连接' }}
                        </div>
                    </div>
                    <div class="mcp-card-footer">
                        <el-switch :model-value="row.enabled" @change="(v: boolean) => toggleEnabled(row, v)" />
                        <div class="action-buttons">
                            <el-button
                                v-if="row.transportType === 'http' && row.connected"
                                size="small"
                                link
                                type="primary"
                                :loading="authorizingId === row.id"
                                @click="authorizeServer(row)"
                            >授权</el-button>
                            <el-button size="small" link type="primary" @click="showTools(row)">工具</el-button>
                            <el-button size="small" link type="primary" :loading="refreshingId === row.id" @click="refreshServer(row)">刷新</el-button>
                            <el-button size="small" link type="primary" @click="openEditDialog(row)">编辑</el-button>
                            <el-button size="small" link type="danger" @click="deleteServer(row)">删除</el-button>
                        </div>
                    </div>
                </div>
            </div>
            <el-empty v-if="!loading && !list.length" :description="emptyText" />
        </div>

        <!-- 新增/编辑对话框 -->
        <el-dialog
            v-model="dialogVisible"
            :title="dialogMode === 'add' ? '新增 MCP 服务器' : '编辑 MCP 服务器'"
            width="620px"
            append-to-body
        >
            <el-form label-position="top">
                <el-form-item label="JSON 配置" required>
                    <el-input
                        v-model="editForm.rawConfig"
                        type="textarea"
                        :rows="10"
                        :placeholder="jsonPlaceholder"
                        class="json-input"
                    />
                </el-form-item>
                <el-form-item label="启用">
                    <el-switch v-model="editForm.enabled" />
                </el-form-item>

                <div v-if="testResult" class="test-result">
                    <div class="test-result-title">连接成功，发现 {{ testResult.length }} 个工具：</div>
                    <div v-for="tool in testResult" :key="tool.name" class="test-tool-item">
                        <span class="tool-name">{{ tool.name }}</span>
                        <span class="tool-desc">{{ tool.description || '' }}</span>
                    </div>
                </div>
            </el-form>
            <template #footer>
                <el-button :loading="testing" @click="testConnection">测试连接</el-button>
                <el-button @click="dialogVisible = false">取消</el-button>
                <el-button type="primary" :loading="saving" @click="saveServer">保存</el-button>
            </template>
        </el-dialog>

        <!-- 工具列表对话框 -->
        <el-dialog v-model="toolsDialogVisible" :title="`「${toolsServerName}」的工具`" width="520px" append-to-body>
            <div v-loading="toolsLoading">
                <el-empty v-if="!toolsLoading && toolsList.length === 0" description="暂无工具（服务器未连接或无工具）" />
                <div v-for="tool in toolsList" :key="tool.name" class="test-tool-item">
                    <span class="tool-name">{{ tool.name }}</span>
                    <span class="tool-desc">{{ tool.description || '' }}</span>
                </div>
            </div>
        </el-dialog>

        <!-- OAuth 授权对话框 -->
        <el-dialog v-model="oauthDialogVisible" title="OAuth 授权" width="520px" append-to-body @close="onOauthDialogClose">
            <div class="oauth-dialog">
                <div>请在浏览器中完成授权，授权完成后会自动连接。若浏览器未自动打开，请复制下方链接手动访问：</div>
                <el-input v-model="oauthAuthorizeUrl" readonly>
                    <template #append>
                        <el-button @click="openAuthorizeUrl">打开浏览器</el-button>
                    </template>
                </el-input>
            </div>
            <template #footer>
                <el-button @click="cancelAuthorize">取消授权</el-button>
            </template>
        </el-dialog>
    </section>
</template>

<style lang="scss" scoped>
.mcp-header {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
    gap: 16px;
    margin-bottom: 14px;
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
    max-width: 560px;
}

.mcp-grid-wrap {
    min-height: 120px;
}

.mcp-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(320px, 1fr));
    gap: 12px;
}

.mcp-card {
    display: flex;
    flex-direction: column;
    border: 1px solid var(--app-line);
    border-radius: var(--app-radius-card);
    background: var(--app-white);
    padding: 14px;
    transition: border-color 0.2s;

    &:hover {
        border-color: rgba(var(--app-accent-rgb), 0.4);
    }
}

.mcp-card-body {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-width: 0;
}

.mcp-card-title {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
}

.mcp-card-status {
    display: flex;
    align-items: center;
    font-size: 12px;
    color: var(--app-text-tertiary);
}

.mcp-card-footer {
    display: flex;
    justify-content: flex-end;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    margin-top: 12px;

    .el-switch {
        margin-right: auto;
    }
}

.action-buttons {
    display: inline-flex;
    align-items: center;
    flex-wrap: wrap;
}

.server-name {
    font-weight: 600;
    color: var(--app-text);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
}

.status-dot {
    display: inline-block;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: rgba(var(--app-text-rgb), 0.24);
    margin-right: 4px;

    &.connected {
        background: var(--app-success);
    }
}

.json-input :deep(textarea) {
    font-family: monospace;
    font-size: 12px;
}

.oauth-hint {
    margin-left: 10px;
}

.oauth-dialog {
    display: grid;
    gap: 12px;
    font-size: 13px;
}

.test-result {
    width: 100%;
    margin-top: 8px;
    padding: 10px 12px;
    border-radius: var(--app-radius-sm);
    background: rgba(var(--app-success-rgb), 0.08);
    max-height: 200px;
    overflow-y: auto;
}

.test-result-title {
    font-size: 13px;
    font-weight: 600;
    margin-bottom: 6px;
}

.test-tool-item {
    display: flex;
    gap: 10px;
    padding: 6px 0;
    border-bottom: 1px solid var(--app-line);
    font-size: 13px;

    .tool-name {
        font-weight: 600;
        flex-shrink: 0;
    }

    .tool-desc {
        color: var(--app-text-secondary);
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
    }
}
</style>