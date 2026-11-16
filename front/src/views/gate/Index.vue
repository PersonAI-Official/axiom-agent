<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { ElMessage } from 'element-plus'
import apiList from '@/api/apiList'
import { ParticlesBg } from '@/components/particles-bg'
import { openExternalUrl, getSystemId } from '@/utils/tauri'
import { usePersonAiStore } from '@/views/ops/stores/personAi'

type ClientAuthConfig = {
    configured: boolean
    loggedIn: boolean
    baseUrl: string
    clientName: string
    authorizedClientId: string
    authorizedClientName: string
    missingConfigFields: string[]
}

type ServerAuthSession = {
    sessionId?: string
    clientId?: string
    clientName?: string
    status?: string
    token?: string
    refreshToken?: string
    publicKey?: string
    expiresAt?: string
    loginUrl?: string
}

const $api = apiList as any
const route = useRoute()
const router = useRouter()
const personAi = usePersonAiStore()

const brandPoints = [
    {
        title: '多智能体协同',
        text : '主智能体可创建专属子智能体，按角色分工自动委派任务，并行推进复杂运维工作。'
    },
    {
        title: '分层记忆系统',
        text : '原始 / 即时 / 短期 / 长期四级记忆，本地化持久存储，确保信息可追溯。'
    },
    {
        title: '技能与定时任务',
        text : '自定义技能动态扩展能力，配合计划任务，让智能体主动思考。'
    },
    {
        title: '安全告警监控',
        text : '服务器指标超阈值自动触发告警，运维智能体联动排查异常并回写结论。'
    },
    {
        title: '危险等级分级',
        text : '命令与脚本执行前自动五级危险分级，高风险需人工确认，非常危险直接拒绝。'
    },
    {
        title: '告警报告自动生成',
        text : '每条告警排查完成后自动生成分析报告并归档，便于事后复盘与追踪。'
    },
    {
        title: '告警自修复（可开关）',
        text : '可开启告警自动修复，在授权场景范围内自动处置故障，其余场景仅分析原因。'
    }
]

const authLoading = ref(false)
const creatingClientSession = ref(false)
const pollingClientSession = ref(false)
const clientSessionId = ref('')
const systemName = ref('')
let clientAuthWindow: Window | null = null
const clientAuthConfig = ref<ClientAuthConfig>({
    configured: false,
    loggedIn: false,
    baseUrl: '',
    clientName: '',
    authorizedClientId: '',
    authorizedClientName: '',
    missingConfigFields: []
})
let clientAuthPollTimer: number | null = null

const agreementChecked = ref(false)
const showAgreementDialog = ref(false)
const submittingAgreement = ref(false)

const agreementRuleItems = [
    '你已合法取得所接入模型 API、账号、密钥和额度的授权；',
    '你承诺仅在已取得上游服务商、模型服务提供方或相关权利方合法授权的范围内使用其 API、账号、密钥、额度及服务能力，不进行未经理授权的转载、倒卖、分销或其他违规商业使用。',
    '如向中华人民共和国境内公众提供生成式人工智能服务，你将依法履行备案登记、安全评估、内容安全、投诉举报、生成合成内容标识、日志留存、个人信息保护等合规义务；',
    '你承诺不会利用本系统实施、协助实施或变相实施违反适用法律法规、监管要求、平台规则、社会公共利益或第三方合法权益的行为。',
    '你理解本合规提醒仅用于风险提示，不构成法律意见、合规审查结论或对你使用本系统行为合法性的保证；你应根据实际业务场景自行咨询专业法律或合规顾问。'
]

const resolveRedirectTarget = (): string => {
    const redirect = route.query.redirect
    if (typeof redirect === 'string' && redirect.startsWith('/')) {
        return redirect
    }
    if (Array.isArray(redirect) && redirect[0] && redirect[0].startsWith('/')) {
        return redirect[0]
    }
    return '/ops'
}

const resolveCurrentSystemId = (): string => {
    const routeSystemId = route.query.systemId
    if (typeof routeSystemId === 'string' && routeSystemId.trim()) {
        return routeSystemId.trim()
    }
    if (Array.isArray(routeSystemId) && routeSystemId[0] && String(routeSystemId[0]).trim()) {
        return String(routeSystemId[0]).trim()
    }

    const searchSystemId = new URLSearchParams(window.location.search).get('systemId')
    if (searchSystemId && searchSystemId.trim()) {
        return searchSystemId.trim()
    }

    const hash = window.location.hash || ''
    const queryIndex = hash.indexOf('?')
    if (queryIndex >= 0) {
        const hashSystemId = new URLSearchParams(hash.slice(queryIndex + 1)).get('systemId')
        if (hashSystemId && hashSystemId.trim()) {
            return hashSystemId.trim()
        }
    }

    return ''
}

