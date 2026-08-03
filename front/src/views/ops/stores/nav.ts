import { defineStore } from 'pinia'
import { ref, computed } from 'vue'
import router from '@/config/router'

export type OpsPage =
    | 'dashboard'
    | 'servers'
    | 'chat'
    | 'schedule'
    | 'backup'
    | 'audit'
    | 'reports'
    | 'trends'
    | 'fileVersion'
    | 'skill'

const opsPages: OpsPage[] = [
    'dashboard',
    'servers',
    'chat',
    'schedule',
    'backup',
    'audit',
    'reports',
    'trends',
    'fileVersion',
    'skill',
]

// 运维场景导航：对话运维为主界面，其余页面以 80% 弹窗形式展示
export const useOpsNavStore = defineStore('opsNav', () => {
    const activePage = computed<OpsPage>(() => {
        const name = String(router.currentRoute.value.name ?? '')
        const page = name.replace(/^ops-/, '') as OpsPage
        return opsPages.includes(page) ? page : 'chat'
    })

    /** 当前弹窗页面（null 表示无弹窗，主界面始终为对话运维） */
    const modalPage = ref<OpsPage | null>(null)

    function go(page: OpsPage) {
        if (page === 'chat') {
            modalPage.value = null
        } else {
            modalPage.value = page
        }
    }

    function closeModal() {
        modalPage.value = null
    }

    return { activePage, go, modalPage, closeModal }
})
