<script lang="ts">
/** 可观测来源类型：metric（指标源）/ trace（链路源） */
export type ObsSourceKind = 'metric' | 'trace'
</script>

<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { ElMessage } from 'element-plus'
import { QuestionFilled } from '@element-plus/icons-vue'
import Modal from './Modal.vue'
import JsonPathTree from './JsonPathTree.vue'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type { ObsSourceVo } from '@/api/moudels/ops'

/**
 * 单源编辑弹窗（Phase 2 多源清单）：新增 / 编辑一个可观测源。
 * 编码在各自 kind 内唯一（后端报「编码已存在」时就地展示在本弹窗里）；
 * 编辑既有源时 Token 留空 = 不修改（后端 apply_token 语义）。
 */
const props = defineProps<{
    modelValue: boolean
    kind: ObsSourceKind
    /** 编辑目标；缺省 / null = 新增 */
    source?: ObsSourceVo | null
}>()

const emit = defineEmits<{
    'update:modelValue': [value: boolean]
    'saved': [source: ObsSourceVo]
}>()

const $api = apiList as { ops: typeof opsApi }
const saving = ref(false)
const testing = ref(false)
const testResult = ref<{ ok: boolean; message: string } | null>(null)
/** 保存失败原因：弹窗内就地展示（如「编码已存在：prod」），不只靠全局 toast */
const saveError = ref('')
/** 是否编辑既有源（编辑时 Token 留空 = 不修改） */
const editing = ref(false)
const tokenSet = ref(false)

const form = ref({
    code: '',
    name: '',
    /** 逗号分隔（与服务器资产标签同款输入） */
    tags: '',
    apiType: 'prometheus' as 'prometheus' | 'custom',
    authScheme: 'bearer' as 'none' | 'bearer',
    baseUrl: '',
    seriesPath: '',
    // 指标源：标签发现查询（多行文本，一行一个 PromQL；空 = 后端用默认 up）
    tagQueries: '',
    token: '',
    allowlist: '',
    allowIntranet: true,
    remark: '',
})

const isTrace = computed(() => props.kind === 'trace')
/** 业务封装自定义端点：信封路径 / 调用一次探测 / 鉴权方式仅对它有独立语义 */
const isCustom = computed(() => !isTrace.value && form.value.apiType === 'custom')

/**
 * Token 字段 `?` 提示（task-94）：原先"输入框下方的常显说明"两条**逐字**迁到这里，hover / 键盘 focus 才展示。
 * 前一段＝该 `?` 原有的写法口径（task-93）；后一段＝原常显说明行（明文 / 占位符 + 不落密钥明文）；
 * 末尾按编辑 / 新增拼上原先"留空语义"那条常显说明（同样逐字）；该语义同时仍留在输入框 placeholder 内。
 */
const tokenTip = computed(
    () =>
        'Token 两种写法都支持：① 明文 Token（保存时加密落库）；② ${密钥名} 占位符（如 ${my_token}）—— 引用「设置 → 密钥管理」里已登记的密钥，源配置里只保存占位符本身，发起查询时才解析成真实密钥，不会把密钥明文写进源配置。占位符未登记或写法非法（如 ${}、${a b}、未闭合）会在保存时报错（由后端校验）。' +
        '可填明文 Token，也可填 ${密钥名} 占位符（如 ${my_token}）：占位符引用「设置 → 密钥管理」中已登记的密钥，查询时才解析成真实密钥，源配置里只保存占位符本身，不会把密钥明文存进源配置。' +
        (tokenSet.value ? '已保存 Token，留空保存 = 保持原 Token 不变。' : '留空保存 = 不带 Token。')
)

const authSchemeOptions = [
    { label: 'Bearer', value: 'bearer' },
    { label: '无鉴权', value: 'none' },
]

