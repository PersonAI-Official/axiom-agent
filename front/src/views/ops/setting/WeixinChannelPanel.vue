<script setup lang="ts">
import QRCode from 'qrcode'
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { ElMessage } from 'element-plus'
import apiList from '@/api/apiList'

const props = defineProps<{
    modelValue: boolean
}>()

const emit = defineEmits<{
    (e: 'update:modelValue', value: boolean): void
}>()

const $api = apiList as any

const enabled = computed({
    get: () => props.modelValue,
    set: (value: boolean) => emit('update:modelValue', value)
})

const loading = ref(false)
const starting = ref(false)
const qrDialogVisible = ref(false)
const tokenConfigured = ref(false)
const clientRunning = ref(false)
const baseUrl = ref('')
const accountId = ref('')
const userId = ref('')
const runtimeError = ref('')
// 渠道消息开关（与 enabled 同一套 get/save 载荷）：默认关闭，两者**相互独立、互不联动**。
// 字段缺失（旧后端未返回）一律按 false —— 即「不发给微信」，不得当成 true。
const showThinkingSummary = ref(false)
const showToolProgress = ref(false)
// 会话是否已失效（后端类型化标志，来自网关 errcode=-14）：Token 已保存 ≠ 会话可用
const sessionExpired = ref(false)
const qrStatus = ref('idle')
const qrcode = ref('')
const qrcodeUrl = ref('')
const qrImageDataUrl = ref('')
const qrImageLoading = ref(false)
const errorMessage = ref('')
const updatedAt = ref<number | null>(null)

