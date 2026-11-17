<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import { ArrowRight, Connection, Delete, Plus } from '@element-plus/icons-vue'
import type { SettingsForm } from './useSettingsForm'
import { deriveProviderName, EMBEDDING_VENDOR_CUSTOM, EMBEDDING_VENDOR_REMOTE, newProviderId } from './useSettingsForm'
import apiList from '@/api/apiList'
import type {
    ChatModelOption,
    EmbeddingModelOption,
    LocalModelTier,
    LocalProviderFormItem,
    LocalProviderModelFormItem,
} from '@/api/moudels/config'
import { usePersonAiStore } from '@/views/ops/stores/personAi'
import { usePersonAiLogin } from '@/views/ops/composables/usePersonAiLogin'

const props = defineProps<{
    form: SettingsForm
}>()

const emit = defineEmits<{
    (e: 'update:form', patch: Partial<SettingsForm>): void
}>()

const updateForm = <K extends keyof SettingsForm>(key: K, value: SettingsForm[K]) => {
    emit('update:form', { [key]: value } as Partial<SettingsForm>)
}

const personAi = usePersonAiStore()
const {
    starting: personAiLoginStarting,
    waiting: personAiLoginWaiting,
    loginUrl: personAiLoginUrl,
    browserOpened: personAiLoginBrowserOpened,
    startLogin: startPersonAiLogin,
    cancelLogin: cancelPersonAiLogin,
    reopenLoginPage: reopenPersonAiLogin,
} = usePersonAiLogin()
const personAiEnabled = ref(personAi.enabled)
const personAiBaseUrl = ref(personAi.baseUrl)
const personAiSaving = ref(false)

async function persistPersonAiProvider(successMessage?: string): Promise<boolean> {
    personAiSaving.value = true
    try {
        await personAi.updateProvider({
            enabled: personAiEnabled.value,
            baseUrl: personAiBaseUrl.value.trim() || undefined,
        })
        if (successMessage) {
            ElMessage.success(successMessage)
        }
        return true
    } catch (error: any) {
        ElMessage.error(error?.msg || error?.message || '保存 Person-AI Provider 失败')
        return false
    } finally {
        personAiSaving.value = false
    }
}

async function savePersonAiProvider() {
    if (await persistPersonAiProvider('Person-AI Provider 配置已保存')) {
        await loadRemoteModels()
    }
}

/** 登录按钮：先落库当前服务地址，再直接打开 Person-AI 网页登录 */
async function loginPersonAi() {
    if (!personAiEnabled.value || personAiSaving.value) return
    if (!(await persistPersonAiProvider())) return
    await startPersonAiLogin()
}

/**
 * 写入剪贴板。
 *
 * WebView2 里 `navigator.clipboard` 在窗口未聚焦时会直接 rejected，
 * 因此失败后回退到 textarea + execCommand。
 */
async function copyTextToClipboard(text: string): Promise<boolean> {
    try {
        if (navigator.clipboard?.writeText) {
            await navigator.clipboard.writeText(text)
            return true
        }
    } catch {
        // 无焦点 / 未授权：继续走兜底方案
    }
    try {
        const textarea = document.createElement('textarea')
        textarea.value = text
        textarea.setAttribute('readonly', '')
        textarea.style.position = 'fixed'
        textarea.style.opacity = '0'
        document.body.appendChild(textarea)
        textarea.select()
        const copied = document.execCommand('copy')
        document.body.removeChild(textarea)
        return copied
    } catch {
        return false
    }
}

/** 复制登录链接：系统/安全软件拦截浏览器拉起时的兜底 */
async function copyPersonAiLoginUrl() {
    const url = personAiLoginUrl.value
    if (!url) return
    if (await copyTextToClipboard(url)) {
        ElMessage.success('登录链接已复制，请在浏览器中打开')
    } else {
        ElMessage.error('复制失败，请手动选中登录链接复制')
    }
}

async function logoutPersonAi() {
    try {
        await (apiList as any).serverAuth?.logout?.()
        await personAi.ensureLoaded(true)
        remoteModels.value = []
        ElMessage.success('已退出 Person-AI')
    } catch (error: any) {
        ElMessage.error(error?.msg || error?.message || '退出 Person-AI 失败')
    }
}

// 远程高质量模型列表（只读，来源于服务端）
const remoteModels = ref<ChatModelOption[]>([])
const remoteLoading = ref(false)

const loadRemoteModels = async () => {
    if (!personAi.enabled) {
        remoteModels.value = []
        return
    }
    remoteLoading.value = true
    try {
        const models = await (apiList as any).config?.getChatModels?.()
        if (Array.isArray(models)) {
            remoteModels.value = models.filter((m: ChatModelOption) => m?.type === 'remote')
        }
    } catch {
        remoteModels.value = []
    } finally {
        remoteLoading.value = false
    }
}

watch(
    () => personAi.enabled,
    (enabled) => {
        personAiEnabled.value = enabled
        if (enabled) void loadRemoteModels()
        else remoteModels.value = []
    },
)
watch(
    () => personAi.baseUrl,
    (value) => {
        personAiBaseUrl.value = value || 'https://personai.chat/person-ai-index'
    },
)
watch(
    () => personAi.loggedIn,
    (loggedIn) => {
        if (loggedIn) void loadRemoteModels()
    },
)

onMounted(() => {
    loadRemoteModels()
    loadEmbeddingModels()
})

const formatContextLength = (value: number) => (value && value > 0) ? value.toLocaleString() : '未设置'

// ─── 本地模型供应商（高/中/低三档） ───

const TIER_META: Array<{ value: LocalModelTier, label: string, short: string, hint: string }> = [
    { value: 'high', label: '高档', short: '高', hint: '主对话、复杂推理' },
    { value: 'middle', label: '中档', short: '中', hint: '中等复杂度任务' },
    { value: 'low', label: '低档', short: '低', hint: '标题、摘要、风险判定等轻量任务' },
]

const providers = computed(() => props.form.localModelProviders || [])

/** 当前编辑中的供应商草稿：编辑即实时回写到表单，取消时按快照还原 */
const draft = ref<LocalProviderFormItem | null>(null)
const editingId = ref<string>('')
const originalDraft = ref<LocalProviderFormItem | null>(null)
const draftIsNew = ref(false)
const advancedOpen = ref(true)
const testState = ref<{ loading: boolean, ok: boolean | null, text: string }>({ loading: false, ok: null, text: '' })
const fetchedModels = ref<string[]>([])
const pickedModel = ref('')
/** 展开模型行高级设置的索引（-1 = 全部收起） */
const expandedModelIndex = ref(-1)

// ─── 内置供应商目录（public/data/modelProviders.json，按需加载） ───

interface ModelCatalogModel {
    id: string
    name: string
    contextLength: number
    multimodal: boolean
    reasoning: boolean
}

interface ModelCatalogProvider {
    id: string
    name: string
    envKey: string
    baseUrl: string
    wireType: string
    rejected: boolean
    rejectReason: string
    models: ModelCatalogModel[]
}

const catalogProviders = ref<ModelCatalogProvider[]>([])
const catalogLoading = ref(false)
const fetchedSource = ref<'remote' | 'builtin'>('remote')
const envDetected = ref<boolean | null>(null)

const catalogById = computed(() => new Map(catalogProviders.value.map(item => [item.id, item])))

