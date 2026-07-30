export default [
    {
        path: '/ops',
        name: 'ops',
        component: () => import('@/views/ops/OpsLayout.vue'),
        redirect: '/ops/dashboard',
        meta: {
            title: '服务器运维'
        },
        children: [
            {
                path: 'dashboard',
                name: 'ops-dashboard',
                component: () => import('@/views/ops/pages/DashboardPage.vue'),
                meta: {
                    title: '运维仪表盘'
                }
            },
            {
                path: 'servers',
                name: 'ops-servers',
                component: () => import('@/views/ops/pages/ServersPage.vue'),
                meta: {
                    title: '服务器管理'
                }
            },
            {
                path: 'chat',
                name: 'ops-chat',
                component: () => import('@/views/ops/pages/ChatPage.vue'),
                meta: {
                    title: '对话运维'
                }
            },
            {
                path: 'schedule',
                name: 'ops-schedule',
                component: () => import('@/views/ops/pages/SchedulePage.vue'),
                meta: {
                    title: '定时任务'
                }
            },
            {
                path: 'backup',
                name: 'ops-backup',
                component: () => import('@/views/ops/pages/BackupPage.vue'),
                meta: {
                    title: '文件备份'
                }
            },
            {
                path: 'audit',
                name: 'ops-audit',
                component: () => import('@/views/ops/pages/AuditPage.vue'),
                meta: {
                    title: '审计日志'
                }
            }
        ]
    }
]
