import { createRouter, createWebHashHistory, type RouteRecordRaw } from 'vue-router'
import config from '@/config'
import {ElNotification} from 'element-plus'
import NProgress from 'nprogress'
import 'nprogress/nprogress.css'
import globalRouter from '@/config/router/moudels/globalRouter'
import serverAuth from '@/api/moudels/serverAuth'
import {isTauri, desktopReadyPromise} from '@/utils/tauri'
import {ensureBootstrapStatus} from '@/utils/bootstrap'
import {pageAllowed, useOpsConfigStore} from '@/views/ops/stores/config'

//设置标题
document.title = config.APP_NAME

const resolveRouteValue = (value: unknown): string => {
    if (Array.isArray(value)) {
        const first = value[0]
        return first ? String(first) : ''
    }
    return value ? String(value) : ''
}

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
            title : '登录门禁',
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
    // 避免后端未启动时调用 serverAuth.getStatus 等 API 触发 401/网络错误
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

    const redirectPath = to.fullPath && to.fullPath !== '/gate'
        ? to.fullPath
        : '/ops'
    const currentSystemId = resolveRouteValue(to.query?.systemId)

    let loggedIn = false
    try {
        if (isTauri) {
            // Tauri 模式读引导状态缓存（main.ts 已拉取，缺失时自动补拉一次）
            const bootstrap = await ensureBootstrapStatus()
            if (!bootstrap) {
                throw new Error('读取登录状态失败')
            }
            loggedIn = bootstrap.loggedIn
        } else {
            const status = await serverAuth.getStatus()
            loggedIn = Boolean(status?.loggedIn)
        }
    } catch (error: any) {
        ElNotification.error({
            title  : '登录状态错误',
            message: error?.msg || error?.message || '读取登录状态失败'
        })
    }

    if (!loggedIn) {
        next({
            path : '/gate',
            query: {
                redirect: redirectPath,
                ...(currentSystemId ? { systemId: currentSystemId } : {})
            }
        })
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