/** 可直接使用的内置供应商：OpenAI 兼容协议且未被标记为不支持 */
const usableCatalogProviders = computed(() =>
    catalogProviders.value.filter(item => item.wireType === 'openai' && !item.rejected),
)

/** 非 OpenAI 协议/专有 SDK：展示但禁止选择，避免配出运行时不可用的条目 */
const unsupportedCatalogProviders = computed(() =>
    catalogProviders.value.filter(item => item.wireType !== 'openai' || item.rejected),
)

const loadProviderCatalog = async () => {
    if (catalogLoading.value || catalogProviders.value.length) return
    catalogLoading.value = true
    try {
        const response = await fetch(`${import.meta.env.BASE_URL}data/modelProviders.json`)
        if (!response.ok) throw new Error(String(response.status))
        const list = await response.json()
        catalogProviders.value = Array.isArray(list) ? list : []
    } catch {
        // 目录加载失败时只保留「自定义供应商」，不阻塞手动配置
        catalogProviders.value = []
    } finally {
        catalogLoading.value = false
    }
}

onMounted(loadProviderCatalog)

/** 当前供应商可用的内置模型元数据（用于自动填充名称/上下文/多模态） */
const catalogModelMap = computed(() => {
    const map = new Map<string, ModelCatalogModel>()
    const entry = draft.value ? catalogById.value.get(draft.value.builtinId) : undefined
    for (const model of entry?.models || []) {
        map.set(model.id, model)
    }
    return map
})

const syncFetchedFromBuiltin = () => {
    const current = draft.value
    if (!current) return
    const entry = catalogById.value.get(current.builtinId)
    if (entry?.models.length) {
        fetchedModels.value = entry.models.map(model => model.id)
        fetchedSource.value = 'builtin'
    }
}

/** 目录异步加载完成时，已处于编辑态的内置供应商补一次可选模型列表 */
watch(
    () => catalogProviders.value.length,
    () => {
        if (draft.value && fetchedSource.value !== 'remote') {
            syncFetchedFromBuiltin()
        }
    },
)

const apiKeyPlaceholder = computed(() => {
    const current = draft.value
    if (!current) return ''
    if (current.apiKeySet) return '留空使用已保存凭据'
    if (current.envKey && !current.apiKey.trim()) {
        return `留空使用环境认证（${current.envKey}）`
    }
    return '请输入 API Key（本地服务可留空）'
})

const envHint = computed(() => {
    const current = draft.value
    if (!current || current.apiKey.trim() || current.apiKeySet || !current.envKey) return ''
    if (envDetected.value === true) return `已检测到环境变量 ${current.envKey}`
    if (envDetected.value === false) {
        return `未检测到环境变量。请填写 API 密钥，或设置环境变量 ${current.envKey}。`
    }
    return `留空时将读取环境变量 ${current.envKey}`
})

/** 检查当前供应商声明的环境变量是否已设置（仅提示，不影响保存） */
const checkDraftEnv = async () => {
    const envKey = draft.value?.envKey?.trim() || ''
    if (!envKey) {
        envDetected.value = null
        return
    }
    try {
        const present = await (apiList as any).config?.checkEnvKeys?.([envKey])
        if ((draft.value?.envKey?.trim() || '') !== envKey) return
        envDetected.value = Array.isArray(present) && present.includes(envKey)
    } catch {
        if ((draft.value?.envKey?.trim() || '') === envKey) envDetected.value = null
    }
}

/** 目录未提供 base_url 的少数供应商（如 OpenAI）用官方默认地址兜底 */
const catalogFallbackBaseUrl = (id: string) => {
    if (id === 'openai') return 'https://api.openai.com/v1'
    return ''
}

/** 选择内置供应商：回填名称、地址、环境变量名与可选模型；切到自定义则解除绑定 */
const onBuiltinProviderChange = (value: string | number | boolean | undefined) => {
    const current = draft.value
    if (!current) return
    const id = String(value || '')
    if (!id) {
        current.builtinId = ''
        current.envKey = ''
        envDetected.value = null
        fetchedModels.value = []
        fetchedSource.value = 'remote'
        return
    }
    const entry = catalogById.value.get(id)
    if (!entry) return
    const changed = current.builtinId !== entry.id
    current.builtinId = entry.id
    current.name = entry.name
    current.envKey = entry.envKey
    current.protocol = 'openai'
    const baseUrl = entry.baseUrl || catalogFallbackBaseUrl(entry.id)
    if (baseUrl) {
        current.url = baseUrl
    } else if (changed) {
        current.url = ''
    }
    if (changed) {
        current.apiKey = ''
        current.apiKeySet = false
        // 内置目录自带模型：默认放入第一个（高档），避免选完供应商仍无可用模型；
        // 其余模型从「内置目录」下拉按需添加，档位可随时调整。
        const first = entry.models[0]
        current.models = first
            ? [{
                code: first.id,
                name: first.name,
                tier: 'high',
                multimodal: first.multimodal,
                contextLength: first.contextLength,
            }]
            : []
        expandedModelIndex.value = -1
    }
    if (entry.models.length) {
        fetchedModels.value = entry.models.map(model => model.id)
        fetchedSource.value = 'builtin'
    } else {
        fetchedModels.value = []
        fetchedSource.value = 'remote'
    }
    void checkDraftEnv()
}

const cloneProvider = (provider: LocalProviderFormItem): LocalProviderFormItem => JSON.parse(JSON.stringify(provider))

const isEditing = (provider: LocalProviderFormItem) => editingId.value === provider.id && Boolean(draft.value)

const providerModelCount = (provider: LocalProviderFormItem) => provider.models.length

const providerTierCount = (provider: LocalProviderFormItem, tier: LocalModelTier) =>
    provider.models.filter(item => item.tier === tier).length

const providerLabel = (provider: LocalProviderFormItem) =>
    provider.name.trim() || deriveProviderName(provider.url) || '未命名供应商'

/** 供应商是否可用：地址与至少一个模型编码齐备 */
const providerReady = (provider: LocalProviderFormItem) =>
    Boolean(provider.url.trim()) && provider.models.some(item => item.code.trim())

// 编辑态实时回写：底部「保存」不会丢失正在编辑的内容；「取消」按快照还原
watch(draft, () => {
    const current = draft.value
    if (!current) return
    updateForm(
        'localModelProviders',
        providers.value.map(provider => (provider.id === current.id ? cloneProvider(current) : provider)),
    )
}, { deep: true })

const startEdit = (provider: LocalProviderFormItem) => {
    editingId.value = provider.id
    draft.value = cloneProvider(provider)
    originalDraft.value = cloneProvider(provider)
    draftIsNew.value = false
    // 已有供应商默认收起「自定义设置」，需要时逐层展开（与截图的折叠层级一致）
    advancedOpen.value = false
    expandedModelIndex.value = -1
    testState.value = { loading: false, ok: null, text: '' }
    fetchedModels.value = []
    pickedModel.value = ''
    fetchedSource.value = provider.builtinId ? 'builtin' : 'remote'
    syncFetchedFromBuiltin()
    envDetected.value = null
    void checkDraftEnv()
}

/** 点击卡片标题 / 「编辑」：展开或收起供应商（收起保留已编辑内容，取消才还原） */
const toggleProvider = (provider: LocalProviderFormItem) => {
    if (isEditing(provider)) {
        closeEditor()
    } else {
        startEdit(provider)
    }
}

