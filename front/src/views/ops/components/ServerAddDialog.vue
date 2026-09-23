<script setup lang="ts">
import { ref, computed, watch } from 'vue'
import { ElMessage } from 'element-plus'
import { Plug, Pencil } from 'lucide-vue-next'
import Modal from '../components/Modal.vue'
import apiList from '@/api/apiList'
import type pluginClientApi from '@/api/moudels/pluginClient'
import type { PluginClientInfo, PluginClientPackage } from '@/api/moudels/pluginClient'
import { openExternalUrl } from '@/utils/tauri'
import type { AddServerInput, EditServerInput } from '../stores/servers'
import type { Server } from '../types'

type FormAuthType = 'password' | 'privateKey' | 'plugin'

const $api = apiList as { pluginClient: typeof pluginClientApi }

const props = defineProps<{
    modelValue: boolean
    /** 传入时为编辑模式：凭证未变更时沿用原凭证 */
    server?: Server
}>()

const emit = defineEmits<{
    'update:modelValue': [value: boolean]
    'submit': [payload: AddServerInput]
    'submit-edit': [payload: EditServerInput & { id: string }]
}>()

const isEdit = computed(() => !!props.server)
const isPlugin = computed(() => form.value.authType === 'plugin')

const form = ref({
    name: '',
    host: '',
    ip: '',
    port: 22,
    username: 'ops',
    authType: 'password' as FormAuthType,
    password: '',
    privateKey: '',
    authCode: '',
    tags: '生产',
    location: '北京-A',
})

/** 编辑模式下服务器原认证方式（新增模式恒为当前选择；后端值为 password / private_key / plugin） */
const originalAuthType = computed<FormAuthType>(() => {
    if (!props.server) return form.value.authType
    const t = props.server.authType
    if (t === 'private_key') return 'privateKey'
    if (t === 'plugin') return 'plugin'
    return 'password'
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
            authType: originalAuthType.value,
            password: '',
            privateKey: '',
            authCode: '',
            tags: s?.tags.join(',') ?? '生产',
            location: s?.location ?? '北京-A',
        }
        // 打开时若已是插件模式，主动刷新一次下载区（authType 未变化时上面的 watch 不会触发）
        if (isPlugin.value) refreshPluginClient()
    },
)

// 认证方式联动：切到 plugin 默认端口 50051（回 SSH 时 22），并刷新下载区
watch(
    () => form.value.authType,
    (t) => {
        if (t === 'plugin') {
            if (form.value.port === 22) form.value.port = 50051
            refreshPluginClient()
        } else {
            if (form.value.port === 50051) form.value.port = 22
            pluginInfo.value = null
        }
    },
)

// ─── 插件客户端版本检查 / 下载 ─────────────────────────────────

const pluginInfo = ref<PluginClientInfo | null>(null)
const downloadingOs = ref<number | null>(null)

/**
 * 查询插件客户端版本文件：有版本 + 有安装包（Linux/Windows）才展示下载区；
 * 未登录 / 404 / 网络异常等一律视为不可下载，且不弹错误
 */
async function refreshPluginClient() {
    try {
        pluginInfo.value = await $api.pluginClient.check()
    } catch {
        pluginInfo.value = null
    }
}

/** 仅当「服务端可查到版本且存在安装包」才渲染下载区（有版本文件可查 + 有包的最简语义） */
const pluginDownloadVisible = computed(
    () =>
        isPlugin.value &&
        !!pluginInfo.value &&
        pluginInfo.value.available &&
        pluginInfo.value.packages.length > 0,
)

/** 按 Linux / Windows 平台族分组展示（族内保持服务端返回顺序；无包的族不渲染） */
const pluginPackageGroups = computed(() => {
    const groups: { family: string; packages: PluginClientPackage[] }[] = []
    for (const family of ['Linux', 'Windows'] as const) {
        const packages = (pluginInfo.value?.packages ?? []).filter((p) =>
            p.osName.toLowerCase().startsWith(family.toLowerCase()),
        )
        if (packages.length > 0) groups.push({ family, packages })
    }
    return groups
})

/** 点击下载：实时获取签名地址（临时地址不缓存）后交给系统浏览器打开 */
async function downloadPackage(p: PluginClientPackage) {
    if (downloadingOs.value !== null) return
    downloadingOs.value = p.osType
    try {
        const url = await $api.pluginClient.downloadUrl({
            params: { versionId: pluginInfo.value!.versionId, osType: p.osType },
        })
        await openExternalUrl(url)
    } catch {
        /* 获取/打开失败：invokeCommand 已统一弹错，这里不再叠加 */
    } finally {
        downloadingOs.value = null
    }
}

// ─── 校验与提交 ─────────────────────────────────

/** 按钮/提示按认证方式动态文案：plugin 用通用「连接测试」，SSH 场景保留「SSH 连接测试」 */
const testTip = computed(() => {
    if (isEdit.value) {
        return '认证方式可切换并重新填写凭证；不切换时沿用原凭证。保存后连接会话将自动重建。'
    }
    return isPlugin.value
        ? '提交后将自动进行客户端插件连接测试；授权码仅存密钥表，不回显。'
        : '提交后将自动进行 SSH 连接测试并识别操作系统；主机名留空时自动通过命令探测回填。密码/私钥仅存密钥表，不回显。'
})

