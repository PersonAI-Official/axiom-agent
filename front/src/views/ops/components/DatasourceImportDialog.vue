<script setup lang="ts">
import { ref, computed, watch } from 'vue'
import { ElMessage } from 'element-plus'
import { UploadCloud, Download, FileJson, CheckCircle2, XCircle } from 'lucide-vue-next'
import Modal from '../components/Modal.vue'
import { downloadTextFile } from '@/utils/download'
import type { AddDatasourceInput } from '../stores/datasources'

const props = defineProps<{
    modelValue: boolean
}>()

const emit = defineEmits<{
    'update:modelValue': [value: boolean]
    'import': [items: AddDatasourceInput[]]
}>()

type AuthType = 'password' | 'ssl_client_cert' | 'no_auth'

interface ImportRow {
    name: string
    dbType: string
    host: string
    port: number
    database: string
    username: string
    authType: AuthType
    credential: string
    sslMode: string
    driverParams: string
    tags: string[]
    location: string
    error?: string
}

/** 各数据库类型的默认端口（与后端适配器注册表一致） */
const DB_TYPE_PORTS: Record<string, number> = {
    mysql: 3306,
    mariadb: 3306,
    postgresql: 5432,
    sqlite: 0,
    mssql: 1433,
    redis: 6379,
}

const DB_TYPE_LABELS: Record<string, string> = {
    mysql: 'MySQL',
    mariadb: 'MariaDB',
    postgresql: 'PostgreSQL',
    sqlite: 'SQLite',
    mssql: 'SQL Server',
    redis: 'Redis',
}

const fileName = ref('')
const rows = ref<ImportRow[]>([])
const fileInput = ref<HTMLInputElement | null>(null)
const importing = ref(false)

const validRows = computed(() => rows.value.filter((r) => !r.error))
const invalidCount = computed(() => rows.value.filter((r) => r.error).length)

/** 依据当前可编辑字段实时校验（补全凭证后自动转为有效） */
function validateRow(r: ImportRow): string | undefined {
    if (!r.name) return '缺少 name'
    if (!r.host) return r.dbType === 'sqlite' ? '缺少文件路径' : '缺少 host'
    // sqlite 无认证语义；no_auth 无需凭证
    if (r.dbType !== 'sqlite' && r.authType !== 'no_auth' && !r.credential.trim()) {
        return r.authType === 'ssl_client_cert' ? '缺少客户端证书' : '缺少 password'
    }
    return undefined
}

// 每次打开时清空上次状态
watch(
    () => props.modelValue,
    (open) => {
        if (open) reset()
    },
)

// 凭证/认证方式可编辑，深度监听以实时更新校验结果
watch(
    rows,
    (list) => {
        list.forEach((r) => {
            r.error = validateRow(r)
        })
    },
    { deep: true },
)

function reset() {
    fileName.value = ''
    rows.value = []
    importing.value = false
    if (fileInput.value) fileInput.value.value = ''
}

/** 将单条 JSON 记录归一化为导入行（兼容 credential/password、逗号分隔 tags 等别名） */
function normalizeEntry(raw: unknown): ImportRow {
    const obj = (raw ?? {}) as Record<string, unknown>
    let dbType = String(obj.dbType ?? obj.db_type ?? 'mysql').trim().toLowerCase()
    if (!DB_TYPE_PORTS[dbType]) dbType = 'mysql'
    const isSqlite = dbType === 'sqlite'
    const host = String(obj.host ?? '').trim()
    const port = Number(obj.port ?? DB_TYPE_PORTS[dbType]) || DB_TYPE_PORTS[dbType]

    const rawAuth = String(obj.authType ?? obj.auth_type ?? '').trim()
    let authType: AuthType = 'password'
    if (isSqlite || rawAuth === 'no_auth') authType = 'no_auth'
    else if (rawAuth === 'ssl_client_cert') authType = 'ssl_client_cert'

    let credential = String(obj.credential ?? '').trim()
    if (!credential) credential = String(obj.password ?? '').trim()

    let tags: string[]
    if (Array.isArray(obj.tags)) {
        tags = (obj.tags as unknown[]).map((t) => String(t).trim()).filter(Boolean)
    } else {
        tags = String(obj.tags ?? '')
            .split(/[,，]/)
            .map((t) => t.trim())
            .filter(Boolean)
    }

    const row: ImportRow = {
        name: String(obj.name ?? '').trim(),
        dbType,
        host,
        port,
        database: String(obj.database ?? '').trim(),
        username: String(obj.username ?? '').trim(),
        authType,
        credential,
        sslMode: String(obj.sslMode ?? obj.ssl_mode ?? 'disabled').trim() || 'disabled',
        driverParams: String(obj.driverParams ?? obj.driver_params ?? '').trim(),
        tags,
        location: String(obj.location ?? '').trim(),
    }
    row.error = validateRow(row)
    return row
}