/** 关闭编辑态并清空草稿（不回写、不还原） */
const closeEditor = () => {
    editingId.value = ''
    draft.value = null
    originalDraft.value = null
    draftIsNew.value = false
    fetchedModels.value = []
    pickedModel.value = ''
    expandedModelIndex.value = -1
    testState.value = { loading: false, ok: null, text: '' }
    envDetected.value = null
    fetchedSource.value = 'remote'
}

const cancelEdit = () => {
    const current = draft.value
    if (current) {
        if (draftIsNew.value) {
            updateForm('localModelProviders', providers.value.filter(provider => provider.id !== current.id))
        } else if (originalDraft.value) {
            const restored = originalDraft.value
            updateForm(
                'localModelProviders',
                providers.value.map(provider => (provider.id === restored.id ? restored : provider)),
            )
        }
    }
    closeEditor()
}

const commitEdit = () => {
    const current = draft.value
    if (!current) return
    if (!current.url.trim()) {
        ElMessage.warning('请填写 API 地址')
        return
    }
    if (!current.models.length) {
        ElMessage.warning('请至少添加一个模型')
        return
    }
    for (let i = 0; i < current.models.length; i++) {
        if (!current.models[i].code.trim()) {
            ElMessage.warning(`请填写第 ${i + 1} 个模型的模型编码`)
            return
        }
    }
    const normalized: LocalProviderFormItem = {
        ...current,
        name: current.name.trim(),
        url: current.url.trim(),
        models: current.models.map(model => ({
            ...model,
            code: model.code.trim(),
            name: model.name.trim(),
            contextLength: Number(model.contextLength) || 0,
        })),
    }
    updateForm(
        'localModelProviders',
        providers.value.map(provider => (provider.id === normalized.id ? normalized : provider)),
    )
    closeEditor()
}

const addProvider = () => {
    const created: LocalProviderFormItem = {
        id: newProviderId(),
        builtinId: '',
        name: '',
        url: '',
        apiKey: '',
        apiKeySet: false,
        envKey: '',
        protocol: 'openai',
        models: [],
    }
    updateForm('localModelProviders', [...providers.value, created])
    editingId.value = created.id
    draft.value = cloneProvider(created)
    originalDraft.value = null
    draftIsNew.value = true
    // 与截图一致：默认只露出供应商与 API 密钥，「自定义设置」按需逐层展开
    advancedOpen.value = false
    expandedModelIndex.value = -1
    testState.value = { loading: false, ok: null, text: '' }
    fetchedModels.value = []
    pickedModel.value = ''
    fetchedSource.value = 'remote'
    envDetected.value = null
    void checkDraftEnv()
}

const removeProvider = async (index: number) => {
    const provider = providers.value[index]
    if (!provider) return
    try {
        await ElMessageBox.confirm(
            `删除模型提供商「${providerLabel(provider)}」？其下模型配置将一并移除。`,
            '删除模型提供商',
            { type: 'warning', confirmButtonText: '删除', cancelButtonText: '取消' },
        )
    } catch {
        return
    }
    if (editingId.value === provider.id) closeEditor()
    updateForm('localModelProviders', providers.value.filter(item => item.id !== provider.id))
}

const addDraftModel = () => {
    if (!draft.value) return
    draft.value.models.push({ code: '', name: '', tier: 'high', multimodal: true, contextLength: 0 })
    expandedModelIndex.value = draft.value.models.length - 1
}

const removeDraftModel = (index: number) => {
    if (!draft.value) return
    draft.value.models.splice(index, 1)
    if (expandedModelIndex.value === index) {
        expandedModelIndex.value = -1
    } else if (expandedModelIndex.value > index) {
        expandedModelIndex.value -= 1
    }
}

const toggleModelDetails = (index: number) => {
    expandedModelIndex.value = expandedModelIndex.value === index ? -1 : index
}

const toggleAdvanced = () => {
    advancedOpen.value = !advancedOpen.value
}

/** 连通性测试 / 拉取可用模型（使用编辑态当前值，无需先保存） */
const testProvider = async (fetchOnly = false) => {
    const current = draft.value
    if (!current) return
    if (!current.url.trim()) {
        ElMessage.warning('请先填写 API 地址')
        return
    }
    testState.value = { loading: true, ok: null, text: fetchOnly ? '正在获取可用模型…' : '正在测试连接…' }
    try {
        const result = await (apiList as any).config?.testLocalModel?.({
            name: '',
            url: current.url.trim(),
            apiKey: current.apiKey || '',
            apiKeySet: Boolean(current.apiKeySet),
            providerId: current.id,
            envKey: current.envKey || undefined,
        })
        const models: string[] = Array.isArray(result?.models) ? result.models : []
        if (result?.success) {
            const parts = [fetchOnly ? '已获取模型列表' : '连接成功']
            if (result.latencyMs) parts.push(`${(result.latencyMs / 1000).toFixed(1)}s`)
            if (result.message) parts.push(result.message)
            testState.value = { loading: false, ok: true, text: parts.join(' · ') }
            if (fetchOnly) {
                fetchedModels.value = models
                fetchedSource.value = 'remote'
                if (!models.length) {
                    ElMessage.warning('服务端未返回可用模型，请手动填写模型编码')
                }
            }
        } else {
            testState.value = { loading: false, ok: false, text: result?.message || '连接失败' }
        }
    } catch (e: any) {
        testState.value = { loading: false, ok: false, text: e?.message || '连接失败' }
    }
}

/** 未被当前供应商引用的可用模型（内置目录带模型名称，便于选择） */
const missingFetchedModels = computed(() => {
    const used = new Set((draft.value?.models || []).map(model => model.code.trim()))
    return fetchedModels.value
        .filter(code => !used.has(code))
        .map(code => {
            const meta = catalogModelMap.value.get(code)
            return {
                code,
                label: meta ? `${meta.name} · ${meta.id}` : code,
            }
        })
})

const addFetchedModel = (code: string) => {
    const current = draft.value
    if (!current || !code) return
    if (current.models.some(item => item.code.trim() === code)) {
        pickedModel.value = ''
        return
    }
    const meta = catalogModelMap.value.get(code)
    current.models.push({
        code,
        name: meta?.name || code,
        tier: 'high',
        multimodal: meta ? meta.multimodal : true,
        contextLength: meta?.contextLength || 0,
    })
    pickedModel.value = ''
    expandedModelIndex.value = current.models.length - 1
}

/** 档位映射预览：每个档位实际使用的供应商/模型（未配置时提示自动回退） */
const tierSummary = computed(() => TIER_META.map(tier => {
    for (const provider of providers.value) {
        const model = provider.models.find(item => item.tier === tier.value && item.code.trim())
        if (model) {
            return {
                ...tier,
                provider: providerLabel(provider),
                model: model.name.trim() || model.code.trim(),
            }
        }
    }
    return { ...tier, provider: '', model: '' }
}))

const draftTestOk = computed(() => testState.value.ok === true)

// ─── 嵌入模型（远程网关为默认，可选自定义直连） ───

const embeddingModels = ref<EmbeddingModelOption[]>([])
const embeddingLoading = ref(false)

const formatDimension = (dimension?: number) => (dimension && dimension > 0 ? `${dimension} 维` : '维度未知')

/**
 * 远程嵌入模型默认选中：优先 bge-m3，缺失时退回列表第一项；
 * 已保存的编码仍在列表中时保持不变（避免覆盖用户选择）
 */
