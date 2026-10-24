<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import Modal from './Modal.vue'
import resourceApi, {
    type ResourceDataPlane,
    type ResourceListItem,
    type ResourceProfile,
} from '@/api/moudels/resource'
import opsApi, { type OpsServer } from '@/api/moudels/ops'

/**
 * 新增 / 编辑中间件与应用
 *
 * 表单只暴露各类型真正需要的字段：
 * - 协议采集类型才有凭证（Redis ACL / RabbitMQ 账号 / ES 账号）
 * - 探测与查询口径不采集凭证，字段直接隐藏，避免用户填了却没用
 */
const props = defineProps<{
    open: boolean
    profiles: ResourceProfile[]
    editing: ResourceListItem | null
    /** 可选归属应用（kind=app 的清单） */
    apps: ResourceListItem[]
}>()

const emit = defineEmits<{ close: []; saved: [] }>()

const typeCode = ref('redis')
const name = ref('')
const serverId = ref('')
const appId = ref('')
const dataPlane = ref<ResourceDataPlane>('collect')
const address = ref('')
const credential = ref('')
const clearCredential = ref(false)
const installType = ref<'direct' | 'docker' | 'podman'>('direct')
const probeUrl = ref('')
const paramsJson = ref('{}')
const tags = ref('')
const groupName = ref('')
const enabled = ref(true)

const servers = ref<OpsServer[]>([])
const saving = ref(false)
const errorText = ref('')
const testResult = ref('')

const profile = computed(() => props.profiles.find((p) => p.typeCode === typeCode.value) ?? null)
const isApp = computed(() => profile.value?.kind === 'app')
const needsCredential = computed(() => Boolean(profile.value?.requiresCredential))
const credentialHint = computed(() => {
    if (props.editing) return '留空表示不修改已保存的凭证'
    return needsCredential.value ? '连接凭证（加密存储，不回传前端）' : '该类型通常无需凭证，可留空'
})

function reset() {
    const editing = props.editing
    typeCode.value = editing?.typeCode ?? props.profiles[0]?.typeCode ?? 'redis'
    name.value = editing?.name ?? ''
    serverId.value = editing?.serverId ?? ''
    appId.value = editing?.appId ?? ''
    dataPlane.value = (editing?.dataPlane as ResourceDataPlane) ?? 'collect'
    address.value = editing?.address ?? ''
    credential.value = ''
    clearCredential.value = false
    installType.value = (editing?.installType as 'direct' | 'docker' | 'podman') ?? 'direct'
    probeUrl.value = ''
    paramsJson.value = '{}'
    tags.value = editing?.tags ?? ''
    groupName.value = editing?.groupName ?? ''
    enabled.value = editing?.enabled ?? true
    errorText.value = ''
    testResult.value = ''
}

watch(
    () => [props.open, props.editing?.id],
    async () => {
        if (!props.open) return
        reset()
        if (!servers.value.length) {
            try {
                servers.value = await opsApi.serverList()
            } catch {
                servers.value = []
            }
        }
    },
    { immediate: true }
)

/** 切换类型时同步默认采集口径与端口提示 */
watch(typeCode, () => {
    const p = profile.value
    if (!p) return
    dataPlane.value = p.dataPlane
    if (!props.editing && !address.value) {
        const host = servers.value.find((s) => s.id === serverId.value)?.host
        if (host && p.kind !== 'app') address.value = `${host}:${p.defaultPort}`
    }
})

watch(serverId, () => {
    const p = profile.value
    const host = servers.value.find((s) => s.id === serverId.value)?.host
    if (!props.editing && p && host && p.kind !== 'app' && !address.value) {
        address.value = `${host}:${p.defaultPort}`
    }
})

async function submit() {
    if (!name.value.trim()) {
        errorText.value = '资源名称不能为空'
        return
    }
    if (isApp.value ? false : !address.value.trim()) {
        errorText.value = '连接地址不能为空'
        return
    }
    saving.value = true
    errorText.value = ''
    try {
        const payload = {
            id: props.editing?.id,
            typeCode: typeCode.value,
            name: name.value.trim(),
            serverId: isApp.value ? '' : serverId.value,
            appId: isApp.value ? '' : appId.value,
            dataPlane: dataPlane.value,
            address: isApp.value ? '' : address.value.trim(),
            credential: credential.value.trim() || undefined,
            clearCredential: clearCredential.value || undefined,
            installType: installType.value,
            probeUrl: probeUrl.value.trim() || undefined,
            paramsJson: paramsJson.value.trim() || '{}',
            tags: tags.value,
            groupName: groupName.value,
            enabled: enabled.value,
        }
        if (props.editing) await resourceApi.update(payload)
        else await resourceApi.create(payload)
        emit('saved')
        emit('close')
    } catch (e) {
        errorText.value = String((e as Error)?.message ?? e)
    } finally {
        saving.value = false
    }
}

async function testNow() {
    if (!props.editing) {
        testResult.value = '请先保存，再测试连接'
        return
    }
    testResult.value = '检测中…'
    try {
        const result = await resourceApi.test(props.editing.id)
        testResult.value = result.ok
            ? `成功：${result.samples.map((s) => `${s.label} ${s.value}${s.unit}`).join(' · ')}`
            : `失败：${result.statusText}`
    } catch (e) {
        testResult.value = `失败：${String((e as Error)?.message ?? e)}`
    }
}

const kindGroups = computed(() => {
    const groups: Array<{ label: string; items: ResourceProfile[] }> = [
        { label: '中间件', items: props.profiles.filter((p) => p.kind === 'middleware') },
        { label: '应用', items: props.profiles.filter((p) => p.kind === 'app') },
    ]
    return groups.filter((g) => g.items.length)
})
</script>

