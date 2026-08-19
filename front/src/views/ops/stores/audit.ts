import { defineStore } from 'pinia'
import { ref, watch } from 'vue'
import { useDebounceFn } from '@vueuse/core'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type { OpsAuditLog } from '@/api/moudels/ops'
import type { AuditLog, AuditTargetType, ExecStatus, ExecStrategy, RiskLevel } from '../types'
import { parseMetricTime } from './servers'

const $api = apiList as { ops: typeof opsApi }

/** 后端审计 PO → 前端 AuditLog（createTime 为 UTC "YYYY-MM-DD HH:MM:SS"） */
function toAuditLog(po: OpsAuditLog): AuditLog {
    const status = (po.status || 'failed') as ExecStatus
    // 执行方式：取消状态 → cancel；confirmedBy=user → 用户确认执行；其余（auto/空/自动流程）→ 自动执行
    const execStrategy: ExecStrategy =
        status === 'cancelled' ? 'cancel' : po.confirmedBy === 'user' ? 'confirm' : 'auto'
    return {
        id: po.id,
        ts: parseMetricTime(po.createTime),
        server: po.serverName,
        command: po.command,
        explanation: po.explanation || '',
        risk: (po.risk || 'safe') as RiskLevel,
        status,
        execStrategy,
        duration: po.duration,
        exitCode: po.exitCode ?? undefined,
        output: po.output || undefined,
    }
}

// 审计日志：ops_audit_list 服务端分页（kw/risk/status/targetType 变更 200ms 防抖重新查询，单页 limit 100）
export const useOpsAuditStore = defineStore('opsAudit', () => {
    const logs = ref<AuditLog[]>([])
    const total = ref(0)
    const kw = ref('')
    const risk = ref<RiskLevel | null>(null)
    const status = ref<ExecStatus | null>(null)
    /** 目标类型筛选（all = 服务器 + 数据库 + 本地） */
    const targetType = ref<AuditTargetType | 'all'>('all')

    async function load() {
        const page = await $api.ops.auditList({
            keyword: kw.value.trim() || undefined,
            risk: risk.value || undefined,
            status: status.value || undefined,
            targetType: targetType.value,
            page: 1,
            size: 100,
        })
        logs.value = page.records.map(toAuditLog)
        total.value = page.total
    }

    const debouncedLoad = useDebounceFn(() => {
        load().catch(() => {})
    }, 200)
    watch([kw, risk, status, targetType], () => debouncedLoad())

    return { logs, total, kw, risk, status, targetType, filtered: logs, load }
})
