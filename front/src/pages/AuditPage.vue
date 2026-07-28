<script setup lang="ts">
import { ref, computed } from "vue"
import {
  Search,
  ScrollText,
  Filter,
  Eye,
  ShieldCheck,
  Terminal,
  Clock,
  User,
} from "lucide-vue-next"
import PageHeader from "@/components/PageHeader.vue"
import Badge from "@/components/Badge.vue"
import Modal from "@/components/Modal.vue"
import { useAuditStore } from "@/stores/audit"
import { riskMeta, execMeta, formatFullTime } from "@/composables/useMeta"
import type { RiskLevel, ExecStatus, AuditLog } from "@/types"

const store = useAuditStore()
const detailOpen = ref(false)
const activeId = ref<string | null>(null)

const active = computed<AuditLog | undefined>(() =>
  activeId.value ? store.logs.find((l) => l.id === activeId.value) : undefined
)

const riskOptions: RiskLevel[] = ["readonly", "low", "high", "forbidden"]
const statusOptions: ExecStatus[] = ["success", "failed", "blocked"]

function openDetail(id: string) {
  activeId.value = id
  detailOpen.value = true
}

// 执行链路回放
const timeline = computed(() => {
  if (!active.value) return []
  const r = active.value
  const steps = [
    { label: "用户发起", ts: r.ts, detail: `用户 ${r.user} 通过对话运维发起请求` },
    { label: "意图识别", ts: r.ts + 80, detail: "解析为运维意图并生成候选命令" },
    { label: "安全审查", ts: r.ts + 200, detail: `风险分级：${riskMeta[r.risk].label}` },
  ]
  if (r.status === "blocked") {
    steps.push({ label: "命令拦截", ts: r.ts + 260, detail: "命中安全黑名单，已阻止执行" })
  } else {
    steps.push({ label: "执行命令", ts: r.ts + 320, detail: `在 ${r.server} 上执行，耗时 ${r.duration}ms` })
    steps.push({
      label: r.status === "success" ? "执行成功" : "执行失败",
      ts: r.ts + 320 + r.duration,
      detail: r.status === "success" ? `退出码 ${r.exitCode}` : `退出码 ${r.exitCode ?? 1}，请排查`,
    })
  }
  return steps
})
</script>

