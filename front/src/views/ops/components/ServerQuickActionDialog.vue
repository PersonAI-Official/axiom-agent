<script setup lang="ts">
import { ref } from 'vue'
import { ElMessage } from 'element-plus'
import { Zap } from 'lucide-vue-next'
import Modal from '../components/Modal.vue'

defineProps<{
    modelValue: boolean
}>()

const emit = defineEmits<{
    'update:modelValue': [value: boolean]
    'save': [payload: { name: string; command: string }]
}>()

const quickActionForm = ref({ name: '', command: '' })

function onSave() {
    const name = quickActionForm.value.name.trim()
    const command = quickActionForm.value.command.trim()
    if (!name) {
        ElMessage.warning('请填写操作名称')
        return
    }
    if (!command) {
        ElMessage.warning('请填写命令模板')
        return
    }
    emit('save', { name, command })
}

function reset() {
    quickActionForm.value = { name: '', command: '' }
}

defineExpose({ reset })
</script>

<template>
  <Modal :open="modelValue" title="新增快捷操作" width="480px" @close="emit('update:modelValue', false)">
    <div class="form-stack">
      <div>
        <label class="ops-mono-tag form-label">操作名称</label>
        <input v-model="quickActionForm.name" class="ops-input ops-mono form-input" placeholder="例如：查看磁盘占用" />
      </div>
      <div>
        <label class="ops-mono-tag form-label">命令模板</label>
        <textarea
          v-model="quickActionForm.command"
          class="ops-input ops-mono form-input form-textarea"
          placeholder="df -h /  支持 ${host} ${server_id} ${server_name} 变量"
        />
      </div>
      <div class="form-tip">
        <Zap :size="13" class="tip-icon" />
        命令支持变量替换：${host}、${server_id}、${server_name}。自定义操作可随时编辑/删除。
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
}

.form-textarea {
  width: 100%;
  min-height: 96px;
  padding: 8px 12px;
  resize: vertical;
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