const applyDefaultEmbeddingModel = (models: EmbeddingModelOption[] = embeddingModels.value) => {
    if (!models.length) return
    const current = props.form.embeddingModelCode?.trim()
    if (current && models.some(m => m.modelCode === current)) return
    const preferred = models.find(m => m.modelCode.trim().toLowerCase() === 'bge-m3') || models[0]
    updateForm('embeddingModelCode', preferred.modelCode)
}

const loadEmbeddingModels = async () => {
    embeddingLoading.value = true
    try {
        const models = await (apiList as any).config?.getEmbeddingModels?.()
        embeddingModels.value = Array.isArray(models) ? models : []
        if (props.form.embeddingVendor !== EMBEDDING_VENDOR_CUSTOM) {
            applyDefaultEmbeddingModel()
        }
    } catch {
        embeddingModels.value = []
    } finally {
        embeddingLoading.value = false
    }
}

const onEmbeddingVendorChange = (value: string | number | boolean | undefined) => {
    const vendor = String(value || '')
    updateForm('embeddingVendor', vendor === EMBEDDING_VENDOR_CUSTOM ? EMBEDDING_VENDOR_CUSTOM : EMBEDDING_VENDOR_REMOTE)
    // 切回远程时若当前编码不在远程列表中（如旧库占位值 default），纠正为默认选中项
    if (vendor !== EMBEDDING_VENDOR_CUSTOM) {
        applyDefaultEmbeddingModel()
    }
}

// 配置异步加载完成（或保存后回填）会整体替换表单对象，此处在列表就绪后重新校正默认选中项；
// 选中的编码已在列表内时 applyDefaultEmbeddingModel 直接返回，不会形成循环
watch(
    () => [props.form.embeddingVendor, props.form.embeddingModelCode, embeddingModels.value.length],
    () => {
        if (props.form.embeddingVendor !== EMBEDDING_VENDOR_CUSTOM) {
            applyDefaultEmbeddingModel()
        }
    },
)

// 嵌入连通性测试：发送测试文本，返回向量即成功（使用表单当前值，无需先保存）
const embeddingTest = ref<{ loading: boolean, ok: boolean | null, text: string }>({ loading: false, ok: null, text: '' })

const testEmbedding = async () => {
    const custom = props.form.embeddingVendor === EMBEDDING_VENDOR_CUSTOM
    if (custom) {
        if (!props.form.embeddingModelUrl?.trim() || !props.form.embeddingModelCode?.trim()) {
            ElMessage.warning('请先填写服务地址与模型编码')
            return
        }
        if (!props.form.embeddingApiKey?.trim() && !props.form.embeddingApiKeySet) {
            ElMessage.warning('请先填写 API Key')
            return
        }
    } else if (!props.form.embeddingModelCode?.trim()) {
        ElMessage.warning('请先选择远程嵌入模型')
        return
    }
    embeddingTest.value = { loading: true, ok: null, text: '正在发送测试文本…' }
    try {
        const result = await (apiList as any).config?.testEmbeddingConfig?.({
            vendor: custom ? EMBEDDING_VENDOR_CUSTOM : EMBEDDING_VENDOR_REMOTE,
            modelCode: props.form.embeddingModelCode?.trim() || '',
            modelUrl: custom ? props.form.embeddingModelUrl?.trim() || '' : '',
            apiKey: props.form.embeddingApiKey?.trim() || '',
        })
        if (result?.success) {
            const parts = [`测试成功 · ${(result.latencyMs / 1000).toFixed(1)}s`]
            if (result.message) parts.push(result.message)
            embeddingTest.value = { loading: false, ok: true, text: parts.join('，') }
        } else {
            embeddingTest.value = { loading: false, ok: false, text: result?.message || '测试失败' }
        }
    } catch (e: any) {
        // 校验类错误由 invokeCommand 统一弹窗，此处只更新卡片内结果
        embeddingTest.value = { loading: false, ok: false, text: e?.message || '测试失败' }
    }
}
</script>

