<script setup lang="ts">
import { ref, computed, watch } from 'vue'
import { ElMessage } from 'element-plus'
import { ArrowLeft, Plug, Pencil } from 'lucide-vue-next'
import Modal from '../components/Modal.vue'
import type { AddDatasourceInput, Datasource, EditDatasourceInput } from '../stores/datasources'
import { DB_TYPES, DB_TYPE_PORTS, dbTypeLabel, parseDriverParams } from '../datasourceTypes'

const props = defineProps<{
    modelValue: boolean
    /** 传入时为编辑模式：凭证不回显，留空 = 保留原凭证 */
    datasource?: Datasource
}>()

const emit = defineEmits<{
    'update:modelValue': [value: boolean]
    'submit': [payload: AddDatasourceInput]
    'submit-edit': [payload: EditDatasourceInput & { id: string }]
}>()

const isEdit = computed(() => !!props.datasource)

const step = ref<'select' | 'config'>('select')
const oceanbaseMode = ref<'mysql' | 'oracle'>('mysql')
const oceanbaseRoute = ref<'odp' | 'direct'>('odp')
const oracleIdentifier = ref<'service' | 'sid'>('service')
const kingbaseSchema = ref('')
const TYPE_ICONS: Record<string, string> = {
    mysql: 'mysql',
    mariadb: 'mariadb',
    postgresql: 'postgres',
    sqlite: 'sqlite',
    mssql: 'sqlserver',
    doris: 'doris',
    oceanbase: 'oceanbase',
    dameng8: 'dm',
    kingbase: 'kingbase',
    greatdb: 'greatdb',
    oracle: 'oracle',
}

function dbTypeIcon(type: string): string {
    return `${import.meta.env.BASE_URL}icons/database/${TYPE_ICONS[type]}.svg`
}

const SSL_MODE_OPTIONS = [
    { value: 'disabled', label: 'disabled（不启用）' },
    { value: 'prefer', label: 'prefer（优先 SSL）' },
    { value: 'require', label: 'require（强制 SSL）' },
    { value: 'verify_ca', label: 'verify_ca（校验 CA）' },
    { value: 'verify_full', label: 'verify_full（校验 CA + 主机名）' },
]

const form = ref({
    name: '',
    dbType: 'mysql',
    host: '',
    port: 3306,
    database: '',
    username: '',
    authType: 'password' as 'password' | 'ssl_client_cert' | 'no_auth',
    credential: '',
    sslMode: 'disabled',
    driverParams: '',
    tags: '',
    location: '',
})

/** SQLite 为本地文件库：host 填文件路径，端口隐藏、库名随文件路径 */
const isSqlite = computed(() => form.value.dbType === 'sqlite')
const isOceanbase = computed(() => form.value.dbType === 'oceanbase')
const isOracle = computed(() => form.value.dbType === 'oracle')
const isDameng = computed(() => form.value.dbType === 'dameng8')
const isKingbase = computed(() => form.value.dbType === 'kingbase')
const isDoris = computed(() => form.value.dbType === 'doris')
const isNewType = computed(() => isDoris.value || isOceanbase.value || isDameng.value || isKingbase.value || isOracle.value)
const databaseRequired = computed(() => isNewType.value && !isDoris.value)
const databaseLabel = computed(() => isOracle.value ? (oracleIdentifier.value === 'sid' ? 'SID' : 'Service Name') : isDameng.value || (isOceanbase.value && oceanbaseMode.value === 'oracle') ? '模式（Schema）' : '库名')
/** no_auth 或 sqlite 时无需账号/凭证 */
const needAuth = computed(() => !isSqlite.value && form.value.authType !== 'no_auth')
const credentialRequired = computed(() => needAuth.value)

function onDbTypeChange() {
    form.value.port = DB_TYPE_PORTS[form.value.dbType] ?? 0
    if (isNewType.value) {
        form.value.authType = 'password'
        form.value.sslMode = 'disabled'
    }
    if (isSqlite.value) {
        form.value.authType = 'no_auth'
    } else if (form.value.authType === 'no_auth') {
        form.value.authType = 'password'
    }
}

