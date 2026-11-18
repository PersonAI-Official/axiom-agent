import { ref } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import serverAuth from '@/api/moudels/serverAuth'
import { isTauri, openExternalUrl } from '@/utils/tauri'
import { usePersonAiStore } from '@/views/ops/stores/personAi'

/**
 * Person-AI 网页登录控制器。
 *
 * 与参考实现（person-git-repository-manager）一致：**建会话与拉起系统浏览器都由
 * 后端命令完成**，授权完成后也由后端把凭据落库；前端只负责发起、轮询状态与展示。
 *
 * 状态放在模块级：即使用户在等待授权时离开设置页，登录流程仍然继续，
 * 下一次进入设置页或积分页会直接看到已登录状态。
 */
const POLL_INTERVAL_MS = 1500
const LOGIN_TIMEOUT_MS = 10 * 60 * 1000

const starting = ref(false)
const waiting = ref(false)
/** 当前登录页地址，用于“重新打开浏览器 / 复制链接” */
const loginUrl = ref('')
/** 后端是否已成功拉起系统浏览器（false 时界面提示手动打开） */
const browserOpened = ref(true)

let sessionId = ''
let pollTimer: number | null = null
let pollStartedAt = 0

function clearPollTimer() {
    if (pollTimer !== null) {
        window.clearTimeout(pollTimer)
        pollTimer = null
    }
}

function stopWaiting() {
    clearPollTimer()
    sessionId = ''
    waiting.value = false
    loginUrl.value = ''
    browserOpened.value = true
}

/** 打不开浏览器时把登录地址交给用户，避免界面停在「等待浏览器授权」却无事发生 */
function showManualOpenHint(targetUrl: string, reason?: string) {
    if (!targetUrl) return
    const detail = reason ? `无法自动打开浏览器：${reason}\n\n` : '浏览器没有自动弹出。\n\n'
    void ElMessageBox.alert(
        `${detail}请复制以下地址到浏览器中打开（完成后本页会自动刷新登录状态）：\n${targetUrl}`,
        '请在浏览器中完成授权',
        { confirmButtonText: '知道了' },
    ).catch(() => undefined)
}

/** 在系统默认浏览器打开当前登录页（浏览器未弹出时重试） */
async function openLoginPage() {
    const targetUrl = loginUrl.value
    if (!targetUrl) return false
    try {
        const win = await openExternalUrl(targetUrl, 'axiom-agent-client-auth')
        if (!win && !isTauri) {
            ElMessage.error('浏览器拦截了登录窗口，请允许弹窗后重试')
            return false
        }
        win?.focus()
        return true
    } catch (error: unknown) {
        const message = error instanceof Error ? error.message : '打开系统浏览器失败'
        ElMessage.error(message)
        showManualOpenHint(targetUrl, message)
        return false
    }
}

async function pollSession(id: string) {
    if (!waiting.value || sessionId !== id) return

    try {
        const session = await serverAuth.getSession(id)
        if (!waiting.value || sessionId !== id) return

        if (session.status === 'completed') {
            // 凭据已由后端命令落库，这里只需刷新 Provider 状态
            stopWaiting()

            const personAi = usePersonAiStore()
            await personAi.ensureLoaded(true)
            if (personAi.loggedIn) {
                ElMessage.success('Person-AI 登录成功')
            } else {
                ElMessage.error('登录已完成，但本地保存失败，请重试')
            }
            return
        }

        if (session.status === 'cancelled') {
            stopWaiting()
            ElMessage.warning('Person-AI 登录已取消')
            return
        }

        if (session.status === 'expired') {
            stopWaiting()
            ElMessage.warning('Person-AI 登录会话已过期，请重新登录')
            return
        }

        if (Date.now() - pollStartedAt > LOGIN_TIMEOUT_MS) {
            stopWaiting()
            ElMessage.warning('Person-AI 登录超时，请重新点击登录')
            return
        }

        pollTimer = window.setTimeout(() => {
            void pollSession(id)
        }, POLL_INTERVAL_MS)
    } catch (error: unknown) {
        stopWaiting()
        const message = error instanceof Error ? error.message : '查询 Person-AI 登录状态失败'
        ElMessage.error(message)
    }
}

/**
 * 创建登录会话（浏览器由后端命令拉起），随后后台轮询授权结果。
 * @returns 是否已成功创建会话（会话状态在后台继续轮询）
 */
async function startLogin(): Promise<boolean> {
    if (starting.value || waiting.value) return false

    starting.value = true
    try {
        const session = await serverAuth.createSession()
        const targetUrl = String(session?.loginUrl || '').trim()
        if (!session?.sessionId) {
            throw new Error('Person-AI 登录会话创建失败，请重试')
        }

        sessionId = session.sessionId
        pollStartedAt = Date.now()
        loginUrl.value = targetUrl
        browserOpened.value = session.browserOpened !== false
        waiting.value = true

        // 后端未能拉起浏览器时，直接把登录地址交给用户手动打开
        if (!browserOpened.value) {
            showManualOpenHint(targetUrl, '后端未能启动系统浏览器')
        }
        void pollSession(session.sessionId)
        return true
    } catch (error: unknown) {
        stopWaiting()
        const message = error instanceof Error ? error.message : '创建 Person-AI 登录会话失败'
        ElMessage.error(message)
        return false
    } finally {
        starting.value = false
    }
}

/** 浏览器没有弹出时，重新打开当前登录页 */
async function reopenLoginPage(): Promise<boolean> {
    if (!waiting.value || !loginUrl.value) return false
    return openLoginPage()
}

/** 取消等待中的登录（同时通知服务端作废会话） */
async function cancelLogin() {
    const id = sessionId
    stopWaiting()
    if (!id) return
    try {
        await serverAuth.cancelSession(id)
        ElMessage.success('已取消 Person-AI 登录')
    } catch {
        // 取消失败不影响本地状态：会话会由服务端自行过期
    }
}

export function usePersonAiLogin() {
    return { starting, waiting, loginUrl, browserOpened, startLogin, cancelLogin, reopenLoginPage }
}