<template>
    <div class="model-settings">
        <!-- 本地模型供应商（高/中/低三档） -->
        <section class="model-group">
            <header class="group-head">
                <div class="group-heading">
                    <span class="group-kicker">MODEL PROVIDERS</span>
                    <div class="group-title-row">
                        <h3 class="group-title">模型提供商</h3>
                        <span class="count-badge">{{ providers.length }}</span>
                    </div>
                </div>
            </header>
            <p class="group-desc">
                以「提供商 + 模型目录」的方式接入本地或 OpenAI 兼容服务（Ollama、LM Studio、vLLM、火山、千帆等），
                并为每个模型标注高 / 中 / 低档。配置后对话默认全部使用本地模型，不再依赖远程网关。
            </p>

            <!-- 档位映射预览 -->
            <div class="tier-board">
                <div v-for="tier in tierSummary" :key="tier.value" class="tier-item">
                    <span class="tier-badge" :class="`is-${tier.value}`">{{ tier.short }}</span>
                    <div class="tier-body">
                        <span class="tier-name">{{ tier.label }}<em>{{ tier.hint }}</em></span>
                        <span v-if="tier.model" class="tier-target">{{ tier.provider }} · {{ tier.model }}</span>
                        <span v-else class="tier-target is-empty">未配置，自动回退到其它档位</span>
                    </div>
                </div>
            </div>

            <div class="provider-list">
                <article
                    v-for="(provider, index) in providers"
                    :key="provider.id"
                    class="provider-card"
                    :class="{ 'is-editing': isEditing(provider) }"
                >
                    <header class="provider-head" @click="toggleProvider(provider)">
                        <div class="provider-identity">
                            <span class="provider-name">{{ providerLabel(provider) }}</span>
                            <span class="provider-tag">{{ provider.builtinId ? '内置' : '自定义' }}</span>
                            <span class="status-dot" :class="{ 'is-ready': providerReady(provider) }" :title="providerReady(provider) ? '已配置' : '未完成配置'" />
                        </div>
                        <span class="provider-meta">
                            {{ providerModelCount(provider) }} 个模型
                            <template v-if="providerModelCount(provider)">
                                · 高 {{ providerTierCount(provider, 'high') }}
                                / 中 {{ providerTierCount(provider, 'middle') }}
                                / 低 {{ providerTierCount(provider, 'low') }}
                            </template>
                        </span>
                        <div class="provider-actions" @click.stop>
                            <el-button size="small" class="edit-btn" @click="toggleProvider(provider)">
                                编辑
                            </el-button>
                            <el-button size="small" link class="remove-btn" @click="removeProvider(index)">
                                删除
                            </el-button>
                        </div>
                    </header>

                    <!-- 编辑态：参照供应商面板，折叠「自定义设置」 -->
                    <div v-if="isEditing(provider) && draft" class="provider-editor">
                        <div class="editor-top">
                            <div class="field">
                                <span class="field-label">供应商</span>
                                <el-select
                                    :model-value="draft.builtinId"
                                    filterable
                                    :loading="catalogLoading"
                                    placeholder="选择内置供应商，或选择「自定义」手动填写"
                                    style="width: 100%"
                                    @change="onBuiltinProviderChange"
                                >
                                    <el-option label="自定义供应商（手动填写地址与模型）" value="" />
                                    <el-option-group label="内置供应商">
                                        <el-option
                                            v-for="item in usableCatalogProviders"
                                            :key="item.id"
                                            :label="item.name"
                                            :value="item.id"
                                        />
                                    </el-option-group>
                                    <el-option-group v-if="unsupportedCatalogProviders.length" label="暂不支持（非 OpenAI 协议）">
                                        <el-option
                                            v-for="item in unsupportedCatalogProviders"
                                            :key="item.id"
                                            :label="`${item.name}（${item.wireType || '专有协议'}）`"
                                            :value="item.id"
                                            disabled
                                        />
                                    </el-option-group>
                                </el-select>
                            </div>
                            <div class="field field--key">
                                <span class="field-label">
                                    API 密钥
                                    <el-tooltip
                                        content="留空则沿用已保存凭据；内置供应商支持环境变量认证，本地服务可不填"
                                        placement="top"
                                    >
                                        <span class="help-dot">?</span>
                                    </el-tooltip>
                                </span>
                                <el-input
                                    v-model="draft.apiKey"
                                    type="password"
                                    show-password
                                    :placeholder="apiKeyPlaceholder"
                                />
                                <p
                                    v-if="envHint"
                                    class="env-hint"
                                    :class="{ 'is-ok': envDetected === true, 'is-warn': envDetected === false }"
                                >
                                    {{ envHint }}
                                </p>
                            </div>
                        </div>

                        <button type="button" class="advanced-toggle" @click="toggleAdvanced">
                            <el-icon :size="13" class="advanced-arrow" :class="{ 'is-open': advancedOpen }">
                                <ArrowRight />
                            </el-icon>
                            自定义设置
                            <span class="advanced-summary">
                                {{ !draft.url.trim() && !draft.builtinId
                                    ? '需展开填写 API 地址'
                                    : `${draft.builtinId ? '内置目录' : '手动配置'} · ${draft.models.length} 个模型` }}
                            </span>
                        </button>

                        <div v-show="advancedOpen" class="advanced-body">
                            <div class="advanced-fields">
                                <div class="field">
                                    <span class="field-label">显示名称</span>
                                    <el-input v-model="draft.name" :placeholder="deriveProviderName(draft.url)" />
                                </div>
                                <div class="field">
                                    <span class="field-label">API 协议</span>
                                    <el-select v-model="draft.protocol" style="width: 100%">
                                        <el-option label="OpenAI Chat Completions" value="openai" />
                                    </el-select>
                                </div>
                                <div class="field field--full">
                                    <span class="field-label">API 地址</span>
                                    <el-input
                                        v-model="draft.url"
                                        placeholder="例如：http://localhost:11434/v1 或 https://ark.cn-beijing.volces.com/api/v3"
                                    />
                                </div>
                            </div>

                            <div class="model-catalog-head">
                                <div class="catalog-title-row">
                                    <span class="field-label">模型目录</span>
                                    <span class="catalog-hint">按档位标注后，主对话自动使用高档</span>
                                </div>
                                <div class="catalog-actions">
                                    <el-button
                                        link
                                        size="small"
                                        :icon="Connection"
                                        :loading="testState.loading"
                                        @click="testProvider(false)"
                                    >
                                        测试连接
                                    </el-button>
                                    <el-button
                                        link
                                        size="small"
                                        :disabled="testState.loading"
                                        @click="testProvider(true)"
                                    >
                                        获取可用模型
                                    </el-button>
                                </div>
                            </div>

                            <div v-if="fetchedModels.length" class="fetched-row">
                                <span class="field-label">
                                    {{ fetchedSource === 'builtin' ? `内置目录 ${fetchedModels.length} 个模型` : `已获取 ${fetchedModels.length} 个模型` }}
                                </span>
                                <el-select
                                    v-model="pickedModel"
                                    placeholder="选择模型添加到目录"
                                    filterable
                                    style="width: 320px"
                                    @update:model-value="addFetchedModel"
                                >
                                    <el-option
                                        v-for="item in missingFetchedModels"
                                        :key="item.code"
                                        :label="item.label"
                                        :value="item.code"
                                    />
                                    <template #empty>
                                        <p class="select-empty">已全部添加</p>
                                    </template>
                                </el-select>
                            </div>
                            <div
                                v-if="testState.text"
                                class="test-result"
                                :class="{ 'is-ok': draftTestOk, 'is-fail': testState.ok === false }"
                            >
                                {{ testState.text }}
                            </div>

                            <div class="model-table-head">
                                <span>模型编码</span>
                                <span>显示名称</span>
                                <span>档位</span>
                                <span />
                                <span />
                            </div>
                            <div class="model-row-list">
                                <template v-for="(model, modelIndex) in draft.models" :key="modelIndex">
                                    <div class="model-row">
                                        <el-input v-model="model.code" placeholder="例如：deepseek-v4.1-flash" />
                                        <el-input v-model="model.name" placeholder="可留空" />
                                        <el-select v-model="model.tier">
                                            <el-option
                                                v-for="tier in TIER_META"
                                                :key="tier.value"
                                                :label="tier.label"
                                                :value="tier.value"
                                            />
                                        </el-select>
                                        <el-button
                                            link
                                            class="model-expand"
                                            :title="expandedModelIndex === modelIndex ? '收起高级设置' : '展开高级设置'"
                                            @click="toggleModelDetails(modelIndex)"
                                        >
                                            <el-icon
                                                :size="14"
                                                class="model-expand-icon"
                                                :class="{ 'is-open': expandedModelIndex === modelIndex }"
                                            >
                                                <ArrowRight />
                                            </el-icon>
                                        </el-button>
                                        <el-button
                                            link
                                            class="model-remove"
                                            :title="'删除该模型'"
                                            @click="removeDraftModel(modelIndex)"
                                        >
                                            <el-icon :size="14"><Delete /></el-icon>
                                        </el-button>
                                    </div>
                                    <div v-if="expandedModelIndex === modelIndex" class="model-row-extra">
                                        <label class="extra-field">
                                            <span class="extra-label">上下文（Token）</span>
                                            <el-input-number
                                                v-model="model.contextLength"
                                                :min="0"
                                                :max="10000000"
                                                :step="1024"
                                                controls-position="right"
                                                placeholder="0 = 未设置"
                                            />
                                        </label>
                                        <label class="extra-field">
                                            <span class="extra-label">多模态</span>
                                            <el-switch v-model="model.multimodal" size="small" />
                                        </label>
                                        <span class="extra-hint">{{ model.contextLength > 0 ? formatContextLength(model.contextLength) : '未设置上下文窗口' }}</span>
                                    </div>
                                </template>
                            </div>
                            <el-button class="add-model-btn" size="small" :icon="Plus" @click="addDraftModel">
                                添加模型
                            </el-button>
                        </div>

                        <div class="editor-actions">
                            <span class="editor-hint">完成后点击底部「保存」写入配置</span>
                            <el-button size="small" @click="cancelEdit">取消</el-button>
                            <el-button size="small" type="primary" @click="commitEdit">完成</el-button>
                        </div>
                    </div>
                </article>

                <button type="button" class="add-provider-card" @click="addProvider">
                    <el-icon :size="15"><Plus /></el-icon>
                    添加模型提供商
                </button>
            </div>

            <p class="group-note">
                对话输入框可直接指定任意本地模型；选择「自动」时，高档任务用高档模型、标题/摘要/风险判定等轻量任务用低档模型。
                某档位未配置模型时按最近档位回退（优先更高档），因此只有一个模型也能完整使用本地对话；
                同档位有多个模型时按列表顺序取第一个。开启多模态后该模型支持图片识别/读取。
            </p>
        </section>

        <!-- Person-AI Provider：可选云端 Provider，选中后展示其能力 -->
        <section class="model-group">
            <header class="group-head">
                <div class="group-heading">
                    <span class="group-kicker">PERSON-AI PROVIDER</span>
                    <div class="group-title-row">
                        <h3 class="group-title">Person-AI 云端 Provider</h3>
                        <el-tag :type="personAi.loggedIn ? 'success' : (personAi.enabled ? 'warning' : 'info')" size="small">
                            {{ personAi.loggedIn ? '已连接' : (personAi.enabled ? '待登录' : '未启用') }}
                        </el-tag>
                    </div>
                </div>
            </header>
            <p class="group-desc">
                选中后，模型网关、皮肤市场、远程技能、通知、反馈、积分、搜索、多媒体、智能体建站与语音能力才会出现；
                未选中时应用继续使用本地/直连模型，版本检查与安装包下载不受影响。
            </p>
            <div class="person-ai-provider-card">
                <div class="person-ai-field">
                    <span class="person-ai-label">启用 Person-AI</span>
                    <el-switch
                        v-model="personAiEnabled"
                        :loading="personAiSaving"
                        :disabled="personAiLoginWaiting"
                        @change="savePersonAiProvider"
                    />
                </div>
                <div class="person-ai-field person-ai-field--grow">
                    <span class="person-ai-label">服务地址</span>
                    <el-input
                        v-model="personAiBaseUrl"
                        placeholder="https://personai.chat/person-ai-index"
                        :disabled="!personAiEnabled || personAiLoginWaiting"
                        @change="savePersonAiProvider"
                    />
                </div>
                <div class="person-ai-actions">
                    <el-button
                        size="small"
                        :loading="personAiSaving"
                        :disabled="!personAiEnabled || personAiLoginWaiting"
                        @click="savePersonAiProvider"
                    >
                        保存
                    </el-button>
                    <template v-if="!personAi.loggedIn">
                        <el-button
                            size="small"
                            type="primary"
                            :loading="personAiLoginStarting || personAiLoginWaiting"
                            :disabled="!personAiEnabled || personAiSaving"
                            @click="loginPersonAi"
                        >
                            {{ personAiLoginWaiting ? '等待浏览器授权' : '登录 Person-AI' }}
                        </el-button>
                        <el-button v-if="personAiLoginWaiting" size="small" @click="cancelPersonAiLogin">
                            取消
                        </el-button>
                    </template>
                    <el-button v-else size="small" @click="logoutPersonAi">退出登录</el-button>
                </div>
            </div>
            <p v-if="personAiLoginWaiting" class="person-ai-login-hint">
                {{
                    personAiLoginBrowserOpened
                        ? '已打开系统浏览器登录页，请完成授权。'
                        : '未能自动打开浏览器，请复制登录链接到浏览器中完成授权。'
                }}
                若浏览器没有弹出，可
                <el-button link type="primary" size="small" @click="reopenPersonAiLogin">重新打开</el-button>
                或
                <el-button link type="primary" size="small" @click="copyPersonAiLoginUrl">复制登录链接</el-button>
                ，成功后当前页面会自动刷新登录状态。
            </p>
            <p v-if="personAi.enabled && !personAi.loggedIn && !personAiLoginWaiting" class="group-note">
                已选中 Person-AI，但尚未登录；云端功能入口已展示，登录后即可使用。
            </p>
        </section>

        <!-- 远程高质量模型（只读目录） -->
        <section v-if="personAi.enabled" class="model-group">
            <header class="group-head">
                <div class="group-heading">
                    <span class="group-kicker">PERSON-AI MODELS</span>
                    <div class="group-title-row">
                        <h3 class="group-title">Person-AI 高质量模型</h3>
                        <span class="count-badge">{{ remoteModels.length }}</span>
                    </div>
                </div>
                <span class="group-note-inline">个可用</span>
            </header>
            <p class="group-desc">
                由 Person-AI 服务端托管的高质量模型；模型由服务端按套餐路由，未登录或服务端不可用时列表为空。
            </p>
            <el-table
                v-loading="remoteLoading"
                :data="remoteModels"
                class="model-table"
            >
                <el-table-column label="模型名称" min-width="180">
                    <template #default="{ row }">
                        <div class="cell-model">
                            <span class="model-dot" />
                            <span class="model-name">{{ row.name || row.code }}</span>
                        </div>
                    </template>
                </el-table-column>
                <el-table-column label="模型编码" min-width="160">
                    <template #default="{ row }">
                        <code class="cell-code">{{ row.code }}</code>
                    </template>
                </el-table-column>
                <el-table-column label="上下文长度" width="160" align="right">
                    <template #default="{ row }">
                        <span class="cell-context">{{ formatContextLength(row.contextLength) }}</span>
                    </template>
                </el-table-column>
                <template #empty>
                    <div class="empty-state">
                        <el-icon :size="22"><Connection /></el-icon>
                        <p class="empty-title">暂无远程高质量模型</p>
                        <p class="empty-desc">未授权或服务端不可用时列表为空</p>
                    </div>
                </template>
            </el-table>
        </section>

        <!-- 嵌入模型（默认远程网关，可选自定义直连） -->
        <section class="model-group">
            <header class="group-head">
                <div class="group-heading">
                    <span class="group-kicker">EMBEDDING</span>
                    <div class="group-title-row">
                        <h3 class="group-title">嵌入模型</h3>
                    </div>
                </div>
                <el-radio-group
                    :model-value="form.embeddingVendor"
                    size="small"
                    @update:model-value="onEmbeddingVendorChange"
                >
                    <el-radio-button :value="EMBEDDING_VENDOR_REMOTE">远程</el-radio-button>
                    <el-radio-button :value="EMBEDDING_VENDOR_CUSTOM">自定义</el-radio-button>
                </el-radio-group>
            </header>
            <p class="group-desc">
                用于知识图谱、记忆检索与技能匹配的文本向量化。远程由服务端托管模型与密钥（推荐）；自定义直连需自行提供 OpenAI 兼容的嵌入接口。
            </p>

            <div class="embedding-fields">
                <template v-if="form.embeddingVendor !== EMBEDDING_VENDOR_CUSTOM">
                    <div class="field">
                        <span class="field-label">远程嵌入模型</span>
                        <el-select
                            :model-value="form.embeddingModelCode"
                            :loading="embeddingLoading"
                            filterable
                            placeholder="请选择远程嵌入模型"
                            style="width: 100%"
                            @update:model-value="(value) => updateForm('embeddingModelCode', String(value || ''))"
                        >
                            <el-option
                                v-for="item in embeddingModels"
                                :key="item.modelCode"
                                :label="`${item.modelName || item.modelCode}（${formatDimension(item.dimension)}）`"
                                :value="item.modelCode"
                            />
                            <template #empty>
                                <p>未获取到远程嵌入模型</p>
                            </template>
                        </el-select>
                        <p v-if="!embeddingLoading && !embeddingModels.length" class="field-hint">
                            未获取到远程嵌入模型（服务端未启用或未分配）：可在服务端启用嵌入模型后重新打开本页，或改用自定义直连。
                        </p>
                    </div>
                </template>
                <template v-else>
                    <div class="field">
                        <span class="field-label">服务地址</span>
                        <el-input
                            :model-value="form.embeddingModelUrl"
                            placeholder="例如: https://api.openai.com/v1 或完整 /embeddings 地址"
                            @update:model-value="(value) => updateForm('embeddingModelUrl', value)"
                        />
                    </div>
                    <div class="field">
                        <span class="field-label">API Key</span>
                        <el-input
                            :model-value="form.embeddingApiKey"
                            type="password"
                            show-password
                            :placeholder="form.embeddingApiKeySet ? '已配置（留空沿用）' : '请输入 API Key'"
                            @update:model-value="(value) => updateForm('embeddingApiKey', value)"
                        />
                    </div>
                    <div class="field">
                        <span class="field-label">模型编码</span>
                        <el-input
                            :model-value="form.embeddingModelCode"
                            placeholder="例如: bge-m3"
                            @update:model-value="(value) => updateForm('embeddingModelCode', value)"
                        />
                    </div>
                </template>
            </div>

            <div class="embedding-actions">
                <el-button
                    size="small"
                    :icon="Connection"
                    :loading="embeddingTest.loading"
                    @click="testEmbedding"
                >
                    测试连接
                </el-button>
                <span class="group-note-inline">发送一条测试文本，返回向量即视为可用</span>
            </div>
            <div
                v-if="embeddingTest.text"
                class="test-result"
                :class="{ 'is-ok': embeddingTest.ok === true, 'is-fail': embeddingTest.ok === false }"
            >
                {{ embeddingTest.text }}
            </div>

            <p class="group-note">
                向量表固定 1024 维，请选择维度一致的模型；更换嵌入模型会改变向量空间，需重建向量索引。远程模式下模型与密钥由服务端托管，本机不保存密钥。
            </p>
        </section>
    </div>
