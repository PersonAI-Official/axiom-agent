<script setup lang="ts">
/**
 * 启动自动检查更新 + 左下角更新提示
 *
 * 打开桌面程序后（后端就绪并稍作延迟）静默调用 check_update；
 * 发现有新版本时在左下角弹出提示卡片：「安装更新」/「稍后」。
 * 下载与安装复用后端 updater 命令，进度通过 update:status-changed 事件跟踪。
 * 仅 Tauri 环境生效；浏览器 / Mock 模式不渲染。
 */
import { onMounted, onUnmounted, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { ElMessage, ElMessageBox } from 'element-plus'
import { Info, X } from 'lucide-vue-next'
import { isTauri, desktopReadyPromise } from '@/utils/tauri'
import { invokeRaw } from '@/utils/invoke'
import apiList from '@/api/apiList'
import {
    markToastOwnedDownload,
    isToastOwnedDownload,
    type UpdateStatus,
} from '@/api/moudels/updater'

const $api = apiList as any
const route = useRoute()
const isLinux = /Linux/i.test(navigator.userAgent) && !/Android/i.test(navigator.userAgent)
const isMacOS = /Macintosh|Mac OS/i.test(navigator.userAgent)

/// 启动后延迟检查，避免与初始化请求和首屏渲染抢资源
const STARTUP_CHECK_DELAY_MS = 2500

const UPDATE_STATUS_EVENT = 'update:status-changed'

type ToastMode = 'available' | 'downloading' | 'error' | 'installing'

const visible = ref(false)
const mode = ref<ToastMode>('available')
const version = ref('')
const progress = ref(0)
const errorMessage = ref('')
/// 本次会话内用户已点「稍后」则不再自动弹出
const dismissed = ref(false)
/// 启动检查失败（网络异常 / 服务端地址未配置）时，登录完成进入主界面后补查一次
/// （版本接口无需登录，此处仅作为失败重试时机）
const startupCheckFailed = ref(false)

let unlisten: UnlistenFn | null = null
let checkTimer: ReturnType<typeof setTimeout> | undefined

/// 更新状态事件统一入口（无论状态由本组件还是设置页触发）
function applyStatus(status: UpdateStatus) {
    switch (status.type) {
    case 'updateAvailable':
        if (dismissed.value) break
        mode.value = 'available'
        version.value = status.version || ''
        visible.value = true
        break
    case 'downloading':
        // 已关闭提示则不打扰，下载完成后仍会弹出安装确认
        if (dismissed.value) break
        mode.value = 'downloading'
        version.value = status.version || version.value
        progress.value = Math.round(status.progress || 0)
        visible.value = true
        break
    case 'downloaded':
        if (isToastOwnedDownload()) {
            markToastOwnedDownload(false)
            promptInstall()
        } else if (visible.value) {
            // 设置页发起的下载由设置页引导安装
            visible.value = false
        }
        break
    case 'installing':
        mode.value = 'installing'
        visible.value = !dismissed.value
        break
    case 'error':
        if (isToastOwnedDownload()) {
            markToastOwnedDownload(false)
            errorMessage.value = status.message || '更新下载失败'
            mode.value = 'error'
            visible.value = !dismissed.value
        } else if (visible.value && mode.value === 'downloading') {
            visible.value = false
        }
        break
    }
}

/// 「安装更新」：先确保后端处于可下载状态（错误重试场景需重新检查），再后台下载
async function installUpdate() {
    try {
        const res = await invokeRaw<UpdateStatus>('check_update')
        if (res.code !== 200 || res.data?.type !== 'updateAvailable') return
        markToastOwnedDownload(true)
        await $api.updater.startDownloadUpdate()
    } catch {
        markToastOwnedDownload(false)
        // invokeRaw 失败（未登录 / 网络异常）静默处理，保持当前提示不变
    }
}

/// 下载完成后打开更新包；macOS 由用户在 Finder 中完成拖拽覆盖。
async function promptInstall() {
    try {
        await ElMessageBox.confirm(
            `v${version.value} 更新包已下载完成，${isLinux ? '是否自动安装并重启应用？' : isMacOS ? '是否打开安装包？' : '是否立即安装？'}`,
            '安装更新',
            {
                confirmButtonText: isLinux ? '安装并重启' : isMacOS ? '打开安装包' : '立即更新',
                cancelButtonText: '稍后安装',
                type: 'success',
            },
        )
    } catch {
        return // 用户选择稍后安装
    }
    try {
        await $api.updater.applyUpdate()
        ElMessage.success(isMacOS ? '已打开更新包，当前应用即将退出。请在 Finder 完成覆盖安装。' : '正在安装更新，完成后应用将自动重启。')
    } catch {
        // invokeCommand 已统一提示错误
    }
}

function dismiss() {
    dismissed.value = true
    visible.value = false
}

/// 静默检查（不走 invokeCommand，失败不弹统一错误提示）
async function silentCheck() {
    try {
        const res = await invokeRaw<UpdateStatus>('check_update')
        const type = res.code === 200 ? res.data?.type : undefined
        startupCheckFailed.value = type !== 'updateAvailable' && type !== 'upToDate'
    } catch {
        startupCheckFailed.value = true
    }
}

/// 登录完成（gate → ops 路由切换）后补查一次（启动检查失败时的重试时机）
watch(
    () => route.fullPath,
    (path, oldPath) => {
        if (!startupCheckFailed.value) return
        if (!path.startsWith('/ops')) return
        if (oldPath && oldPath.startsWith('/ops')) return
        startupCheckFailed.value = false
        silentCheck()
    },
)

onMounted(async () => {
    if (!isTauri) return
    unlisten = await listen<UpdateStatus>(UPDATE_STATUS_EVENT, (event) => {
        applyStatus(event.payload)
    })
    await desktopReadyPromise
    checkTimer = setTimeout(silentCheck, STARTUP_CHECK_DELAY_MS)
})

onUnmounted(() => {
    if (unlisten) {
        unlisten()
        unlisten = null
    }
    if (checkTimer) clearTimeout(checkTimer)
})
</script>

<template>
    <Transition name="update-toast">
        <div v-if="isTauri && visible" class="update-toast" role="alert">
            <Info :size="17" class="update-toast-icon" />
            <div class="update-toast-body">
                <div class="update-toast-title">
                    现有更新可用: axiom运维智能体
                    <span v-if="version" class="update-toast-version">v{{ version }}</span>
                </div>

                <template v-if="mode === 'downloading'">
                    <div class="update-toast-progress">
                        <el-progress :percentage="progress" :stroke-width="6" />
                    </div>
                    <div class="update-toast-sub">正在下载更新包…</div>
                </template>
                <div v-else-if="mode === 'installing'" class="update-toast-sub">
                    正在应用更新，应用将自动重启…
                </div>
                <div v-else-if="mode === 'error'" class="update-toast-sub update-toast-sub--error">
                    {{ errorMessage }}
                </div>

                <div v-if="mode === 'available' || mode === 'error'" class="update-toast-actions">
                    <el-button type="primary" size="small" @click="installUpdate">安装更新</el-button>
                    <el-button size="small" @click="dismiss">稍后</el-button>
                </div>
            </div>
            <button class="update-toast-close" title="关闭" @click="dismiss">
                <X :size="14" />
            </button>
        </div>
    </Transition>
</template>

<style lang="scss" scoped>
.update-toast {
    position: fixed;
    left: 16px;
    bottom: 16px;
    z-index: 3000;
    display: flex;
    align-items: flex-start;
    gap: 10px;
    width: 380px;
    max-width: calc(100vw - 32px);
    box-sizing: border-box;
    padding: 12px 14px;
    border: 1px solid var(--app-line-dark);
    border-radius: var(--app-radius-sm);
    background: var(--app-white);
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.14);
}

