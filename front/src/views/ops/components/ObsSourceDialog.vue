<script lang="ts">
/** 可观测来源类型：metrics（指标查询）/ tracing（链路查询） */
export type ObsSourceKind = 'metrics' | 'tracing'
</script>

<script setup lang="ts">
import { ref, watch } from 'vue'
import { ElMessage } from 'element-plus'
import { QuestionFilled } from '@element-plus/icons-vue'
import Modal from './Modal.vue'
import JsonPathTree from './JsonPathTree.vue'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'

const props = defineProps<{
    modelValue: boolean
    kind: ObsSourceKind
}>()

const emit = defineEmits<{
    'update:modelValue': [value: boolean]
    'saved': []
}>()

const $api = apiList as { ops: typeof opsApi }
const loading = ref(false)
const saving = ref(false)
const testing = ref(false)
const testResult = ref<{ ok: boolean; message: string } | null>(null)
const tokenSet = ref(false)
const form = ref({
    apiType: 'prometheus' as 'prometheus' | 'custom',
    authScheme: 'bearer' as 'none' | 'bearer',
    seriesPath: '',
    // 业务封装：标签发现查询（多行文本，一行一个 PromQL；空 = 后端用默认 up）
    tagQueries: '',
    url: '',
    token: '',
    allowlist: '',
})

/** 多行文本 → 逐行去空白、丢空行（一行一个 PromQL）；结果为空串表示「恢复默认」 */
function normalizeTagQueries(text: string): string {
    return text
        .split('\n')
        .map((line) => line.trim())
        .filter(Boolean)
        .join('\n')
}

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
            url: form.value.url.trim(),
            token: form.value.token || undefined,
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

const authSchemeOptions = [
    { label: 'Bearer', value: 'bearer' },
    { label: '无鉴权', value: 'none' },
]

// 打开时拉取对应类型的已保存配置回填（Token 不回显，仅回显是否已设置）
watch(
    () => props.modelValue,
    async (open) => {
        if (!open) return
        testResult.value = null
        form.value.token = ''
        probeVo.value = null
        probeJson.value = null
        await loadConfig()
    },
)

async function loadConfig() {
    try {
        loading.value = true
        if (props.kind === 'metrics') {
            // invokeCommand 已解包 Res 并只返回 data（成功码 200，见 utils/invoke.ts）
            const data = await $api.ops.metricSourceGlobalGet()
            if (data) {
                form.value.apiType = data.apiType
                form.value.authScheme = (data.authScheme as 'none' | 'bearer') || 'bearer'
                form.value.seriesPath = data.seriesPath || ''
                // 契约：读为 string[]（空数组 = 默认 up）；后端未落地时缺省 → 空
                form.value.tagQueries = Array.isArray(data.tagQueries) ? data.tagQueries.join('\n') : ''
                form.value.url = data.url
                form.value.allowlist = data.allowlist
                tokenSet.value = data.tokenSet
            }
        } else {
            // 链路源仅支持标准协议（Jaeger HTTP API）：只回显地址 / 白名单 / Token 是否已设置
            const data = await $api.ops.traceSourceGlobalGet()
            if (data) {
                form.value.url = data.url
                form.value.allowlist = data.allowlist
                tokenSet.value = data.tokenSet
            }
        }
    } catch {
        /* invokeCommand 已统一弹错 */
    } finally {
        loading.value = false
    }
}

/** 保存 / 测试连接前的必填校验：API 地址（格式）、域名白名单（留空将拒绝全部出网） */
function validateForm(): boolean {
    const url = form.value.url.trim()
    if (!url) {
        ElMessage.warning('请填写 API 地址')
        return false
    }
    try {
        new URL(url)
    } catch {
        ElMessage.warning('API 地址格式不正确，需包含协议（如 https://host/...）')
        return false
    }
    if (!form.value.allowlist.trim()) {
        ElMessage.warning('请填写域名白名单，留空将拒绝全部出网请求')
        return false
    }
    return true
}

