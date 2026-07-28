<script setup lang="ts">
import { ref } from "vue"
import { useRouter } from "vue-router"
import { TerminalSquare, Lock, User, CircleDot, ShieldCheck, ArrowRight, AlertCircle } from "lucide-vue-next"
import { useAuthStore } from "@/stores/auth"

const router = useRouter()
const auth = useAuthStore()

const username = ref("ops")
const password = ref("axiom")
const remember = ref(true)
const error = ref("")
const loading = ref(false)

async function submit() {
  error.value = ""
  if (!username.value.trim() || !password.value.trim()) {
    error.value = "请输入账号和密码"
    return
  }
  loading.value = true
  await new Promise((r) => setTimeout(r, 600))
  auth.login(username.value.trim(), password.value)
  loading.value = false
  router.push("/")
}
</script>

<template>
  <div class="relative flex min-h-screen items-center justify-center overflow-hidden bg-base-900 bg-grid">
    <!-- 氛围光晕 -->
    <div class="pointer-events-none absolute -top-40 left-1/2 h-96 w-[640px] -translate-x-1/2 rounded-full bg-teal/10 blur-[120px]" />
    <div class="pointer-events-none absolute bottom-0 right-0 h-72 w-72 rounded-full bg-amber/5 blur-[100px]" />

    <!-- 左侧品牌区 -->
    <div class="pointer-events-none absolute left-0 top-0 hidden h-full w-1/2 flex-col justify-between p-12 lg:flex">
      <div class="flex items-center gap-2.5">
        <div class="grid h-9 w-9 place-items-center rounded-md bg-teal/15 text-teal ring-1 ring-teal/30">
          <TerminalSquare :size="19" :stroke-width="1.75" />
        </div>
        <div class="leading-tight">
          <div class="font-mono text-base font-semibold text-ink">AXIOM</div>
          <div class="mono-tag text-ink-faint">ops console</div>
        </div>
      </div>
      <div class="max-w-md">
        <div class="mono-tag mb-3 text-teal">// mission control</div>
        <h1 class="text-balance font-mono text-3xl font-semibold leading-tight text-ink">
          用一句话<br />驾驭你的 Linux 集群
        </h1>
        <p class="mt-4 text-sm leading-relaxed text-ink-muted">
          自然语言驱动——意图识别、安全审查、命令执行与结果解读。把重复的运维交给智能体，把判断留给你。
        </p>
        <div class="mt-8 flex items-center gap-6 text-xs text-ink-faint">
          <div class="flex items-center gap-1.5">
            <ShieldCheck :size="14" class="text-teal" />
            <span>分级安全审查</span>
          </div>
          <div class="flex items-center gap-1.5">
            <CircleDot :size="14" class="text-ok" />
            <span>全链路审计</span>
          </div>
        </div>
      </div>
      <div class="font-mono text-[11px] text-ink-faint">© 2026 AXIOM · 大模型网关接入</div>
    </div>

    <!-- 登录卡片 -->
    <div class="relative z-10 w-full max-w-[400px] px-6">
      <div class="card scanline relative overflow-hidden p-7">
        <div class="pointer-events-none absolute inset-x-0 top-0 h-px bg-gradient-to-r from-transparent via-teal/60 to-transparent" />
        <div class="mb-6">
          <div class="mono-tag mb-1 text-teal">// gateway login</div>
          <h2 class="font-mono text-lg font-semibold text-ink">接入运维控制台</h2>
          <p class="mt-1 text-xs text-ink-muted">使用大模型网关账号登录</p>
        </div>

        <form class="space-y-4" @submit.prevent="submit">
          <div>
            <label class="mono-tag mb-1.5 block text-ink-muted">账号</label>
            <div class="relative">
              <User :size="15" class="pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 text-ink-faint" />
              <input v-model="username" type="text" autocomplete="username" class="input-field pl-9 font-mono" placeholder="ops" />
            </div>
          </div>
          <div>
            <label class="mono-tag mb-1.5 block text-ink-muted">密码</label>
            <div class="relative">
              <Lock :size="15" class="pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 text-ink-faint" />
              <input v-model="password" type="password" autocomplete="current-password" class="input-field pl-9 font-mono" placeholder="••••••••" />
            </div>
          </div>

          <div class="flex items-center justify-between text-xs">
            <label class="flex cursor-pointer items-center gap-2 text-ink-muted">
              <input v-model="remember" type="checkbox" class="h-3.5 w-3.5 accent-teal" />
              保持会话
            </label>
            <a class="text-teal/80 hover:text-teal" href="#">忘记密码？</a>
          </div>

          <div v-if="error" class="flex items-center gap-2 rounded-md border border-danger/30 bg-danger/10 px-3 py-2 text-xs text-danger">
            <AlertCircle :size="14" />
            {{ error }}
          </div>

          <button type="submit" :disabled="loading" class="btn-teal h-10 w-full text-sm">
            <span v-if="!loading" class="flex items-center gap-2">
              登录控制台
              <ArrowRight :size="15" />
            </span>
            <span v-else class="flex items-center gap-2">
              <CircleDot :size="14" class="animate-breathe" />
              正在接入…
            </span>
          </button>
        </form>

        <!-- 网关状态 -->
        <div class="mt-6 flex items-center justify-between border-t border-base-400 pt-4">
          <div class="flex items-center gap-2">
            <CircleDot :size="12" class="text-ok animate-breathe" />
            <span class="mono-tag text-ink-soft">网关在线</span>
          </div>
          <span class="font-mono text-[11px] text-ink-faint">gateway.local:443</span>
        </div>
      </div>
      <p class="mt-4 text-center font-mono text-[11px] text-ink-faint">
        演示环境 · 任意非空账号密码即可登录
      </p>
    </div>
  </div>
</template>
