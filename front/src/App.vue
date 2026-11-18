<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { isTauri, desktopReadyPromise } from '@/utils/tauri'
import UpdateNotification from '@/components/UpdateNotification.vue'
import FeedbackWidget from '@/components/FeedbackWidget.vue'
import zhCn from 'element-plus/es/locale/lang/zh-cn'
import { usePersonAiStore } from '@/views/ops/stores/personAi'

// Tauri 模式下后端未就绪时显示旋转等待页；浏览器模式直接就绪
const ready = ref(!isTauri)
const personAi = usePersonAiStore()
onMounted(async () => {
    if (isTauri) {
        await desktopReadyPromise
        ready.value = true
    }
    await personAi.ensureLoaded()
})
</script>

<template>
    <el-config-provider :locale="zhCn">
        <div id="app" :class="{ 'app-desktop': isTauri }">
        <!-- Tauri 模式后端启动中显示旋转等待页 -->
        <div v-if="isTauri && !ready" class="startup-loading">
            <div class="startup-spinner" />
            <div class="startup-text">正在启动服务，请稍候…</div>
        </div>
        <div v-show="!isTauri || ready" class="router-view-wrapper">
            <router-view />
        </div>
        <!-- 启动自动检查更新 + 左下角更新提示（仅 Tauri 模式生效） -->
        <UpdateNotification />
        <!-- 右下角反馈入口：仅 Person-AI 已连接时展示 -->
        <FeedbackWidget v-if="personAi.loggedIn && personAi.has('feedback')" />
        </div>
    </el-config-provider>
</template>
<style lang="scss">
body {
    margin: 0;
    overflow: hidden;
    background: var(--app-bg-page);
    -webkit-font-smoothing: antialiased;
    -moz-osx-font-smoothing: grayscale;
}

html,
body,
#app {
    height: 100%;
}
</style>
<style lang="scss" scoped>
#app {
    height: 100%;
    position: relative;
}

.router-view-wrapper {
    height: 100%;
}

/* 后端启动旋转等待页（仅 Tauri 模式） */
.startup-loading {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 18px;
    background: var(--app-bg-page);
    z-index: 1000;
}

.startup-spinner {
    width: 42px;
    height: 42px;
    border: 4px solid rgba(94, 23, 235, 0.18);
    border-top-color: #5e17eb;
    border-radius: 50%;
    animation: startup-spin 0.9s linear infinite;
}

.startup-text {
    color: #6b6b78;
    font-size: 14px;
    letter-spacing: 0.5px;
}

@keyframes startup-spin {
    to {
        transform: rotate(360deg);
    }
}

.app-desktop {
    display: flex;
    flex-direction: column;
    height: 100vh;
    overflow: hidden;

    :deep(> *) {
        flex: 1;
        overflow: hidden;
        min-height: 0;
    }
}
</style>