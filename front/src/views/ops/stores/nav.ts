import { defineStore } from 'pinia'
import { computed } from 'vue'
import router from '@/config/router'

export type OpsPage =
    | 'dashboard'
    | 'board'
    | 'boardEdit'
    | 'servers'
    | 'datasources'
    | 'resources'
    | 'topology'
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
    'board',
    'boardEdit',
    'servers',
    'datasources',
    'resources',
    'topology',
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
        let page = name.replace(/^ops-/, '') as OpsPage
        // 编辑页归属「看板」菜单高亮
        if (page === 'boardEdit') page = 'board'
        return opsPages.includes(page) ? page : 'chat'
    })

    function go(page: OpsPage) {
        router.push({ name: `ops-${page}` })
    }

    /** 打开看板编辑页（整页预览 + 批注） */
    function goEdit(id: string) {
        router.push({ name: 'ops-boardEdit', query: { id } })
    }

    return { activePage, go, goEdit }
})
