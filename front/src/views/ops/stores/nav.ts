import { defineStore } from 'pinia'
import { computed } from 'vue'
import router from '@/config/router'

export type OpsPage = 'dashboard' | 'servers' | 'chat' | 'schedule' | 'backup' | 'audit'

const opsPages: OpsPage[] = ['dashboard', 'servers', 'chat', 'schedule', 'backup', 'audit']

// 运维场景内部页签导航：基于全局路由 /ops/*，页面按需加载、切走即销毁
export const useOpsNavStore = defineStore('opsNav', () => {
    const activePage = computed<OpsPage>(() => {
        const name = String(router.currentRoute.value.name ?? '')
        const page = name.replace(/^ops-/, '') as OpsPage
        return opsPages.includes(page) ? page : 'dashboard'
    })

    function go(page: OpsPage) {
        router.push({ name: `ops-${page}` })
    }

    return { activePage, go }
})
