<script setup lang="ts">
import { watch, onBeforeUnmount } from 'vue'
import { X } from 'lucide-vue-next'

const props = defineProps<{
  open: boolean
  title: string
  width?: string
}>()

const emit = defineEmits<{ close: [] }>()

function onKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') emit('close')
}

watch(
    () => props.open,
    (val) => {
        if (val) window.addEventListener('keydown', onKeydown)
        else window.removeEventListener('keydown', onKeydown)
    },
)

onBeforeUnmount(() => window.removeEventListener('keydown', onKeydown))
</script>

<template>
  <Teleport to="body">
    <Transition name="ops-fade">
      <div v-if="open" class="ops-root ops-drawer-mask">
        <div class="mask" @click="emit('close')" />
        <div class="ops-card panel" :style="{ width: width ?? '420px' }">
          <div class="header">
            <span class="ops-mono title">{{ title }}</span>
            <button class="close-btn" @click="emit('close')">
              <X :size="16" />
            </button>
          </div>
          <div class="body">
            <slot />
          </div>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped lang="scss">
.ops-drawer-mask {
  position: fixed;
  inset: 0;
  z-index: 2000;
  height: auto;
  background: transparent;
}

.mask {
  position: absolute;
  inset: 0;
  background: var(--app-mask);
}

.panel {
  position: absolute;
  right: 0;
  top: 0;
  height: 100%;
  border-radius: 0;
  border-right: none;
  border-top: none;
  border-bottom: none;
}

.header {
  display: flex;
  height: 48px;
  align-items: center;
  justify-content: space-between;
  border-bottom: 1px solid var(--app-line-dark);
  padding: 0 16px;
}

.title {
  font-size: 14px;
  font-weight: 600;
  color: var(--app-text);
}

.close-btn {
  display: grid;
  place-items: center;
  width: 28px;
  height: 28px;
  border: none;
  border-radius: var(--app-radius-xs);
  background: transparent;
  color: var(--app-text-secondary);
  cursor: pointer;

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-text);
  }
}

.body {
  height: calc(100% - 48px);
  overflow-y: auto;
  padding: 16px;
}

.ops-fade-enter-active,
.ops-fade-leave-active {
  transition: opacity 0.2s ease;
}
.ops-fade-enter-from,
.ops-fade-leave-to {
  opacity: 0;
}
</style>