async function testConnection() {
    if (!validateForm()) return
    try {
        testing.value = true
        testResult.value = null
        // 批量测试工具的单项调用；Token 留空由后端沿用已保存的
        const res = await $api.ops.obsSourceTestBatch([
            props.kind === 'metrics'
                ? {
                    kind: 'metrics' as const,
                    url: form.value.url.trim(),
                    token: form.value.token || undefined,
                    allowlist: form.value.allowlist.trim(),
                    apiType: form.value.apiType,
                    authScheme: form.value.authScheme,
                    seriesPath: form.value.seriesPath.trim(),
                }
                : {
                    kind: 'tracing' as const,
                    url: form.value.url.trim(),
                    token: form.value.token || undefined,
                    allowlist: form.value.allowlist.trim(),
                    // 链路源仅支持标准协议（Jaeger HTTP API）：不再传 apiType / 请求模板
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
    } catch {
        /* invokeCommand 已统一弹错 */
    } finally {
        testing.value = false
    }
}

async function save() {
    if (!validateForm()) return
    try {
        saving.value = true
        if (props.kind === 'metrics') {
            await $api.ops.metricSourceGlobalSet({
                url: form.value.url.trim(),
                token: form.value.token || undefined,
                allowlist: form.value.allowlist.trim(),
                apiType: form.value.apiType,
                authScheme: form.value.apiType === 'custom' ? form.value.authScheme : undefined,
                seriesPath: form.value.apiType === 'custom' ? form.value.seriesPath.trim() : undefined,
                // 契约：空串 = 恢复默认 up；非业务封装不传（缺省 = 保持原值），与「Token 留空 = 不修改」一致
                tagQueries: form.value.apiType === 'custom' ? normalizeTagQueries(form.value.tagQueries) : undefined,
            })
        } else {
            // 链路源仅支持标准协议（Jaeger HTTP API），无业务封装模板；apiType 由后端固定
            await $api.ops.traceSourceGlobalSet({
                url: form.value.url.trim(),
                token: form.value.token || undefined,
                allowlist: form.value.allowlist.trim(),
            })
        }
        ElMessage.success('保存成功')
        emit('saved')
        emit('update:modelValue', false)
    } catch {
        /* invokeCommand 已统一弹错 */
    } finally {
        saving.value = false
    }
}
</script>

<template>
  <Modal
    :open="modelValue"
    :title="kind === 'metrics' ? '配置指标查询源' : '配置链路查询源'"
    width="560px"
    @close="emit('update:modelValue', false)"
  >
    <div class="form-stack" v-loading="loading">
      <div v-if="kind === 'metrics'">
        <label class="ops-mono-tag form-label">API 类型</label>
        <el-radio-group v-model="form.apiType" :disabled="saving || testing">
          <el-radio-button value="prometheus">Prometheus 原生</el-radio-button>
          <el-radio-button value="custom">业务封装（自定义端点）</el-radio-button>
        </el-radio-group>
      </div>
      <div v-if="kind !== 'metrics'">
        <label class="ops-mono-tag form-label">API 类型</label>
        <div class="form-tip-line">标准协议：Jaeger HTTP API（仅支持标准协议，不支持业务封装 / 自定义端点）</div>
      </div>
      <div v-if="kind === 'metrics' && form.apiType === 'custom'">
        <label class="ops-mono-tag form-label">鉴权方式</label>
        <el-radio-group v-model="form.authScheme" :disabled="saving || testing">
          <el-radio-button v-for="opt in authSchemeOptions" :key="opt.value" :value="opt.value">{{ opt.label }}</el-radio-button>
        </el-radio-group>
      </div>
      <div>
        <label class="ops-mono-tag form-label">
          API 地址<span class="req">*</span>
          <el-tooltip placement="top" :content="kind === 'metrics' && form.apiType === 'custom'
            ? '填完整 query 端点（不做路径拼接）；参数约定 promql / start / end（Unix 毫秒）/ step'
            : (kind === 'metrics' ? '标准 Prometheus 端点，如 http://prometheus:9090（后端自动补 /api/v1/...）' : '链路查询标准端点：Jaeger Query 服务地址，如 http://jaeger:16686（后端自动补 /api/...）')">
            <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
          </el-tooltip>
        </label>
        <input
          v-model="form.url"
          class="ops-input ops-mono form-input"
          :placeholder="kind === 'metrics'
            ? (form.apiType === 'custom' ? 'https://host/your/metrics/query/endpoint' : 'http://prometheus:9090')
            : 'http://jaeger:16686'"
        />
      </div>
      <div v-if="!(kind === 'metrics' && form.apiType === 'custom' && form.authScheme === 'none')">
        <label class="ops-mono-tag form-label">{{ kind === 'metrics' ? 'Bearer Token' : '鉴权 Token' }}</label>
        <input
          v-model="form.token"
          type="password"
          class="ops-input ops-mono form-input"
          :placeholder="tokenSet ? '已设置（留空表示不修改）' : '可选'"
        />
      </div>
      <div>
        <label class="ops-mono-tag form-label">
          域名白名单<span class="req">*</span>
          <el-tooltip placement="top" content="出网门禁按此白名单校验，一行一个，支持 host / https://host:port / CIDR；留空将拒绝全部出网请求">
            <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
          </el-tooltip>
        </label>
        <textarea
          v-model="form.allowlist"
          class="ops-input ops-mono form-input form-textarea"
          rows="4"
          placeholder="一行一个：example.com / https://host:port / CIDR"
        ></textarea>
      </div>
      <div v-if="kind === 'metrics' && form.apiType === 'custom'">
        <label class="ops-mono-tag form-label">
          响应结构映射（序列数组路径）
          <el-tooltip placement="top" content="填好地址/Token 后点「调用一次」，在响应树中点选「序列数组」所在节点自动生成路径；缺省 data。测试连接与采集均按此路径严格解析，不再猜测">
            <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
          </el-tooltip>
        </label>
        <div class="mapping-row">
          <input
            v-model="form.seriesPath"
            class="ops-input ops-mono mapping-input"
            placeholder="data（业务封装惯例，点路径 a.b.c）"
          />
          <button class="ops-btn-ghost header-btn" :disabled="probing || saving || testing || !form.url.trim()" @click="probe">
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
      <div v-if="kind === 'metrics' && form.apiType === 'custom'">
        <label class="ops-mono-tag form-label">
          标签发现查询
          <el-tooltip placement="top" content="用于从指标源响应中发现标签（设置页「指标标签」深钻的数据来源）：一行一个 PromQL，按序尝试直到取到序列；留空 = 用默认 up。宽泛无界的正则选择器在超大源上可能因超过上游 timeseries 上限被拒绝，此时改填更具体的指标名。">
            <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
          </el-tooltip>
        </label>
        <textarea
          v-model="form.tagQueries"
          class="ops-input ops-mono form-input form-textarea"
          rows="3"
          :disabled="saving || testing"
          :placeholder="'up（默认，留空即用）\n你希望深钻的业务指标名（一行一个）'"
        ></textarea>
        <div class="form-tip-line">一行一个 PromQL；留空 = 默认 up。宽泛无界的正则选择器（如 {__name__=~".+"}）在超大源上可能被上游拒绝（超过 timeseries 上限），可改填更具体的指标名。</div>
      </div>
      <div v-if="testResult" class="test-result" :class="testResult.ok ? 'test-result--ok' : 'test-result--error'">
        {{ testResult.ok ? '✓' : '✕' }} {{ testResult.message }}
      </div>
      <div class="form-actions">
        <button class="ops-btn-ghost header-btn" :disabled="testing" @click="testConnection">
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
