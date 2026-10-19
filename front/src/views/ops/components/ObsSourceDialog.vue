<script lang="ts">
/** 可观测来源类型：metrics（指标查询）/ tracing（链路查询） */
export type ObsSourceKind = 'metrics' | 'tracing'
</script>

<script setup lang="ts">
import { ref, watch } from 'vue'
import { ElMessage } from 'element-plus'
import Modal from './Modal.vue'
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
    authScheme: 'token' as 'none' | 'bearer' | 'token',
    url: '',
    token: '',
    allowlist: '',
    allowIntranet: false,
})

const authSchemeOptions = [
    { label: 'Bearer', value: 'bearer' },
    { label: 'Token', value: 'token' },
    { label: '无鉴权', value: 'none' },
]

// 打开时拉取对应类型的已保存配置回填（Token 不回显，仅回显是否已设置）
watch(
    () => props.modelValue,
    async (open) => {
        if (!open) return
        testResult.value = null
        form.value.token = ''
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
                form.value.authScheme = (data.authScheme as 'none' | 'bearer' | 'token') || 'token'
                form.value.url = data.url
                form.value.allowlist = data.allowlist
                form.value.allowIntranet = data.allowIntranet
                tokenSet.value = data.tokenSet
            }
        } else {
            const data = await $api.ops.traceSourceGlobalGet()
            if (data) {
                form.value.url = data.url
                form.value.allowlist = data.allowlist
                form.value.allowIntranet = data.allowIntranet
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
                    allowIntranet: form.value.allowIntranet,
                    apiType: form.value.apiType,
                    authScheme: form.value.authScheme,
                }
                : {
                    kind: 'tracing' as const,
                    url: form.value.url.trim(),
                    token: form.value.token || undefined,
                    allowlist: form.value.allowlist.trim(),
                    allowIntranet: form.value.allowIntranet,
                },
        ])
        const r = res?.[0]
        if (!r) {
            testResult.value = { ok: false, message: '测试无返回' }
            return
        }
        // 批量单项失败不抛异常，逐项回 ok/message，需自行展示
        const scheme = props.kind === 'tracing' && r.authScheme ? `（${r.authScheme}）` : ''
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
                allowIntranet: form.value.allowIntranet,
                apiType: form.value.apiType,
                authScheme: form.value.apiType === 'custom' ? form.value.authScheme : undefined,
            })
        } else {
            await $api.ops.traceSourceGlobalSet({
                url: form.value.url.trim(),
                token: form.value.token || undefined,
                allowlist: form.value.allowlist.trim(),
                allowIntranet: form.value.allowIntranet,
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
        <label class="ops-mono-tag form-label">{{ kind === 'metrics' ? (form.apiType === 'custom' ? (form.authScheme === 'bearer' ? 'Bearer Token' : 'Access Token') : 'Bearer Token') : '鉴权 Token' }}</label>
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
      <div class="form-switch-row">
        <label class="ops-mono-tag form-label">允许访问内网</label>
        <el-switch v-model="form.allowIntranet" :disabled="saving || testing" />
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