</template>

<style scoped lang="scss">
/* 模型配置：供应商卡片式增删改 + 高/中/低档位映射，主题色跟随皮肤 tokens；
 * :global 内严禁 SCSS 嵌套，逐条写完整选择器 */

.model-settings {
    display: flex;
    flex-direction: column;
    gap: 16px;
}

.model-group {
    background: var(--app-bg-subtle);
    border: 1px solid var(--app-line);
    border-radius: var(--app-radius-card);
    padding: 16px 20px 14px;
}

.group-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
}

.group-heading {
    min-width: 0;
}

.group-kicker {
    display: block;
    font-family: var(--app-code-font-family);
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.14em;
    line-height: 1.4;
    color: var(--app-text-tertiary);
    text-transform: uppercase;
}

.group-title-row {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 2px;
}

.group-title {
    margin: 0;
    font-size: 16px;
    font-weight: 700;
    color: var(--app-text);
    line-height: 1.4;
}

.count-badge {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 20px;
    height: 18px;
    padding: 0 6px;
    border-radius: 9px;
    background: rgba(var(--app-accent-rgb), 0.08);
    color: var(--app-accent);
    font-size: 12px;
    font-weight: 700;
    font-variant-numeric: tabular-nums;
    flex-shrink: 0;
}

.group-note-inline {
    font-size: 12px;
    color: var(--app-text-tertiary);
    line-height: 24px;
    flex-shrink: 0;
}