let pollTimer: number | null = null
// 与后端 QrLoginStatus 映射后的取值保持一致：waiting/scanned 表示进行中，
// confirmed/failed/expired/idle 为终态，收到后应停止轮询。
const isPollingStatus = computed(() => ['waiting', 'scanned', 'pending', 'waiting_scan', 'waiting_confirm'].includes(qrStatus.value))
const isQrPageUrl = computed(() => /^https?:\/\//i.test(qrcodeUrl.value))
const qrPayload = computed(() => qrcodeUrl.value || qrcode.value)

const statusText = computed(() => {
    // 会话已失效优先于「已绑定」：网关 errcode=-14 后 Token 仍在，但收发消息都不会成功。
    // 正在走扫码流程（waiting/scanned）时让位给扫码状态，避免与二维码提示互相打架。
    if (sessionExpired.value && tokenConfigured.value && !isPollingStatus.value) {
        return '会话已失效'
    }
    switch (qrStatus.value) {
    case 'waiting':
    case 'pending':
        return '等待扫码'
    case 'scanned':
    case 'waiting_confirm':
        return '等待确认'
    case 'confirmed':
        return '已绑定'
    case 'expired':
        return '二维码已过期'
    case 'failed':
        return '扫码失败'
    default:
        return tokenConfigured.value ? '已绑定' : '未绑定'
    }
})

const statusClass = computed(() => {
    if (sessionExpired.value && tokenConfigured.value && !isPollingStatus.value) {
        return 'danger'
    }
    if (qrStatus.value === 'confirmed' || tokenConfigured.value) {
        return 'success'
    }
    if (qrStatus.value === 'failed' || qrStatus.value === 'expired') {
        return 'danger'
    }
    if (isPollingStatus.value) {
        return 'pending'
    }
    return 'idle'
})

// 「客户端」显示的是实例是否存在；会话失效后长轮询已退出，实例仍存在（is_running 只看实例），
// 直接显示「运行中」会误导用户，这里按失效态改写文案。
const clientStatusText = computed(() => {
    if (sessionExpired.value) {
        return '已停止（会话失效）'
    }
    return clientRunning.value ? '运行中' : '未启动'
})

const openQrDialog = () => {
    if (!qrPayload.value) {
        return
    }
    qrDialogVisible.value = true
}

const applyConfig = (res: any, syncEnabled = false) => {
    if (syncEnabled) {
        enabled.value = Boolean(res?.enabled)
    }
    tokenConfigured.value = Boolean(res?.tokenConfigured)
    clientRunning.value = Boolean(res?.clientRunning)
    baseUrl.value = String(res?.baseUrl || '')
    accountId.value = String(res?.accountId || '')
    userId.value = String(res?.userId || '')
    runtimeError.value = String(res?.runtimeError || '')
    // 严格 `=== true`：字段缺失 / null / 非布尔一律按 false（关闭），不因缺失把消息发给微信
    showThinkingSummary.value = res?.showThinkingSummary === true
    showToolProgress.value = res?.showToolProgress === true
    sessionExpired.value = Boolean(res?.sessionExpired)
}

const applyStatus = (res: any) => {
    qrStatus.value = String(res?.status || (tokenConfigured.value ? 'confirmed' : 'idle'))
    qrcode.value = String(res?.qrcode || '')
    qrcodeUrl.value = String(res?.qrcodeUrl || '')
    // 绑定状态以配置回读为准，状态轮询只做「升级为已绑定」，避免未启动扫码会话时把已绑定误判为未绑定
    if (res?.tokenConfigured === true) {
        tokenConfigured.value = true
    }
    baseUrl.value = String(res?.baseUrl || baseUrl.value || '')
    accountId.value = String(res?.accountId || accountId.value || '')
    userId.value = String(res?.userId || userId.value || '')
    errorMessage.value = String(res?.errorMessage || '')
    updatedAt.value = typeof res?.updatedAt === 'number' ? res.updatedAt : null
}

const loadConfigOnly = async (syncEnabled = false) => {
    const res = await $api.config.getWeixinConfig()
    applyConfig(res, syncEnabled)
}

const loadStatusOnly = async () => {
    const res = await $api.config.getWeixinQrLoginStatus()
    applyStatus(res)
}

const load = async () => {
    loading.value = true
    try {
        await Promise.all([loadConfigOnly(true), loadStatusOnly()])
        if (isPollingStatus.value) {
            startPolling()
        } else {
            stopPolling()
        }
    } catch (error: any) {
        errorMessage.value = error?.msg || error?.message || '加载微信配置失败'
    } finally {
        loading.value = false
    }
}

let renderToken = 0

const renderQrCode = async (payload: string) => {
    const currentRenderToken = ++renderToken
    if (!payload) {
        qrImageDataUrl.value = ''
        qrImageLoading.value = false
        return
    }
    qrImageLoading.value = true
    try {
        const dataUrl = await QRCode.toDataURL(payload, {
            width: 720,
            margin: 2,
            errorCorrectionLevel: 'M',
            color: {
                dark: '#111827',
                light: '#ffffff'
            }
        })
        if (currentRenderToken === renderToken) {
            qrImageDataUrl.value = dataUrl
        }
    } catch (error: any) {
        if (currentRenderToken === renderToken) {
            qrImageDataUrl.value = ''
            errorMessage.value = error?.message || '生成二维码图片失败'
        }
    } finally {
        if (currentRenderToken === renderToken) {
            qrImageLoading.value = false
        }
    }
}

const pollStatus = async () => {
    try {
        await loadStatusOnly()
        if (!isPollingStatus.value) {
            stopPolling()
            if (qrStatus.value === 'confirmed') {
                qrDialogVisible.value = false
                ElMessage.success('微信扫码绑定成功')
            }
            // 扫码成功后后端已自动落 enabled=true 并启动渠道，必须同步回读开关，
            // 否则随后点「保存」会用旧值(false)覆盖回去、把刚启动的渠道停掉
            await loadConfigOnly(true)
        }
    } catch (error: any) {
        errorMessage.value = error?.msg || error?.message || '查询扫码状态失败'
        stopPolling()
    }
}

const startPolling = () => {
    if (pollTimer !== null) {
        return
    }
    pollTimer = window.setInterval(() => {
        void pollStatus()
    }, 2000)
}

const stopPolling = () => {
    if (pollTimer !== null) {
        window.clearInterval(pollTimer)
        pollTimer = null
    }
}

const startQrLogin = async () => {
    starting.value = true
    errorMessage.value = ''
    try {
        const res = await $api.config.startWeixinQrLogin()
        applyStatus(res)
        qrDialogVisible.value = true
        startPolling()
        ElMessage.success('二维码已生成，请使用微信扫码')
    } catch (error: any) {
        errorMessage.value = error?.msg || error?.message || '生成二维码失败'
        ElMessage.error(errorMessage.value)
    } finally {
        starting.value = false
    }
}

const validate = () => {
    if (enabled.value && !tokenConfigured.value) {
        return '启用微信通道前请先完成扫码绑定'
    }
    return ''
}

const getPayload = () => ({
    enabled: enabled.value,
    // 与 enabled 同一载荷、随既有「保存」一起提交（无第二个保存按钮）；两者各自独立上报
    showThinkingSummary: showThinkingSummary.value,
    showToolProgress: showToolProgress.value
})

defineExpose({
    load,
    validate,
    getPayload,
    stopPolling
})

onBeforeUnmount(() => {
    stopPolling()
})

watch(qrPayload, (value) => {
    void renderQrCode(String(value || ''))
}, { immediate: true })
</script>

<template>
    <div class="weixin-channel-panel">
        <el-form-item label="启用微信">
            <el-switch v-model="enabled" />
            <span class="hint inline-hint">开启后使用扫码绑定的微信账号接收并回复消息</span>
        </el-form-item>

        <!-- 渠道消息开关：与「启用微信」同一套 get/save 载荷，随底部「保存」一起提交。
             二者相互独立、互不联动；默认关闭（后端未返回该字段时按 false）。 -->
        <el-form-item label="展示思考摘要">
            <el-switch v-model="showThinkingSummary" />
            <span class="hint inline-hint">关闭后不向微信发送「💭 思考摘要」，仅发送最终答案。</span>
        </el-form-item>

        <el-form-item label="展示工具调用过程">
            <el-switch v-model="showToolProgress" />
            <span class="hint inline-hint">关闭后不向微信发送「🔧 调用工具…」与「✅ 执行完成…」进度消息。</span>
        </el-form-item>

        <template v-if="enabled">
            <div class="weixin-toolbar">
                <el-button type="primary" plain size="small" :loading="starting || loading" @click="startQrLogin">
                    {{ tokenConfigured ? '重新扫码' : '获取二维码' }}
                </el-button>
                <el-button
                    v-if="qrPayload"
                    plain
                    size="small"
                    :disabled="starting || loading"
                    @click="openQrDialog"
                >
                    查看二维码
                </el-button>
                <span class="status-badge" :class="statusClass">{{ statusText }}</span>
            </div>

            <div v-if="errorMessage" class="hint error-text">{{ errorMessage }}</div>
            <div v-if="runtimeError" class="hint error-text">运行异常：{{ runtimeError }}</div>
            <div
                v-if="sessionExpired && tokenConfigured && !isPollingStatus"
                class="hint error-text"
            >
                会话已失效，请重新扫码：Token 已保存但微信网关已拒绝该会话（errcode -14 session
                timeout）。该会话有效期由微信网关决定，无法自动续期，只能重新扫码登录。
                <el-button
                    type="primary"
                    plain
                    size="small"
                    :loading="starting || loading"
                    @click="startQrLogin"
                >
                    重新扫码
                </el-button>
            </div>
            <div v-if="qrPayload && isPollingStatus" class="hint qr-entry-hint">二维码已生成，可点击“查看二维码”继续扫码</div>

            <div class="meta-grid">
                <div class="meta-item">
                    <span class="meta-label">Token</span>
                    <span class="meta-value">{{ tokenConfigured ? '已保存' : '未保存' }}</span>
                </div>
                <div class="meta-item">
                    <span class="meta-label">客户端</span>
                    <span class="meta-value" :class="{ 'error-text': sessionExpired }">{{ clientStatusText }}</span>
                </div>
                <div class="meta-item">
                    <span class="meta-label">账号 ID</span>
                    <span class="meta-value">{{ accountId || '未绑定' }}</span>
                </div>
                <div class="meta-item">
                    <span class="meta-label">用户 ID</span>
                    <span class="meta-value">{{ userId || '未绑定' }}</span>
                </div>
                <div class="meta-item meta-item-full">
                    <span class="meta-label">Base URL</span>
                    <span class="meta-value">{{ baseUrl || '未返回' }}</span>
                </div>
                <div v-if="updatedAt" class="meta-item meta-item-full">
                    <span class="meta-label">最近更新</span>
                    <span class="meta-value">{{ new Date(updatedAt).toLocaleString() }}</span>
                </div>
            </div>
        </template>
    </div>

    <el-dialog
        v-model="qrDialogVisible"
        title="微信扫码登录"
        width="920px"
        top="5vh"
        append-to-body
        class="weixin-qr-dialog"
    >
        <div class="qr-dialog-body">
            <div class="qr-dialog-preview">
                <img
                    v-if="qrImageDataUrl"
                    :src="qrImageDataUrl"
                    alt="微信扫码二维码"
                    class="qr-dialog-image"
                >
                <div v-else class="qr-dialog-placeholder">
                    {{ qrImageLoading ? '二维码生成中...' : '二维码暂未生成' }}
                </div>
            </div>
            <div class="qr-dialog-side">
                <span class="status-badge" :class="statusClass">{{ statusText }}</span>
                <div class="qr-dialog-title">请使用微信扫码，并在手机上确认登录</div>
                <div class="hint">扫码成功后会自动保存 bot_token、账号 ID、用户 ID 等关键信息。</div>
                <div v-if="errorMessage" class="hint error-text">{{ errorMessage }}</div>
                <div v-if="runtimeError" class="hint error-text">运行异常：{{ runtimeError }}</div>
                <div class="qr-dialog-meta">
                    <div class="qr-dialog-meta-item">
                        <span class="meta-label">账号 ID</span>
                        <span class="meta-value">{{ accountId || '未绑定' }}</span>
                    </div>
                    <div class="qr-dialog-meta-item">
                        <span class="meta-label">用户 ID</span>
                        <span class="meta-value">{{ userId || '未绑定' }}</span>
                    </div>
                    <div class="qr-dialog-meta-item qr-dialog-meta-item-full">
                        <span class="meta-label">Base URL</span>
                        <span class="meta-value">{{ baseUrl || '未返回' }}</span>
                    </div>
                </div>
            </div>
        </div>
        <template #footer>
            <div class="qr-dialog-footer">
                <el-link
                    v-if="isQrPageUrl"
                    :href="qrcodeUrl"
                    target="_blank"
                    rel="noopener noreferrer"
                    type="primary"
                >
                    新窗口打开扫码页
                </el-link>
                <el-button @click="qrDialogVisible = false">关闭</el-button>
            </div>
        </template>
    </el-dialog>
</template>

<style scoped lang="scss">
.weixin-channel-panel {
    .hint {
        font-size: 12px;
        line-height: 1.5;
        color: rgba(var(--app-text-rgb), 0.5);
    }

    .inline-hint {
        margin-left: 12px;
    }

    .weixin-toolbar {
        display: flex;
        align-items: center;
        gap: 12px;
        margin-bottom: 12px;
    }

    .status-badge {
        display: inline-flex;
        align-items: center;
        padding: 4px 10px;
        border-radius: var(--app-radius-xs);
        font-size: 12px;
        line-height: 1;
        border: 1px solid var(--app-line);
        color: rgba(var(--app-text-rgb), 0.64);
        background: rgba(var(--app-text-rgb), 0.05);

        &.success {
            color: rgba(var(--app-text-rgb), 0.76);
            border-color: rgba(var(--app-text-rgb), 0.1);
            background: rgba(var(--app-text-rgb), 0.08);
        }

        &.pending {
            color: rgba(var(--app-text-rgb), 0.72);
            border-color: rgba(var(--app-text-rgb), 0.1);
            background: rgba(var(--app-text-rgb), 0.08);
        }

        &.danger {
            color: rgba(var(--app-text-rgb), 0.76);
            border-color: rgba(var(--app-text-rgb), 0.12);
            background: rgba(var(--app-text-rgb), 0.1);
        }
    }

    .meta-grid {
        display: grid;
        grid-template-columns: repeat(2, minmax(0, 1fr));
        gap: 10px;
        margin-bottom: 14px;

        @media (max-width: 720px) {
            grid-template-columns: 1fr;
        }
    }

    .qr-entry-hint {
        margin-bottom: 12px;
    }

    .meta-item {
        display: flex;
        flex-direction: column;
        gap: 4px;
        padding: 10px 12px;
        border-radius: var(--app-radius-sm);
        background: var(--app-bg-subtle);
        border: 1px solid var(--app-line);
    }

    .meta-item-full {
        grid-column: 1 / -1;
    }

    .meta-label {
        font-size: 12px;
        color: rgba(var(--app-text-rgb), 0.44);
    }

    .meta-value {
        font-size: 13px;
        color: var(--app-text);
        word-break: break-all;
    }

    .error-text {
        color: rgba(var(--app-text-rgb), 0.72);
        margin-bottom: 10px;
    }
}

:deep(.weixin-qr-dialog) {
    .el-dialog__body {
        padding-top: 12px;
    }
}

.qr-dialog-body {
    display: grid;
    grid-template-columns: minmax(420px, 1fr) minmax(300px, 360px);
    gap: 20px;

    @media (max-width: 900px) {
        grid-template-columns: 1fr;
    }
}

.qr-dialog-preview {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 100%;
    min-height: 520px;
    padding: 28px;
    border-radius: var(--app-radius-card);
    background: var(--app-bg-subtle);
    border: 1px solid var(--app-line);

    @media (max-width: 900px) {
        min-height: 360px;
        padding: 20px;
    }
}

.qr-dialog-image {
    display: block;
    width: min(100%, 520px);
    aspect-ratio: 1 / 1;
    object-fit: contain;
}

.qr-dialog-placeholder {
    display: flex;
    align-items: center;
    justify-content: center;
    width: min(100%, 520px);
    aspect-ratio: 1 / 1;
    border-radius: var(--app-radius-sm);
    color: rgba(var(--app-text-rgb), 0.52);
    background: var(--app-bg-muted);
    border: 1px dashed rgba(var(--app-text-rgb), 0.18);
}

.qr-dialog-side {
    display: flex;
    flex-direction: column;
    gap: 12px;
}

.qr-dialog-title {
    font-size: 20px;
    font-weight: 600;
    color: var(--app-text);
}

.qr-dialog-meta {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 10px;
    margin-top: 6px;

    @media (max-width: 900px) {
        grid-template-columns: 1fr;
    }
}

.qr-dialog-meta-item {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 12px;
    border-radius: var(--app-radius-sm);
    background: var(--app-bg-subtle);
    border: 1px solid var(--app-line);
}

.qr-dialog-meta-item-full {
    grid-column: 1 / -1;
}

.qr-dialog-footer {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
}
</style>