<template>
  <Modal :open="open" :title="editing ? `编辑：${editing.name}` : '新增资源'" width="640px" @close="emit('close')">
    <div class="form">
      <div class="row">
        <label class="field">
          <span class="ops-mono-tag">类型</span>
          <el-select v-model="typeCode" size="small" placeholder="选择类型" :disabled="Boolean(editing)">
            <el-option-group v-for="group in kindGroups" :key="group.label" :label="group.label">
              <el-option v-for="item in group.items" :key="item.typeCode" :label="item.label" :value="item.typeCode" />
            </el-option-group>
          </el-select>
        </label>
        <label class="field">
          <span class="ops-mono-tag">名称</span>
          <input v-model="name" class="ops-input" placeholder="如 prod-redis-01" />
        </label>
      </div>

      <div class="row">
        <label class="field">
          <span class="ops-mono-tag">承载主机</span>
          <el-select v-model="serverId" size="small" clearable placeholder="选择主机（用于 SSH 只读补充采集）" :disabled="isApp">
            <el-option v-for="server in servers" :key="server.id" :label="`${server.name}（${server.host}）`" :value="server.id" />
          </el-select>
        </label>
        <label v-if="!isApp" class="field">
          <span class="ops-mono-tag">归属应用</span>
          <el-select v-model="appId" size="small" clearable placeholder="可选：该实例属于哪个业务应用">
            <el-option v-for="app in apps" :key="app.id" :label="app.name" :value="app.id" />
          </el-select>
        </label>
      </div>

      <div v-if="!isApp" class="row">
        <label class="field field--wide">
          <span class="ops-mono-tag">连接地址</span>
          <input v-model="address" class="ops-input" :placeholder="profile?.addressHint ?? 'host:port'" />
        </label>
        <label class="field">
          <span class="ops-mono-tag">采集口径</span>
          <el-select v-model="dataPlane" size="small">
            <el-option label="协议采集" value="collect" />
            <el-option label="仅探活" value="probe" />
            <el-option label="外部查询" value="query" />
          </el-select>
        </label>
      </div>

      <div v-if="!isApp" class="row">
        <label class="field">
          <span class="ops-mono-tag">部署方式</span>
          <el-select v-model="installType" size="small">
            <el-option label="直接部署" value="direct" />
            <el-option label="Docker" value="docker" />
            <el-option label="Podman" value="podman" />
          </el-select>
        </label>
        <label class="field field--wide">
          <span class="ops-mono-tag">凭证</span>
          <input v-model="credential" class="ops-input" type="password" :placeholder="credentialHint" />
        </label>
      </div>

      <div v-if="editing && !isApp && needsCredential" class="row">
        <label class="checkbox ops-mono-tag">
          <input v-model="clearCredential" type="checkbox" />
          <span>清空已保存的凭证</span>
        </label>
      </div>

      <div v-if="!isApp" class="row">
        <label class="field field--wide">
          <span class="ops-mono-tag">额外参数（JSON）</span>
          <input v-model="paramsJson" class="ops-input" :placeholder="profile?.paramsHint ?? '{}'" />
        </label>
        <label class="field">
          <span class="ops-mono-tag">探活路径</span>
          <input v-model="probeUrl" class="ops-input" :placeholder="profile?.probePath ?? '可选'" />
        </label>
      </div>

      <div class="row">
        <label class="field">
          <span class="ops-mono-tag">分组</span>
          <input v-model="groupName" class="ops-input" placeholder="可选，用于列表分组" />
        </label>
        <label class="field field--wide">
          <span class="ops-mono-tag">标签</span>
          <input v-model="tags" class="ops-input" placeholder="逗号分隔，如 核心,支付链路" />
        </label>
      </div>

      <div class="row">
        <label class="checkbox ops-mono-tag">
          <input v-model="enabled" type="checkbox" />
          <span>启用采集与告警</span>
        </label>
        <div class="spacer" />
        <button class="ops-btn-ghost" :disabled="!editing" @click="testNow">测试连接</button>
      </div>

      <div v-if="profile" class="hint ops-mono-tag">
        {{ profile.label }}：{{ profile.dataPlaneLabel }}口径 · 默认端口 {{ profile.defaultPort }}
        <template v-if="profile.paramsHint"> · {{ profile.paramsHint }}</template>
      </div>
      <div v-if="testResult" class="hint ops-mono-tag">{{ testResult }}</div>
      <div v-if="errorText" class="hint err ops-mono-tag">{{ errorText }}</div>

      <div class="footer">
        <button class="ops-btn-ghost" @click="emit('close')">取消</button>
        <button class="ops-btn-primary" :disabled="saving" @click="submit">
          {{ saving ? '保存中…' : '保存' }}
        </button>
      </div>
    </div>
  </Modal>
</template>

<style scoped lang="scss">
.form {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.row {
  display: flex;
  align-items: flex-end;
  gap: 10px;
}

.field {
  display: flex;
  flex-direction: column;
  gap: 4px;
  min-width: 180px;
  flex: 1;
  &--wide { flex: 1.6; }
  :deep(.el-select) { width: 100%; }
}

.checkbox {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 11px;
  color: var(--app-text-secondary);
}

.spacer { flex: 1; }

.hint {
  font-size: 11px;
  color: var(--app-text-tertiary);
  &.err { color: var(--app-danger); }
}

.footer {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  padding-top: 6px;
}
</style>