function parseJson(text: string): unknown[] {
    const data = JSON.parse(text)
    if (Array.isArray(data)) return data
    if (data && typeof data === 'object') {
        const wrapped = (data as Record<string, unknown>).datasources
        if (Array.isArray(wrapped)) return wrapped
        return [data]
    }
    throw new Error('JSON 顶层必须是数组或包含 datasources 数组的对象')
}

function onFileChange(e: Event) {
    const input = e.target as HTMLInputElement
    const file = input.files?.[0]
    if (!file) return
    const reader = new FileReader()
    reader.onload = () => {
        try {
            const list = parseJson(String(reader.result ?? ''))
            if (!list.length) {
                ElMessage.warning('文件中没有数据源记录')
                return
            }
            rows.value = list.map(normalizeEntry)
            fileName.value = file.name
        } catch (err) {
            ElMessage.error(err instanceof Error ? `解析失败：${err.message}` : '解析失败')
            rows.value = []
            fileName.value = ''
        }
    }
    reader.readAsText(file)
}

async function downloadTemplate() {
    const sample = [
        {
            name: 'prod-mysql-01',
            dbType: 'mysql',
            host: '10.20.0.1',
            port: 3306,
            database: 'app_db',
            username: 'readonly_user',
            authType: 'password',
            credential: '你的数据库密码',
            sslMode: 'disabled',
            tags: ['生产', '核心库'],
            location: '北京-A',
        },
        {
            name: 'local-sqlite',
            dbType: 'sqlite',
            host: 'D:/data/app.db',
            authType: 'no_auth',
            tags: ['本地'],
            location: '',
        },
    ]
    await downloadTextFile('datasources-template.json', JSON.stringify(sample, null, 2), 'application/json')
}

function onSubmit() {
    if (importing.value) return
    const items: AddDatasourceInput[] = validRows.value.map((r) => ({
        name: r.name,
        dbType: r.dbType,
        host: r.host,
        port: r.port,
        database: r.database,
        username: r.username,
        authType: r.authType,
        credential: r.credential,
        sslMode: r.sslMode,
        driverParams: r.driverParams,
        tags: r.tags,
        location: r.location,
    }))
    if (!items.length) {
        ElMessage.warning('没有可导入的有效记录，请先补充必填项')
        return
    }
    importing.value = true
    emit('import', items)
}
</script>

<template>
  <Modal :open="modelValue" title="批量导入数据源" width="920px" @close="emit('update:modelValue', false)">
    <!-- 未选择文件：文件选择 + 模板下载 -->
    <div v-if="!rows.length" class="import-empty">
      <input
        ref="fileInput"
        type="file"
        accept=".json,application/json"
        class="file-input"
        @change="onFileChange"
      />
      <div class="drop-hint">
        <UploadCloud :size="22" class="drop-icon" />
        <span>选择包含数据源列表的 JSON 文件</span>
        <span class="ops-mono-tag drop-sub">支持 [{ "name", "dbType", "host", "credential", ... }, ...] 数组</span>
      </div>
      <div class="empty-actions">
        <button class="ops-btn-ghost header-btn" @click="fileInput?.click()">
          <FileJson :size="14" /> 选择文件
        </button>
        <button class="ops-btn-ghost header-btn" @click="downloadTemplate">
          <Download :size="14" /> 下载模板
        </button>
      </div>
      <div class="import-tip">
        字段说明：name（名称，必填）、host（连接地址，必填；sqlite 填文件路径）、
        dbType（mysql / mariadb / postgresql / sqlite / mssql / redis，默认 mysql）、
        credential（密码或客户端证书，也兼容 password 字段）、
        authType（password / ssl_client_cert / no_auth，默认 password；sqlite 强制 no_auth）、
        port（缺省按类型默认端口）、database（库名，redis 填 DB 序号）、username、sslMode、
        driverParams（JSON 字符串）、tags（标签数组或逗号分隔）、location。
        导入后会自动连接测试，凭证经 AES-256-GCM 加密存储且不会回显。
      </div>
    </div>

    <!-- 已解析：预览 + 补全凭证 -->
    <div v-else class="import-preview">
      <div class="preview-head">
        <span class="ops-mono-tag">{{ fileName }}</span>
        <span class="preview-count">
          有效 <b class="ok">{{ validRows.length }}</b> 条
          <template v-if="invalidCount"> / 无效 <b class="err">{{ invalidCount }}</b> 条</template>
        </span>
        <button class="ops-btn-ghost header-btn" @click="fileInput?.click()">
          <FileJson :size="14" /> 重新选择
        </button>
      </div>
      <div class="preview-table-wrap">
        <table class="preview-table">
          <thead>
            <tr>
              <th class="ops-mono-tag">状态</th>
              <th class="ops-mono-tag">名称</th>
              <th class="ops-mono-tag">类型</th>
              <th class="ops-mono-tag">地址</th>
              <th class="ops-mono-tag">库</th>
              <th class="ops-mono-tag">账号</th>
              <th class="ops-mono-tag">认证</th>
              <th class="ops-mono-tag">凭证</th>
              <th class="ops-mono-tag">标签</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="(r, i) in rows" :key="i" :class="{ 'row-invalid': r.error }">
              <td>
                <CheckCircle2 v-if="!r.error" :size="14" class="ok-icon" />
                <XCircle v-else :size="14" class="err-icon" :title="r.error" />
              </td>
              <td class="ops-mono">{{ r.name || '-' }}</td>
              <td class="ops-mono">{{ DB_TYPE_LABELS[r.dbType] ?? r.dbType }}</td>
              <td class="ops-mono">{{ r.dbType === 'sqlite' ? r.host : `${r.host}:${r.port}` }}</td>
              <td class="ops-mono">{{ r.database || '-' }}</td>
              <td class="ops-mono">{{ r.username || '-' }}</td>
              <td>
                <select v-model="r.authType" class="ops-input ops-mono auth-select" :disabled="r.dbType === 'sqlite'">
                  <option value="password">密码</option>
                  <option value="ssl_client_cert">证书</option>
                  <option value="no_auth">无认证</option>
                </select>
              </td>
              <td>
                <input
                  v-model="r.credential"
                  type="password"
                  class="ops-input ops-mono credential-input"
                  :disabled="r.authType === 'no_auth'"
                  :placeholder="r.error || (r.authType === 'ssl_client_cert' ? '证书内容' : '密码')"
                />
              </td>
              <td>
                <div class="tags-cell">
                  <span v-for="t in r.tags" :key="t" class="ops-mono tag">{{ t }}</span>
                </div>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
      <div class="preview-foot">
        <button class="ops-btn-ghost header-btn" @click="emit('update:modelValue', false)">取消</button>
        <button
          class="ops-btn-primary header-btn"
          :disabled="importing || !validRows.length"
          @click="onSubmit"
        >
          <UploadCloud :size="14" />
          {{ importing ? '导入中…' : `导入 ${validRows.length} 条` }}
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
  &:disabled {
    opacity: 0.5;
    cursor: not-allowed;
  }
}