/** 逗号 / 中文逗号 / 分号分隔 → 去空去重（与服务器资产标签一致） */
function parseTags(text: string): string[] {
    const out: string[] = []
    for (const raw of text.split(/[,，;；]/)) {
        const tag = raw.trim()
        if (tag && !out.includes(tag)) out.push(tag)
    }
    return out
}

/** 多行文本 → 逐行去空白、丢空行（一行一个 PromQL）；结果为空串表示「用内置默认」 */
function normalizeTagQueries(text: string): string {
    return text
        .split('\n')
        .map((line) => line.trim())
        .filter(Boolean)
        .join('\n')
}

/** 从 invokeCommand 抛出的错误取可展示原因（业务错误与原生错误都已带 message） */
function errorReason(err: unknown): string {
    const msg = err instanceof Error ? err.message : String(err ?? '')
    return msg.trim() || '未知错误'
}

/** 打开时按编辑目标回填（Token 恒不回填，只回显是否已设置） */
watch(
    () => props.modelValue,
    (open) => {
        if (!open) return
        const src = props.source ?? null
        editing.value = Boolean(src?.id)
        tokenSet.value = Boolean(src?.hasToken)
        testResult.value = null
        saveError.value = ''
        form.value = {
            code: src?.code ?? '',
            name: src?.name ?? '',
            tags: (src?.tags ?? []).join(', '),
            apiType: src && src.apiType === 'custom' ? 'custom' : 'prometheus',
            authScheme: src?.authScheme === 'none' ? 'none' : 'bearer',
            baseUrl: src?.baseUrl ?? '',
            seriesPath: src?.seriesPath ?? '',
            tagQueries: src?.tagQueries ?? '',
            token: '',
            allowlist: src?.allowlist ?? '',
            allowIntranet: src ? src.allowIntranet !== false : true,
            remark: src?.remark ?? '',
        }
    },
    { immediate: true },
)

// 「调用一次」探测：拉真实响应渲染 JSON 树，点选生成序列数组映射路径
const probing = ref(false)
const probeVo = ref<{ statusCode: number; elapsedMs: number; authScheme: string; body: string; truncated: boolean } | null>(null)
const probeJson = ref<unknown>(null)

async function probe() {
    try {
        probing.value = true
        probeVo.value = null
        probeJson.value = null
        // invokeCommand 已解包 Res 并只返回 data（成功码 200，见 utils/invoke.ts）
        // 按表单当前值探测（Token 留空由后端沿用已保存，与测试连接一致），无需先保存
        const data = await $api.ops.metricProbe({
            kind: 'metrics' as const,
            id: props.source?.id,
            url: form.value.baseUrl.trim(),
            token: form.value.token.trim() || undefined,
            allowlist: form.value.allowlist.trim(),
            apiType: form.value.apiType,
            authScheme: form.value.authScheme,
            seriesPath: form.value.seriesPath.trim(),
        })
        probeVo.value = data
        try {
            probeJson.value = JSON.parse(data.body)
        } catch {
            ElMessage.warning('响应体不是合法 JSON，无法渲染结构树')
        }
    } catch {
        /* invokeCommand 已统一弹错 */
    } finally {
        probing.value = false
    }
}

/** 就地可见的表单校验（与服务端口径一致：编码/名称/地址/白名单） */
function validateForm(): string {
    const code = form.value.code.trim()
    if (!code) return '请填写唯一编码'
    if (code.length > 64) return '编码最长 64 个字符'
    if (!/^[A-Za-z0-9_-]+$/.test(code)) return '编码只允许字母、数字、下划线、中划线（不可含空格）'
    if (!form.value.name.trim()) return '请填写名称'
    const url = form.value.baseUrl.trim()
    if (!url) return '请填写 API 地址'
    try {
        new URL(url)
    } catch {
        return 'API 地址格式不正确，需包含协议（如 https://host/...）'
    }
    if (!form.value.allowlist.trim()) return '请填写出网白名单，留空将拒绝全部出网请求'
    return ''
}

