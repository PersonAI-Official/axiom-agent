<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { ElMessage } from 'element-plus'
import apiList from '@/api/apiList'
import type { UpdateStatus } from '@/api/moudels/updater'

const emit = defineEmits<{
    (e: 'logout'): void
}>()

const $api = apiList as any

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
</script>

<template>
    <div class="about-section">
        <div class="about-header">
            <img src="/person-ai-logo.png" alt="Person-ai Logo" class="about-logo" />
            <h2 class="about-title">Person-ai</h2>
            <p class="about-subtitle">个人智能助手系统 (v{{ appVersion || '-' }})</p>
        </div>

        <div class="about-content">
            <p class="about-description">
                旨在通过深度的思考链与完善的记忆闭环，为您打造私有、安全且全能的数字助理。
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

                <div v-if="updateStatus.type === 'downloaded'" class="update-hint update-success">
                    v{{ updateStatus.version }} 更新包已下载完成：{{ updateStatus.filePath }}
                </div>

                <div v-if="updateStatus.type === 'error'" class="update-hint update-error">
                    {{ updateStatus.message }}
                </div>
            </section>

            <section class="section-card about-card">
                <div class="section-title">核心能力</div>
                <div class="capability-list">
                    <div class="capability-item">
                        <div class="capability-icon">🤖</div>
                        <div class="capability-info">
                            <div class="capability-name">ReactAgent 架构</div>
                            <div class="capability-desc">真正的“思考-行动-观察”思维链，支持 AI 根据任务自主决策与工具调用。</div>
                        </div>
                    </div>
                    <div class="capability-item">
                        <div class="capability-icon">🧠</div>
                        <div class="capability-info">
                            <div class="capability-name">多层记忆体系</div>
                            <div class="capability-desc">整合原始、短期、长期记忆（摘要/抽象）与知识图谱，无感留存对话上下文。</div>
                        </div>
                    </div>
                    <div class="capability-item">
                        <div class="capability-icon">🛠️</div>
                        <div class="capability-info">
                            <div class="capability-name">动态技能管理</div>
                            <div class="capability-desc">通过 Markdown 定义与配套脚本轻松扩展 AI 技能，实现跨领域专业能力。</div>
                        </div>
                    </div>
                    <div class="capability-item">
                        <div class="capability-icon">🤝</div>
                        <div class="capability-info">
                            <div class="capability-name">多智能体协同</div>
                            <div class="capability-desc">支持创建多个智能体实例与数据隔离，按场景切换并协同完成复杂任务。</div>
                        </div>
                    </div>
                    <div class="capability-item">
                        <div class="capability-icon">🔌</div>
                        <div class="capability-info">
                            <div class="capability-name">全场景场景接入</div>
                            <div class="capability-desc">原生支持 Web、企业微信、微信扫码及飞书等多平台消息互联互通。</div>
                        </div>
                    </div>
                    <div class="capability-item">
                        <div class="capability-icon">📅</div>
                        <div class="capability-info">
                            <div class="capability-name">自主全时运行</div>
                            <div class="capability-desc">AI 可自主维护备忘录、定时任务及记忆库自动整理，全天候响应。</div>
                        </div>
                    </div>
                </div>
            </section>

            <div class="about-footer-info">
                <p>© 2026 Person-ai Open Source Team. Distributed under AGPL v3 License.</p>
            </div>
            <div class="about-actions">
                <el-button type="danger" plain @click="emit('logout')">
                    退出登录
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