const appendSystemIdToTarget = (target: string): string => {
    const systemId = resolveCurrentSystemId()
    if (!systemId || !target.startsWith('/')) {
        return target
    }

    const [path, hashFragment = ''] = target.split('#', 2)
    const [pathname, search = ''] = path.split('?', 2)
    const params = new URLSearchParams(search)
    if (!params.get('systemId')) {
        params.set('systemId', systemId)
    }

    const resolvedPath = params.toString() ? `${pathname}?${params.toString()}` : pathname
    return hashFragment ? `${resolvedPath}#${hashFragment}` : resolvedPath
}

const clientAuthStatusText = computed(() => {
    if (authLoading.value) {
        return '正在读取 Person-AI 连接配置...'
    }
    if (pollingClientSession.value) {
        return '浏览器登录中，正在轮询 Person-AI 会话状态...'
    }
    if (clientAuthConfig.value.loggedIn) {
        return '本地已保存 Person-AI 登录凭据，正在返回。'
    }
    if (!clientAuthConfig.value.configured) {
        return '当前未配置 Person-AI 服务地址，暂时无法登录。'
    }
    return '请完成浏览器授权；该步骤只影响 Person-AI 云端能力，不影响本地模型与版本更新。'
})

const missingConfigLabel = computed(() => {
    if (!clientAuthConfig.value.missingConfigFields.length) {
        return ''
    }
    return clientAuthConfig.value.missingConfigFields.join('、')
})

const clearClientAuthPolling = () => {
    if (clientAuthPollTimer !== null) {
        window.clearTimeout(clientAuthPollTimer)
        clientAuthPollTimer = null
    }
}

const closeClientAuthWindow = () => {
    if (clientAuthWindow && !clientAuthWindow.closed) {
        clientAuthWindow.close()
    }
    clientAuthWindow = null
}

const navigateAfterLogin = async () => {
    const target = appendSystemIdToTarget(resolveRedirectTarget())
    await router.replace(target)
}

const loadClientAuthConfig = async () => {
    authLoading.value = true
    try {
        const serverAuthStatus = await $api.serverAuth.getStatus()
        const rawBaseUrl = String(serverAuthStatus?.baseUrl || '')
        const missingConfigFields = rawBaseUrl ? [] : ['server_auth_base_url']

        clientAuthConfig.value = {
            configured: missingConfigFields.length === 0,
            loggedIn: Boolean(serverAuthStatus?.loggedIn),
            baseUrl: rawBaseUrl,
            clientName: String(serverAuthStatus?.clientName || ''),
            authorizedClientId: String(serverAuthStatus?.authorizedClientId || ''),
            authorizedClientName: String(serverAuthStatus?.authorizedClientName || ''),
            missingConfigFields
        }

        if (clientAuthConfig.value.loggedIn) {
            clearClientAuthPolling()
            pollingClientSession.value = false
            clientSessionId.value = ''
        }
    } catch (error: unknown) {
        const message = error instanceof Error ? error.message : '读取客户端登录配置失败'
        ElMessage.error(message)
        clientAuthConfig.value = {
            configured: false,
            loggedIn: false,
            baseUrl: '',
            clientName: '',
            authorizedClientId: '',
            authorizedClientName: '',
            missingConfigFields: ['server_auth_base_url']
        }
    } finally {
        authLoading.value = false
    }
}

const pollClientSession = async (sessionId: string) => {
    try {
        const session = (await $api.serverAuth.getSession(sessionId)) as ServerAuthSession

        if (session.status === 'completed') {
            if (!session.token || !session.publicKey || !session.clientId) {
                throw new Error('登录已完成，但返回结果不完整')
            }

            await $api.serverAuth.saveResult({
                token: session.token,
                refreshToken: session.refreshToken,
                publicKey: session.publicKey,
                clientId: session.clientId,
                clientName: session.clientName || clientAuthConfig.value.clientName
            })
            clearClientAuthPolling()
            closeClientAuthWindow()
            pollingClientSession.value = false
            clientSessionId.value = ''
            await personAi.ensureLoaded(true)
            await loadClientAuthConfig()

            if (clientAuthConfig.value.loggedIn) {
                ElMessage.success('登录成功')
                if (agreementChecked.value) {
                    await saveAgreementAcceptance()
                }
                await navigateAfterLogin()
            } else {
                ElMessage.error('登录已完成，但本地后端保存失败')
            }
            return
        }

        if (session.status === 'cancelled') {
            clearClientAuthPolling()
            closeClientAuthWindow()
            pollingClientSession.value = false
            clientSessionId.value = ''
            ElMessage.warning('登录已取消')
            return
        }

        if (session.status === 'expired') {
            clearClientAuthPolling()
            closeClientAuthWindow()
            pollingClientSession.value = false
            clientSessionId.value = ''
            ElMessage.warning('登录会话已过期，请重新登录')
            return
        }

        clientAuthPollTimer = window.setTimeout(() => {
            void pollClientSession(sessionId)
        }, 1500)
    } catch (error: unknown) {
        clearClientAuthPolling()
        closeClientAuthWindow()
        pollingClientSession.value = false
        clientSessionId.value = ''
        const message = error instanceof Error ? error.message : '轮询客户端登录状态失败'
        ElMessage.error(message)
    }
}