function selectType(type: string) {
    if (form.value.dbType !== type) {
        form.value.host = ''
        form.value.database = ''
        form.value.username = ''
        form.value.credential = ''
        form.value.driverParams = ''
        oceanbaseMode.value = 'mysql'
        oceanbaseRoute.value = 'odp'
        oracleIdentifier.value = 'service'
        kingbaseSchema.value = ''
    }
    form.value.dbType = type
    onDbTypeChange()
    step.value = 'config'
}

function onOceanbaseRouteChange() {
    form.value.port = oceanbaseRoute.value === 'odp' ? 2883 : 2881
}

// 每次打开弹窗时按模式初始化表单（编辑态凭证不回显，留空 = 保留原凭证）
watch(
    () => props.modelValue,
    (open) => {
        if (!open) return
        const d = props.datasource
        step.value = d ? 'config' : 'select'
        const params = parseDriverParams(d?.driverParams ?? '')
        oceanbaseMode.value = params.oceanbaseMode === 'oracle' ? 'oracle' : 'mysql'
        oceanbaseRoute.value = params.oceanbaseRoute === 'direct' ? 'direct' : 'odp'
        oracleIdentifier.value = params.oracleIdentifier === 'sid' ? 'sid' : 'service'
        kingbaseSchema.value = typeof params.kingbaseSchema === 'string' ? params.kingbaseSchema : ''
        form.value = {
            name: d?.name ?? '',
            dbType: d?.dbType ?? 'mysql',
            host: d?.host ?? '',
            port: d?.port ?? DB_TYPE_PORTS[d?.dbType ?? 'mysql'],
            database: d?.database ?? '',
            username: d?.username ?? '',
            authType: (d?.authType as 'password' | 'ssl_client_cert' | 'no_auth') ?? 'password',
            credential: '',
            sslMode: d?.sslMode ?? 'disabled',
            driverParams: d?.driverParams ?? '',
            tags: d?.tags.join(',') ?? '',
            location: d?.location ?? '',
        }
    },
)

function onSubmit() {
    const host = form.value.host.trim()
    if (!host) {
        ElMessage.warning(isSqlite.value ? '请填写 SQLite 数据库文件路径' : '请填写连接地址')
        return
    }
    if (!form.value.name.trim()) {
        ElMessage.warning('请填写数据源名称')
        return
    }
    // 驱动参数填写时校验 JSON 合法性
    let driverParams = form.value.driverParams.trim()
    let params: Record<string, unknown> = {}
    if (driverParams) {
        try {
            const parsed: unknown = JSON.parse(driverParams)
            if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) throw new Error('object required')
            params = parsed as Record<string, unknown>
        } catch {
            ElMessage.warning('驱动参数不是合法的 JSON')
            return
        }
    }
    if (isOceanbase.value) {
        params.oceanbaseMode = oceanbaseMode.value
        params.oceanbaseRoute = oceanbaseRoute.value
    }
    if (isOracle.value) params.oracleIdentifier = oracleIdentifier.value
    if (isKingbase.value) {
        const schema = kingbaseSchema.value.trim()
        if (schema) params.kingbaseSchema = schema
        else delete params.kingbaseSchema
    }
    driverParams = Object.keys(params).length ? JSON.stringify(params) : ''
    if (!isSqlite.value && (!Number.isInteger(form.value.port) || form.value.port < 1 || form.value.port > 65535)) {
        ElMessage.warning('端口须为 1–65535 的整数')
        return
    }
    if (databaseRequired.value && !form.value.database.trim()) {
        ElMessage.warning(`请填写${databaseLabel.value}`)
        return
    }
    if (isNewType.value && !form.value.username.trim()) {
        ElMessage.warning('请填写账号')
        return
    }
    // sqlite：库名随文件路径
    const database = isSqlite.value
        ? host
        : form.value.database.trim()
    const base = {
        name: form.value.name.trim(),
        dbType: form.value.dbType,
        host,
        port: isSqlite.value ? 0 : form.value.port,
        database,
        username: form.value.username.trim(),
        authType: form.value.authType,
        sslMode: form.value.sslMode,
        driverParams,
        tags: form.value.tags.split(/[,，]/).map((t) => t.trim()).filter(Boolean),
        location: form.value.location.trim(),
    }
    const credential = form.value.credential
    if (isEdit.value) {
        // 留空 = 保留原凭证（后端 datasource_update 未传 credential 时保留）
        emit('submit-edit', {
            id: props.datasource!.id,
            ...base,
            credential: credential.trim() ? credential : undefined,
        })
        return
    }
    if (credentialRequired.value && !credential.trim()) {
        ElMessage.warning(
            form.value.authType === 'ssl_client_cert' ? '请填写客户端证书内容' : '请填写密码',
        )
        return
    }
    emit('submit', { ...base, credential })
}
</script>