<template>
  <div>
    <PageHeader
      eyebrow="// audit"
      title="审计日志"
      subtitle="全链路操作记录——谁、何时、在哪台机器、执行了什么、结果如何"
    >
      <template #actions>
        <span class="mono-tag text-ink-faint">共 {{ store.logs.length }} 条</span>
      </template>
    </PageHeader>

    <!-- 过滤栏 -->
    <div class="card mb-4 flex flex-wrap items-center gap-3 p-3">
      <div class="relative min-w-[240px] flex-1">
        <Search :size="14" class="pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 text-ink-faint" />
        <input
          v-model="store.kw"
          class="input-field pl-9 font-mono text-sm"
          placeholder="搜索命令 / 服务器 / 用户…"
        />
      </div>
      <div class="flex items-center gap-1.5">
        <Filter :size="13" class="text-ink-faint" />
        <button
          class="rounded-md border px-2.5 py-1.5 font-mono text-[11px] transition-colors"
          :class="!store.risk ? 'border-teal/40 bg-teal/10 text-teal' : 'border-base-400 text-ink-muted hover:text-ink'"
          @click="store.risk = null"
        >全部风险</button>
        <button
          v-for="r in riskOptions"
          :key="r"
          class="flex items-center gap-1.5 rounded-md border px-2.5 py-1.5 font-mono text-[11px] transition-colors"
          :class="store.risk === r ? 'border-teal/40 bg-teal/10 text-teal' : 'border-base-400 text-ink-muted hover:text-ink'"
          @click="store.risk = store.risk === r ? null : r"
        >
          <span class="h-1.5 w-1.5 rounded-full" :class="riskMeta[r].dot" />
          {{ riskMeta[r].label }}
        </button>
      </div>
      <div class="flex items-center gap-1.5">
        <button
          class="rounded-md border px-2.5 py-1.5 font-mono text-[11px] transition-colors"
          :class="!store.status ? 'border-teal/40 bg-teal/10 text-teal' : 'border-base-400 text-ink-muted hover:text-ink'"
          @click="store.status = null"
        >全部状态</button>
        <button
          v-for="st in statusOptions"
          :key="st"
          class="rounded-md border px-2.5 py-1.5 font-mono text-[11px] transition-colors"
          :class="store.status === st ? 'border-teal/40 bg-teal/10 text-teal' : 'border-base-400 text-ink-muted hover:text-ink'"
          @click="store.status = store.status === st ? null : st"
        >
          {{ execMeta[st].label }}
        </button>
      </div>
    </div>

    <!-- 日志表格 -->
    <div class="card overflow-hidden">
      <table class="w-full text-sm">
        <thead>
          <tr class="border-b border-base-400 text-left">
            <th class="mono-tag px-4 py-3 font-medium text-ink-muted">时间</th>
            <th class="mono-tag px-4 py-3 font-medium text-ink-muted">用户</th>
            <th class="mono-tag px-4 py-3 font-medium text-ink-muted">服务器</th>
            <th class="mono-tag px-4 py-3 font-medium text-ink-muted">命令</th>
            <th class="mono-tag px-4 py-3 font-medium text-ink-muted">风险</th>
            <th class="mono-tag px-4 py-3 font-medium text-ink-muted">结果</th>
            <th class="mono-tag px-4 py-3 font-medium text-ink-muted">耗时</th>
            <th class="mono-tag px-4 py-3 text-right font-medium text-ink-muted">详情</th>
          </tr>
        </thead>
        <tbody class="divide-y divide-base-400/60">
          <tr
            v-for="log in store.filtered"
            :key="log.id"
            class="group cursor-pointer transition-colors hover:bg-base-600/50"
            @click="openDetail(log.id)"
          >
            <td class="whitespace-nowrap px-4 py-3 font-mono text-xs text-ink-soft">{{ formatFullTime(log.ts) }}</td>
            <td class="px-4 py-3">
              <div class="flex items-center gap-1.5">
                <User :size="12" class="text-ink-faint" />
                <span class="font-mono text-xs text-ink-soft">{{ log.user }}</span>
              </div>
            </td>
            <td class="px-4 py-3 font-mono text-xs text-ink-soft">{{ log.server }}</td>
            <td class="max-w-[280px] px-4 py-3">
              <code class="block truncate font-mono text-xs text-teal-soft">{{ log.command }}</code>
            </td>
            <td class="px-4 py-3"><Badge kind="risk" :value="log.risk" /></td>
            <td class="px-4 py-3"><Badge kind="exec" :value="log.status" /></td>
            <td class="whitespace-nowrap px-4 py-3 font-mono text-xs text-ink-muted">
              {{ log.status === 'blocked' ? '—' : log.duration + 'ms' }}
            </td>
            <td class="px-4 py-3 text-right">
              <button class="grid h-7 w-7 place-items-center rounded-md text-ink-muted hover:bg-base-500 hover:text-teal" @click.stop="openDetail(log.id)">
                <Eye :size="14" />
              </button>
            </td>
          </tr>
        </tbody>
      </table>
      <div v-if="!store.filtered.length" class="px-4 py-12 text-center text-sm text-ink-muted">
        无匹配的审计记录
      </div>
      <div class="flex items-center justify-between border-t border-base-400 px-4 py-3 text-xs text-ink-muted">
        <span>显示 {{ store.filtered.length }} / {{ store.logs.length }} 条</span>
        <span class="mono-tag">click row → 回放</span>
      </div>
    </div>

    <!-- 详情回放 -->
    <Modal :open="detailOpen" title="操作详情回放" width="620px" @close="detailOpen = false">
      <div v-if="active" class="space-y-5">
        <!-- 概览 -->
        <div class="card p-4">
          <div class="mb-3 flex items-center justify-between">
            <div class="flex items-center gap-2">
              <Badge kind="risk" :value="active.risk" />
              <Badge kind="exec" :value="active.status" />
            </div>
            <span class="mono-tag text-ink-faint">{{ active.id }}</span>
          </div>
          <div class="grid grid-cols-2 gap-3 font-mono text-xs">
            <div>
              <div class="text-ink-faint">时间</div>
              <div class="text-ink">{{ formatFullTime(active.ts) }}</div>
            </div>
            <div>
              <div class="text-ink-faint">用户</div>
              <div class="text-ink">{{ active.user }}</div>
            </div>
            <div>
              <div class="text-ink-faint">服务器</div>
              <div class="text-ink">{{ active.server }}</div>
            </div>
            <div>
              <div class="text-ink-faint">耗时</div>
              <div class="text-ink">{{ active.status === 'blocked' ? '—' : active.duration + 'ms' }}</div>
            </div>
          </div>
        </div>

        <!-- 命令 -->
        <div class="overflow-hidden rounded-lg border border-base-400 bg-base-900">
          <div class="flex items-center gap-2 border-b border-base-400 px-3 py-2">
            <Terminal :size="13" class="text-teal" />
            <span class="mono-tag text-ink-muted">执行命令</span>
          </div>
          <pre class="cursor-block overflow-x-auto px-3 py-2.5 font-mono text-[13px] leading-relaxed text-teal-soft">{{ active.command }}</pre>
        </div>

        <!-- 执行链路 -->
        <div>
          <div class="mono-tag mb-3 flex items-center gap-1.5 text-ink-muted">
            <ScrollText :size="12" class="text-teal" /> 执行链路
          </div>
          <div class="relative space-y-3 border-l border-base-400 pl-5">
            <div v-for="(step, i) in timeline" :key="i" class="relative">
              <span
                class="absolute -left-[26px] top-1 h-2.5 w-2.5 rounded-full ring-4 ring-base-700"
                :class="i === timeline.length - 1
                  ? (active.status === 'success' ? 'bg-ok' : active.status === 'blocked' ? 'bg-amber' : 'bg-danger')
                  : 'bg-teal'"
              />
              <div class="flex items-center gap-2">
                <span class="font-mono text-xs font-semibold text-ink">{{ step.label }}</span>
                <span class="mono-tag text-ink-faint">{{ formatFullTime(step.ts) }}</span>
              </div>
              <p class="mt-0.5 text-xs text-ink-muted">{{ step.detail }}</p>
            </div>
          </div>
        </div>

        <!-- 安全说明 -->
        <div class="rounded-md border border-base-400 bg-base-600/40 px-3 py-2.5">
          <div class="flex items-start gap-2 text-xs text-ink-muted">
            <ShieldCheck :size="13" class="mt-0.5 shrink-0" :class="riskMeta[active.risk].text" />
            <span>{{ riskMeta[active.risk].desc }}</span>
          </div>
        </div>
      </div>
    </Modal>
  </div>
</template>