const handleStartClientAuth = async () => {
    if (creatingClientSession.value || pollingClientSession.value) {
        return
    }

    try {
        creatingClientSession.value = true
        const session = (await $api.serverAuth.createSession()) as ServerAuthSession
        const loginUrl = String(session?.loginUrl || '')

        if (!session.sessionId || !loginUrl) {
            throw new Error('客户端登录会话创建成功，但返回信息不完整')
        }

        clientSessionId.value = session.sessionId
        pollingClientSession.value = true

        const win = await openExternalUrl(loginUrl, 'axiom-agent-client-auth')
        if (!win) {
            // Tauri 环境下 openExternalUrl 返回 null（系统浏览器无法获取窗口引用），属正常情况
            // 浏览器环境下返回 null 表示被弹窗拦截器拦截
            if (!('__TAURI_INTERNALS__' in window)) {
                throw new Error('浏览器拦截了登录窗口，请允许弹窗后重试')
            }
        }
        clientAuthWindow = win
        if (clientAuthWindow) {
            clientAuthWindow.focus()
        }

        await pollClientSession(session.sessionId)
    } catch (error: unknown) {
        closeClientAuthWindow()
        pollingClientSession.value = false
        clientSessionId.value = ''
        const message = error instanceof Error ? error.message : '创建客户端登录会话失败'
        ElMessage.error(message)
    } finally {
        creatingClientSession.value = false
    }
}

const saveAgreementAcceptance = async () => {
    try {
        submittingAgreement.value = true
        await $api.config.updateSystemConfig({
            userAgreement: true,
        })
    } catch {
        // ignore - agreement save failure shouldn't block login
    } finally {
        submittingAgreement.value = false
    }
}

const handleCancelClientAuth = async () => {
    if (!clientSessionId.value) {
        return
    }

    try {
        await $api.serverAuth.cancelSession(clientSessionId.value)
        clearClientAuthPolling()
        closeClientAuthWindow()
        pollingClientSession.value = false
        clientSessionId.value = ''
        ElMessage.success('已取消登录')
    } catch (error: unknown) {
        const message = error instanceof Error ? error.message : '取消登录失败'
        ElMessage.error(message)
    }
}

onMounted(async () => {
    // 查询系统名称（systemId 由后端自动生成）
    try {
        systemName.value = await getSystemId()
    } catch {
        systemName.value = ''
    }
    await loadClientAuthConfig()
    if (clientAuthConfig.value.loggedIn) {
        await navigateAfterLogin()
    }
})

onBeforeUnmount(() => {
    clearClientAuthPolling()
    closeClientAuthWindow()
})
</script>