<template>
  <Modal
    :open="modelValue"
    :title="isEdit ? '编辑数据源' : (step === 'select' ? '选择数据库类型' : `新增 ${dbTypeLabel(form.dbType)} 数据源`)"
    width="560px"
    @close="emit('update:modelValue', false)"
  >
    <div v-if="step === 'select'" class="type-picker">
      <button v-for="o in DB_TYPES" :key="o.value" class="type-option" @click="selectType(o.value)">
        <img class="type-icon" :src="dbTypeIcon(o.value)" alt="" aria-hidden="true" />
        <span class="type-name">{{ o.label }}</span>
      </button>
    </div>
    <div v-else class="form-stack">
      <button v-if="!isEdit" type="button" class="type-back-btn" @click="step = 'select'">
        <ArrowLeft :size="14" :stroke-width="1.75" aria-hidden="true" />
        <span>返回选择类型</span>
      </button>
      <div class="form-grid-2">
        <div>
          <label class="ops-mono-tag form-label required">数据源名称</label>
          <input v-model="form.name" class="ops-input ops-mono form-input" placeholder="prod-mysql-01" />
        </div>
        <div>
          <label class="ops-mono-tag form-label">数据库类型</label>
          <div class="ops-input ops-mono form-input type-readonly">{{ dbTypeLabel(form.dbType) }}</div>
        </div>
      </div>

      <div class="form-grid-2">
        <div>
          <label class="ops-mono-tag form-label required">{{ isSqlite ? '文件路径' : isDoris ? 'FE 地址' : '连接地址' }}</label>
          <input
            v-model="form.host"
            class="ops-input ops-mono form-input"
            :placeholder="isSqlite ? 'D:/data/app.db' : '10.20.0.1 或 db.example.com'"
          />
        </div>
        <div v-if="!isSqlite">
          <label class="ops-mono-tag form-label">{{ isDoris ? '查询端口' : '端口' }}</label>
          <input v-model.number="form.port" type="number" class="ops-input ops-mono form-input" />
        </div>
      </div>

      <div class="form-grid-2">
        <div v-if="!isSqlite">
          <label class="ops-mono-tag form-label" :class="{ required: databaseRequired }">{{ databaseLabel }}</label>
          <input
            v-model="form.database"
            class="ops-input ops-mono form-input"
            :placeholder="isDoris ? '可选，留空不指定默认库' : 'app_db'"
          />
        </div>
        <div v-if="!isSqlite">
          <label class="ops-mono-tag form-label" :class="{ required: isNewType }">账号</label>
          <input v-model="form.username" class="ops-input ops-mono form-input" :placeholder="isOceanbase ? 'user@tenant#cluster' : 'readonly_user'" />
        </div>
      </div>

      <div v-if="isOceanbase" class="form-grid-2">
        <div><label class="ops-mono-tag form-label">兼容模式</label><select v-model="oceanbaseMode" class="ops-input ops-mono form-input form-select"><option value="mysql">MySQL 模式</option><option value="oracle">Oracle 模式</option></select></div>
        <div><label class="ops-mono-tag form-label">连接方式</label><select v-model="oceanbaseRoute" class="ops-input ops-mono form-input form-select" @change="onOceanbaseRouteChange"><option value="odp">ODP（2883）</option><option value="direct">直连（2881）</option></select></div>
      </div>
      <div v-if="isOracle"><label class="ops-mono-tag form-label">连接标识方式</label><select v-model="oracleIdentifier" class="ops-input ops-mono form-input form-select"><option value="service">Service Name</option><option value="sid">SID</option></select></div>
      <div v-if="isKingbase"><label class="ops-mono-tag form-label">默认模式（选填）</label><input v-model="kingbaseSchema" class="ops-input ops-mono form-input" placeholder="留空则沿用服务端 search_path（如 public，区分大小写）" /></div>

      <div v-if="!isSqlite" class="form-grid-2">
        <div>
          <label class="ops-mono-tag form-label">认证方式</label>
          <select v-model="form.authType" class="ops-input ops-mono form-input form-select" :disabled="isNewType">
            <option value="password">密码</option>
            <option v-if="!isNewType" value="ssl_client_cert">SSL 客户端证书</option>
            <option v-if="!isNewType" value="no_auth">无认证</option>
          </select>
        </div>
        <div v-if="needAuth">
          <label class="ops-mono-tag form-label" :class="{ required: !isEdit && credentialRequired }">
            {{ form.authType === 'ssl_client_cert' ? '客户端证书' : '密码' }}
          </label>
          <input
            v-model="form.credential"
            :type="form.authType === 'ssl_client_cert' ? 'text' : 'password'"
            class="ops-input ops-mono form-input"
            :placeholder="isEdit ? '留空则保留原凭证' : (form.authType === 'ssl_client_cert' ? '客户端证书内容' : '登录密码')"
          />
        </div>
      </div>

      <div class="form-grid-2">
        <div v-if="!isSqlite && !isNewType">
          <label class="ops-mono-tag form-label">SSL 模式</label>
          <select v-model="form.sslMode" class="ops-input ops-mono form-input form-select">
            <option v-for="o in SSL_MODE_OPTIONS" :key="o.value" :value="o.value">{{ o.label }}</option>
          </select>
        </div>
        <div>
          <label class="ops-mono-tag form-label">位置</label>
          <input v-model="form.location" class="ops-input ops-mono form-input" placeholder="北京-A" />
        </div>
      </div>

      <div>
        <label class="ops-mono-tag form-label">驱动参数（JSON，选填）</label>
        <textarea
          v-model="form.driverParams"
          class="ops-input ops-mono form-input form-textarea"
          placeholder='{"charset":"utf8mb4","connectTimeout":5000}'
        />
      </div>

      <div>
        <label class="ops-mono-tag form-label">标签（逗号分隔）</label>
        <input v-model="form.tags" class="ops-input ops-mono form-input" placeholder="生产,核心库" />
      </div>

      <div class="form-tip">
        <Plug v-if="!isEdit" :size="13" class="tip-icon" />
        <Pencil v-else :size="13" class="tip-icon" />
        {{ isEdit
          ? '凭证不回显；留空 = 保留原凭证，填写 = 更换凭证。保存后连接池将自动重建。'
          : '提交后将自动进行连接测试并回写状态；凭证经 AES-256-GCM 加密存储，不回显。' }}
      </div>

      <div class="form-actions">
        <button class="ops-btn-ghost header-btn" @click="emit('update:modelValue', false)">取消</button>
        <button class="ops-btn-primary header-btn" @click="onSubmit">
          {{ isEdit ? '保存修改' : '保存并后台测试连接' }}
        </button>
      </div>
    </div>
  </Modal>
