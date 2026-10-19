<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { ElMessage } from 'element-plus'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'

const $api = apiList as { ops: typeof opsApi }
const loading = ref(false)
const saving = ref(false)
const testing = ref(false)
const config = ref({ url: '', allowlist: '', allowIntranet: false, tokenSet: false })
const form = ref({ url: '', token: '', allowlist: '', allowIntranet: false })

async function loadConfig() {
    try {
        loading.value = true
        // invokeCommand 已解包 Res 并只返回 data（成功码 200，见 utils/invoke.ts）
        const data = await $api.ops.traceSourceGlobalGet()
        if (data) {
            config.value = data
            form.value.url = config.value.url
            form.value.allowlist = config.value.allowlist
            form.value.allowIntranet = config.value.allowIntranet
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
        // set 返回 null、无返回值可判成功：invokeCommand 业务失败会 throw，无异常即成功
        await $api.ops.traceSourceGlobalSet({
            url: form.value.url.trim(),
            token: form.value.token || undefined,
            allowlist: form.value.allowlist.trim(),
            allowIntranet: form.value.allowIntranet,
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
        const res = await $api.ops.traceSourceTest({
            url: form.value.url.trim(),
            token: form.value.token || undefined,
            allowlist: form.value.allowlist.trim(),
            allowIntranet: form.value.allowIntranet,
        })
        const scheme = res.authScheme ? `（${res.authScheme}）` : ''
        if (res.statusCode >= 200 && res.statusCode < 300) {
            ElMessage.success(`连接成功：HTTP ${res.statusCode}，耗时 ${res.elapsedMs}ms${scheme}`)
        } else {
            ElMessage.warning(`已连通但返回 HTTP ${res.statusCode}，耗时 ${res.elapsedMs}ms${scheme}`)
        }
    } catch {
        /* invokeCommand 已统一弹错 */
    } finally {
        testing.value = false
    }
}

onMounted(loadConfig)
</script>

<template>
  <div class="trace-source-panel">
    <el-form :model="form" label-width="140px" label-position="left" class="settings-form-inner">
      <el-form-item label="链路查询地址" prop="url">
        <el-input
          v-model="form.url"
          placeholder="https://trace.example.com/api/traces"
          clearable
          :disabled="saving || testing"
        />
        <div class="form-hint">链路查询 API 完整地址（连通性测试按该地址直接 GET）</div>
      </el-form-item>
      <el-form-item label="鉴权 Token" prop="token">
        <el-input v-model="form.token" type="password" placeholder="留空表示不修改" clearable :disabled="saving || testing" show-password />
        <div class="form-hint">可选；设置后经 credential_crypto 加密存储，测试时优先 Bearer、401/403 自动换 Token 重试</div>
      </el-form-item>
      <el-form-item label="域名白名单" prop="allowlist">
        <el-input v-model="form.allowlist" type="textarea" :rows="4" placeholder="example.com&#10;api.internal:8080" :disabled="saving || testing" />
        <div class="form-hint">一行一个，支持 host / https://host:port / CIDR</div>
      </el-form-item>
      <el-form-item label="允许访问内网" prop="allowIntranet">
        <el-switch v-model="form.allowIntranet" :disabled="saving || testing" />
      </el-form-item>
      <el-form-item label="当前状态">
        <div class="status-block">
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
.trace-source-panel { padding: 8px 0; }
.form-hint { margin-top: 6px; font-size: 12px; color: var(--el-text-color-placeholder); line-height: 1.7; }
.status-block { background: var(--el-fill-light); border-radius: 6px; padding: 12px 16px; }
.status-row { display: flex; gap: 8px; margin: 6px 0; }
.status-row .label { color: var(--el-text-color-secondary); min-width: 100px; }
.status-row .value { color: var(--el-text-color-primary); word-break: break-all; }
</style>
