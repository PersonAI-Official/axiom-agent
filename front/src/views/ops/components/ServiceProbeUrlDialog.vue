<script lang="ts">
/** 绑定目标：服务（installType=direct）或容器（docker / podman） */
export interface ProbeUrlTarget {
    id: string
    name: string
    installType: string
    probeUrl?: string
}
</script>

<script setup lang="ts">
import { ref, watch } from 'vue'
import { ElMessage } from 'element-plus'
import { Link } from 'lucide-vue-next'
import Modal from './Modal.vue'

const props = defineProps<{
    modelValue: boolean
    target: ProbeUrlTarget | null
}>()

const emit = defineEmits<{
    'update:modelValue': [value: boolean]
    'save': [url: string | null]
}>()

const url = ref('')

// 目标变化时用最新绑定值回填输入框
watch(
    () => props.target,
    (t) => {
        url.value = t?.probeUrl ?? ''
    },
    { immediate: true },
)

function onSave() {
    const value = url.value.trim()
    if (value && !/^https?:\/\//i.test(value)) {
        ElMessage.warning('URL 必须以 http:// 或 https:// 开头')
        return
    }
    emit('save', value || null)
}
</script>

<template>
  <Modal
    :open="modelValue"
    :title="`绑定探测 URL${target ? ` · ${target.name}` : ''}`"
    width="480px"
    @close="emit('update:modelValue', false)"
  >
    <div class="form-stack">
      <div>
        <label class="ops-mono-tag form-label">探测 URL</label>
        <input
          v-model="url"
          class="ops-input ops-mono form-input"
          placeholder="http:// 或 https:// 开头，例如：https://example.com/healthz"
        />
      </div>
      <div class="form-tip">
        <Link :size="13" class="tip-icon" />
        为{{ target?.installType === 'direct' ? '服务' : '容器' }}绑定 HTTP 探测地址后，指标采集时会顺带检查该地址的可访问性，失败将触发告警；清空保存即解除绑定。
      </div>
      <div class="form-actions">
        <button class="ops-btn-ghost header-btn" @click="emit('update:modelValue', false)">取消</button>
        <button class="ops-btn-primary header-btn" @click="onSave">保存</button>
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

.form-tip {
  border-radius: var(--app-radius-xs);
  border: 1px solid rgba(var(--app-info-rgb), 0.3);
  background: rgba(var(--app-info-rgb), 0.06);
  padding: 8px 12px;
  font-size: 12px;
  color: var(--app-info);
}

.tip-icon {
  margin-right: 6px;
  vertical-align: -2px;
}

.form-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  border-top: 1px solid var(--app-line-dark);
  padding-top: 16px;
}
</style>
