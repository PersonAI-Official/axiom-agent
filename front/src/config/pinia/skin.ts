import { defineStore } from 'pinia'
import { ref } from 'vue'
import { listen } from '@tauri-apps/api/event'
import { save as saveDialog } from '@tauri-apps/plugin-dialog'
import skinApi from '@/api/moudels/skin'
import type { MarketSkin, SkinData, SkinInfo } from '@/api/moudels/skin'
import { invokeRaw } from '@/utils/invoke'
import { isTauri } from '@/utils/tauri'
import * as skinEngine from '@/utils/skinEngine'

export const useSkinStore = defineStore('skin', () => {
    const activeSkinId = ref('')
    const installedSkins = ref<SkinInfo[]>([])
    const marketList = ref<MarketSkin[]>([])
    const marketTotal = ref(0)
    const isLoading = ref(false)
    const previewUrlCache = ref<Record<string, string>>({})

    async function loadInstalledSkins() {
        isLoading.value = true
        try {
            const list = await skinApi.list()
            installedSkins.value = list || []
            const active = installedSkins.value.find((item) => item.isActive)
            activeSkinId.value = active ? active.id : 'default'
        } finally {
            isLoading.value = false
        }
    }

    async function applySkinById(id: string) {
        const skinData = await skinApi.get(id)
        await skinEngine.applySkin(skinData)
        activeSkinId.value = id
    }

    async function activate(id: string) {
        await skinApi.activate(id)
        // 直接应用皮肤并刷新列表，不依赖 skin-changed 事件
        // （生产环境下事件监听可能因动态 chunk 加载等问题未建立）
        try {
            await applySkinById(id)
            await loadInstalledSkins()
        } catch (e) {
            // 应用失败时由 skin-changed 事件兜底
        }
    }

    async function installFromZipBytes(zipBytes: number[], overwrite = false) {
        const info = await skinApi.install(zipBytes, overwrite)
        await loadInstalledSkins()
        return info
    }

    async function installFromPath(zipPath: string, overwrite = false) {
        const info = await skinApi.importFromPath(zipPath, overwrite)
        await loadInstalledSkins()
        return info
    }

    async function uninstall(id: string) {
        await skinApi.uninstall(id)
        const cached = previewUrlCache.value[id]
        if (cached) {
            URL.revokeObjectURL(cached)
            delete previewUrlCache.value[id]
        }
        await loadInstalledSkins()
        // 卸载激活皮肤时后端已重置为 default 并 emit skin-changed，由事件监听统一应用，避免重复应用
    }

    async function exportSkin(id: string) {
        const fileName = `${id}.zip`
        // Tauri 桌面端：原生保存对话框 + 后端写文件，
        // 规避 WebView2 File System Access API 对系统目录的限制（tauri.localhost 无法写入）
        if (isTauri) {
            const savePath = await saveDialog({
                title: '导出皮肤',
                defaultPath: fileName,
                filters: [{ name: '皮肤包', extensions: ['zip'] }]
            })
            if (!savePath) return false // 用户取消
            await skinApi.exportZip(id, savePath)
            return true
        }
        const bytes = await skinApi.exportZip(id)
        if (typeof window.showSaveFilePicker === 'function') {
            try {
                const handle = await window.showSaveFilePicker({
                    suggestedName: fileName,
                    types: [{ description: '皮肤包', accept: { 'application/zip': ['.zip'] } }]
                })
                const writable = await handle.createWritable()
                await writable.write(new Blob([new Uint8Array(bytes)], { type: 'application/zip' }))
                await writable.close()
                return true
            } catch (e) {
                if (e instanceof DOMException && e.name === 'AbortError') return false
                throw e
            }
        }
        const blob = new Blob([new Uint8Array(bytes)], { type: 'application/zip' })
        const url = URL.createObjectURL(blob)
        const link = document.createElement('a')
        link.href = url
        link.download = fileName
        link.click()
        URL.revokeObjectURL(url)
        return true
    }

    async function fetchMarket(params: { tags?: string[], keyword?: string, page?: number, size?: number } = {}) {
        isLoading.value = true
        try {
            const res = await skinApi.listMarket(params)
            marketList.value = res?.list || []
            marketTotal.value = res?.total || 0
        } finally {
            isLoading.value = false
        }
    }

    async function fetchMarketDetail(id: string) {
        return skinApi.getMarket(id)
    }

    async function downloadAndInstall(id: string, overwrite = false) {
        const zipBytes = await skinApi.downloadMarket(id)
        const info = await skinApi.install(zipBytes, overwrite)
        await loadInstalledSkins()
        return info
    }

    async function getPreviewUrl(id: string) {
        const info = installedSkins.value.find((item) => item.id === id)
        if (info?.previewUrl && /^https?:\/\//i.test(info.previewUrl)) return info.previewUrl
        const cached = previewUrlCache.value[id]
        if (cached) return cached
        const bytes = await skinApi.readResource(id, 'preview.png')
        const url = URL.createObjectURL(new Blob([new Uint8Array(bytes)], { type: 'image/png' }))
        previewUrlCache.value[id] = url
        return url
    }

    async function initActiveSkin() {
        try {
            const res = await invokeRaw<SkinData>('get_active_skin')
            if (res.code !== 200 || !res.data) return
            await skinEngine.applySkin(res.data)
            activeSkinId.value = res.data.info.id
        } catch (e) {
            // ignore
        }
    }

    // 监听后端 skin-changed 事件（LLM 皮肤工具或设置面板操作触发），
    // 刷新已安装列表并重新应用当前激活皮肤，保证界面实时生效
    function clearPreviewUrlCache() {
        for (const url of Object.values(previewUrlCache.value)) {
            URL.revokeObjectURL(url)
        }
        previewUrlCache.value = {}
    }

    async function listenSkinChanged() {
        try {
            await listen('skin-changed', async () => {
                // 皮肤可能已被重装/更新，先释放并清空本地预览缓存，避免沿用旧 blob URL
                clearPreviewUrlCache()
                await loadInstalledSkins()
                await initActiveSkin()
            })
        } catch (e) {
            // ignore
        }
    }

    return {
        activeSkinId,
        installedSkins,
        marketList,
        marketTotal,
        isLoading,
        previewUrlCache,
        loadInstalledSkins,
        applySkinById,
        activate,
        installFromZipBytes,
        installFromPath,
        uninstall,
        exportSkin,
        fetchMarket,
        fetchMarketDetail,
        downloadAndInstall,
        getPreviewUrl,
        initActiveSkin,
        listenSkinChanged
    }
})
