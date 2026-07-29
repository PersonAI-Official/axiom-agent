<script setup lang="ts">
import { ref, computed } from "vue"
import { useRouter } from "vue-router"
import {
  Search,
  Plus,
  Server as ServerIcon,
  Eye,
  MoreVertical,
  MapPin,
  Cpu,
  MemoryStick,
  HardDrive,
  Clock,
  RefreshCw,
  Trash2,
  Plug,
  Terminal,
} from "lucide-vue-next"
import PageHeader from "@/components/PageHeader.vue"
import Badge from "@/components/Badge.vue"
import ResourceBar from "@/components/ResourceBar.vue"
import Drawer from "@/components/Drawer.vue"
import Modal from "@/components/Modal.vue"
import { useServersStore } from "@/stores/servers"
import { formatTime } from "@/composables/useMeta"
import type { Server, ServerDetail } from "@/types"

const router = useRouter()
const store = useServersStore()

const drawerOpen = ref(false)
const activeId = ref<string | null>(null)
const modalOpen = ref(false)
const menuId = ref<string | null>(null)

const activeDetail = ref<ServerDetail | undefined>(undefined)
const activeServer = computed(() =>
  activeId.value ? store.servers.find((s) => s.id === activeId.value) : undefined
)

async function openDetail(id: string) {
  activeId.value = id
  drawerOpen.value = true
  activeDetail.value = undefined
  try {
    activeDetail.value = await store.detail(id)
  } catch {
    /* 后端不可用时仅展示概览 */
  }
}

const form = ref({
  name: "",
  host: "",
  ip: "",
  port: 22,
  username: "ops",
  distro: "Ubuntu 22.04 LTS",
  tags: "生产",
  location: "北京-A",
})

async function submitAdd() {
  try {
    await store.add({
      name: form.value.name || "new-host",
      host: form.value.host || form.value.ip,
      port: form.value.port,
      username: form.value.username,
      tags: form.value.tags.split(/[,，]/).map((t) => t.trim()).filter(Boolean),
      location: form.value.location,
    })
    modalOpen.value = false
  } catch {
    /* 保存失败保持弹窗 */
  }
}

async function removeServer(s: Server) {
  menuId.value = null
  try {
    await store.remove(s.id)
  } catch {
    /* ignore */
  }
}

function refreshAll() {
  store.refresh().catch(() => {})
}

function reconnect(s: Server) {
  store.setStatus(s.id, s.status === "offline" ? "online" : "offline")
  menuId.value = null
}
</script>

