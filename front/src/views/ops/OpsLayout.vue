<script setup lang="ts">
import Layout from '@/components/layout/Index.vue'
import OpsShell from './components/OpsShell.vue'
import './style/ops.scss'
</script>

<template>
  <Layout>
    <div class="ops-page">
      <OpsShell />
    </div>
  </Layout>
</template>

<style scoped lang="scss">
.ops-page {
  height: calc(100vh - var(--title-bar-height, 0px));
  min-height: calc(100vh - var(--title-bar-height, 0px));
  background: var(--app-white);
  color: var(--app-text);
  display: flex;
  overflow: hidden;
}
</style>
