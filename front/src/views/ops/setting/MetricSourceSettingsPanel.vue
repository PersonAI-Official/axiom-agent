<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { ElMessage } from 'element-plus'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'

const $api = apiList as { ops: typeof opsApi }
const loading = ref(false)
const saving = ref(false)
const testing = ref(false)
const config = ref({ url: '', allowlist: '', allowIntranet: false, tokenSet: false, apiType: 'prometheus' as 'prometheus' | 'poseidon' })
const form = ref({ url: '', token: '', allowlist: '', allowIntranet: false, apiType: 'prometheus' as 'prometheus' | 'poseidon' })

async function loadConfig() {
    try {
        loading.value = true
        // invokeCommand 已解包 Res 并只返回 data（成功码 200，见 utils/invoke.ts），
        // 直接使用返回值，不得再按 { code, data } 壳解析（评审 C[F01]）
        const data = await $api.ops.metricSourceGlobalGet()
        if (data) {
            config.value = data
            form.value.url = config.value.url
            form.value.allowlist = config.value.allowlist
            form.value.allowIntranet = config.value.allowIntranet
            form.value.apiType = config.value.apiType ?? 'prometheus'
            form.value.token = ''
        }
    } catch {
        /* invokeCommand 已统一弹错 */
    } finally {
        loading.value = false
    }
}

async function save() {
    try {
        saving.value = true
        // set 返回 null、无返回值可判成功：invokeCommand 业务失败会 throw，无异常即成功（评审 C[F01]）
        await $api.ops.metricSourceGlobalSet({
            url: form.value.url.trim(),
            token: form.value.token || undefined,
            allowlist: form.value.allowlist.trim(),
            allowIntranet: form.value.allowIntranet,
            apiType: form.value.apiType,
        })
        ElMessage.success('保存成功')
        await loadConfig()
    } catch {
        /* invokeCommand 已统一弹错 */
    } finally {
        saving.value = false
    }
}

async function testConnection() {
    try {
        testing.value = true
        // 测试用表单当前值（未保存也可测）；Token 留空由后端沿用已保存的
        const res = await $api.ops.metricSourceTest({
            url: form.value.url.trim(),
            token: form.value.token || undefined,
            allowlist: form.value.allowlist.trim(),
            allowIntranet: form.value.allowIntranet,
            apiType: form.value.apiType,
        })
        ElMessage.success(`连接成功：耗时 ${res.elapsedMs}ms，返回 ${res.seriesCount} 条序列`)
    } catch {
        /* invokeCommand 已统一弹错（解析失败时会带响应体片段，便于定位形状） */
    } finally {
        testing.value = false
    }
}

onMounted(loadConfig)
</script>

<template>
  <div class="metric-source-panel">
    <el-form :model="form" label-width="140px" label-position="left" class="settings-form-inner">
      <el-form-item label="API 类型" prop="apiType">
        <el-radio-group v-model="form.apiType" :disabled="saving || testing">
          <el-radio-button value="prometheus">Prometheus 原生</el-radio-button>
          <el-radio-button value="poseidon">业务封装（Poseidon）</el-radio-button>
        </el-radio-group>
      </el-form-item>
      <el-form-item label="API 地址" prop="url">
        <el-input
          v-model="form.url"
          :placeholder="form.apiType === 'poseidon' ? 'https://poseidon.example.com' : 'http://prometheus:9090'"
          clearable
          :disabled="saving"
        />
        <div class="form-hint">
          {{ form.apiType === 'poseidon'
            ? '业务网关地址（自动拼接 /api/monitor/prometheus/query_range/，也可填完整 query_range 端点）'
            : 'Prometheus / VictoriaMetrics 根地址（自动拼接 /api/v1/query）' }}
        </div>
      </el-form-item>
      <el-form-item :label="form.apiType === 'poseidon' ? 'Access Token' : 'Bearer Token'" prop="token">
        <el-input v-model="form.token" type="password" placeholder="留空表示不修改" clearable :disabled="saving" show-password />
        <div class="form-hint">可选；设置后经 credential_crypto 加密存储{{ form.apiType === 'poseidon' ? '，以 Authorization: Token 头发送' : '' }}</div>
      </el-form-item>
      <el-form-item label="域名白名单" prop="allowlist">
        <el-input v-model="form.allowlist" type="textarea" :rows="4" placeholder="example.com&#10;api.internal:8080" :disabled="saving" />
        <div class="form-hint">一行一个，支持 host / https://host:port / CIDR</div>
      </el-form-item>
      <el-form-item label="允许访问内网" prop="allowIntranet">
        <el-switch v-model="form.allowIntranet" :disabled="saving" />
      </el-form-item>
      <el-form-item label="当前状态">
        <div class="status-block">
          <div class="status-row"><span class="label">API 类型：</span><span class="value">{{ config.apiType === 'poseidon' ? '业务封装（Poseidon）' : 'Prometheus 原生' }}</span></div>
          <div class="status-row"><span class="label">地址：</span><span class="value">{{ config.url || '未配置' }}</span></div>
          <div class="status-row"><span class="label">白名单条数：</span><span class="value">{{ config.allowlist ? config.allowlist.split('\n').filter(Boolean).length : 0 }}</span></div>
          <div class="status-row"><span class="label">允许内网：</span><span class="value">{{ config.allowIntranet ? '是' : '否' }}</span></div>
          <div class="status-row"><span class="label">Token：</span><span class="value">{{ config.tokenSet ? '已设置（加密）' : '未设置' }}</span></div>
        </div>
      </el-form-item>
      <el-form-item>
        <el-button type="primary" :loading="saving" @click="save" :disabled="!form.url.trim()">保存配置</el-button>
        <el-button :loading="testing" @click="testConnection" :disabled="!form.url.trim()">测试连接</el-button>
        <el-button @click="loadConfig" :disabled="loading">刷新</el-button>
      </el-form-item>
    </el-form>
  </div>
</template>

<style scoped>
.metric-source-panel { padding: 8px 0; }
.form-hint { margin-top: 6px; font-size: 12px; color: var(--el-text-color-placeholder); line-height: 1.7; }
.status-block { background: var(--el-fill-light); border-radius: 6px; padding: 12px 16px; }
.status-row { display: flex; gap: 8px; margin: 6px 0; }
.status-row .label { color: var(--el-text-color-secondary); min-width: 100px; }
.status-row .value { color: var(--el-text-color-primary); word-break: break-all; }
</style>