/** 取当前认证方式对应的凭证值（password → 密码；privateKey → 私钥；plugin → 授权码） */
function currentCredential(): string {
    if (form.value.authType === 'password') return form.value.password
    if (form.value.authType === 'privateKey') return form.value.privateKey
    return form.value.authCode
}

function onSubmit() {
    if (!form.value.port || form.value.port < 1 || form.value.port > 65535) {
        ElMessage.warning('请填写有效端口（1-65535）')
        return
    }
    // plugin 模式不展示用户名输入（gRPC 插件连接不依赖用户名），统一提交 '-'（后端按字符串存储）
    const username = isPlugin.value ? '-' : form.value.username
    const base = {
        name: form.value.name.trim(),
        host: form.value.host || form.value.ip,
        port: form.value.port,
        username,
        tags: form.value.tags.split(/[,，]/).map((t) => t.trim()).filter(Boolean),
        location: form.value.location,
    }
    if (!isPlugin.value && !username.trim()) {
        ElMessage.warning('请填写用户名')
        return
    }
    const credential = currentCredential()
    if (isEdit.value) {
        // 编辑：切换认证方式时必须填写新凭证；不切换时留空沿用原凭证（后端部分更新）
        if (form.value.authType !== originalAuthType.value && !credential.trim()) {
            ElMessage.warning(isPlugin.value ? '请填写授权码' : '切换认证方式时请填写对应凭证')
            return
        }
        emit('submit-edit', {
            id: props.server!.id,
            ...base,
            authType: form.value.authType,
            ...(credential.trim() ? { credential: credential.trim() } : {}),
        })
        return
    }
    if (!credential.trim()) {
        ElMessage.warning(isPlugin.value ? '请填写授权码' : '请填写 SSH 登录密码')
        return
    }
    emit('submit', {
        ...base,
        authType: form.value.authType,
        credential: credential.trim(),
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
      <div :class="isPlugin ? 'form-grid-2' : 'form-grid-3'">
        <div>
          <label class="ops-mono-tag form-label required">端口</label>
          <input v-model.number="form.port" type="number" class="ops-input ops-mono form-input" :placeholder="isPlugin ? '50051' : '22'" />
        </div>
        <div v-if="!isPlugin">
          <label class="ops-mono-tag form-label required">用户</label>
          <input v-model="form.username" class="ops-input ops-mono form-input" />
        </div>
        <div>
          <label class="ops-mono-tag form-label">位置</label>
          <input v-model="form.location" class="ops-input ops-mono form-input" />
        </div>
      </div>
      <div class="form-grid-2">
        <div>
          <label class="ops-mono-tag form-label">认证方式</label>
          <select v-model="form.authType" class="ops-input ops-mono form-input form-select">
            <option value="password">密码</option>
            <option value="privateKey">私钥</option>
            <option value="plugin">客户端插件</option>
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
      <div v-if="form.authType === 'plugin'">
        <label class="ops-mono-tag form-label required">授权码</label>
        <input
          v-model="form.authCode"
          type="password"
          class="ops-input ops-mono form-input"
          placeholder="在堡垒机客户端执行 axiom-agent-plugin reset-auth 获取"
        />
      </div>
      <!-- 插件模式：客户端安装包下载（仅有版本文件可查且存在安装包时才显示；异常/版本缺失一律隐藏） -->
      <div v-if="pluginDownloadVisible" class="plugin-download">
        <span class="ops-mono-tag">插件客户端 v{{ pluginInfo?.version }} 可下载</span>
        <div v-for="g in pluginPackageGroups" :key="g.family" class="plugin-download-group">
          <span class="plugin-download-family">{{ g.family }} 客户端</span>
          <div class="plugin-download-actions">
            <button
              v-for="p in g.packages"
              :key="p.osType"
              class="ops-btn-ghost download-btn"
              :disabled="downloadingOs !== null"
              @click="downloadPackage(p)"
            >
              {{ downloadingOs === p.osType ? '下载中…' : `下载 ${p.osName.replace(/^(Linux|Windows)\s*/i, '')}` }}
            </button>
          </div>
        </div>
      </div>
      <div>
        <label class="ops-mono-tag form-label">标签（逗号分隔）</label>
        <input v-model="form.tags" class="ops-input ops-mono form-input" placeholder="生产,web,nginx" />
      </div>
      <div class="form-tip">
        <Plug v-if="!isEdit" :size="13" class="tip-icon" />
        <Pencil v-else :size="13" class="tip-icon" />
        {{ testTip }}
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

.plugin-download {
  display: flex;
  flex-direction: column;
  gap: 8px;
  border-radius: var(--app-radius-xs);
  border: 1px solid rgba(var(--app-accent-rgb), 0.3);
  background: rgba(var(--app-accent-rgb), 0.06);
  padding: 10px 12px;
}

.plugin-download-group {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}

.plugin-download-family {
  font-size: 12px;
  color: var(--app-text-secondary);
}

.plugin-download-actions {
  display: flex;
  gap: 8px;
  flex-wrap: wrap;
}

.download-btn {
  height: 28px;
  padding: 0 10px;
  font-size: 12px;

  &:disabled {
    opacity: 0.5;
    cursor: not-allowed;
  }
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

/* 必填项标记（与手动校验保持一致：IP/端口/用户(SSH)/新增时凭证） */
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
