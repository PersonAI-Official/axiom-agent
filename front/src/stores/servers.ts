import { defineStore } from "pinia"
import { ref, computed } from "vue"
import type { Server, ServerDetail } from "@/types"
import { mockServers, mockServerDetails } from "@/mock"

export const useServersStore = defineStore("servers", () => {
  const servers = ref<Server[]>([...mockServers])
  const keyword = ref("")
  const activeTag = ref<string | null>(null)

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

  function detail(id: string): ServerDetail | undefined {
    return mockServerDetails[id]
  }

  function add(server: Server) {
    servers.value.unshift(server)
  }

  function setStatus(id: string, status: Server["status"]) {
    const s = servers.value.find((x) => x.id === id)
    if (s) s.status = status
  }

  return { servers, keyword, activeTag, tags, filtered, stats, detail, add, setStatus }
})
