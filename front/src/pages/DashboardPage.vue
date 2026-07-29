<script setup lang="ts">
import { ref, computed, onMounted } from "vue"
import { useRouter } from "vue-router"
import {
  Server as ServerIcon,
  Cpu,
  MemoryStick,
  HardDrive,
  TriangleAlert,
  MessagesSquare,
  PlusCircle,
  Activity,
  ArrowUpRight,
  CircleAlert,
  Info,
} from "lucide-vue-next"
import PageHeader from "@/components/PageHeader.vue"
import StatCard from "@/components/StatCard.vue"
import Badge from "@/components/Badge.vue"
import ResourceBar from "@/components/ResourceBar.vue"
import { useServersStore } from "@/stores/servers"
import { listAlerts, getMetricSeries } from "@/api"
import { isDesktop } from "@/api/env"
import { mockAlerts, mockMetrics } from "@/mock"
import { formatTime } from "@/composables/useMeta"
import type { Alert, MetricPoint } from "@/types"

const router = useRouter()
const servers = useServersStore()
const s = servers.stats

// 非桌面（纯浏览器）直接用 mock 数据，桌面走 IPC
const desktop = isDesktop()
const alerts = ref<Alert[]>(desktop ? [] : mockAlerts)
const metrics = ref<MetricPoint[]>(desktop ? [] : mockMetrics)

onMounted(async () => {
  if (!desktop) return
  // 触发后端指标采集（失败静默），再拉取告警与监控序列
  servers.refresh().catch(() => {})
  try {
    const [a, m] = await Promise.all([listAlerts(), getMetricSeries()])
    alerts.value = a
    metrics.value = m
  } catch {
    /* 后端不可用时静默 */
  }
})

const cpuTrend = computed(() => metrics.value.map((m) => m.cpu))
const memTrend = computed(() => metrics.value.map((m) => m.memory))
const netTrend = computed(() => metrics.value.map((m) => m.net))
const onlineTrend = [4, 5, 5, 4, 5, 5, 5, 5, 5, 4, 5, 5]

const topServers = computed(() =>
  [...servers.servers].sort((a, b) => b.memory - a.memory).slice(0, 4)
)

const alertMeta: Record<Alert["level"], { text: string; dot: string; icon: typeof Info }> = {
  critical: { text: "text-danger", dot: "bg-danger", icon: CircleAlert },
  warning: { text: "text-amber", dot: "bg-amber", icon: TriangleAlert },
  info: { text: "text-info", dot: "bg-info", icon: Info },
}

function goto(path: string) {
  router.push(path)
}
</script>

