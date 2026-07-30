/**
 * 首屏引导状态缓存
 *
 * Tauri 模式下后端 get_bootstrap_status 一次返回 systemId + 登录态 + token 状态，
 * 替代首屏 get_system_id / get_server_auth_status / get_token_status 的串行 IPC。
 * 登录（saveResult）与登出（logout）成功后由 serverAuth API 模块负责清除缓存。
 */

import { invokeCommand } from '@/utils/invoke'
import { isTauri } from '@/utils/tauri'

export interface BootstrapStatus {
    systemId: string
    loggedIn: boolean
    hasToken: boolean
    tokenValid: boolean
    expired: boolean
}

let cache: BootstrapStatus | null = null
let pending: Promise<BootstrapStatus | null> | null = null

export function clearBootstrapStatus(): void {
    cache = null
}

export async function ensureBootstrapStatus(): Promise<BootstrapStatus | null> {
    if (!isTauri) {
        return null
    }
    if (cache) {
        return cache
    }
    if (!pending) {
        pending = invokeCommand<BootstrapStatus>('get_bootstrap_status')
            .then((status) => {
                cache = status
                return status
            })
            .catch((err) => {
                console.error('获取引导状态失败:', err)
                return null
            })
            .finally(() => {
                pending = null
            })
    }
    return pending
}
