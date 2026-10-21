/**
 * Tauri IPC 适配层
 *
 * 替代 axios HTTP 调用，通过 Tauri invoke 与 Rust 后端直接通信。
 * 自动解析 Rust 端 Res<T> 响应格式 ({code, msg, data})，
 * 成功时返回 data，失败时弹出提示并抛出错误。
 *
 * Mock 模式：VITE_MOCK=true 时拦截所有调用，返回静态数据。
 */

import { invoke } from '@tauri-apps/api/core'
import { ElMessage, ElMessageBox } from 'element-plus'
import { useDebounceFn } from '@vueuse/core'
import { isMock } from '@/mock'

/** Rust 端 Res<T> 响应结构 */
interface Res<T> {
    code: number
    msg: string
    data: T | null
}

/** invoke 错误（Rust 端 AppError 序列化后） */
interface InvokeError {
    code?: number
    msg?: string
}

// FIX: 多个 invoke 同时失败时重复弹窗
let errorDialogShowing = false

/**
 * 调用 Tauri command 并自动解包 Res<T>
 *
 * 对应原 axios 拦截器的成功/错误处理逻辑：
 * - code === 200 → 返回 data
 * - code !== 200 → 弹出错误提示，抛出错误
 *
 * @param command Rust 端 #[tauri::command] 函数名（snake_case）
 * @param args    传给 Rust 函数的参数对象
 * @returns       Res<T>.data 的值
 *
 * @example
 * const list = await invokeCommand<AiAgentVo[]>('list_agents', { keyword: 'test' })
 */
export async function invokeCommand<T = unknown>(
    command: string,
    args?: Record<string, unknown>
): Promise<T> {
    // Mock 模式：直接返回静态数据（动态引入，避免 mock 数据进入生产包）
    if (isMock) {
        const { handleMockCommand } = await import('@/mock/mockInvoke')
        return handleMockCommand<T>(command, args)
    }

    try {
        const res = await invoke<Res<T>>(command, args)

        // 成功响应
        if (res.code === 200) {
            return res.data as T
        }

        // 业务错误（code !== 200）
        handleBusinessError(res.code, res.msg)
        throw new Error(res.msg || `命令 ${command} 执行失败`)
    } catch (err: unknown) {
        // Tauri invoke 层错误（Rust 返回 Err(AppError)）
        if (err instanceof Error) {
            // 尝试解析 JSON 格式的错误（Rust AppError 序列化）
            const parsed = tryParseInvokeError(err.message)
            if (parsed) {
                handleBusinessError(parsed.code, parsed.msg)
                throw new Error(parsed.msg || `命令 ${command} 执行失败`)
            }
            // 非 JSON 格式的原生错误
            if (!errorDialogShowing) {
                ElMessage.error(err.message || `命令 ${command} 执行失败`)
            }
            throw err
        }
        // 非 Error 的 reject：Rust 侧 `Err(AppError)` 经 serde 序列化为普通对象 `{ code, message }`
        // （见 src-tauri/src/error.rs 的 Serialize 实现）。若不在此归一化，后端错误文案会一路丢失，
        // 调用方只能拿到 `[object Object]`（看板组件、面板均受影响）。
        const raw = err as { code?: number; message?: string; msg?: string } | null | undefined
        const message = typeof raw?.message === 'string' && raw.message
            ? raw.message
            : (typeof raw?.msg === 'string' ? raw.msg : '')
        if (message) {
            const code = typeof raw?.code === 'number' ? raw.code : 500
            handleBusinessError(code, message)
            // 抛出真 Error（`err.message` 可读），同时保留 code/msg 字段，兼容既有 `error?.msg` 取值写法
            const error = new Error(message) as Error & { code?: number; msg?: string }
            error.code = code
            error.msg = message
            throw error
        }
        throw err
    }
}

/**
 * 调用 Tauri command（不自动解包，返回完整 Res<T>）
 *
 * 用于需要检查 code 或 msg 的场景。
 */
export async function invokeRaw<T = unknown>(
    command: string,
    args?: Record<string, unknown>
): Promise<Res<T>> {
    // Mock 模式（动态引入，避免 mock 数据进入生产包）
    if (isMock) {
        const { handleMockRaw } = await import('@/mock/mockInvoke')
        return handleMockRaw<T>(command, args)
    }
    return await invoke<Res<T>>(command, args)
}

/**
 * 处理业务错误（对应原 axios response 拦截器）
 */
function handleBusinessError(code: number, msg: string): void {
    if (code === 501) {
        // 未授权，跳转登录（保留原逻辑）
        if (!errorDialogShowing) {
            errorDialogShowing = true
            const debouncedFn = useDebounceFn(() => {
                ElMessageBox.alert(msg, {
                    title: '提示',
                    confirmButtonText: '确定',
                    type: 'warning',
                }).then(() => {
                    // 桌面模式下无登录页，仅提示
                    errorDialogShowing = false
                }).catch(() => {
                    errorDialogShowing = false
                })
            }, 300)
            debouncedFn()
        }
    } else {
        if (!errorDialogShowing) {
            errorDialogShowing = true
            ElMessage.error(msg || '操作失败')
            // 使用 setTimeout 避免短时间内多个错误弹窗
            setTimeout(() => { errorDialogShowing = false }, 300)
        }
    }
}

/**
 * 尝试将 invoke 错误消息解析为 InvokeError
 * Rust AppError 序列化后为 JSON: {"code": 500, "msg": "..."}
 */
function tryParseInvokeError(message: string): InvokeError | null {
    try {
        // Tauri v2 invoke error 格式: `Command "xxx" returned error: {"code":500,"msg":"..."}`
        // 或直接为 JSON 字符串
        const jsonStart = message.indexOf('{')
        if (jsonStart >= 0) {
            const jsonStr = message.substring(jsonStart)
            const parsed = JSON.parse(jsonStr)
            if (parsed && typeof parsed.code === 'number') {
                return parsed as InvokeError
            }
        }
        return null
    } catch {
        return null
    }
}
