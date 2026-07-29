import { createRouter, createWebHashHistory } from 'vue-router'
import { useAuthStore } from '@/stores/auth'
import LoginPage from '@/pages/LoginPage.vue'
import DashboardPage from '@/pages/DashboardPage.vue'
import ServersPage from '@/pages/ServersPage.vue'
import ChatPage from '@/pages/ChatPage.vue'
import AuditPage from '@/pages/AuditPage.vue'

// 定义路由配置
const routes = [
  {
    path: '/login',
    name: 'login',
    component: LoginPage,
    meta: { public: true, title: '登录' },
  },
  {
    path: '/',
    name: 'dashboard',
    component: DashboardPage,
    meta: { title: '运维仪表盘' },
  },
  {
    path: '/servers',
    name: 'servers',
    component: ServersPage,
    meta: { title: '服务器管理' },
  },
  {
    path: '/chat',
    name: 'chat',
    component: ChatPage,
    meta: { title: '对话运维' },
  },
  {
    path: '/audit',
    name: 'audit',
    component: AuditPage,
    meta: { title: '审计日志' },
  },
]

// 创建路由实例
const router = createRouter({
  history: createWebHashHistory(),
  routes,
})

// 路由守卫：未登录跳转登录页
router.beforeEach((to) => {
  const auth = useAuthStore()
  if (!to.meta.public && !auth.isAuthed) {
    return { name: 'login' }
  }
  if (to.name === 'login' && auth.isAuthed) {
    return { name: 'dashboard' }
  }
})

export default router
