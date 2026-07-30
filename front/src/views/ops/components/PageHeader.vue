<script setup lang="ts">
defineProps<{
  title: string
  subtitle?: string
  eyebrow?: string
}>()
</script>

<template>
  <div class="ops-page-header">
    <div>
      <div v-if="eyebrow" class="ops-mono-tag eyebrow">{{ eyebrow }}</div>
      <h1 class="ops-mono title">{{ title }}</h1>
      <p v-if="subtitle" class="subtitle">{{ subtitle }}</p>
    </div>
    <div class="actions">
      <slot name="actions" />
    </div>
  </div>
</template>

<style scoped lang="scss">
.ops-page-header {
  margin-bottom: 24px;
  display: flex;
  align-items: flex-end;
  justify-content: space-between;
  gap: 16px;
}

.eyebrow {
  margin-bottom: 4px;
  color: var(--app-accent);
}

.title {
  font-size: 20px;
  font-weight: 600;
  color: var(--app-text);
  margin: 0;
}

.subtitle {
  margin: 4px 0 0;
  font-size: 14px;
  color: var(--app-text-secondary);
}

.actions {
  display: flex;
  align-items: center;
  gap: 8px;
}
</style>