.group-desc {
    margin: 8px 0 0;
    font-size: 13px;
    line-height: 1.7;
    color: var(--app-text-secondary);
    max-width: 680px;
}

/* ---- 档位映射预览 ---- */
.tier-board {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 10px;
    margin-top: 14px;
    padding: 10px 12px;
    background: var(--app-white);
    border: 1px solid var(--app-line);
    border-radius: var(--app-radius-card);
}

.tier-item {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    min-width: 0;
}

.tier-badge {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 22px;
    height: 22px;
    border-radius: 6px;
    font-size: 12px;
    font-weight: 700;
    flex-shrink: 0;
    color: var(--app-white);
    background: var(--app-text-tertiary);

    &.is-high {
        background: var(--app-accent);
    }

    &.is-middle {
        background: #6366f1;
    }

    &.is-low {
        background: #10b981;
    }
}

.tier-body {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
}

.tier-name {
    font-size: 12px;
    font-weight: 600;
    color: var(--app-text);

    em {
        margin-left: 6px;
        font-style: normal;
        font-weight: 400;
        color: var(--app-text-tertiary);
    }
}

.tier-target {
    font-size: 12px;
    color: var(--app-text-secondary);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;

    &.is-empty {
        color: var(--app-text-tertiary);
    }
}

/* ---- 供应商卡片 ---- */
.provider-list {
    display: flex;
    flex-direction: column;
    gap: 10px;
    margin-top: 12px;
}

.provider-card {
    background: var(--app-white);
    border: 1px solid var(--app-line);
    border-radius: var(--app-radius-card);
    padding: 10px 14px;

    &.is-editing {
        border-color: var(--app-line-dark);
        box-shadow: 0 2px 10px rgba(var(--app-text-rgb), 0.05);
    }
}

.provider-head {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 32px;
}

.provider-identity {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
}

.provider-name {
    font-size: 14px;
    font-weight: 600;
    color: var(--app-text);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
}

.provider-tag {
    flex-shrink: 0;
    padding: 1px 6px;
    border: 1px solid var(--app-line-dark);
    border-radius: var(--app-radius-xs);
    font-size: 11px;
    line-height: 16px;
    color: var(--app-text-secondary);
}

.status-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--app-line-dark);
    flex-shrink: 0;

    &.is-ready {
        background: #22c55e;
    }
}

.provider-meta {
    flex: 1;
    min-width: 0;
    font-size: 12px;
    color: var(--app-text-tertiary);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
}

.provider-actions {
    display: flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
}

.edit-btn {
    font-weight: 600;
}

.remove-btn {
    color: var(--app-danger);
    font-size: 13px;

    &:hover {
        color: var(--app-danger-deep, var(--app-danger));
    }
}

/* ---- 供应商编辑区 ---- */
/* 供应商编辑区：沿用常规表单尺寸，卡片高度靠多层折叠控制 */
.provider-editor {
    margin-top: 10px;
    padding: 14px;
    background: var(--app-bg-subtle);
    border: 1px solid var(--app-line);
    border-radius: var(--app-radius-card);
}

.editor-top {
    display: grid;
    grid-template-columns: minmax(0, 1.25fr) minmax(0, 1fr);
    gap: 12px;
}

.field--full {
    grid-column: 1 / -1;
}

.help-dot {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 14px;
    height: 14px;
    margin-left: 4px;
    border: 1px solid var(--app-line-dark);
    border-radius: 50%;
    font-size: 10px;
    line-height: 1;
    color: var(--app-text-tertiary);
    cursor: help;
    vertical-align: middle;
}

.env-hint {
    margin: 6px 0 0;
    font-size: 12px;
    line-height: 1.5;
    color: var(--app-text-tertiary);
    word-break: break-all;

    &.is-warn {
        color: var(--app-warning-text);
    }

    &.is-ok {
        color: var(--app-success-deep, var(--app-success));
    }
}

.advanced-summary {
    margin-left: 8px;
    font-size: 11px;
    font-weight: 400;
    color: var(--app-text-tertiary);
}

.field {
    min-width: 0;
}

.field-label {
    display: block;
    margin-bottom: 6px;
    font-size: 12px;
    font-weight: 600;
    color: var(--app-text-secondary);
}

