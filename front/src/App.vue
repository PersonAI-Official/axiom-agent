<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { isTauri, desktopReadyPromise } from '@/utils/tauri'
import zhCn from 'element-plus/es/locale/lang/zh-cn'

// Tauri 模式下后端未就绪时显示旋转等待页；浏览器模式直接就绪
const ready = ref(!isTauri)
onMounted(async () => {
    if (isTauri) {
        await desktopReadyPromise
        ready.value = true
    }
    // 延迟加载非关键资源（首屏渲染完成后加载，避免阻塞首次绘制）

    // 1. Element Plus 脚本 API 样式（ElMessage/ElMessageBox/ElNotification/ElLoading）
    //    这些组件通常在用户交互后才触发，无需在首屏同步加载
    import('element-plus/es/components/message/style/css')
    import('element-plus/es/components/message-box/style/css')
    import('element-plus/es/components/notification/style/css')
    import('element-plus/es/components/loading/style/css')

    // 2. 字体文件合计约 13MB，异步加载不影响界面首次呈现
    const fontLink = document.createElement('link')
    fontLink.rel = 'stylesheet'
    fontLink.href = new URL('@/assets/fonts/fonts.css', import.meta.url).href
    document.head.appendChild(fontLink)
})

const startResize = async (direction: string) => {
    if (!isTauri) return
    try {
        const { getCurrentWindow } = await import('@tauri-apps/api/window')
        await getCurrentWindow().startResizeDragging(direction as any)
    } catch (e) {
        console.error('startResize failed:', e)
    }
}
</script>

<template>
    <el-config-provider :locale="zhCn">
        <div id="app" :class="{ 'app-desktop': isTauri }">
        <!-- 窗口缩放边缘（仅 Tauri 环境） -->
        <template v-if="isTauri">
            <div class="resize-edge resize-edge--top" @mousedown="startResize('north')" />
            <div class="resize-edge resize-edge--bottom" @mousedown="startResize('south')" />
            <div class="resize-edge resize-edge--left" @mousedown="startResize('west')" />
            <div class="resize-edge resize-edge--right" @mousedown="startResize('east')" />
            <div class="resize-corner resize-corner--tl" @mousedown="startResize('north-west')" />
            <div class="resize-corner resize-corner--tr" @mousedown="startResize('north-east')" />
            <div class="resize-corner resize-corner--bl" @mousedown="startResize('south-west')" />
            <div class="resize-corner resize-corner--br" @mousedown="startResize('south-east')" />
        </template>
        <!-- Tauri 模式后端启动中显示旋转等待页 -->
        <div v-if="isTauri && !ready" class="startup-loading">
            <div class="startup-spinner" />
            <div class="startup-text">正在启动服务，请稍候…</div>
        </div>
        <router-view v-show="!isTauri || ready" />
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
    --title-bar-height: 0px;
}

body:has(#app.app-desktop) {
    --title-bar-height: 0px;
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
    --title-bar-height: 0px;

    :deep(> *) {
        flex: 1;
        overflow: hidden;
        min-height: 0;
    }
}

/* 窗口缩放边缘 */
.resize-edge {
    position: fixed;
    z-index: 9999;

    &--top {
        top: 0;
        left: 6px;
        right: 6px;
        height: 3px;
        cursor: ns-resize;
    }

    &--bottom {
        bottom: 0;
        left: 6px;
        right: 6px;
        height: 3px;
        cursor: ns-resize;
    }

    &--left {
        top: 6px;
        bottom: 6px;
        left: 0;
        width: 3px;
        cursor: ew-resize;
    }

    &--right {
        top: 6px;
        bottom: 6px;
        right: 0;
        width: 3px;
        cursor: ew-resize;
    }
}

.resize-corner {
    position: fixed;
    z-index: 9999;
    width: 6px;
    height: 6px;

    &--tl {
        top: 0;
        left: 0;
        cursor: nwse-resize;
    }

    &--tr {
        top: 0;
        right: 0;
        cursor: nesw-resize;
    }

    &--bl {
        bottom: 0;
        left: 0;
        cursor: nesw-resize;
    }

    &--br {
        bottom: 0;
        right: 0;
        cursor: nwse-resize;
    }
}
</style>
