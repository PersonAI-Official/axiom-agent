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
                path: 'board',
                name: 'ops-board',
                component: () => import('@/views/ops/pages/BoardPage.vue'),
                meta: {
                    title: '看板'
                }
            },
            {
                path: 'board-edit',
                name: 'ops-boardEdit',
                component: () => import('@/views/ops/pages/BoardEditPage.vue'),
                meta: {
                    title: '看板编辑'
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
                path: 'datasources',
                name: 'ops-datasources',
                component: () => import('@/views/ops/pages/DatasourcesPage.vue'),
                meta: {
                    title: '数据源管理'
                }
            },
            {
                path: 'topology',
                name: 'ops-topology',
                component: () => import('@/views/ops/pages/TopologyPage.vue'),
                meta: {
                    title: '依赖拓扑'
                }
            },
            {
                path: 'resources',
                name: 'ops-resources',
                component: () => import('@/views/ops/pages/ResourcesPage.vue'),
                meta: {
                    title: '中间件与应用'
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
                    title: '自动化'
                }
            },
            {
                path: 'scan',
                name: 'ops-scan',
                component: () => import('@/views/ops/pages/ScanPage.vue'),
                meta: {
                    title: '危险扫描'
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
            },
            {
                path: 'alerts',
                name: 'ops-alerts',
                component: () => import('@/views/ops/pages/AlertsPage.vue'),
                meta: {
                    title: '全部告警'
                }
            },
            {
                path: 'trends',
                name: 'ops-trends',
                component: () => import('@/views/ops/pages/TrendsPage.vue'),
                meta: {
                    title: '趋势分析'
                }
            },
            {
                path: 'reports',
                name: 'ops-reports',
                component: () => import('@/views/ops/pages/ReportsPage.vue'),
                meta: {
                    title: '报表中心'
                }
            },
            {
                path: 'skill-tools',
                name: 'ops-skillTools',
                component: () => import('@/views/ops/pages/SkillToolsPage.vue'),
                meta: {
                    title: '技能与工具'
                }
            },
            {
                path: 'graph',
                name: 'ops-graph',
                component: () => import('@/views/ops/pages/GraphPage.vue'),
                meta: {
                    title: '图谱记忆'
                }
            },
            {
                path: 'collect-log',
                name: 'ops-collectLog',
                component: () => import('@/views/ops/pages/CollectLogPage.vue'),
                meta: {
                    title: '采集日志'
                }
            },
            {
                path: 'settings',
                name: 'ops-settings',
                component: () => import('@/views/ops/setting/SettingsPage.vue'),
                meta: {
                    title: '系统配置'
                }
            },
            {
                path: 'credits',
                name: 'ops-credits',
                component: () => import('@/views/ops/pages/CreditsPage.vue'),
                meta: {
                    title: '我的积分',
                    requiresPersonAi: true
                }
            }
        ]
    }
]