.advanced-toggle {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    margin-top: 14px;
    padding: 0;
    border: none;
    background: transparent;
    font-size: 12px;
    font-weight: 600;
    color: var(--app-text-secondary);
    cursor: pointer;

    &:hover {
        color: var(--app-text);
    }
}

.advanced-arrow {
    transition: transform 0.18s ease;

    &.is-open {
        transform: rotate(90deg);
    }
}

.advanced-body {
    display: flex;
    flex-direction: column;
    gap: 12px;
    margin-top: 10px;
    padding-top: 12px;
    border-top: 1px solid var(--app-line);
}

.advanced-fields {
    display: grid;
    grid-template-columns: minmax(0, 1.8fr) minmax(0, 1fr);
    gap: 12px;
}

.model-catalog-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-top: 2px;
}

.catalog-title-row {
    display: flex;
    flex-direction: column;
    gap: 2px;

    .field-label {
        margin-bottom: 0;
    }
}

.catalog-hint {
    font-size: 11px;
    color: var(--app-text-tertiary);
}

.catalog-actions {
    display: flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
}

.fetched-row {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;

    .field-label {
        margin-bottom: 0;
    }
}

.select-empty {
    margin: 0;
    padding: 8px 12px;
    font-size: 12px;
    color: var(--app-text-tertiary);
}

.model-table-head,
.model-row {
    display: grid;
    grid-template-columns: minmax(0, 1.35fr) minmax(0, 1fr) 96px 28px 28px;
    gap: 8px;
    align-items: center;
}

.model-table-head {
    font-size: 11px;
    color: var(--app-text-tertiary);
    padding: 0 2px;
}

.model-row-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
}

.model-expand {
    min-height: 20px !important;
    padding: 2px !important;
    color: var(--app-text-tertiary);

    &:hover {
        color: var(--app-accent);
    }
}

.model-expand-icon {
    transition: transform 0.18s ease;

    &.is-open {
        transform: rotate(90deg);
    }
}

.model-remove {
    min-height: 20px !important;
    padding: 4px !important;
    color: var(--app-text-tertiary);

    &:hover {
        color: var(--app-danger);
    }
}

.model-row-extra {
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 10px 12px;
    background: var(--app-white);
    border: 1px dashed var(--app-line);
    border-radius: var(--app-radius-sm);

    :deep(.el-input-number) {
        width: 140px;
    }
}

.extra-field {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
}

.extra-label {
    font-size: 12px;
    color: var(--app-text-tertiary);
    white-space: nowrap;
}

.extra-hint {
    margin-left: auto;
    font-size: 12px;
    color: var(--app-text-tertiary);
    white-space: nowrap;
}

.add-model-btn {
    align-self: flex-start;
    border-style: dashed !important;
    margin-top: 2px;
}

.editor-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    justify-content: flex-end;
    margin-top: 14px;
    padding-top: 12px;
    border-top: 1px solid var(--app-line);
}

.editor-hint {
    margin-right: auto;
    font-size: 11px;
    color: var(--app-text-tertiary);
}

.add-provider-card {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    width: 100%;
    padding: 12px;
    border: 1px dashed var(--app-line-dark);
    border-radius: var(--app-radius-card);
    background: transparent;
    font-size: 13px;
    color: var(--app-text-secondary);
    cursor: pointer;
    transition: border-color 0.18s ease, color 0.18s ease, background 0.18s ease;

    &:hover {
        border-color: var(--app-accent);
        color: var(--app-accent);
        background: rgba(var(--app-accent-rgb), 0.04);
    }
}

/* ---- Person-AI Provider 卡片 ---- */
.person-ai-provider-card {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    gap: 12px;
    padding: 14px;
    border: 1px solid var(--app-line);
    border-radius: var(--app-radius-card);
    background: rgba(var(--app-text-rgb), 0.02);
}

.person-ai-field {
    display: flex;
    flex-direction: column;
    gap: 6px;
    min-width: 140px;

    &--grow {
        flex: 1 1 320px;
    }
}

.person-ai-label {
    font-size: 12px;
    color: var(--app-text-secondary);
}

.person-ai-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-left: auto;
}

.person-ai-login-hint {
    margin: 10px 0 0;
    font-size: 12px;
    line-height: 1.7;
    color: var(--app-text-secondary);
}

/* ---- 远程模型：紧凑索引表 ---- */
.model-table {
    --el-table-border-color: var(--app-line);
    --el-table-header-bg-color: transparent;
    --el-table-header-text-color: var(--app-text-secondary);
    --el-table-bg-color: transparent;
    --el-table-tr-bg-color: transparent;
    --el-table-row-hover-bg-color: rgba(var(--app-text-rgb), 0.03);
    margin-top: 12px;
    border-radius: var(--app-radius-sm);
    overflow: hidden;

    :deep(.el-table__header th.el-table__cell) {
        padding: 8px 0;
        font-size: 13px;
        font-weight: 600;
    }

    :deep(.el-table__body td.el-table__cell) {
        padding: 10px 0;
    }

    :deep(.el-table__body tr:hover > td.el-table__cell) {
        background: rgba(var(--app-text-rgb), 0.03);
    }
}

.cell-model {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
}

.model-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--app-accent);
    flex-shrink: 0;
}

.model-name {
    font-size: 14px;
    color: var(--app-text);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
}

.cell-code {
    font-family: var(--app-code-font-family);
    font-size: 13px;
    color: var(--app-text-secondary);
}

.cell-context {
    font-size: 14px;
    color: var(--app-text);
    font-variant-numeric: tabular-nums;
}

.empty-state {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 2px;
    padding: 30px 0;
    color: var(--app-text-tertiary);

    .empty-title {
        margin: 6px 0 0;
        font-size: 14px;
        font-weight: 600;
        color: var(--app-text-secondary);
    }

    .empty-desc {
        margin: 0;
        font-size: 12px;
    }
}

.test-result {
    margin-top: 10px;
    padding: 8px 10px;
    border-radius: var(--app-radius-sm);
    font-size: 13px;
    line-height: 1.6;
    word-break: break-all;

    &.is-ok {
        color: var(--app-success-deep, var(--app-success));
        background: rgba(var(--app-success-rgb), 0.08);
    }

    &.is-fail {
        color: var(--app-danger-deep, var(--app-danger));
        background: rgba(var(--app-danger-rgb), 0.08);
    }
}

.embedding-fields {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 12px;
    margin-top: 12px;
}

.embedding-actions {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-top: 12px;
}

.field-hint {
    margin: 6px 0 0;
    font-size: 12px;
    line-height: 1.7;
    color: var(--app-text-tertiary);
}

.group-note {
    margin: 14px 0 0;
    padding-top: 12px;
    border-top: 1px dashed var(--app-line);
    font-size: 12px;
    line-height: 1.7;
    color: var(--app-text-tertiary);
}

@media (max-width: 860px) {
    .tier-board {
        grid-template-columns: 1fr;
    }

    .editor-top {
        grid-template-columns: 1fr;
    }

    .advanced-fields {
        grid-template-columns: 1fr;
    }

    .model-table-head,
    .model-row {
        grid-template-columns: minmax(0, 1.2fr) minmax(0, 1fr) 92px 26px 26px;
    }
}

@media (max-width: 720px) {
    .group-head {
        flex-wrap: wrap;
    }

    .embedding-fields {
        grid-template-columns: 1fr;
    }
}
</style>