async function testConnection() {
    const invalid = validateForm()
    if (invalid) {
        saveError.value = invalid
        return
    }
    saveError.value = ''
    try {
        testing.value = true
        testResult.value = null
        // 批量测试工具的单项调用（未保存草稿）：Token 留空时若带 id 由后端沿用该已保存源的 Token
        const res = await $api.ops.obsSourceTestBatch([
            isTrace.value
                ? {
                    kind: 'tracing' as const,
                    id: props.source?.id,
                    url: form.value.baseUrl.trim(),
                    token: form.value.token.trim() || undefined,
                    allowlist: form.value.allowlist.trim(),
                }
                : {
                    kind: 'metrics' as const,
                    id: props.source?.id,
                    url: form.value.baseUrl.trim(),
                    token: form.value.token.trim() || undefined,
                    allowlist: form.value.allowlist.trim(),
                    apiType: form.value.apiType,
                    authScheme: form.value.authScheme,
                    seriesPath: form.value.seriesPath.trim(),
                },
        ])
        const r = res?.[0]
        if (!r) {
            testResult.value = { ok: false, message: '测试无返回' }
            return
        }
        // 批量单项失败不抛异常，逐项回 ok/message，需自行展示；成功时回显实际鉴权 scheme
        const scheme = r.ok && r.authScheme ? `（${r.authScheme}）` : ''
        testResult.value = { ok: r.ok, message: r.ok ? `${r.message}${scheme}` : r.message }
    } catch (err) {
        testResult.value = { ok: false, message: errorReason(err) }
    } finally {
        testing.value = false
    }
}

async function save() {
    const invalid = validateForm()
    if (invalid) {
        saveError.value = invalid
        return
    }
    saveError.value = ''
    try {
        saving.value = true
        const saved = await $api.ops.obsSourceSave({
            id: editing.value ? props.source?.id : undefined,
            code: form.value.code.trim(),
            kind: props.kind,
            name: form.value.name.trim(),
            tags: parseTags(form.value.tags),
            apiType: isTrace.value ? 'jaeger' : form.value.apiType,
            baseUrl: form.value.baseUrl.trim(),
            // 信封路径仅业务封装有意义，但已保存值原样回传（避免编辑其它字段时被清空）
            seriesPath: form.value.seriesPath.trim(),
            authScheme: form.value.authScheme,
            tagQueries: normalizeTagQueries(form.value.tagQueries),
            // 空 = 不修改（新增时为无鉴权）
            token: form.value.token.trim() || undefined,
            allowlist: form.value.allowlist.trim(),
            allowIntranet: form.value.allowIntranet,
            remark: form.value.remark.trim(),
        })
        emit('saved', saved)
        emit('update:modelValue', false)
    } catch (err) {
        // 就地提示：编码冲突 / 地址非法 / 非高级 / Token 占位符未登记或写法非法等后端错误串**原样展示**
        // （不在前端改写文案，也不在前端复制占位符校验规则，后端是唯一权威）
        saveError.value = errorReason(err)
    } finally {
        saving.value = false
    }
}
</script>