<template>
    <div class="gate-page">
      <ParticlesBg
        class="hero-bg"
        :quantity="100"
        :ease="100"
        :color="'#000'"
        :staticity="10"
        refresh
      />
        <div class="gate-shell">
            <section class="brand-panel">
                <div class="brand-header">
                    <img class="brand-logo" src="/logo.ico" alt="axiom运维智能体" />
                    <div>
                        <div class="brand-name">axiom运维智能体</div>
                        <div class="brand-tagline">基于 ReactAgent 架构的个人 AI 助手系统，让智能体真正成为你的数字分身。</div>
                    </div>
                </div>
                <div class="brand-points">
                    <el-carousel
                        class="brand-carousel"
                        height="132px"
                        direction="horizontal"
                        :interval="4500"
                        indicator-position="outside"
                        arrow="never"
                        pause-on-hover
                    >
                        <el-carousel-item
                            v-for="(point, index) in brandPoints"
                            :key="index"
                        >
                            <div class="brand-point">
                                <span class="point-title">{{ point.title }}</span>
                                <span class="point-text">{{ point.text }}</span>
                            </div>
                        </el-carousel-item>
                    </el-carousel>
                </div>
            </section>
            <div class="gate-card">
                <div class="gate-title">连接 Person-AI</div>
                <div class="gate-desc">{{ clientAuthStatusText }}</div>
                <div class="gate-meta">
                    <div class="gate-meta-item">客户端名称：{{ systemName || '加载中...' }}</div>
                    <div class="gate-meta-item">服务端地址：{{ clientAuthConfig.baseUrl || '未配置' }}</div>
                </div>
                <div v-if="missingConfigLabel" class="gate-warning">
                    缺少配置项：{{ missingConfigLabel }}。请先在「设置 → 模型配置 → Person-AI Provider」中填写服务地址，再发起登录。
                </div>
                <div class="gate-agreement">
                    <el-checkbox v-model="agreementChecked">我已阅读并同意</el-checkbox>
                    <span class="agreement-link" @click="showAgreementDialog = true">《用户协议》</span>
                </div>
                <div class="gate-actions">
                    <el-button
                        type="primary"
                        :loading="creatingClientSession || authLoading"
                        :disabled="!clientAuthConfig.configured || pollingClientSession || !agreementChecked"
                        @click="handleStartClientAuth"
                    >
                        登录 Person-AI
                    </el-button>
                    <el-button
                        v-if="pollingClientSession && clientSessionId"
                        @click="handleCancelClientAuth"
                    >
                        取消登录
                    </el-button>
                </div>
            </div>
        </div>

        <el-dialog
            v-model="showAgreementDialog"
            title="用户协议"
            width="640px"
            class="gate-agreement-dialog"
            align-center
        >
            <div class="agreement-view-content">
                <div class="agreement-intro">
                    请仔细阅读以下合规声明。勾选即表示您已阅读并同意以下内容。
                </div>
                <div class="agreement-rules">
                    <div v-for="(item, index) in agreementRuleItems" :key="index" class="agreement-rule">
                        <span class="rule-index">{{ index + 1 }}.</span>
                        <span>{{ item }}</span>
                    </div>
                </div>
            </div>
            <template #footer>
                <el-button type="primary" @click="showAgreementDialog = false">我知道了</el-button>
            </template>
        </el-dialog>
    </div>
</template>

<style scoped lang="scss">
.gate-page {
    min-height: 100vh;
    padding: 24px;
    box-sizing: border-box;
    background: var(--app-bg-muted);
    color: var(--app-text);
    font-family: 'SF Pro Display', 'SF Pro Text', 'PingFang SC', 'Helvetica Neue', sans-serif;
    display: flex;
    align-items: center;
    justify-content: center;
    position: relative;
    overflow: hidden;
}

.gate-shell {
    width: min(1040px, 100%);
    display: grid;
    grid-template-columns: minmax(280px, 360px) minmax(0, 1fr);
    gap: 24px;
    align-items: stretch;
}

.hero-bg {
  position: absolute;
  top: 0;
  left: 0;
  width: 100%;
  height: 100%;
  z-index: 0;
  pointer-events: none;
}

.brand-panel {
    padding: 36px;
    border-radius: var(--app-radius-card);
    background: var(--app-white);
    border: 1px solid var(--app-line-dark);
    color: var(--app-text);
    display: flex;
    flex-direction: column;
    position: relative;
    overflow: hidden;
}

.brand-header {
    display: flex;
    align-items: center;
    gap: 18px;
    position: relative;
    z-index: 1;
}

.brand-logo {
    width: 60px;
    height: 60px;
    border-radius: var(--app-radius-card);
    background: var(--app-bg-subtle);
    padding: 10px;
    box-sizing: border-box;
}

.brand-name {
    font-size: 26px;
    font-weight: 700;
    letter-spacing: -0.02em;
    color: var(--app-text);
    white-space: nowrap;
}

.brand-tagline {
    margin-top: 4px;
    font-size: 14px;
    line-height: 1.65;
    color: var(--app-text-secondary);
}

.brand-points {
    margin-top: 32px;
    display: flex;
    flex-direction: column;
    gap: 16px;
    position: relative;
    z-index: 1;
}

