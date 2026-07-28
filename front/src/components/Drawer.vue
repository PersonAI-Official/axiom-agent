<script setup lang="ts">
import { X } from "lucide-vue-next"

defineProps<{
  open: boolean
  title: string
  width?: string
}>()

const emit = defineEmits<{ close: [] }>()
</script>

<template>
  <Teleport to="body">
    <Transition name="fade">
      <div v-if="open" class="fixed inset-0 z-50">
        <div class="absolute inset-0 bg-base-900/70 backdrop-blur-sm" @click="emit('close')" />
        <div
          class="absolute right-0 top-0 h-full border-l border-base-400 bg-base-700 shadow-card"
          :style="{ width: width ?? '420px' }"
        >
          <div class="flex h-12 items-center justify-between border-b border-base-400 px-4">
            <span class="font-mono text-sm font-semibold text-ink">{{ title }}</span>
            <button class="grid h-7 w-7 place-items-center rounded-md text-ink-muted hover:bg-base-500 hover:text-ink" @click="emit('close')">
              <X :size="16" />
            </button>
          </div>
          <div class="h-[calc(100%-48px)] overflow-y-auto p-4">
            <slot />
          </div>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.fade-enter-active,
.fade-leave-active {
  transition: opacity 0.2s ease;
}
.fade-enter-from,
.fade-leave-to {
  opacity: 0;
}
</style>
