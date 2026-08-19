<script setup lang="ts">
import { ref, computed, watch } from 'vue'
import { ElMessage } from 'element-plus'
import { Plug, Pencil } from 'lucide-vue-next'
import Modal from '../components/Modal.vue'
import type { AddServerInput, EditServerInput } from '../stores/servers'
import type { Server } from '../types'

const props = defineProps<{
    modelValue: boolean
    /** 传入时为编辑模式：凭证（密码/私钥）不可修改 */
    server?: Server
}>()

const emit = defineEmits<{
    'update:modelValue': [value: boolean]
    'submit': [payload: AddServerInput]
    'submit-edit': [payload: EditServerInput & { id: string }]
}>()

const isEdit = computed(() => !!props.server)

const form = ref({
    name: '',
    host: '',
    ip: '',
    port: 22,
    username: 'ops',
    authType: 'password' as 'password' | 'privateKey',
    password: '',
    privateKey: '',
    tags: '生产',
    location: '北京-A',
})

// 每次打开弹窗时按模式初始化表单
watch(
    () => props.modelValue,
    (open) => {
        if (!open) return
        const s = props.server
        form.value = {
            name: s?.name ?? '',
            host: s?.host ?? '',
            ip: s?.host ?? '',
            port: s?.port ?? 22,
            username: s?.username ?? 'ops',
            authType: 'password',
            password: '',
            privateKey: '',
            tags: s?.tags.join(',') ?? '生产',
            location: s?.location ?? '北京-A',
        }
    },
)

function onSubmit() {
    const base = {
        name: form.value.name.trim(),
        host: form.value.host || form.value.ip,
        port: form.value.port,
        username: form.value.username,
        tags: form.value.tags.split(/[,，]/).map((t) => t.trim()).filter(Boolean),
        location: form.value.location,
    }
    if (isEdit.value) {
        emit('submit-edit', { id: props.server!.id, ...base })
        return
    }
    const credential = form.value.authType === 'password' ? form.value.password : form.value.privateKey
    if (!credential.trim()) {
        ElMessage.warning(form.value.authType === 'password' ? '请填写 SSH 登录密码' : '请填写私钥内容')
        return
    }
    emit('submit', {
        ...base,
        authType: form.value.authType,
        credential,
    })
}
</script>

<template>
  <Modal
    :open="modelValue"
    :title="isEdit ? '编辑服务器' : '新增服务器'"
    width="520px"
    @close="emit('update:modelValue', false)"
  >
    <div class="form-stack">
      <div class="form-grid-2">
        <div>
          <label class="ops-mono-tag form-label">主机名（选填）</label>
          <input v-model="form.name" class="ops-input ops-mono form-input" placeholder="留空则自动探测" />
        </div>
        <div>
          <label class="ops-mono-tag form-label required">IP 地址</label>
          <input v-model="form.ip" class="ops-input ops-mono form-input" placeholder="10.20.0.1" />
        </div>
      </div>
      <div class="form-grid-3">
        <div>
          <label class="ops-mono-tag form-label">端口</label>
          <input v-model.number="form.port" type="number" class="ops-input ops-mono form-input" />
        </div>
        <div>
          <label class="ops-mono-tag form-label required">用户</label>
          <input v-model="form.username" class="ops-input ops-mono form-input" />
        </div>
        <div>
          <label class="ops-mono-tag form-label">位置</label>
          <input v-model="form.location" class="ops-input ops-mono form-input" />
        </div>
      </div>
      <template v-if="!isEdit">
        <div class="form-grid-2">
          <div>
            <label class="ops-mono-tag form-label">认证方式</label>
            <select v-model="form.authType" class="ops-input ops-mono form-input form-select">
              <option value="password">密码</option>
              <option value="privateKey">私钥</option>
            </select>
          </div>
          <div v-if="form.authType === 'password'">
            <label class="ops-mono-tag form-label required">密码</label>
            <input
              v-model="form.password"
              type="password"
              class="ops-input ops-mono form-input"
              placeholder="SSH 登录密码"
            />
          </div>
        </div>
        <div v-if="form.authType === 'privateKey'">
          <label class="ops-mono-tag form-label required">私钥内容</label>
          <textarea
            v-model="form.privateKey"
            class="ops-input ops-mono form-input form-textarea"
            placeholder="-----BEGIN OPENSSH PRIVATE KEY-----"
          />
        </div>
      </template>
      <div>
        <label class="ops-mono-tag form-label">标签（逗号分隔）</label>
        <input v-model="form.tags" class="ops-input ops-mono form-input" placeholder="生产,web,nginx" />
      </div>
      <div class="form-tip">
        <Plug v-if="!isEdit" :size="13" class="tip-icon" />
        <Pencil v-else :size="13" class="tip-icon" />
        {{ isEdit
          ? '密码/私钥不可在此修改，仍使用原凭证；保存后连接会话将自动重建。'
          : '提交后将自动进行 SSH 连接测试并识别操作系统；主机名留空时自动通过命令探测回填。密码/私钥仅存密钥表，不回显。' }}
      </div>
      <div class="form-actions">
        <button class="ops-btn-ghost header-btn" @click="emit('update:modelValue', false)">取消</button>
        <button class="ops-btn-primary header-btn" @click="onSubmit">{{ isEdit ? '保存修改' : '连接测试并保存' }}</button>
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

.form-grid-2 {
  display: grid;
  grid-template-columns: repeat(2, 1fr);
  gap: 12px;
}

.form-grid-3 {
  display: grid;
  grid-template-columns: repeat(3, 1fr);
  gap: 12px;
}

.form-label {
  margin-bottom: 6px;
  display: block;
  color: var(--app-text-secondary);
}

/* 必填项标记（与手动校验保持一致：IP/用户/新增时凭证） */
.form-label.required::after {
  content: ' *';
  color: var(--app-danger);
}

.form-input {
  font-size: 14px;
}

.form-select {
  width: 100%;
  appearance: none;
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
