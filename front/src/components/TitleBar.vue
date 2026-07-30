<template>
    <div class="title-bar" data-tauri-drag-region @dblclick="toggleMaximize">
        <div class="title-bar__left" data-tauri-drag-region>
            <div class="title-bar__logo">
                <img src="/person-ai-logo.png" alt="Person-Ai Logo" />
            </div>
            <span class="title-bar__title">Person-Ai</span>
        </div>
        <div class="title-bar__controls">
            <button
                class="title-bar__btn"
                type="button"
                title="最小化"
                @click="minimize"
            >
                <svg width="10" height="10" viewBox="0 0 10 10">
                    <path d="M0 5 L10 5" stroke="currentColor" stroke-width="1" />
                </svg>
            </button>
            <button
                class="title-bar__btn"
                type="button"
                :title="isMaximized ? '还原' : '最大化'"
                @click="toggleMaximize"
            >
                <svg v-if="!isMaximized" width="10" height="10" viewBox="0 0 10 10">
                    <rect x="0.5" y="0.5" width="9" height="9" fill="none" stroke="currentColor" stroke-width="1" />
                </svg>
                <svg v-else width="10" height="10" viewBox="0 0 10 10">
                    <rect x="0.5" y="2.5" width="7" height="7" fill="none" stroke="currentColor" stroke-width="1" />
                    <path d="M2.5 2.5 L2.5 0.5 L9.5 0.5 L9.5 7.5 L7.5 7.5" fill="none" stroke="currentColor" stroke-width="1" />
                </svg>
            </button>
            <button
                class="title-bar__btn title-bar__btn--close"
                type="button"
                title="关闭"
                @click="close"
            >
                <svg width="10" height="10" viewBox="0 0 10 10">
                    <path d="M0 0 L10 10 M10 0 L0 10" stroke="currentColor" stroke-width="1" />
                </svg>
            </button>
        </div>
    </div>
</template>

<script setup lang="ts">
import { ref, onMounted, onUnmounted } from 'vue'
import { getCurrentWindow } from '@tauri-apps/api/window'
import type { UnlistenFn } from '@tauri-apps/api/event'

const appWindow = getCurrentWindow()
const isMaximized = ref(false)
let unlistenResize: UnlistenFn | undefined

const updateMaximized = async () => {
    isMaximized.value = await appWindow.isMaximized()
}

const minimize = () => appWindow.minimize()
const toggleMaximize = () => appWindow.toggleMaximize()
const close = () => appWindow.close()

onMounted(async () => {
    await updateMaximized()
    unlistenResize = await appWindow.onResized(updateMaximized)
})

onUnmounted(() => {
    unlistenResize?.()
})
</script>

<style scoped lang="scss">
.title-bar {
    height: 32px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0 0 0 16px;
    background: var(--el-bg-color, var(--app-white));
    border-bottom: 1px solid var(--el-border-color-light, #e4e7ed);
    user-select: none;
    flex-shrink: 0;
    z-index: 1000;

    &__left {
        display: flex;
        align-items: center;
    }

    &__logo {
        width: 28px;
        height: 28px;
        margin-right: 8px;
        pointer-events: none;
        flex-shrink: 0;

        img {
            width: 100%;
            height: 100%;
            object-fit: contain;
        }
    }

    &__title {
        font-size: 12px;
        color: var(--el-text-color-secondary, #909399);
        pointer-events: none;
    }

    &__controls {
        display: flex;
        height: 100%;
    }

    &__btn {
        width: 46px;
        height: 32px;
        border: none;
        background: transparent;
        cursor: pointer;
        display: flex;
        align-items: center;
        justify-content: center;
        color: var(--el-text-color-primary, #303133);
        transition: background-color 0.15s;

        &:hover {
            background: var(--el-fill-color-light, #f5f7fa);
        }

        &--close:hover {
            background: #e81123;
            color: var(--app-white);
        }
    }
}
</style>
