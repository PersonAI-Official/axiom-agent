import { defineStore } from 'pinia'
import { ref } from 'vue'
import personAiApi, { type PersonAiCapability, type PersonAiProviderUpdate, type PersonAiStatus } from '@/api/moudels/personAi'

/**
 * Person-AI Provider 状态与能力矩阵。
 *
 * - enabled：用户是否在模型配置里选中 Person-AI（决定功能入口是否展示）
 * - loggedIn：登录凭据是否完整（决定功能是否可执行）
 * - capabilities：选中时展示的能力列表
 */
export const usePersonAiStore = defineStore('personAi', () => {
    const enabled = ref(false)
    const loggedIn = ref(false)
    const baseUrl = ref('https://personai.chat/person-ai-index')
    const name = ref('Person-AI')
    const clientName = ref('')
    const capabilities = ref<PersonAiCapability[]>([])
    const loaded = ref(false)

    function setStatus(status: PersonAiStatus | null | undefined) {
        enabled.value = Boolean(status?.enabled)
        loggedIn.value = Boolean(status?.loggedIn)
        baseUrl.value = status?.baseUrl || 'https://personai.chat/person-ai-index'
        name.value = status?.name || 'Person-AI'
        clientName.value = status?.clientName || ''
        capabilities.value = Array.isArray(status?.capabilities) ? status.capabilities : []
        loaded.value = true
    }

    async function ensureLoaded(force = false) {
        if (loaded.value && !force) return
        try {
            setStatus(await personAiApi.getStatus())
        } catch {
            // 后端未就绪时保持默认（未选中），避免阻塞首屏
        }
    }

    async function updateProvider(patch: PersonAiProviderUpdate) {
        setStatus(await personAiApi.updateProvider(patch))
        return enabled.value
    }

    /** 入口是否展示：选中 Person-AI 即展示（未登录时由页面置灰/引导登录） */
    function has(capability: PersonAiCapability): boolean {
        return enabled.value && capabilities.value.includes(capability)
    }

    /** 功能是否可执行：选中 + 登录 + 能力包含 */
    function canUse(capability: PersonAiCapability): boolean {
        return has(capability) && loggedIn.value
    }

    return {
        enabled,
        loggedIn,
        baseUrl,
        name,
        clientName,
        capabilities,
        loaded,
        setStatus,
        ensureLoaded,
        updateProvider,
        has,
        canUse,
    }
})
