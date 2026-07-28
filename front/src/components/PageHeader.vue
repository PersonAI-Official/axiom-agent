<script setup lang="ts">
defineProps<{
  title: string
  subtitle?: string
  eyebrow?: string
}>()
</script>

<template>
  <div class="mb-6 flex items-end justify-between gap-4">
    <div>
      <div v-if="eyebrow" class="mono-tag mb-1 text-teal">{{ eyebrow }}</div>
      <h1 class="font-mono text-xl font-semibold text-ink">{{ title }}</h1>
      <p v-if="subtitle" class="mt-1 text-sm text-ink-muted">{{ subtitle }}</p>
    </div>
    <div class="flex items-center gap-2">
      <slot name="actions" />
    </div>
  </div>
</template>
