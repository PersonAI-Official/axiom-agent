<script setup lang="ts">
import { ref } from 'vue'
import { ElMessage } from 'element-plus'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type { OpsTraceQueryVo } from '@/api/moudels/ops'

const $api = apiList as { ops: typeof opsApi }
const loading = ref(false)
const params = ref('')
const result = ref<OpsTraceQueryVo | null>(null)

function prettyBody(raw: string): string {
    try {
        return JSON.stringify(JSON.parse(raw), null, 2)
    } catch {
        return raw
    }
}

async function run() {
    try {
        loading.value = true
        // 已保存的链路查询地址直接 GET（可带 query 参数）；业务失败由 invokeCommand 统一弹错
        const res = await $api.ops.traceQuery(params.value.trim() || undefined)
        result.value = res
        if (res && res.statusCode >= 200 && res.statusCode < 300) {
            ElMessage.success(`请求完成：HTTP ${res.statusCode}，耗时 ${res.elapsedMs}ms`)
        } else if (res) {
            ElMessage.warning(`已连通但返回 HTTP ${res.statusCode}`)
        }
    } catch {
        /* invokeCommand 已统一弹错 */
    } finally {
        loading.value = false
    }
}
</script>

<template>
  <div class="trace-query-panel">
    <el-form label-width="140px" label-position="left" :disabled="loading">
      <el-form-item label="Query 参数">
        <el-input
          v-model="params"
          placeholder="可空 = 直接 GET 地址；如 service=order-svc&limit=20"
          clearable
          @keyup.enter="run"
        />
        <div class="form-hint">原始 query 串拼在已保存的链路查询地址后（? 或 &amp; 自动衔接）</div>
      </el-form-item>
      <el-form-item>
        <el-button type="primary" :loading="loading" @click="run">执行请求</el-button>
      </el-form-item>
    </el-form>

    <div v-if="result" class="result-block">
      <div class="result-meta">
        HTTP {{ result.statusCode }} · 耗时 {{ result.elapsedMs }}ms · 鉴权 {{ result.authScheme || '无' }}
        <span v-if="result.truncated" class="truncated-tag">（响应体已截断 200K 字符）</span>
      </div>
      <pre class="ops-mono json-view">{{ prettyBody(result.body) }}</pre>
    </div>
    <div v-else class="empty-tip">按已保存的链路查询地址发起 GET，返回原始 JSON —— 可用于探索业务 API 的真实形状</div>
  </div>
</template>

<style scoped>
.trace-query-panel { padding: 8px 0; }
.form-hint { margin-top: 6px; font-size: 12px; color: var(--el-text-color-placeholder); line-height: 1.7; }
.result-block { margin-top: 16px; }
.result-meta { font-size: 12px; color: var(--el-text-color-secondary); margin-bottom: 8px; }
.truncated-tag { color: var(--el-color-warning); }
.json-view {
    margin: 0;
    padding: 12px 16px;
    background: var(--el-fill-light);
    border-radius: 6px;
    font-size: 12px;
    line-height: 1.6;
    max-height: 420px;
    overflow: auto;
    white-space: pre-wrap;
    word-break: break-all;
}
.empty-tip { margin-top: 16px; font-size: 13px; color: var(--el-text-color-placeholder); }
</style>
