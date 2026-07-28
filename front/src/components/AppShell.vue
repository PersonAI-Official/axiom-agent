<script setup lang="ts">
import { computed } from "vue"
import { useRoute, useRouter } from "vue-router"
import {
  LayoutDashboard,
  Server,
  MessagesSquare,
  ScrollText,
  LogOut,
  TerminalSquare,
  CircleDot,
} from "lucide-vue-next"
import { useAuthStore } from "@/stores/auth"
import { cn } from "@/lib/utils"

const route = useRoute()
const router = useRouter()
const auth = useAuthStore()

const nav = [
  { name: "dashboard", to: "/", label: "运维仪表盘", icon: LayoutDashboard },
  { name: "servers", to: "/servers", label: "服务器管理", icon: Server },
  { name: "chat", to: "/chat", label: "对话运维", icon: MessagesSquare },
  { name: "audit", to: "/audit", label: "审计日志", icon: ScrollText },
]

const activeName = computed(() => route.name as string)

function go(to: string) {
  router.push(to)
}

function logout() {
  auth.logout()
  router.push("/login")
}
</script>

<template>
  <div class="flex h-full bg-base-800">
    <!-- 侧边栏 -->
    <aside class="flex w-60 shrink-0 flex-col border-r border-base-400 bg-base-900">
      <!-- Logo -->
      <div class="flex h-14 items-center gap-2.5 border-b border-base-400 px-5">
        <div class="grid h-8 w-8 place-items-center rounded-md bg-teal/15 text-teal ring-1 ring-teal/30">
          <TerminalSquare :size="17" :stroke-width="1.75" />
        </div>
        <div class="leading-tight">
          <div class="font-mono text-sm font-semibold text-ink">AXIOM</div>
          <div class="mono-tag text-ink-faint">ops console</div>
        </div>
      </div>

      <!-- 导航 -->
      <nav class="flex-1 space-y-1 p-3">
        <div class="mono-tag mb-2 px-3 text-ink-faint">导航</div>
        <button
          v-for="item in nav"
          :key="item.name"
          @click="go(item.to)"
          :class="cn(
            'group flex w-full items-center gap-3 rounded-md px-3 py-2 text-sm transition-all duration-200',
            activeName === item.name
              ? 'bg-teal/10 text-teal ring-1 ring-inset ring-teal/25'
              : 'text-ink-soft hover:bg-base-600 hover:text-ink'
          )"
        >
          <component :is="item.icon" :size="16" :stroke-width="1.75" />
          <span>{{ item.label }}</span>
          <span v-if="activeName === item.name" class="ml-auto h-1.5 w-1.5 rounded-full bg-teal animate-breathe" />
        </button>
      </nav>

      <!-- 网关状态 -->
      <div class="mx-3 mb-3 rounded-md border border-base-400 bg-base-700/60 p-3">
        <div class="flex items-center gap-2">
          <CircleDot :size="13" class="text-ok animate-breathe" />
          <span class="mono-tag text-ink-soft">网关在线</span>
        </div>
        <div class="mt-1.5 font-mono text-[11px] text-ink-faint">gateway.local · v2.4</div>
      </div>

      <!-- 用户 -->
      <div class="border-t border-base-400 p-3">
        <div class="flex items-center gap-3 rounded-md px-2 py-2">
          <div class="grid h-8 w-8 place-items-center rounded-full bg-base-600 font-mono text-xs text-teal ring-1 ring-base-300">
            {{ (auth.username ?? "U").slice(0, 2).toUpperCase() }}
          </div>
          <div class="min-w-0 flex-1 leading-tight">
            <div class="truncate text-sm text-ink">{{ auth.username ?? "未登录" }}</div>
            <div class="mono-tag text-ink-faint">运维工程师</div>
          </div>
          <button class="grid h-7 w-7 place-items-center rounded-md text-ink-muted hover:bg-base-500 hover:text-danger" title="退出登录" @click="logout">
            <LogOut :size="15" />
          </button>
        </div>
      </div>
    </aside>

    <!-- 主内容 -->
    <main class="flex-1 overflow-y-auto bg-grid">
      <div class="mx-auto max-w-[1400px] p-6 lg:p-8">
        <slot />
      </div>
    </main>
  </div>
</template>
