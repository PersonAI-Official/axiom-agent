<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { ElMessage, ElMessageBox } from 'element-plus'
import apiList from '@/api/apiList'
import { isToastOwnedDownload, type UpdateStatus } from '@/api/moudels/updater'
import { usePersonAiStore } from '@/views/ops/stores/personAi'

const emit = defineEmits<{
    (e: 'logout'): void
}>()

const $api = apiList as any
const personAi = usePersonAiStore()
const isLinux = /Linux/i.test(navigator.userAgent) && !/Android/i.test(navigator.userAgent)
const isMacOS = /Macintosh|Mac OS/i.test(navigator.userAgent)

const appVersion = ref('')
const updateStatus = ref<UpdateStatus>({ type: 'idle' })
let unlisten: UnlistenFn | null = null

const checking = computed(() => updateStatus.value.type === 'checking')
const downloading = computed(() => updateStatus.value.type === 'downloading')

onMounted(async () => {
    try {
        appVersion.value = await $api.updater.getAppVersion()
    } catch {
        appVersion.value = ''
    }
    try {
        updateStatus.value = await $api.updater.getUpdateStatus()
    } catch {
        // 忽略状态同步失败
    }
    unlisten = await listen<UpdateStatus>('update:status-changed', (event) => {
        updateStatus.value = event.payload
        // 下载完成后主动询问是否立即安装（左下角提示发起的下载由其自行引导，避免双重弹窗）
        if (event.payload.type === 'downloaded' && !isToastOwnedDownload()) {
            promptInstall()
        }
    })
})

onUnmounted(() => {
    if (unlisten) {
        unlisten()
        unlisten = null
    }
})

async function checkUpdate() {
    try {
        const status: UpdateStatus = await $api.updater.checkUpdate()
        updateStatus.value = status
        if (status.type === 'upToDate') {
            ElMessage.success('当前已是最新版本')
        }
    } catch {
        // invokeCommand 已统一提示错误
    }
}

async function startDownload() {
    try {
        await $api.updater.startDownloadUpdate()
    } catch {
        // invokeCommand 已统一提示错误
    }
}

async function applyUpdate() {
    try {
        await $api.updater.applyUpdate()
    } catch {
        // invokeCommand 已统一提示错误
    }
}