.update-toast-icon {
    flex-shrink: 0;
    margin-top: 1px;
    color: var(--el-color-success);
}

.update-toast-body {
    flex: 1;
    min-width: 0;
}

.update-toast-title {
    font-size: 13px;
    font-weight: 600;
    line-height: 1.5;
    color: var(--app-text);
}

.update-toast-version {
    color: var(--app-accent);
}

.update-toast-progress {
    margin-top: 8px;

    .el-progress {
        --el-progress-text-font-size: 11px;
    }
}

.update-toast-sub {
    margin-top: 4px;
    font-size: 12px;
    line-height: 1.5;
    color: var(--app-text-tertiary);

    &--error {
        color: var(--el-color-danger);
        word-break: break-all;
    }
}

.update-toast-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 10px;
}

.update-toast-close {
    display: grid;
    place-items: center;
    flex-shrink: 0;
    width: 22px;
    height: 22px;
    border: none;
    border-radius: 4px;
    background: transparent;
    color: var(--app-text-tertiary);
    cursor: pointer;

    &:hover {
        background: var(--app-bg-hover);
        color: var(--app-text);
    }
}

.update-toast-enter-active,
.update-toast-leave-active {
    transition: opacity 0.25s ease, transform 0.25s ease;
}

.update-toast-enter-from,
.update-toast-leave-to {
    opacity: 0;
    transform: translateY(12px);
}
</style>