<template>
  <div @click="menuId = null">
    <PageHeader
      eyebrow="// assets"
      title="服务器管理"
      subtitle="管理集群主机资产、连接状态与资源水位"
    >
      <template #actions>
        <button class="btn-ghost h-9 px-3 text-xs" @click="refreshAll">
          <RefreshCw :size="14" />
          刷新状态
        </button>
        <button class="btn-teal h-9 px-3 text-xs" @click="modalOpen = true">
          <Plus :size="14" />
          新增服务器
        </button>
      </template>
    </PageHeader>

    <!-- 过滤栏 -->
    <div class="card mb-4 flex flex-wrap items-center gap-3 p-3">
      <div class="relative min-w-[240px] flex-1">
        <Search :size="14" class="pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 text-ink-faint" />
        <input
          v-model="store.keyword"
          class="input-field pl-9 font-mono text-sm"
          placeholder="搜索主机名 / IP / 系统…"
        />
      </div>
      <div class="flex items-center gap-1.5">
        <button
          class="rounded-md border px-2.5 py-1.5 font-mono text-[11px] transition-colors"
          :class="!store.activeTag ? 'border-teal/40 bg-teal/10 text-teal' : 'border-base-400 text-ink-muted hover:text-ink'"
          @click="store.activeTag = null"
        >
          全部
        </button>
        <button
          v-for="t in store.tags"
          :key="t"
          class="rounded-md border px-2.5 py-1.5 font-mono text-[11px] transition-colors"
          :class="store.activeTag === t ? 'border-teal/40 bg-teal/10 text-teal' : 'border-base-400 text-ink-muted hover:text-ink'"
          @click="store.activeTag = t"
        >
          {{ t }}
        </button>
      </div>
    </div>

    <!-- 资产表格 -->
    <div class="card overflow-hidden">
      <table class="w-full text-sm">
        <thead>
          <tr class="border-b border-base-400 text-left">
            <th class="mono-tag px-4 py-3 font-medium text-ink-muted">主机</th>
            <th class="mono-tag px-4 py-3 font-medium text-ink-muted">地址</th>
            <th class="mono-tag px-4 py-3 font-medium text-ink-muted">状态</th>
            <th class="mono-tag px-4 py-3 font-medium text-ink-muted">系统</th>
            <th class="mono-tag px-4 py-3 font-medium text-ink-muted">资源</th>
            <th class="mono-tag px-4 py-3 font-medium text-ink-muted">标签</th>
            <th class="mono-tag px-4 py-3 font-medium text-ink-muted">运行时长</th>
            <th class="mono-tag px-4 py-3 text-right font-medium text-ink-muted">操作</th>
          </tr>
        </thead>
        <tbody class="divide-y divide-base-400/60">
          <tr
            v-for="srv in store.filtered"
            :key="srv.id"
            class="group cursor-pointer transition-colors hover:bg-base-600/50"
            @click="openDetail(srv.id)"
          >
            <td class="px-4 py-3">
              <div class="flex items-center gap-2.5">
                <div class="grid h-7 w-7 place-items-center rounded-md bg-base-600 text-ink-soft ring-1 ring-base-400">
                  <ServerIcon :size="13" />
                </div>
                <span class="font-mono text-ink">{{ srv.name }}</span>
              </div>
            </td>
            <td class="px-4 py-3 font-mono text-xs text-ink-soft">{{ srv.ip }}:{{ srv.port }}</td>
            <td class="px-4 py-3"><Badge kind="status" :value="srv.status" /></td>
            <td class="px-4 py-3 text-xs text-ink-soft">{{ srv.distro }}</td>
            <td class="px-4 py-3">
              <div class="flex w-44 flex-col gap-1">
                <ResourceBar :value="srv.cpu" compact label="C" />
                <ResourceBar :value="srv.memory" compact label="M" />
                <ResourceBar :value="srv.disk" compact label="D" />
              </div>
            </td>
            <td class="px-4 py-3">
              <div class="flex flex-wrap gap-1">
                <span
                  v-for="t in srv.tags"
                  :key="t"
                  class="rounded border border-base-400 bg-base-600 px-1.5 py-0.5 font-mono text-[10px] text-ink-muted"
                >{{ t }}</span>
              </div>
            </td>
            <td class="px-4 py-3 font-mono text-xs text-ink-soft">{{ srv.uptime }}</td>
            <td class="px-4 py-3 text-right" @click.stop>
              <div class="relative flex items-center justify-end gap-1">
                <button class="grid h-7 w-7 place-items-center rounded-md text-ink-muted hover:bg-base-500 hover:text-teal" title="详情" @click="openDetail(srv.id)">
                  <Eye :size="14" />
                </button>
                <button class="grid h-7 w-7 place-items-center rounded-md text-ink-muted hover:bg-base-500 hover:text-ink" @click="menuId = menuId === srv.id ? null : srv.id">
                  <MoreVertical :size="14" />
                </button>
                <div v-if="menuId === srv.id" class="absolute right-0 top-9 z-10 w-36 overflow-hidden rounded-md border border-base-300 bg-base-700 py-1 shadow-card">
                  <button class="flex w-full items-center gap-2 px-3 py-1.5 text-xs text-ink-soft hover:bg-base-500 hover:text-ink" @click="reconnect(srv)">
                    <Plug :size="13" /> {{ srv.status === 'offline' ? '连接主机' : '断开连接' }}
                  </button>
                  <button class="flex w-full items-center gap-2 px-3 py-1.5 text-xs text-ink-soft hover:bg-base-500 hover:text-ink" @click="router.push('/chat')">
                    <Terminal :size="13" /> 对话运维
                  </button>
                  <div class="my-1 h-px bg-base-400" />
                  <button class="flex w-full items-center gap-2 px-3 py-1.5 text-xs text-danger hover:bg-danger/10" @click="removeServer(srv)">
                    <Trash2 :size="13" /> 删除
                  </button>
                </div>
              </div>
            </td>
          </tr>
        </tbody>
      </table>
      <div v-if="!store.filtered.length" class="px-4 py-12 text-center text-sm text-ink-muted">
        未匹配到服务器
      </div>
      <div class="flex items-center justify-between border-t border-base-400 px-4 py-3 text-xs text-ink-muted">
        <span>共 {{ store.filtered.length }} 台主机</span>
        <span class="mono-tag">click row → 详情</span>
      </div>
    </div>

    <!-- 详情抽屉 -->
    <Drawer :open="drawerOpen" :title="activeServer?.name ?? '详情'" width="440px" @close="drawerOpen = false">
      <div v-if="activeServer" class="space-y-5">
        <!-- 概览 -->
        <div class="card p-4">
          <div class="flex items-center justify-between">
            <Badge kind="status" :value="activeServer.status" />
            <span class="mono-tag text-ink-faint">{{ activeServer.id }}</span>
          </div>
          <div class="mt-3 grid grid-cols-2 gap-3 font-mono text-xs">
            <div>
              <div class="text-ink-faint">IP</div>
              <div class="text-ink">{{ activeServer.ip }}:{{ activeServer.port }}</div>
            </div>
            <div>
              <div class="text-ink-faint">用户</div>
              <div class="text-ink">{{ activeServer.username }}</div>
            </div>
            <div>
              <div class="text-ink-faint">系统</div>
              <div class="text-ink">{{ activeServer.distro }}</div>
            </div>
            <div>
              <div class="text-ink-faint">位置</div>
              <div class="text-ink">{{ activeServer.location }}</div>
            </div>
          </div>
        </div>

        <!-- 资源 -->
        <div class="card p-4">
          <div class="mono-tag mb-3 text-ink-muted">资源水位</div>
          <div class="space-y-3">
            <div>
              <div class="mb-1 flex items-center gap-2 text-xs text-ink-soft"><Cpu :size="13" /> CPU</div>
              <ResourceBar :value="activeServer.cpu" />
            </div>
            <div>
              <div class="mb-1 flex items-center gap-2 text-xs text-ink-soft"><MemoryStick :size="13" /> 内存</div>
              <ResourceBar :value="activeServer.memory" />
            </div>
            <div>
              <div class="mb-1 flex items-center gap-2 text-xs text-ink-soft"><HardDrive :size="13" /> 磁盘</div>
              <ResourceBar :value="activeServer.disk" />
            </div>
          </div>
        </div>

        <!-- 服务 -->
        <div v-if="activeDetail" class="card p-4">
          <div class="mono-tag mb-3 text-ink-muted">服务状态</div>
          <div class="space-y-2">
            <div v-for="svc in activeDetail.services" :key="svc.name" class="flex items-center justify-between rounded-md bg-base-600/50 px-3 py-2">
              <span class="font-mono text-xs text-ink">{{ svc.name }}</span>
              <div class="flex items-center gap-2">
                <span class="font-mono text-[11px] text-ink-faint">{{ svc.uptime }}</span>
                <span class="h-1.5 w-1.5 rounded-full" :class="svc.status === 'running' ? 'bg-ok animate-breathe' : 'bg-danger'" />
              </div>
            </div>
          </div>
        </div>

        <!-- 最近操作 -->
        <div v-if="activeDetail" class="card p-4">
          <div class="mono-tag mb-3 text-ink-muted">最近操作</div>
          <div class="space-y-2.5">
            <div v-for="(op, i) in activeDetail.recentOps" :key="i" class="flex items-start gap-2 text-xs">
              <Clock :size="12" class="mt-0.5 text-ink-faint" />
              <div class="min-w-0 flex-1">
                <div class="truncate font-mono text-ink-soft">{{ op.action }}</div>
                <div class="mono-tag text-ink-faint">{{ op.user }} · {{ formatTime(op.ts) }}</div>
              </div>
            </div>
          </div>
        </div>

        <!-- 操作 -->
        <div class="flex gap-2">
          <button class="btn-teal h-9 flex-1 text-xs" @click="router.push('/chat')">
            <Terminal :size="13" /> 对话运维
          </button>
          <button class="btn-ghost h-9 px-3 text-xs" @click="reconnect(activeServer)">
            <Plug :size="13" /> 重连
          </button>
        </div>
      </div>
    </Drawer>

    <!-- 新增弹窗 -->
    <Modal :open="modalOpen" title="新增服务器" width="520px" @close="modalOpen = false">
      <div class="space-y-4">
        <div class="grid grid-cols-2 gap-3">
          <div>
            <label class="mono-tag mb-1.5 block text-ink-muted">主机名</label>
            <input v-model="form.name" class="input-field font-mono text-sm" placeholder="prod-web-01" />
          </div>
          <div>
            <label class="mono-tag mb-1.5 block text-ink-muted">IP 地址</label>
            <input v-model="form.ip" class="input-field font-mono text-sm" placeholder="10.20.0.1" />
          </div>
        </div>
        <div class="grid grid-cols-3 gap-3">
          <div>
            <label class="mono-tag mb-1.5 block text-ink-muted">端口</label>
            <input v-model.number="form.port" type="number" class="input-field font-mono text-sm" />
          </div>
          <div>
            <label class="mono-tag mb-1.5 block text-ink-muted">用户</label>
            <input v-model="form.username" class="input-field font-mono text-sm" />
          </div>
          <div>
            <label class="mono-tag mb-1.5 block text-ink-muted">位置</label>
            <input v-model="form.location" class="input-field font-mono text-sm" />
          </div>
        </div>
        <div>
          <label class="mono-tag mb-1.5 block text-ink-muted">操作系统</label>
          <input v-model="form.distro" class="input-field font-mono text-sm" />
        </div>
        <div>
          <label class="mono-tag mb-1.5 block text-ink-muted">标签（逗号分隔）</label>
          <input v-model="form.tags" class="input-field font-mono text-sm" placeholder="生产,web,nginx" />
        </div>
        <div class="rounded-md border border-info/30 bg-info/5 px-3 py-2 text-xs text-info">
          <Plug :size="13" class="mr-1.5 inline" />
          提交后将自动进行 SSH 连接测试与健康检查。
        </div>
        <div class="flex justify-end gap-2 border-t border-base-400 pt-4">
          <button class="btn-ghost h-9 px-4 text-xs" @click="modalOpen = false">取消</button>
          <button class="btn-teal h-9 px-4 text-xs" @click="submitAdd">连接测试并保存</button>
        </div>
      </div>
    </Modal>
  </div>
</template>