.brand-carousel {
    width: 100%;

    :deep(.el-carousel__container) {
        border-radius: var(--app-radius-sm);
    }

    :deep(.el-carousel__indicators--outside) {
        margin-top: 14px;
    }

    :deep(.el-carousel__indicator--horizontal .el-carousel__button) {
        width: 14px;
        height: 4px;
        border-radius: var(--app-radius-xs);
        background: rgba(var(--app-text-rgb), 0.18);
        opacity: 1;
        transition: background 0.3s ease, width 0.3s ease;
    }

    :deep(.el-carousel__indicator--horizontal.is-active .el-carousel__button) {
        width: 26px;
        background: var(--app-text);
    }
}

.brand-point {
    padding: 20px;
    border-radius: var(--app-radius-sm);
    background: var(--app-bg-subtle);
    border: 1px solid var(--app-line);
    display: flex;
    flex-direction: column;
    gap: 8px;
    box-sizing: border-box;
    height: 100%;
    justify-content: center;
}

.point-title {
    font-size: 15px;
    font-weight: 600;
    color: var(--app-text);
    letter-spacing: 0.02em;
}

.point-text {
    font-size: 13px;
    line-height: 1.75;
    color: var(--app-text-secondary);
}

.gate-card {
    padding: 36px;
    border-radius: var(--app-radius-card);
    background: var(--app-white);
    border: 1px solid var(--app-line-dark);
    display: flex;
    flex-direction: column;
    min-height: 100%;
}

.gate-title {
    font-size: 30px;
    font-weight: 700;
    color: var(--app-text);
    letter-spacing: -0.02em;
}

.gate-desc {
    margin-top: 10px;
    font-size: 15px;
    line-height: 1.7;
    color: var(--app-text-secondary);
}

.gate-meta {
    margin-top: 20px;
    padding: 18px;
    background: var(--app-bg-subtle);
    border-radius: var(--app-radius-sm);
    border: 1px solid var(--app-line);
}

.gate-meta-item {
    display: flex;
    align-items: center;
    gap: 10px;
    font-size: 14px;
    color: var(--app-text-secondary);

    &:not(:last-child) {
        margin-bottom: 10px;
    }

    &::before {
        content: '';
        width: 8px;
        height: 8px;
        border-radius: 50%;
        background: var(--app-text-tertiary);
        flex-shrink: 0;
    }
}

.gate-warning {
    margin-top: 16px;
    padding: 16px 18px;
    border-radius: var(--app-radius-sm);
    background: rgba(var(--app-warning-rgb), 0.08);
    color: var(--app-warning-text);
    font-size: 14px;
    line-height: 1.7;
    border: 1px solid rgba(var(--app-warning-rgb), 0.22);
}

.gate-actions {
    margin-top: auto;
    padding-top: 20px;
    display: flex;
    gap: 12px;
    flex-wrap: wrap;
}

.gate-agreement {
    margin-top: 16px;
    display: flex;
    align-items: center;
    gap: 4px;
    font-size: 14px;
    color: var(--app-text-secondary);
    padding: 14px 16px;
    background: var(--app-bg-subtle);
    border: 1px solid var(--app-line);
    border-radius: var(--app-radius-sm);

    :deep(.el-checkbox__label) {
        color: var(--app-text-secondary);
        font-size: 14px;
    }

    :deep(.el-checkbox__input.is-checked+.el-checkbox__label) {
        color: var(--app-text);
    }
}

.agreement-link {
    color: var(--app-text);
    cursor: pointer;
    font-size: 14px;
    font-weight: 500;
    text-decoration: underline;
    transition: color 0.2s ease;

    &:hover {
        color: var(--app-text-secondary);
    }
}

.agreement-view-content {
    display: flex;
    flex-direction: column;
    gap: 16px;
}

.agreement-intro {
    color: var(--app-text-secondary);
    font-size: 14px;
    line-height: 1.7;
}

.agreement-rules {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 16px;
    border: 1px solid var(--app-line);
    border-radius: var(--app-radius-sm);
    background: var(--app-bg-subtle);
}

.agreement-rule {
    display: flex;
    gap: 8px;
    font-size: 14px;
    line-height: 1.7;
    color: var(--app-text-secondary);
}

.rule-index {
    flex: 0 0 auto;
    font-weight: 600;
    color: var(--app-text);
}

:deep(.el-button) {
    border-radius: var(--app-radius-sm);
    padding: 12px 24px;
    font-weight: 500;
    font-size: 14px;
}

@media (max-width: 900px) {
    .gate-page {
        padding: 14px;
    }

    .gate-shell {
        grid-template-columns: 1fr;
    }

    .brand-panel,
    .gate-card {
        padding: 22px;
    }

    .brand-header {
        align-items: flex-start;
    }

    .brand-name {
        font-size: 22px;
    }
}
</style>