<template>
  <div class="flex h-[calc(100vh-3rem)] flex-col overflow-hidden lg:h-[calc(100vh-4rem)]">
    <PageHeader
      eyebrow="// overview"
      title="运维仪表盘"
      subtitle="实时掌控服务器集群状态、资源水位与告警事件"
    >
      <template #actions>
        <button class="btn-ghost h-9 px-3 text-xs" @click="goto('/servers')">
          <ServerIcon :size="14" />
          服务器管理
        </button>
        <button class="btn-teal h-9 px-3 text-xs" @click="goto('/chat')">
          <MessagesSquare :size="14" />
          对话运维
        </button>
      </template>
    </PageHeader>

    <!-- 统计卡 -->
    <div class="grid shrink-0 grid-cols-2 gap-4 lg:grid-cols-4">
      <StatCard
        label="服务器总数"
        :value="s.total"
        unit="台"
        :icon="ServerIcon"
        tone="teal"
        :trend="onlineTrend"
        :foot="`在线 ${s.online} · 离线 ${s.offline} · 告警 ${s.warning}`"
      />
      <StatCard
        label="平均 CPU"
        :value="s.avgCpu"
        unit="%"
        :icon="Cpu"
        tone="info"
        :trend="cpuTrend"
        foot="近 1 小时趋势"
      />
      <StatCard
        label="平均内存"
        :value="s.avgMem"
        unit="%"
        :icon="MemoryStick"
        :tone="s.avgMem >= 75 ? 'amber' : 'teal'"
        :trend="memTrend"
        foot="近 1 小时趋势"
      />
      <StatCard
        label="平均磁盘"
        :value="s.avgDisk"
        unit="%"
        :icon="HardDrive"
        :tone="s.avgDisk >= 75 ? 'amber' : 'teal'"
        :trend="netTrend"
        foot="近 1 小时趋势"
      />
    </div>

    <!-- 监控 + 告警（弹性填充） -->
    <div class="mt-4 grid min-h-0 flex-1 grid-cols-1 gap-4 lg:grid-cols-3">
      <!-- 监控图表 -->
      <div class="card flex min-h-0 flex-col lg:col-span-2">
        <div class="flex shrink-0 items-center justify-between border-b border-base-400 px-5 py-3">
          <div class="flex items-center gap-2">
            <Activity :size="15" class="text-teal" />
            <span class="font-mono text-sm font-semibold text-ink">资源监控</span>
            <span class="mono-tag text-ink-faint">近 60min</span>
          </div>
          <div class="flex items-center gap-4 text-[11px]">
            <span class="flex items-center gap-1.5 text-ink-muted"><span class="h-1.5 w-1.5 rounded-full bg-teal" />CPU</span>
            <span class="flex items-center gap-1.5 text-ink-muted"><span class="h-1.5 w-1.5 rounded-full bg-amber" />内存</span>
            <span class="flex items-center gap-1.5 text-ink-muted"><span class="h-1.5 w-1.5 rounded-full bg-info" />网络</span>
          </div>
        </div>
        <!-- 条形图（弹性高度） -->
        <div class="flex min-h-0 flex-1 flex-col p-5">
          <div class="flex min-h-0 flex-1 items-end gap-2">
            <div v-for="(m, i) in metrics" :key="i" class="flex h-full min-w-0 flex-1 flex-col items-center justify-end gap-1">
              <div class="flex w-full flex-1 items-end justify-center gap-0.5">
                <div class="w-1.5 rounded-t bg-teal/70 transition-all hover:bg-teal" :style="{ height: m.cpu + '%' }" :title="`CPU ${m.cpu}%`" />
                <div class="w-1.5 rounded-t bg-amber/70 transition-all hover:bg-amber" :style="{ height: m.memory + '%' }" :title="`内存 ${m.memory}%`" />
                <div class="w-1.5 rounded-t bg-info/70 transition-all hover:bg-info" :style="{ height: m.net + '%' }" :title="`网络 ${m.net}%`" />
              </div>
              <span class="mono-tag shrink-0 text-ink-faint">{{ m.t }}</span>
            </div>
          </div>
        </div>
        <!-- Top 主机 -->
        <div class="shrink-0 border-t border-base-400 px-5 py-3">
          <div class="mono-tag mb-2.5 text-ink-muted">资源占用 TOP 主机</div>
          <div class="space-y-2">
            <div v-for="srv in topServers" :key="srv.id" class="flex items-center gap-4">
              <div class="flex w-40 items-center gap-2">
                <span class="h-1.5 w-1.5 rounded-full" :class="srv.status === 'online' ? 'bg-ok' : srv.status === 'warning' ? 'bg-amber' : 'bg-ink-faint'" />
                <span class="truncate font-mono text-xs text-ink">{{ srv.name }}</span>
              </div>
              <div class="flex-1"><ResourceBar :value="srv.cpu" label="CPU" compact /></div>
              <div class="flex-1"><ResourceBar :value="srv.memory" label="MEM" compact /></div>
              <div class="flex-1"><ResourceBar :value="srv.disk" label="DISK" compact /></div>
            </div>
          </div>
        </div>
      </div>

      <!-- 告警 -->
      <div class="card flex min-h-0 flex-col">
        <div class="flex shrink-0 items-center justify-between border-b border-base-400 px-5 py-3">
          <div class="flex items-center gap-2">
            <TriangleAlert :size="15" class="text-amber" />
            <span class="font-mono text-sm font-semibold text-ink">最近告警</span>
          </div>
          <span class="mono-tag text-ink-faint">{{ alerts.length }} 条</span>
        </div>
        <div class="min-h-0 flex-1 divide-y divide-base-400/60 overflow-y-auto">
          <div
            v-for="a in alerts"
            :key="a.id"
            class="group flex cursor-pointer items-start gap-3 px-5 py-3 transition-colors hover:bg-base-600/50"
            @click="goto('/chat')"
          >
            <span class="mt-1 h-2 w-2 shrink-0 rounded-full" :class="alertMeta[a.level].dot" />
            <div class="min-w-0 flex-1">
              <div class="flex items-center gap-2">
                <Badge kind="exec" :value="a.level === 'critical' ? 'blocked' : 'pending'" />
                <span class="font-mono text-xs text-ink">{{ a.server }}</span>
                <span class="ml-auto mono-tag text-ink-faint">{{ formatTime(a.ts) }}</span>
              </div>
              <p class="mt-1 text-xs leading-relaxed text-ink-soft">{{ a.message }}</p>
            </div>
            <ArrowUpRight :size="14" class="mt-1 text-ink-faint opacity-0 transition-opacity group-hover:opacity-100" />
          </div>
        </div>
        <div class="shrink-0 border-t border-base-400 p-3">
          <button class="btn-ghost h-8 w-full text-xs" @click="goto('/audit')">查看全部审计</button>
        </div>
      </div>
    </div>

    <!-- 快捷入口 -->
    <div class="mt-4 grid shrink-0 grid-cols-1 gap-4 sm:grid-cols-3">
      <button
        class="card scanline group relative overflow-hidden p-4 text-left transition-all hover:border-teal/40"
        @click="goto('/chat')"
      >
        <div class="flex items-center justify-between">
          <div class="grid h-9 w-9 place-items-center rounded-md bg-teal/10 text-teal ring-1 ring-teal/25">
            <MessagesSquare :size="17" />
          </div>
          <ArrowUpRight :size="16" class="text-ink-faint transition-colors group-hover:text-teal" />
        </div>
        <div class="mt-3 font-mono text-sm font-semibold text-ink">对话运维</div>
        <p class="mt-1 text-xs text-ink-muted">用自然语言指挥服务器，自动生成安全命令</p>
      </button>

      <button
        class="card group relative overflow-hidden p-4 text-left transition-all hover:border-amber/40"
        @click="goto('/servers')"
      >
        <div class="flex items-center justify-between">
          <div class="grid h-9 w-9 place-items-center rounded-md bg-amber/10 text-amber ring-1 ring-amber/25">
            <PlusCircle :size="17" />
          </div>
          <ArrowUpRight :size="16" class="text-ink-faint transition-colors group-hover:text-amber" />
        </div>
        <div class="mt-3 font-mono text-sm font-semibold text-ink">新增服务器</div>
        <p class="mt-1 text-xs text-ink-muted">接入主机、配置 SSH 凭证、连接测试</p>
      </button>

      <button
        class="card group relative overflow-hidden p-4 text-left transition-all hover:border-info/40"
        @click="goto('/servers')"
      >
        <div class="flex items-center justify-between">
          <div class="grid h-9 w-9 place-items-center rounded-md bg-info/10 text-info ring-1 ring-info/25">
            <ServerIcon :size="17" />
          </div>
          <ArrowUpRight :size="16" class="text-ink-faint transition-colors group-hover:text-info" />
        </div>
        <div class="mt-3 font-mono text-sm font-semibold text-ink">资产清单</div>
        <p class="mt-1 text-xs text-ink-muted">查看全部主机状态、分组与资源水位</p>
      </button>
    </div>
  </div>
</template>