.file-input {
  display: none;
}

/* ---------- 空态：文件选择 ---------- */
.import-empty {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 16px;
  padding: 24px 0 8px;
}

.drop-hint {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 6px;
  color: var(--app-text-secondary);
  font-size: 13px;
}

.drop-icon {
  color: var(--app-accent);
}

.drop-sub {
  color: var(--app-text-tertiary);
}

.empty-actions {
  display: flex;
  gap: 8px;
}

.import-tip {
  border-radius: var(--app-radius-xs);
  border: 1px solid rgba(var(--app-info-rgb), 0.3);
  background: rgba(var(--app-info-rgb), 0.06);
  padding: 8px 12px;
  font-size: 12px;
  line-height: 1.6;
  color: var(--app-info);
}

/* ---------- 预览表格 ---------- */
.import-preview {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.preview-head {
  display: flex;
  align-items: center;
  gap: 12px;
}

.preview-count {
  flex: 1;
  font-size: 12px;
  color: var(--app-text-secondary);
}

.preview-count .ok {
  color: var(--app-success);
}

.preview-count .err {
  color: var(--app-danger);
}

.preview-table-wrap {
  overflow-x: auto;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-xs);
}

.preview-table {
  width: 100%;
  min-width: 860px;
  font-size: 12px;
  border-collapse: collapse;

  th {
    border-bottom: 1px solid var(--app-line-dark);
    padding: 8px 10px;
    text-align: left;
    font-weight: 500;
    color: var(--app-text-secondary);
    white-space: nowrap;
  }

  td {
    padding: 6px 10px;
    border-bottom: 1px solid var(--app-line);
    vertical-align: middle;
  }

  tbody tr:last-child td {
    border-bottom: none;
  }
}

.row-invalid {
  background: rgba(var(--app-danger-rgb), 0.05);
}

.ok-icon {
  color: var(--app-success);
}

.err-icon {
  color: var(--app-danger);
}

.auth-select {
  width: 72px;
  padding: 4px 6px;
  font-size: 12px;
}

.credential-input {
  width: 160px;
  padding: 4px 8px;
  font-size: 12px;
}

.tags-cell {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
}

.tag {
  border-radius: 4px;
  border: 1px solid var(--app-line-dark);
  background: var(--app-bg-muted);
  padding: 1px 5px;
  font-size: 11px;
  color: var(--app-text-secondary);
}

.preview-foot {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  border-top: 1px solid var(--app-line-dark);
  padding-top: 16px;
}
</style>
