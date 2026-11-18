import { invokeCommand } from '@/utils/invoke'
import { clearBootstrapStatus } from '@/utils/bootstrap'

export type ServerAuthStatus = {
    configured: boolean
    loggedIn: boolean
    baseUrl: string
    clientName: string
    authorizedClientId: string
    authorizedClientName: string
}

export type ServerAuthSession = {
    sessionId: string
    clientId: string
    clientName: string
    status: string
    token: string
    refreshToken: string
    publicKey: string
    expiresAt: string
    loginUrl: string
    /** 后端是否已成功拉起系统浏览器 */
    browserOpened?: boolean
}

export type ServerAuthTokenStatus = {
    hasToken: boolean
    valid: boolean
    expired: boolean
    expiresAt: string
    expiresIn: number | null
    subject: string
    role: string
}

export type ServerAuthAccountInfo = {
    username: string
    vipLevel: number
    remainingTokens: number
    avatarUrl: string | null
}

const serverAuth = {
    getStatus() {
        return invokeCommand<ServerAuthStatus>('get_server_auth_status')
    },
    getTokenStatus() {
        return invokeCommand<ServerAuthTokenStatus>('get_token_status')
    },
    createSession() {
        return invokeCommand<ServerAuthSession>('create_auth_session')
    },
    getSession(sessionId: string) {
        return invokeCommand<ServerAuthSession>('get_auth_session', { sessionId })
    },
    cancelSession(sessionId: string) {
        return invokeCommand<boolean>('cancel_auth_session', { sessionId })
    },
    saveResult(payload: {
        token: string
        refreshToken?: string
        publicKey: string
        clientId: string
        clientName?: string
    }) {
        return invokeCommand<boolean>('save_auth_result', { req: payload }).then((res) => {
            clearBootstrapStatus()
            return res
        })
    },
    logout() {
        return invokeCommand<boolean>('logout_server_auth').then((res) => {
            clearBootstrapStatus()
            return res
        })
    },
    getAccountInfo() {
        return invokeCommand<ServerAuthAccountInfo>('get_account_info')
    }
}

export default serverAuth