</template>

<style scoped lang="scss">
.type-picker { display: grid; grid-template-columns: repeat(2, 1fr); gap: 10px; }
.type-option { display: flex; align-items: center; gap: 12px; min-height: 60px; padding: 10px 12px; border: 1px solid var(--app-line-dark); border-radius: var(--app-radius-xs); background: var(--app-bg-muted); color: var(--app-text); cursor: pointer; text-align: left; }
.type-option:hover { border-color: var(--app-accent); }
.type-icon { flex: 0 0 34px; width: 34px; height: 34px; object-fit: contain; }
.type-name { font-size: 14px; font-weight: 500; }
.type-back-btn {
  display: inline-flex;
  align-self: flex-start;
  align-items: center;
  gap: 6px;
  min-height: 32px;
  padding: 6px 10px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
  background: var(--app-bg-muted);
  color: var(--app-text-secondary);
  font-family: inherit;
  font-size: 12px;
  line-height: 18px;
  cursor: pointer;
  transition: color 0.15s, background 0.15s, border-color 0.15s;

  &:hover {
    border-color: rgba(var(--app-accent-rgb), 0.3);
    background: rgba(var(--app-accent-rgb), 0.06);
    color: var(--app-accent);
  }

  &:focus-visible {
    outline: 2px solid var(--app-accent);
    outline-offset: 2px;
  }
}
.type-readonly { display: flex; align-items: center; }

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

.form-label {
  margin-bottom: 6px;
  display: block;
  color: var(--app-text-secondary);
}

/* 必填项标记（与手动校验保持一致：名称/地址/新增时凭证） */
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
  min-height: 64px;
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
