<script setup lang="ts">
import { ElButton } from 'element-plus'

defineEmits<{
    (e: 'open-settings'): void
}>()
</script>

<template>
    <header class="ops-header">
        <div class="header-brand">
            <span class="brand-mark">A</span>
            <h1 class="title">Axiom Agent 服务器运维</h1>
        </div>
        <div class="header-actions">
            <ElButton @click="$emit('open-settings')">
                系统配置
            </ElButton>
        </div>
    </header>
</template>

<style scoped lang="scss">
.ops-header {
    position: sticky;
    top: 0;
    z-index: 20;
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 16px;
    height: 52px;
    padding: 0 20px;
    background: var(--app-white);
    border-bottom: 1px solid var(--app-line-dark);
    flex-shrink: 0;
}

.header-brand {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
}

.brand-mark {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    border-radius: var(--app-radius-xs);
    background: var(--app-text);
    color: var(--app-white);
    font-size: 13px;
    font-weight: 700;
    line-height: 1;
    flex-shrink: 0;
    user-select: none;
}

.title {
    font-size: 15px;
    font-weight: 600;
    letter-spacing: -0.01em;
    white-space: nowrap;
}

.header-actions {
    display: flex;
    align-items: center;
    gap: 12px;
    flex-shrink: 0;
}

.header-actions :deep(.el-button) {
    border-radius: var(--app-radius-sm);
    padding: 8px 16px;
    font-size: 13px;
    font-weight: 500;
}

@media (max-width: 900px) {
    .ops-header {
        height: auto;
        padding: 10px 16px;
        flex-direction: column;
        align-items: stretch;
    }

    .header-actions {
        justify-content: flex-end;
    }
}
</style>
