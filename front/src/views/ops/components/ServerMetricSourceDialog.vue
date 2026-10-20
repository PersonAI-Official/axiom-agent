<script lang="ts">
/** 指标源设置目标：单台服务器 */
export interface MetricSourceTarget {
    id: string
    name: string
    metricSource: 'ssh' | 'prometheus' | 'mixed'
    metricInstance: string
}
</script>

<script setup lang="ts">
import { ref, watch } from 'vue'
import { ElMessage } from 'element-plus'
import Modal from './Modal.vue'

const props = defineProps<{
    modelValue: boolean
    target: MetricSourceTarget | null
}>()

const emit = defineEmits<{
    'update:modelValue': [value: boolean]
    'save': [metricSource: 'ssh' | 'prometheus' | 'mixed', metricInstance: string]
}>()

const metricSource = ref<'ssh' | 'prometheus' | 'mixed'>('ssh')
const metricInstance = ref('')

// 目标变化时用最新绑定值回填表单
watch(
    () => props.target,
    (t) => {
        metricSource.value = t?.metricSource ?? 'ssh'
        metricInstance.value = t?.metricInstance ?? ''
    },
    { immediate: true },
)

function onSave() {
    // Prometheus / 混合 必须填实例标签：缺失时外部源无法定位序列，
    // 采集会整轮报错回退 SSH（不填则等于没配）
    if (metricSource.value !== 'ssh' && !metricInstance.value.trim()) {
        ElMessage.warning('选择 Prometheus / 混合 时必须填写实例标签（instance）')
        return
    }
    emit('save', metricSource.value, metricInstance.value.trim())
}
</script>

<template>
  <Modal
    :open="modelValue"
    :title="`指标源设置${target ? ` · ${target.name}` : ''}`"
    width="520px"
    @close="emit('update:modelValue', false)"
  >
    <div class="form-stack">
      <div>
        <label class="ops-mono-tag form-label">指标源</label>
        <el-radio-group v-model="metricSource">
          <el-radio-button value="ssh">SSH 脚本</el-radio-button>
          <el-radio-button value="prometheus">Prometheus</el-radio-button>
          <el-radio-button value="mixed">混合</el-radio-button>
        </el-radio-group>
        <div class="form-tip">
          SSH：运行完整采集脚本（服务/容器/访问探测不可替代）；Prometheus：仅覆盖资源指标；混合：SSH 全量 + Prometheus 覆盖资源字段。Prometheus 需先在「设置 → 运维配置 → 采集 → 指标来源」配置全局地址。
        </div>
      </div>
      <div>
        <label class="ops-mono-tag form-label">实例标签（instance）</label>
        <input
          v-model="metricInstance"
          class="ops-input ops-mono form-input"
          placeholder="10.0.0.1:9100"
          :disabled="metricSource === 'ssh'"
        />
        <div class="form-tip">
          目标在 Prometheus 中 node_exporter 序列的 instance 标签值；选 Prometheus / 混合 时必填，填错会导致查不到序列而整轮回退 SSH。
        </div>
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
  margin-top: 8px;
  border-radius: var(--app-radius-xs);
  border: 1px solid rgba(var(--app-info-rgb), 0.3);
  background: rgba(var(--app-info-rgb), 0.06);
  padding: 8px 12px;
  font-size: 12px;
  color: var(--app-info);
  line-height: 1.7;
}

.form-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  border-top: 1px solid var(--app-line-dark);
  padding-top: 16px;
}
</style>