<template>
  <Modal
    :open="modelValue"
    :title="`${editing ? '编辑' : '新增'}${isTrace ? '链路源' : '指标源'}`"
    width="560px"
    @close="emit('update:modelValue', false)"
  >
    <div class="form-stack">
      <div class="edit-tip">
        {{ isTrace
          ? '链路源仅用于智能体工具与看板查询（标准 Jaeger HTTP API），不参与服务器采集。'
          : '指标源仅用于智能体工具与看板查询，不参与服务器采集（服务器采集恒为 SSH 脚本）。' }}
      </div>
      <div>
        <label class="ops-mono-tag form-label">
          唯一编码<span class="req">*</span>
          <el-tooltip placement="top" :trigger="['hover', 'focus']" content="智能体工具与看板按编码指定从哪个源查询；同一类型（指标/链路）内不可重复，不同类型可用同名编码（如指标与链路各配一条 prod）。建议用 dev / test / prod 这类短编码。">
            <el-icon class="label-tip-icon" tabindex="0"><QuestionFilled /></el-icon>
          </el-tooltip>
        </label>
        <input
          v-model="form.code"
          class="ops-input ops-mono form-input"
          placeholder="prod（字母/数字/下划线/中划线）"
        />
      </div>
      <div>
        <label class="ops-mono-tag form-label">名称<span class="req">*</span></label>
        <input
          v-model="form.name"
          class="ops-input form-input"
          placeholder="生产环境 Prometheus"
        />
      </div>
      <div>
        <label class="ops-mono-tag form-label">
          标签
          <el-tooltip placement="top" :trigger="['hover', 'focus']" content="与「服务器管理」的资产标签同款：逗号分隔多个，用于快速筛选源（如 生产,北京）。">
            <el-icon class="label-tip-icon" tabindex="0"><QuestionFilled /></el-icon>
          </el-tooltip>
        </label>
        <input
          v-model="form.tags"
          class="ops-input form-input"
          placeholder="生产, 北京（逗号分隔，可留空）"
        />
      </div>
      <div v-if="!isTrace">
        <label class="ops-mono-tag form-label">API 类型</label>
        <el-radio-group v-model="form.apiType" :disabled="saving || testing">
          <el-radio-button value="prometheus">Prometheus 原生</el-radio-button>
          <el-radio-button value="custom">业务封装（自定义端点）</el-radio-button>
        </el-radio-group>
      </div>
      <div v-else>
        <label class="ops-mono-tag form-label">API 类型</label>
        <div class="form-tip-line">标准协议：Jaeger HTTP API（仅支持标准协议，不支持业务封装 / 自定义端点）</div>
      </div>
      <div>
        <label class="ops-mono-tag form-label">
          API 地址<span class="req">*</span>
          <el-tooltip placement="top" :trigger="['hover', 'focus']" :content="isTrace
            ? '链路查询标准端点：Jaeger Query 服务地址，如 http://jaeger:16686（后端自动补 /api/...）'
            : (isCustom
              ? '填完整 query 端点（不做路径拼接）；参数约定 promql / start / end（Unix 毫秒）/ step'
              : '标准 Prometheus 端点，如 http://prometheus:9090（后端自动补 /api/v1/...）')">
            <el-icon class="label-tip-icon" tabindex="0"><QuestionFilled /></el-icon>
          </el-tooltip>
        </label>
        <input
          v-model="form.baseUrl"
          class="ops-input ops-mono form-input"
          :placeholder="isTrace ? 'http://jaeger:16686' : (isCustom ? 'https://host/your/metrics/query/endpoint' : 'http://prometheus:9090')"
        />
      </div>
      <div v-if="isCustom">
        <label class="ops-mono-tag form-label">
          响应结构映射（序列数组路径）
          <el-tooltip placement="top" :trigger="['hover', 'focus']" content="填好地址/Token 后点「调用一次」，在响应树中点选「序列数组」所在节点自动生成路径；缺省 data。测试连接与查询均按此路径严格解析，不再猜测">
            <el-icon class="label-tip-icon" tabindex="0"><QuestionFilled /></el-icon>
          </el-tooltip>
        </label>
        <div class="mapping-row">
          <input
            v-model="form.seriesPath"
            class="ops-input ops-mono mapping-input"
            placeholder="data（业务封装惯例，点路径 a.b.c）"
          />
          <button class="ops-btn-ghost header-btn" :disabled="probing || saving || testing || !form.baseUrl.trim()" @click="probe">
            {{ probing ? '调用中…' : '调用一次' }}
          </button>
        </div>
        <div v-if="probeVo" class="probe-meta">
          探测状态 {{ probeVo.statusCode }} · 耗时 {{ probeVo.elapsedMs }}ms · 鉴权 {{ probeVo.authScheme || '无' }}
          <span v-if="probeVo.truncated">（响应体已截断展示）</span>
        </div>
        <div v-if="probeJson !== null" class="probe-tree">
          <JsonPathTree
            :value="probeJson"
            path=""
            :selected="form.seriesPath.trim()"
            @select="(p: string) => (form.seriesPath = p)"
          />
        </div>
      </div>
      <div v-if="!isTrace">
        <label class="ops-mono-tag form-label">
          标签发现查询
          <el-tooltip placement="top" :trigger="['hover', 'focus']" content="用于从指标源响应中发现标签（「采集」页签里按源「刷新标签」的数据来源）：一行一个 PromQL，按序尝试直到取到序列；留空 = 用默认 up。宽泛无界的正则选择器在超大源上可能因超过上游 timeseries 上限被拒绝，此时改填更具体的指标名。原生源优先走 /api/v1/labels。可留空（用内置默认）；旧配置里的值会回填在这里，改动前请确认源的可查询性。">
            <el-icon class="label-tip-icon" tabindex="0"><QuestionFilled /></el-icon>
          </el-tooltip>
        </label>
        <textarea
          v-model="form.tagQueries"
          class="ops-input ops-mono form-input form-textarea"
          rows="3"
          :disabled="saving || testing"
          placeholder="up（默认，留空即用）&#10;你希望深钻的业务指标名（一行一个）"
        ></textarea>
      </div>
      <div>
        <label class="ops-mono-tag form-label">鉴权方式</label>
        <el-radio-group v-model="form.authScheme" :disabled="saving || testing">
          <el-radio-button v-for="opt in authSchemeOptions" :key="opt.value" :value="opt.value">{{ opt.label }}</el-radio-button>
        </el-radio-group>
      </div>
      <div v-if="form.authScheme !== 'none'">
        <label class="ops-mono-tag form-label">
          Token
          <el-tooltip placement="top" :trigger="['hover', 'focus']" :content="tokenTip">
            <el-icon class="label-tip-icon" tabindex="0"><QuestionFilled /></el-icon>
          </el-tooltip>
        </label>
        <input
          v-model="form.token"
          type="password"
          class="ops-input ops-mono form-input"
          :placeholder="tokenSet ? '已设置，留空表示不修改' : '可选（留空 = 无 Token）'"
        />
      </div>
      <div>
        <label class="ops-mono-tag form-label">
          出网白名单<span class="req">*</span>
          <el-tooltip placement="top" :trigger="['hover', 'focus']" content="出网门禁按此白名单校验，一行一个，支持 host / https://host:port / CIDR；留空将拒绝全部出网请求">
            <el-icon class="label-tip-icon" tabindex="0"><QuestionFilled /></el-icon>
          </el-tooltip>
        </label>
        <textarea
          v-model="form.allowlist"
          class="ops-input ops-mono form-input form-textarea"
          rows="4"
          placeholder="一行一个：example.com / https://host:port / CIDR"
        ></textarea>
      </div>
      <div class="form-switch-row">
        <label class="ops-mono-tag form-label">
          允许访问内网地址
          <el-tooltip placement="top" :trigger="['hover', 'focus']" content="仅对所有来源 HTTP 操作生效：开启则内网地址只需命中白名单即可访问；关闭后内网地址一律拒绝（含解析到内网 IP 的域名）。">
            <el-icon class="label-tip-icon" tabindex="0"><QuestionFilled /></el-icon>
          </el-tooltip>
        </label>
        <el-switch v-model="form.allowIntranet" :disabled="saving || testing" />
      </div>
      <div>
        <label class="ops-mono-tag form-label">备注</label>
        <textarea
          v-model="form.remark"
          class="ops-input form-input form-textarea"
          rows="2"
          placeholder="可选：谁维护 / 用途 / 注意事项"
        ></textarea>
      </div>
      <div v-if="testResult" class="test-result" :class="testResult.ok ? 'test-result--ok' : 'test-result--error'">
        {{ testResult.ok ? '✓' : '✕' }} {{ testResult.message }}
      </div>
      <div v-if="saveError" class="save-error">✕ {{ saveError }}</div>
      <div class="form-actions">
        <button class="ops-btn-ghost header-btn" :disabled="testing || saving" @click="testConnection">
          {{ testing ? '测试中…' : '测试连接' }}
        </button>
        <span class="actions-spacer"></span>
        <button class="ops-btn-ghost header-btn" @click="emit('update:modelValue', false)">取消</button>
        <button class="ops-btn-primary header-btn" :disabled="saving" @click="save">保存</button>
      </div>
    </div>
  </Modal>
