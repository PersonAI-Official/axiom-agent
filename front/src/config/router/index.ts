import { createRouter, createWebHashHistory, type RouteRecordRaw } from 'vue-router'
import config from '@/config'
import {ElNotification} from 'element-plus'
import NProgress from 'nprogress'
import 'nprogress/nprogress.css'
import globalRouter from '@/config/router/moudels/globalRouter'
import {isTauri, desktopReadyPromise} from '@/utils/tauri'
import {pageAllowed, useOpsConfigStore} from '@/views/ops/stores/config'
import {usePersonAiStore} from '@/views/ops/stores/personAi'

//设置标题
document.title = config.APP_NAME

const constantRouterMap: RouteRecordRaw[] = [
    {
        path     : '/',
        name     : 'Layout',
        redirect : '/ops'
    },
    {
        path     : '/gate',
        name     : 'gate',
        component: () => import('@/views/gate/Index.vue'),
        meta: {
            title : '连接 Person-AI',
            public: true
        }
    },
    ...globalRouter,
    {
        path     : '/404',
        name     : '404',
        component: () => import('@/views/NotFind.vue'),
        meta: {
            public: true
        }
    },
    {
        path     : '/:pathMatch(.*)',
        name     : 'everyThing',
        component: () => import('@/views/NotFind.vue'),
        meta: {
            public: true
        }
    }
]
// 默认控件
const router = createRouter({
    history: createWebHashHistory(),
    routes : constantRouterMap
})

/**
 * 监听路由
 */
router.beforeEach(async (to, from, next) => {
    NProgress.start()
    // Tauri 模式下等待后端就绪（backendUrl + systemId）后再处理导航，
    // 避免后端未启动时调用 Person-AI 状态等 API 触发 401/网络错误
    if (isTauri) {
        await desktopReadyPromise
    }
    //动态标题
    document.title = to.meta.title ? `${to.meta.title} - ${config.APP_NAME}` : `${config.APP_NAME}`

    const isPublicRoute = to.matched.some((record) => record.meta?.public === true)

    if (isPublicRoute) {
        next()
        return
    }

    // Person-AI 不再是全局门禁：应用默认以本地/直连模式进入。
    // 只有标注了 requiresPersonAi 的云端页面，才要求用户先选中 Person-AI Provider。
    const personAi = usePersonAiStore()
    await personAi.ensureLoaded()
    if (to.meta?.requiresPersonAi && !personAi.enabled) {
        ElNotification.warning({
            title: '需要 Person-AI',
            message: '请先在「设置 → 模型配置」中启用 Person-AI Provider',
        })
        next({ name: 'ops-chat' })
        return
    }

    // 运维页面按使用等级放行：等级不足的页面重定向到对话页
    // （chat/settings 为全等级基础能力；菜单层同步隐藏入口）
    if (to.name && String(to.name).startsWith('ops-')) {
        const page = String(to.name).replace(/^ops-/, '')
        const opsConfig = useOpsConfigStore()
        await opsConfig.ensureLoaded()
        if (!pageAllowed(opsConfig.usageLevel, page)) {
            next({ name: 'ops-chat' })
            return
        }
    }

    next()
})
router.afterEach((to, from) => {
    NProgress.done()
})

router.onError((error) => {
    NProgress.done()
    ElNotification.error({
        title: '路由错误', message: error.message
    })
})
export default router
