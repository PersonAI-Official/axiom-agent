<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { ElMessage } from 'element-plus'
import { Connection, Delete, Plus } from '@element-plus/icons-vue'
import type { SettingsForm } from './useSettingsForm'
import { EMBEDDING_VENDOR_CUSTOM, EMBEDDING_VENDOR_REMOTE } from './useSettingsForm'
import apiList from '@/api/apiList'
import type { ChatModelOption, EmbeddingModelOption, LocalHighModelFormItem } from '@/api/moudels/config'

const props = defineProps<{
    form: SettingsForm
}>()

const emit = defineEmits<{
    (e: 'update:form', patch: Partial<SettingsForm>): void
}>()

const updateForm = <K extends keyof SettingsForm>(key: K, value: SettingsForm[K]) => {
    emit('update:form', { [key]: value } as Partial<SettingsForm>)
}

// 远程高质量模型列表（只读，来源于服务端）
const remoteModels = ref<ChatModelOption[]>([])
const remoteLoading = ref(false)

const loadRemoteModels = async () => {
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

onMounted(() => {
    loadRemoteModels()
    loadEmbeddingModels()
})

const formatContextLength = (value: number) => (value && value > 0) ? value.toLocaleString() : '未设置'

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

// 本地高档模型列表（可多条，均为高档）
const localModels = computed(() => props.form.localModelHighList)

const updateLocalModel = (index: number, patch: Partial<LocalHighModelFormItem>) => {
    const list = props.form.localModelHighList.map((it, i) => (i === index ? { ...it, ...patch } : it))
    updateForm('localModelHighList', list)
}

const removeLocalModel = (index: number) => {
    updateForm('localModelHighList', props.form.localModelHighList.filter((_, i) => i !== index))
    // 同步前移测试状态，避免删除后索引错位
    const next: typeof testStates.value = {}
    for (const [k, v] of Object.entries(testStates.value)) {
        const i = Number(k)
        if (i === index) continue
        next[i > index ? i - 1 : i] = v
    }
    testStates.value = next
}

const addLocalModel = () => {
    updateForm('localModelHighList', [
        ...props.form.localModelHighList,
        { name: '', url: '', apiKey: '', apiKeySet: false, multimodal: true, contextLength: 0 },
    ])
}

// 连通性测试：按卡片索引记录测试状态与结果（使用表单当前值，无需先保存）
const testStates = ref<Record<number, { loading: boolean, ok: boolean | null, text: string }>>({})

const testModel = async (index: number) => {
    const model = localModels.value[index]
    if (!model) return
    if (!model.name?.trim() || !model.url?.trim()) {
        ElMessage.warning('请先填写模型名称与服务地址')
        return
    }
    testStates.value[index] = { loading: true, ok: null, text: '正在测试连接…' }
    try {
        const result = await (apiList as any).config?.testLocalModel?.({
            name: model.name.trim(),
            url: model.url.trim(),
            apiKey: model.apiKey || '',
            apiKeySet: Boolean(model.apiKeySet),
        })
        if (result?.success) {
            const parts = [`连接成功 · ${(result.latencyMs / 1000).toFixed(1)}s`]
            if (result.message) parts.push(result.message)
            testStates.value[index] = { loading: false, ok: true, text: parts.join('，') }
        } else {
            testStates.value[index] = { loading: false, ok: false, text: result?.message || '连接失败' }
        }
    } catch (e: any) {
        // 校验类错误（名称/地址为空）由 invokeCommand 统一弹窗，此处只更新卡片内结果
        testStates.value[index] = { loading: false, ok: false, text: e?.message || '连接失败' }
    }
}
</script>

<template>
    <div class="model-settings">
        <!-- 远程高质量模型（只读目录） -->
        <section class="model-group">
            <header class="group-head">
                <div class="group-heading">
                    <span class="group-kicker">REMOTE MODELS</span>
                    <div class="group-title-row">
                        <h3 class="group-title">远程高质量模型</h3>
                        <span class="count-badge">{{ remoteModels.length }}</span>
                    </div>
                </div>
                <span class="group-note-inline">个可用</span>
            </header>
            <p class="group-desc">
                由服务端托管的远程高质量模型，在主对话输入框可直接选择使用。未授权或服务端不可用时列表为空。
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

        <!-- 本地对话模型（可编辑条目） -->
        <section class="model-group">
            <header class="group-head">
                <div class="group-heading">
                    <span class="group-kicker">LOCAL LLM</span>
                    <div class="group-title-row">
                        <h3 class="group-title">本地对话模型</h3>
                        <span class="count-badge">{{ localModels.length }}</span>
                    </div>
                </div>
                <el-button class="add-model-btn" size="small" :icon="Plus" @click="addLocalModel">
                    添加本地模型
                </el-button>
            </header>
            <p class="group-desc">
                仅维护高档模型，用于主对话等复杂推理任务；中、低档任务（摘要、风险评估、标题生成等）由远程网关按质量档位选型。仅支持配置 OpenAI 协议接口（Ollama、LM Studio 等 OpenAI 兼容服务）。
            </p>

            <div class="model-list">
                <article
                    v-for="(model, index) in localModels"
                    :key="index"
                    class="model-card"
                >
                    <header class="card-head">
                        <span class="card-index">{{ index + 1 }}</span>
                        <span class="card-title">{{ model.name?.trim() || '未命名模型' }}</span>
                        <el-button
                            class="card-test"
                            link
                            :disabled="testStates[index]?.loading"
                            title="测试连接（使用当前填写的信息，无需保存）"
                            @click="testModel(index)"
                        >
                            <el-icon :size="15" :class="{ 'is-loading': testStates[index]?.loading }"><Connection /></el-icon>
                        </el-button>
                        <el-button
                            class="card-remove"
                            link
                            :disabled="localModels.length <= 1"
                            @click="removeLocalModel(index)"
                        >
                            <el-icon :size="15"><Delete /></el-icon>
                        </el-button>
                    </header>
                    <div class="card-fields">
                        <div class="field">
                            <span class="field-label">模型名称</span>
                            <el-input
                                :model-value="model.name"
                                placeholder="例如: qwen2.5:72b"
                                @update:model-value="(value) => updateLocalModel(index, { name: value })"
                            />
                        </div>
                        <div class="field">
                            <span class="field-label">服务地址</span>
                            <el-input
                                :model-value="model.url"
                                placeholder="例如: http://localhost:11434/v1"
                                @update:model-value="(value) => updateLocalModel(index, { url: value })"
                            />
                        </div>
                        <div class="field">
                            <span class="field-label">API Key</span>
                            <el-input
                                :model-value="model.apiKey"
                                type="password"
                                show-password
                                :placeholder="model.apiKeySet ? '已配置（留空沿用）' : '请输入 API Key'"
                                @update:model-value="(value) => updateLocalModel(index, { apiKey: value, apiKeySet: false })"
                            />
                        </div>
                        <div class="field">
                            <span class="field-label">上下文长度（Token）</span>
                            <el-input-number
                                :model-value="model.contextLength"
                                :min="0"
                                :max="10000000"
                                :step="1024"
                                controls-position="right"
                                style="width: 100%"
                                @update:model-value="(value) => updateLocalModel(index, { contextLength: Number(value) || 0 })"
                            />
                        </div>
                        <div class="field field--switch">
                            <span class="field-label">多模态</span>
                            <div class="switch-row">
                                <el-switch
                                    :model-value="Boolean(model.multimodal)"
                                    @update:model-value="(value) => updateLocalModel(index, { multimodal: Boolean(value) })"
                                />
                                <span class="switch-text">{{ model.multimodal ? '支持图片识别与读取' : '仅文本' }}</span>
                            </div>
                        </div>
                    </div>
                    <div
                        v-if="testStates[index]?.text"
                        class="test-result"
                        :class="{ 'is-ok': testStates[index]?.ok === true, 'is-fail': testStates[index]?.ok === false }"
                    >
                        {{ testStates[index]?.text }}
                    </div>
                </article>
            </div>

            <p class="group-note">
                可配置多条高档本地模型，对话页面输入框的模型选择器中会逐条展示，可指定使用其中任意一条；选择「自动」时不传模型编码，由后端优先使用列表第一条。关闭多模态后，该模型不提供图片识别/读取能力，对话时也不支持上传图片。中、低档任务全部由远程网关按质量档位选型。
            </p>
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
/* 材料体系对照源设计：远程目录只读表 + 本地高档多卡片增删，主题色跟随皮肤 tokens；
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

.add-model-btn {
    flex-shrink: 0;
    border-style: dashed !important;
    font-weight: 600;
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

/* ---- 本地模型：条目卡片 ---- */
.model-list {
    margin-top: 14px;
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 12px;
}

.model-card {
    min-width: 0;
    background: var(--app-white);
    border: 1px solid var(--app-line);
    border-radius: var(--app-radius-card);
    padding: 12px 16px 16px;
    transition: border-color 0.18s ease, box-shadow 0.18s ease;

    &:hover {
        border-color: var(--app-line-dark);
        box-shadow: 0 1px 3px rgba(var(--app-text-rgb), 0.04);
    }
}

.card-head {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 12px;
}

.card-index {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 22px;
    height: 22px;
    border-radius: 6px;
    background: var(--app-accent);
    color: var(--app-white);
    font-size: 12px;
    font-weight: 700;
    flex-shrink: 0;
}

.card-title {
    flex: 1;
    min-width: 0;
    font-size: 13px;
    font-weight: 600;
    color: var(--app-text);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
}

.card-remove {
    flex-shrink: 0;
    padding: 4px;
    color: var(--app-text-tertiary);

    &:hover:not(.is-disabled) {
        color: var(--app-danger);
    }

    &.is-disabled {
        opacity: 0.35;
    }
}

.card-test {
    flex-shrink: 0;
    padding: 4px;
    color: var(--app-text-tertiary);

    &:hover:not(.is-disabled) {
        color: var(--app-accent);
    }
}

.test-result {
    margin-top: 12px;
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

.card-fields {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 12px;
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

.field {
    min-width: 0;
}

.field--switch {
    grid-column: 1 / -1;
}

.field-label {
    display: block;
    margin-bottom: 6px;
    font-size: 12px;
    font-weight: 600;
    color: var(--app-text-secondary);
}

.switch-row {
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 32px;
}

.switch-text {
    font-size: 13px;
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

@media (max-width: 720px) {
    .model-list {
        grid-template-columns: 1fr;
    }

    .card-fields {
        grid-template-columns: 1fr;
    }

    .embedding-fields {
        grid-template-columns: 1fr;
    }

    .field--switch {
        grid-column: auto;
    }

    .group-head {
        flex-wrap: wrap;
    }

    .group-note-inline {
        line-height: 24px;
    }
}
</style>