</template>

<style scoped lang="scss">
.header-btn {
  height: 36px;
  padding: 0 12px;
  font-size: 12px;
}

.form-stack {
  display: flex;
  flex-direction: column;
  gap: 16px;
}

.edit-tip {
  font-size: 12px;
  line-height: 1.6;
  color: var(--app-text-secondary, var(--el-text-color-secondary, #888));
  border-radius: var(--app-radius-xs);
  background: rgba(127, 127, 127, 0.07);
  padding: 8px 12px;
}

.form-label {
  margin-bottom: 6px;
  display: block;
  color: var(--app-text-secondary);
}

.req {
  color: var(--el-color-danger, #ef4444);
  margin-left: 2px;
}

.label-tip-icon {
  margin-left: 4px;
  color: var(--el-text-color-secondary);
  cursor: help;
  vertical-align: -2px;
}

/* task-94：字段说明改为 `?` hover/focus 展示后，图标必须键盘可达 —— 聚焦时给出可见焦点环 */
.label-tip-icon:focus-visible {
  outline: 1px solid var(--el-color-primary, #409eff);
  outline-offset: 1px;
  border-radius: 2px;
}

.form-input {
  font-size: 14px;
  width: 100%;
}

.form-textarea {
  resize: vertical;
  line-height: 1.7;
}
.form-tip-line {
  font-size: 12px;
  line-height: 1.6;
  color: var(--app-text-secondary, var(--el-text-color-secondary, #888));
}

.form-switch-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.form-switch-row .form-label {
  margin-bottom: 0;
}

.mapping-row {
  display: flex;
  gap: 8px;
  align-items: center;
}

.mapping-input {
  flex: 1;
}

.probe-meta {
  font-size: 12px;
  color: var(--app-text-secondary, var(--el-text-color-secondary, #888));
  margin-top: 6px;
}

.probe-tree {
  margin-top: 6px;
  border-radius: var(--app-radius-xs);
  border: 1px solid var(--app-border, rgba(127, 127, 127, 0.25));
  background: rgba(127, 127, 127, 0.04);
  padding: 6px 4px;
  max-height: 260px;
  overflow: auto;
}

.test-result {
  border-radius: var(--app-radius-xs);
  padding: 8px 12px;
  font-size: 12px;
  line-height: 1.7;
  word-break: break-all;
}

.test-result--ok {
  border: 1px solid rgba(var(--app-success-rgb, 34 197 94), 0.35);
  background: rgba(34, 197, 94, 0.06);
  color: var(--app-success);
}

.test-result--error {
  border: 1px solid rgba(var(--app-danger-rgb, 239 68 68), 0.35);
  background: rgba(239, 68, 68, 0.06);
  color: var(--app-danger);
}

.save-error {
  border-radius: var(--app-radius-xs);
  border: 1px solid rgba(var(--app-danger-rgb, 239 68 68), 0.35);
  background: rgba(239, 68, 68, 0.06);
  color: var(--app-danger);
  padding: 8px 12px;
  font-size: 12px;
  line-height: 1.7;
  word-break: break-all;
}

.form-actions {
  display: flex;
  align-items: center;
  gap: 8px;
  border-top: 1px solid var(--app-line-dark);
  padding-top: 16px;
}

.actions-spacer {
  flex: 1;
}
</style>