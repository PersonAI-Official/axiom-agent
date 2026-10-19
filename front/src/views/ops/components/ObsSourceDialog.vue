<script lang="ts">
/** 可观测来源类型：metrics（指标查询）/ tracing（链路查询） */
export type ObsSourceKind = 'metrics' | 'tracing'
</script>

<script setup lang="ts">
import { ref, watch } from 'vue'
import { ElMessage } from 'element-plus'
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
    url: '',
    token: '',
    allowlist: '',
})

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
                form.value.url = data.url
                form.value.allowlist = data.allowlist
                tokenSet.value = data.tokenSet
            }
        } else {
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

async function testConnection() {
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
            })
        } else {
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
      <div v-if="kind === 'metrics' && form.apiType === 'custom'">
        <label class="ops-mono-tag form-label">鉴权方式</label>
        <el-radio-group v-model="form.authScheme" :disabled="saving || testing">
          <el-radio-button v-for="opt in authSchemeOptions" :key="opt.value" :value="opt.value">{{ opt.label }}</el-radio-button>
        </el-radio-group>
      </div>
      <div>
        <label class="ops-mono-tag form-label">API 地址</label>
        <input
          v-model="form.url"
          class="ops-input ops-mono form-input"
          :placeholder="kind === 'metrics'
            ? (form.apiType === 'custom' ? 'https://host/api/monitor/prometheus/query_range/' : 'http://prometheus:9090')
            : 'https://trace.example.com/api/traces'"
        />
        <div v-if="kind === 'metrics' && form.apiType === 'custom'" class="form-tip">
          填完整 query 端点（不做路径拼接）；参数约定 promql / start / end（Unix 毫秒）/ step
        </div>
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
        <label class="ops-mono-tag form-label">域名白名单</label>
        <textarea
          v-model="form.allowlist"
          class="ops-input ops-mono form-input form-textarea"
          rows="4"
          placeholder="一行一个：example.com / https://host:port / CIDR"
        ></textarea>
        <div class="form-tip">
          出网门禁按此白名单校验，一行一个，支持 host / https://host:port / CIDR
        </div>
      </div>
      <div v-if="kind === 'metrics' && form.apiType === 'custom'">
        <label class="ops-mono-tag form-label">响应结构映射（序列数组路径）</label>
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
        <div class="form-tip">
          填好地址/Token 后点「调用一次」，在响应树中点选「序列数组」所在节点自动生成路径；缺省 data。测试连接与采集均按此路径严格解析，不再猜测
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
      <div v-if="testResult" class="test-result" :class="testResult.ok ? 'test-result--ok' : 'test-result--error'">
        {{ testResult.ok ? '✓' : '✕' }} {{ testResult.message }}
      </div>
      <div class="form-actions">
        <button class="ops-btn-ghost header-btn" :disabled="testing || !form.url.trim()" @click="testConnection">
          {{ testing ? '测试中…' : '测试连接' }}
        </button>
        <span class="actions-spacer"></span>
        <button class="ops-btn-ghost header-btn" @click="emit('update:modelValue', false)">取消</button>
        <button class="ops-btn-primary header-btn" :disabled="saving || !form.url.trim()" @click="save">保存</button>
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

.form-input {
  font-size: 14px;
  width: 100%;
}

.form-textarea {
  resize: vertical;
  line-height: 1.7;
}

.form-switch-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.form-switch-row .form-label {
  margin-bottom: 0;
}

.form-tip {
  border-radius: var(--app-radius-xs);
  border: 1px solid rgba(var(--app-info-rgb), 0.3);
  background: rgba(var(--app-info-rgb), 0.06);
  padding: 8px 12px;
  font-size: 12px;
  color: var(--app-info);
  line-height: 1.7;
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
