import { defineStore } from 'pinia'
import { computed } from 'vue'
import router from '@/config/router'

export type OpsPage =
    | 'dashboard'
    | 'servers'
    | 'datasources'
    | 'chat'
    | 'schedule'
    | 'scan'
    | 'backup'
    | 'audit'
    | 'alerts'
    | 'reports'
    | 'trends'
    | 'skillTools'
    | 'graph'
    | 'collectLog'

const opsPages: OpsPage[] = [
    'dashboard',
    'servers',
    'datasources',
    'chat',
    'schedule',
    'scan',
    'backup',
    'audit',
    'alerts',
    'reports',
    'trends',
    'skillTools',
    'graph',
    'collectLog',
]

// 运维场景导航：对话运维为主界面，其余页面以路由形式切换右侧主区域
export const useOpsNavStore = defineStore('opsNav', () => {
    const activePage = computed<OpsPage>(() => {
        const name = String(router.currentRoute.value.name ?? '')
        const page = name.replace(/^ops-/, '') as OpsPage
        return opsPages.includes(page) ? page : 'chat'
    })

    function go(page: OpsPage) {
        router.push({ name: `ops-${page}` })
    }

    return { activePage, go }
})
