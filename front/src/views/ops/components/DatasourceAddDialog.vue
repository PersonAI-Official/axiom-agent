<script setup lang="ts">
import { ref, computed, watch } from 'vue'
import { ElMessage } from 'element-plus'
import { Plug, Pencil } from 'lucide-vue-next'
import Modal from '../components/Modal.vue'
import type { AddDatasourceInput, Datasource, EditDatasourceInput } from '../stores/datasources'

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

/** 各数据库类型的默认端口与展示名（与后端适配器注册表一致） */
const DB_TYPE_OPTIONS: { value: string; label: string; port: number }[] = [
    { value: 'mysql', label: 'MySQL', port: 3306 },
    { value: 'mariadb', label: 'MariaDB', port: 3306 },
    { value: 'postgresql', label: 'PostgreSQL', port: 5432 },
    { value: 'sqlite', label: 'SQLite', port: 0 },
    { value: 'mssql', label: 'SQL Server', port: 1433 },
    { value: 'redis', label: 'Redis', port: 6379 },
]

const SSL_MODE_OPTIONS = [
    { value: 'disabled', label: 'disabled（不启用）' },
    { value: 'prefer', label: 'prefer（优先 SSL）' },
    { value: 'require', label: 'require（强制 SSL）' },
    { value: 'verify_ca', label: 'verify_ca（校验 CA）' },
    { value: 'verify_full', label: 'verify_full（校验 CA + 主机名）' },
]

const ENV_OPTIONS = [
    { value: 'prod', label: '生产' },
    { value: 'test', label: '测试' },
    { value: 'dev', label: '开发' },
    { value: 'unknown', label: '未知' },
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
    env: 'unknown',
})

/** SQLite 为本地文件库：host 填文件路径，端口隐藏、库名随文件路径 */
const isSqlite = computed(() => form.value.dbType === 'sqlite')
/** Redis 无库名语义，database 填 db 序号（0-15） */
const isRedis = computed(() => form.value.dbType === 'redis')
/** no_auth 或 sqlite 时无需账号/凭证 */
const needAuth = computed(() => !isSqlite.value && form.value.authType !== 'no_auth')

function onDbTypeChange() {
    const opt = DB_TYPE_OPTIONS.find((o) => o.value === form.value.dbType)
    if (opt) form.value.port = opt.port
    if (isSqlite.value) {
        form.value.authType = 'no_auth'
    } else if (form.value.authType === 'no_auth' && !isRedis.value) {
        form.value.authType = 'password'
    }
}

// 每次打开弹窗时按模式初始化表单（编辑态凭证不回显，留空 = 保留原凭证）
watch(
    () => props.modelValue,
    (open) => {
        if (!open) return
        const d = props.datasource
        form.value = {
            name: d?.name ?? '',
            dbType: d?.dbType ?? 'mysql',
            host: d?.host ?? '',
            port: d?.port ?? 3306,
            database: d?.database ?? '',
            username: d?.username ?? '',
            authType: (d?.authType as 'password' | 'ssl_client_cert' | 'no_auth') ?? 'password',
            credential: '',
            sslMode: d?.sslMode ?? 'disabled',
            driverParams: d?.driverParams ?? '',
            tags: d?.tags.join(',') ?? '',
            location: d?.location ?? '',
            env: d?.env ?? 'unknown',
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
    const driverParams = form.value.driverParams.trim()
    if (driverParams) {
        try {
            JSON.parse(driverParams)
        } catch {
            ElMessage.warning('驱动参数不是合法的 JSON')
            return
        }
    }
    // sqlite：库名随文件路径；redis：库名默认为 db 序号 0
    const database = isSqlite.value
        ? host
        : form.value.database.trim() || (isRedis.value ? '0' : '')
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
        env: form.value.env,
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
    if (needAuth.value && !credential.trim()) {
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
    :title="isEdit ? '编辑数据源' : '新增数据源'"
    width="560px"
    @close="emit('update:modelValue', false)"
  >
    <div class="form-stack">
      <div class="form-grid-2">
        <div>
          <label class="ops-mono-tag form-label">数据源名称</label>
          <input v-model="form.name" class="ops-input ops-mono form-input" placeholder="prod-mysql-01" />
        </div>
        <div>
          <label class="ops-mono-tag form-label">数据库类型</label>
          <select
            v-model="form.dbType"
            class="ops-input ops-mono form-input form-select"
            :disabled="isEdit"
            @change="onDbTypeChange"
          >
            <option v-for="o in DB_TYPE_OPTIONS" :key="o.value" :value="o.value">{{ o.label }}</option>
          </select>
        </div>
      </div>

      <div class="form-grid-2">
        <div>
          <label class="ops-mono-tag form-label">{{ isSqlite ? '文件路径' : '连接地址' }}</label>
          <input
            v-model="form.host"
            class="ops-input ops-mono form-input"
            :placeholder="isSqlite ? 'D:/data/app.db' : '10.20.0.1 或 db.example.com'"
          />
        </div>
        <div v-if="!isSqlite">
          <label class="ops-mono-tag form-label">端口</label>
          <input v-model.number="form.port" type="number" class="ops-input ops-mono form-input" />
        </div>
      </div>

      <div class="form-grid-2">
        <div v-if="!isSqlite">
          <label class="ops-mono-tag form-label">{{ isRedis ? 'DB 序号（0-15）' : '库名' }}</label>
          <input
            v-model="form.database"
            class="ops-input ops-mono form-input"
            :placeholder="isRedis ? '0' : 'app_db'"
          />
        </div>
        <div v-if="!isSqlite">
          <label class="ops-mono-tag form-label">账号</label>
          <input v-model="form.username" class="ops-input ops-mono form-input" placeholder="readonly_user" />
        </div>
        <div>
          <label class="ops-mono-tag form-label">环境</label>
          <select v-model="form.env" class="ops-input ops-mono form-input form-select">
            <option v-for="o in ENV_OPTIONS" :key="o.value" :value="o.value">{{ o.label }}</option>
          </select>
        </div>
      </div>

      <div v-if="!isSqlite" class="form-grid-2">
        <div>
          <label class="ops-mono-tag form-label">认证方式</label>
          <select v-model="form.authType" class="ops-input ops-mono form-input form-select">
            <option value="password">密码</option>
            <option value="ssl_client_cert">SSL 客户端证书</option>
            <option value="no_auth">无认证</option>
          </select>
        </div>
        <div v-if="needAuth">
          <label class="ops-mono-tag form-label">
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
        <div v-if="!isSqlite && !isRedis">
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
          {{ isEdit ? '保存修改' : '连接测试并保存' }}
        </button>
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

.form-label {
  margin-bottom: 6px;
  display: block;
  color: var(--app-text-secondary);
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
