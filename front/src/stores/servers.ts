import { defineStore } from "pinia"
import { ref, computed } from "vue"
import type { Server, ServerDetail } from "@/types"
import { mockServers, mockServerDetails } from "@/mock"
import { isDesktop } from "@/api/env"
import {
  listServers,
  getServerDetail,
  addServer,
  updateServer,
  deleteServer,
  testSshConnection,
  refreshMetrics,
  type AddServerInput,
  type TestSshInput,
} from "@/api"

// Tauri 桌面环境走 IPC，纯浏览器（yarn dev）走本地 mock
const desktop = isDesktop()

export const useServersStore = defineStore("servers", () => {
  const servers = ref<Server[]>(desktop ? [] : [...mockServers])
  const keyword = ref("")
  const activeTag = ref<string | null>(null)

  // 初始加载（Tauri IPC 异步，页面响应式自动更新）
  async function load() {
    if (!desktop) return
    servers.value = await listServers()
  }
  load().catch(() => {})

  const tags = computed(() => {
    const set = new Set<string>()
    servers.value.forEach((s) => s.tags.forEach((t) => set.add(t)))
    return [...set]
  })

  const filtered = computed(() => {
    const kw = keyword.value.trim().toLowerCase()
    return servers.value.filter((s) => {
      const matchKw =
        !kw ||
        s.name.toLowerCase().includes(kw) ||
        s.ip.includes(kw) ||
        s.distro.toLowerCase().includes(kw)
      const matchTag = !activeTag.value || s.tags.includes(activeTag.value)
      return matchKw && matchTag
    })
  })

  const stats = computed(() => {
    const total = servers.value.length
    const online = servers.value.filter((s) => s.status === "online").length
    const warning = servers.value.filter((s) => s.status === "warning").length
    const offline = servers.value.filter((s) => s.status === "offline").length
    const avgCpu = Math.round(
      servers.value.reduce((a, s) => a + s.cpu, 0) / (total || 1)
    )
    const avgMem = Math.round(
      servers.value.reduce((a, s) => a + s.memory, 0) / (total || 1)
    )
    const avgDisk = Math.round(
      servers.value.reduce((a, s) => a + s.disk, 0) / (total || 1)
    )
    return { total, online, warning, offline, avgCpu, avgMem, avgDisk }
  })

  async function detail(id: string): Promise<ServerDetail | undefined> {
    if (!desktop) return mockServerDetails[id]
    return getServerDetail(id)
  }

  async function add(input: AddServerInput): Promise<Server> {
    if (!desktop) {
      // mock 模式：本地构造并插入（模拟原行为）
      const s: Server = {
        id: "srv-" + Math.random().toString(36).slice(2, 6),
        name: input.name,
        host: input.host,
        ip: input.host,
        port: input.port,
        username: input.username,
        status: "online",
        distro: "Ubuntu 22.04 LTS",
        tags: input.tags,
        cpu: Math.floor(Math.random() * 40),
        memory: Math.floor(Math.random() * 50),
        disk: Math.floor(Math.random() * 60),
        uptime: "0d 0h",
        location: input.location ?? "",
      }
      servers.value.unshift(s)
      return s
    }
    const s = await addServer(input)
    servers.value.unshift(s)
    return s
  }

  async function update(server: Server, password?: string): Promise<Server> {
    if (!desktop) {
      const i = servers.value.findIndex((x) => x.id === server.id)
      if (i >= 0) servers.value[i] = server
      return server
    }
    const s = await updateServer(server, password)
    const i = servers.value.findIndex((x) => x.id === s.id)
    if (i >= 0) servers.value[i] = s
    return s
  }

  async function remove(id: string) {
    if (!desktop) {
      servers.value = servers.value.filter((x) => x.id !== id)
      return
    }
    await deleteServer(id)
    servers.value = servers.value.filter((x) => x.id !== id)
  }

  async function testConnection(input: TestSshInput) {
    if (!desktop) {
      return { ok: true, message: "mock 环境：连接成功（未实际测试）" }
    }
    return testSshConnection(input)
  }

  async function refresh(id?: string) {
    if (!desktop) return
    servers.value = await refreshMetrics(id)
  }

  function setStatus(id: string, status: Server["status"]) {
    const s = servers.value.find((x) => x.id === id)
    if (s) s.status = status
  }

  return {
    servers,
    keyword,
    activeTag,
    tags,
    filtered,
    stats,
    detail,
    add,
    update,
    remove,
    testConnection,
    refresh,
    setStatus,
    load,
  }
})
