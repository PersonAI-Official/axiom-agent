<script setup lang="ts">
import { ref } from 'vue'
import { useRouter } from 'vue-router'
import { ElMessage } from 'element-plus'
import apiList from '@/api/apiList'
import Layout from '@/components/layout/Index.vue'
import HomePageHeader from '@/views/home/HomePageHeader.vue'
import SettingsDialog from '@/views/home/setting/SettingsDialog.vue'
import OpsShell from './components/OpsShell.vue'
import './style/ops.scss'

const $api = apiList as any
const router = useRouter()
const isSettingsVisible = ref(false)

const handleLogoutClientAuth = async () => {
    try {
        await $api.serverAuth.logout()
        ElMessage.success('已退出客户端授权')
        await router.replace('/gate')
    } catch (error: any) {
        ElMessage.error(error?.msg || error?.message || '退出客户端授权失败')
    }
}
</script>

<template>
  <Layout>
    <div class="ops-page">
      <HomePageHeader @open-settings="isSettingsVisible = true" />
      <main class="ops-main">
        <OpsShell />
      </main>
    </div>

    <SettingsDialog
      v-model="isSettingsVisible"
      @logout="handleLogoutClientAuth"
    />
  </Layout>
</template>

<style scoped lang="scss">
.ops-page {
  height: calc(100vh - var(--title-bar-height, 0px));
  min-height: calc(100vh - var(--title-bar-height, 0px));
  background: var(--app-white);
  color: var(--app-text);
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

.ops-main {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
}
</style>
