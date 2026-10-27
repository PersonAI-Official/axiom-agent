import { defineStore } from 'pinia'
import { ref } from 'vue'
import configApi from '@/api/moudels/config'

/** 使用等级（system_config 的 usageLevel；三档严格递进，高档包含低档全部能力） */
export type UsageLevel = 'basic' | 'intermediate' | 'advanced'

/** 等级权重：数值越大功能越多 */
export const USAGE_LEVEL_WEIGHT: Record<UsageLevel, number> = {
    basic: 0,
    intermediate: 1,
    advanced: 2,
}

/** 各页面（nav key）最低使用等级；未列出的页面（chat/settings）全等级可见 */
export const PAGE_MIN_LEVEL: Record<string, UsageLevel> = {
    dashboard: 'advanced',
    board: 'advanced',
    schedule: 'intermediate',
    skillTools: 'intermediate',
    audit: 'intermediate',
    scan: 'advanced',
    alerts: 'advanced',
    trends: 'advanced',
    reports: 'advanced',
    collectLog: 'advanced',
    resources: 'advanced',
    topology: 'advanced',
}

/** 指标采集相关能力（数据源指标图表 / 手动采集）全等级开放：
 *  服务器/数据库指标采集全等级运行，页面指标数据不随等级裁剪（告警链路仍仅高级） */
export const METRIC_MIN_LEVEL: UsageLevel = 'basic'

/** 解析 usageLevel 配置值；缺省或非法值回退 basic（初级为缺省档，与后端解析规则一致） */
export function normalizeLevel(value?: string | null): UsageLevel {
    const v = (value ?? '').trim().toLowerCase()
    if (v === 'basic' || v === 'intermediate' || v === 'advanced') return v
    return 'basic'
}

/** 当前等级是否可访问指定页面 */
export function pageAllowed(level: UsageLevel, page: string): boolean {
    const min = PAGE_MIN_LEVEL[page]
    if (!min) return true
    return USAGE_LEVEL_WEIGHT[level] >= USAGE_LEVEL_WEIGHT[min]
}

/** 当前等级是否可用指标采集相关能力 */
export function metricAllowed(level: UsageLevel): boolean {
    return USAGE_LEVEL_WEIGHT[level] >= USAGE_LEVEL_WEIGHT[METRIC_MIN_LEVEL]
}

// 运维场景使用等级：读取 system_config 的 usageLevel，驱动菜单/路由/页面区块裁剪。
// 设置页切换等级后调用 setLevel 立即生效，无需刷新。
export const useOpsConfigStore = defineStore('opsConfig', () => {
    const usageLevel = ref<UsageLevel>('basic')
    const loaded = ref(false)

    /** 从 system_config 拉取使用等级（读取失败保持当前值，缺省视为 basic） */
    async function ensureLoaded(force = false) {
        if (loaded.value && !force) return
        try {
            const list = (await configApi.getConfigList()) ?? []
            const item = Array.isArray(list)
                ? list.find((cfg) => cfg.configKey === 'usageLevel')
                : null
            usageLevel.value = normalizeLevel(item?.configValue)
            loaded.value = true
        } catch {
            // 读取失败保持当前值（默认 basic）
        }
    }

    /** 设置页切换等级后同步本地状态（菜单/路由即时生效） */
    function setLevel(level: UsageLevel) {
        usageLevel.value = normalizeLevel(level)
        loaded.value = true
    }

    return { usageLevel, loaded, ensureLoaded, setLevel }
})