/// 下载完成后打开更新包；macOS 由用户在 Finder 中完成拖拽覆盖。
async function promptInstall() {
    try {
        await ElMessageBox.confirm(
            `v${updateStatus.value.version} 更新包已下载完成，${isLinux ? '是否自动安装并重启应用？' : isMacOS ? '是否打开安装包？' : '是否立即安装？'}`,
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
    await applyUpdate()
}
</script>

<template>
    <div class="about-section">
        <div class="about-header">
            <img src="/logo.ico" alt="axiom运维智能体 Logo" class="about-logo" />
            <h2 class="about-title">axiom运维智能体</h2>
            <p class="about-subtitle">Linux 服务器运维智能体 (v{{ appVersion || '-' }})</p>
        </div>

        <div class="about-content">
            <p class="about-description">
                通过自然语言对话驱动 Linux 服务器运维：意图识别 → 命令生成 → 安全分级审查 → SSH 执行 → 结果解读，让运维工作更安全、更高效。
            </p>

            <section class="section-card about-card update-card">
                <div class="section-title">版本更新</div>
                <div class="update-row">
                    <span class="update-label">当前版本</span>
                    <span class="update-value">v{{ appVersion || '-' }}</span>
                    <el-button
                        type="primary"
                        size="small"
                        :loading="checking"
                        :disabled="downloading"
                        @click="checkUpdate"
                    >
                        检查更新
                    </el-button>
                </div>

                <div v-if="updateStatus.type === 'upToDate'" class="update-hint">
                    当前已是最新版本
                </div>

                <div v-if="updateStatus.type === 'updateAvailable'" class="update-available">
                    <div class="update-row">
                        <span class="update-label">发现新版本</span>
                        <span class="update-value update-new-version">
                            v{{ updateStatus.version }}
                        </span>
                        <span v-if="updateStatus.releaseDate" class="update-size">
                            发布于 {{ updateStatus.releaseDate }}
                        </span>
                    </div>
                    <el-button type="primary" size="small" @click="startDownload">
                        立即更新
                    </el-button>
                </div>

                <div v-if="updateStatus.type === 'downloading'" class="update-downloading">
                    <div class="update-hint">正在下载 v{{ updateStatus.version }} 更新包...</div>
                    <el-progress :percentage="Math.round(updateStatus.progress || 0)" />
                </div>

                <div v-if="updateStatus.type === 'downloaded'" class="update-downloaded">
                    <div class="update-hint update-success">
                        v{{ updateStatus.version }} 更新包已下载完成：{{ updateStatus.filePath }}
                    </div>
                    <el-button type="primary" size="small" @click="applyUpdate">
                        {{ isLinux ? '安装并重启' : isMacOS ? '打开安装包并退出' : '立即更新' }}
                    </el-button>
                </div>

                <div v-if="updateStatus.type === 'installing'" class="update-hint">
                    {{ isLinux ? '正在请求系统授权并安装，应用完成后自动重启...' : isMacOS ? '安装包已打开，应用正在退出...' : '正在应用更新并重启...' }}
                </div>

                <div v-if="updateStatus.type === 'error'" class="update-hint update-error">
                    {{ updateStatus.message }}
                </div>
            </section>

            <section class="section-card about-card">
                <div class="section-title">核心能力</div>
                <div class="capability-list">
                    <div class="capability-item">
                        <div class="capability-icon">💬</div>
                        <div class="capability-info">
                            <div class="capability-name">自然语言运维</div>
                            <div class="capability-desc">用日常语言描述运维需求，AI 自动识别意图并生成对应 Linux 命令。</div>
                        </div>
                    </div>
                    <div class="capability-item">
                        <div class="capability-icon">🛡️</div>
                        <div class="capability-info">
                            <div class="capability-name">安全分级审查</div>
                            <div class="capability-desc">命令执行前自动进行 forbidden / high / low / readonly 风险分级，高危操作需人工确认。</div>
                        </div>
                    </div>
                    <div class="capability-item">
                        <div class="capability-icon">🔐</div>
                        <div class="capability-info">
                            <div class="capability-name">SSH 安全执行</div>
                            <div class="capability-desc">基于 SSH2 连接远程服务器，命令执行、结果回传全程可追溯。</div>
                        </div>
                    </div>
                    <div class="capability-item">
                        <div class="capability-icon">📊</div>
                        <div class="capability-info">
                            <div class="capability-name">资产看板与监控</div>
                            <div class="capability-desc">集中管理服务器资产，实时展示运行状态、监控采样与关键指标。</div>
                        </div>
                    </div>
                    <div class="capability-item">
                        <div class="capability-icon">📝</div>
                        <div class="capability-info">
                            <div class="capability-name">全链路审计</div>
                            <div class="capability-desc">会话、命令、执行结果与操作人全程记录，满足运维合规与回溯需求。</div>
                        </div>
                    </div>
                    <div class="capability-item">
                        <div class="capability-icon">⚙️</div>
                        <div class="capability-info">
                            <div class="capability-name">灵活模型配置</div>
                            <div class="capability-desc">支持 OpenAI 兼容大模型接口；未配置 API Key 时自动回退本地规则引擎。</div>
                        </div>
                    </div>
                </div>
            </section>

            <div class="about-footer-info">
                <p>© 2026 Axiom Agent Open Source Team. Distributed under AGPL v3 License.</p>
            </div>
            <div v-if="personAi.loggedIn" class="about-actions">
                <el-button type="danger" plain @click="emit('logout')">
                    退出 Person-AI
                </el-button>
            </div>
        </div>
    </div>
</template>

<style lang="scss">
.about-section {
    animation: fadeIn 0.3s ease-out;
    padding-bottom: 20px;
}

.about-header {
    text-align: center;
    padding: 24px 0 32px;
}

.about-logo {
    width: 100px;
    height: 100px;
    margin-bottom: 16px;
}

.about-title {
    font-size: 28px;
    font-weight: 800;
    color: var(--app-text);
    margin: 0;
    letter-spacing: -0.5px;
}

.about-subtitle {
    font-size: 14px;
    color: var(--app-text-tertiary);
    margin: 4px 0 0;
    font-weight: 500;
}

.about-description {
    font-size: 15px;
    line-height: 1.6;
    color: rgba(var(--app-text-rgb), 0.72);
    text-align: center;
    max-width: 600px;
    margin: 0 auto 32px;
}

.about-card {
    padding: 16px !important;
    background: var(--app-bg-subtle) !important;
    border-radius: var(--app-radius-card);
}

.update-card {
    margin-bottom: 16px;
}

.update-row {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-top: 8px;
}

.update-label {
    font-size: 13px;
    color: rgba(var(--app-text-rgb), 0.56);
}

.update-value {
    font-size: 14px;
    font-weight: 700;
    color: var(--app-text);
}

.update-new-version {
    color: var(--el-color-primary);
}

.update-size {
    font-size: 12px;
    color: var(--app-text-placeholder);
}

.update-hint {
    margin-top: 10px;
    font-size: 13px;
    color: rgba(var(--app-text-rgb), 0.56);
}

.update-available {
    margin-top: 8px;

    .el-button {
        margin-top: 4px;
    }
}

.update-downloaded {
    margin-top: 10px;

    .el-button {
        margin-top: 8px;
    }
}

.update-downloading {
    margin-top: 10px;

    .el-progress {
        margin-top: 8px;
    }
}

.update-success {
    color: var(--el-color-success);
    word-break: break-all;
}

.update-error {
    color: var(--el-color-danger);
}

.capability-list {
    display: flex;
    flex-direction: column;
    gap: 16px;
}

.capability-item {
    display: flex;
    align-items: flex-start;
    gap: 14px;
    padding: 12px;
    border-radius: var(--app-radius-card);
    transition: background 0.2s ease;

    &:hover {
        background: rgba(var(--app-text-rgb), 0.04);
    }
}

.capability-icon {
    font-size: 24px;
    width: 40px;
    height: 40px;
    display: flex;
    align-items: center;
    justify-content: center;
    background: var(--app-white);
    border: 1px solid var(--app-line);
    border-radius: var(--app-radius-sm);
    flex-shrink: 0;
}

.capability-info {
    flex: 1;
}

.capability-name {
    font-size: 14px;
    font-weight: 700;
    color: var(--app-text);
    margin-bottom: 2px;
}

.capability-desc {
    font-size: 13px;
    line-height: 1.5;
    color: rgba(var(--app-text-rgb), 0.56);
}

.about-footer-info {
    margin-top: 40px;
    text-align: center;
    font-size: 12px;
    color: var(--app-text-placeholder);
}

.about-actions {
    margin-top: 20px;
    display: flex;
    justify-content: center;
}

@keyframes fadeIn {
    from { opacity: 0; transform: translateY(10px); }
    to { opacity: 1; transform: translateY(0); }
}
</style>
