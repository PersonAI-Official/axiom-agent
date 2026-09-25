<script setup lang="ts">
import { ref, computed, watch } from 'vue'
import { ElMessage } from 'element-plus'
import { UploadCloud, Download, FileJson, FileSpreadsheet, CheckCircle2, XCircle } from 'lucide-vue-next'
import ExcelJS from 'exceljs'
import Modal from '../components/Modal.vue'
import { downloadBinaryFile, downloadTextFile } from '@/utils/download'
import type { AddServerInput } from '../stores/servers'

const props = defineProps<{
    modelValue: boolean
    format: 'json' | 'excel'
}>()

const emit = defineEmits<{
    'update:modelValue': [value: boolean]
    'import': [items: AddServerInput[]]
}>()

interface ImportRow {
    name: string
    host: string
    port: number
    username: string
    authType: 'password' | 'privateKey' | 'plugin'
    credential: string
    tags: string[]
    location: string
    error?: string
}

const fileName = ref('')
const rows = ref<ImportRow[]>([])
const fileInput = ref<HTMLInputElement | null>(null)
const importing = ref(false)

const validRows = computed(() => rows.value.filter((r) => !r.error))
const invalidCount = computed(() => rows.value.filter((r) => r.error).length)

/** 依据当前可编辑字段实时校验（补全凭证后自动转为有效） */
function validateRow(r: ImportRow): string | undefined {
    if (!r.host) return '缺少 host / ip'
    // plugin 模式用户名非必填（归一化时已填 '-'）；SSH 模式必填
    if (r.authType !== 'plugin' && !r.username) return '缺少 username'
    if (!r.credential.trim()) {
        if (r.authType === 'plugin') return '缺少授权码'
        return r.authType === 'password' ? '缺少 password' : '缺少 privateKey'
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

/** 将单条 JSON 记录归一化为导入行（兼容 host/ip、credential/password/privateKey 别名） */
function normalizeEntry(raw: unknown): ImportRow {
    const obj = (raw ?? {}) as Record<string, unknown>
    const host = String(obj.host ?? obj.ip ?? '').trim()
    const authType: 'password' | 'privateKey' | 'plugin' =
        String(obj.authType ?? '') === 'privateKey' || String(obj.authType ?? '') === 'private_key'
            ? 'privateKey'
            : String(obj.authType ?? '') === 'plugin'
                ? 'plugin'
                : 'password'
    // plugin 模式用户名非必填，归一化为 '-'（后端导入要求 username 非空）
    const username = String(obj.username ?? '').trim() || (authType === 'plugin' ? '-' : '')
    const port = Number(obj.port ?? 22) || 22
    let credential = String(obj.credential ?? '').trim()
    if (!credential && authType === 'password') credential = String(obj.password ?? '').trim()
    if (!credential && authType === 'privateKey') credential = String(obj.privateKey ?? '').trim()
    let tags: string[]
    if (Array.isArray(obj.tags)) {
        tags = (obj.tags as unknown[]).map((t) => String(t).trim()).filter(Boolean)
    } else {
        tags = String(obj.tags ?? '')
            .split(/[,，]/)
            .map((t) => t.trim())
            .filter(Boolean)
    }
    const location = String(obj.location ?? '').trim()

    let error: string | undefined
    if (!host) error = '缺少 host / ip'
    else if (authType !== 'plugin' && !username) error = '缺少 username'
    else if (!credential) {
        if (authType === 'plugin') error = '缺少授权码'
        else error = authType === 'password' ? '缺少 password' : '缺少 privateKey'
    }
    return {
        name: String(obj.name ?? '').trim(),
        host,
        port,
        username,
        authType,
        credential,
        tags,
        location,
        error,
    }
}

function parseJson(text: string): unknown[] {
    const data = JSON.parse(text)
    if (Array.isArray(data)) return data
    if (data && typeof data === 'object') {
        const wrapped = (data as Record<string, unknown>).servers
        if (Array.isArray(wrapped)) return wrapped
        return [data]
    }
    throw new Error('JSON 顶层必须是数组或包含 servers 数组的对象')
}

async function onFileChange(e: Event) {
    const input = e.target as HTMLInputElement
    const file = input.files?.[0]
    if (!file) return
    try {
        let list: unknown[]
        if (props.format === 'excel') {
            const workbook = new ExcelJS.Workbook()
            await workbook.xlsx.load(await file.arrayBuffer())
            const sheet = workbook.worksheets[0]
            if (!sheet) throw new Error('工作簿中没有工作表')
            const headers = new Map<string, number>()
            sheet.getRow(1).eachCell((cell, col) => {
                const header = String(cell.value ?? '').trim().toLowerCase()
                if (header) headers.set(header, col)
            })
            const aliases: Record<string, string[]> = {
                name: ['主机名', 'name'], host: ['地址', 'host', 'ip'], port: ['端口', 'port'],
                username: ['用户名', 'username'], authType: ['认证方式', 'authtype', 'auth type'],
                credential: ['凭证', 'credential', 'password', 'privatekey'], tags: ['标签', 'tags'],
                location: ['位置', 'location'],
            }
            const columns = Object.fromEntries(Object.entries(aliases).map(([key, names]) => [
                key, names.map((name) => headers.get(name)).find((col) => col !== undefined),
            ])) as Record<string, number | undefined>
            if (columns.host === undefined) throw new Error('缺少“地址”或 host 列')
            list = []
            sheet.eachRow((row, rowNumber) => {
                if (rowNumber === 1) return
                const item: Record<string, unknown> = {}
                Object.entries(columns).forEach(([key, col]) => {
                    if (col !== undefined) item[key] = row.getCell(col).text.trim()
                })
                if (columns.port !== undefined) item.port = row.getCell(columns.port).value
                list.push(item)
            })
        } else {
            const text = await file.text()
            list = parseJson(text)
        }
        if (!list.length) {
            ElMessage.warning('文件中没有服务器记录')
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

async function downloadJsonTemplate() {
    const sample = [
        {
            name: 'web-01',
            host: '10.20.0.1',
            port: 22,
            username: 'ops',
            authType: 'password',
            credential: '你的 SSH 密码',
            tags: ['生产', 'web'],
            location: '北京-A',
        },
        {
            name: 'db-01',
            host: '10.20.0.2',
            port: 22,
            username: 'ops',
            authType: 'privateKey',
            credential: '-----BEGIN OPENSSH PRIVATE KEY-----',
            tags: ['生产', 'db'],
            location: '北京-A',
        },
        {
            name: 'bf-01',
            host: '10.20.0.3',
            port: 50051,
            username: '',
            authType: 'plugin',
            credential: '你的客户端授权码',
            tags: ['生产', '堡垒机'],
            location: '北京-A',
        },
    ]
    await downloadTextFile('servers-template.json', JSON.stringify(sample, null, 2), 'application/json')
}

async function downloadExcelTemplate() {
    const workbook = new ExcelJS.Workbook()
    const sheet = workbook.addWorksheet('服务器导入模板')
    sheet.columns = [
        { header: '主机名', key: 'name', width: 20 }, { header: '地址', key: 'host', width: 24 },
        { header: '端口', key: 'port', width: 10 }, { header: '用户名', key: 'username', width: 18 },
        { header: '认证方式', key: 'authType', width: 16 }, { header: '凭证', key: 'credential', width: 40 },
        { header: '标签', key: 'tags', width: 28 }, { header: '位置', key: 'location', width: 20 },
    ]
    sheet.addRows([
        { name: 'web-01', host: '10.20.0.1', port: 22, username: 'ops', authType: 'password', credential: '你的 SSH 密码', tags: '生产,web', location: '北京-A' },
        { name: 'db-01', host: '10.20.0.2', port: 22, username: 'ops', authType: 'privateKey', credential: '-----BEGIN OPENSSH PRIVATE KEY-----', tags: '生产,db', location: '北京-A' },
        { name: 'bf-01', host: '10.20.0.3', port: 50051, username: '', authType: 'plugin', credential: '你的客户端授权码', tags: '生产,堡垒机', location: '北京-A' },
    ])
    const buffer = await workbook.xlsx.writeBuffer()
    await downloadBinaryFile(
        'servers-template.xlsx',
        buffer,
        'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',
    )
}

function downloadTemplate() {
    return props.format === 'excel' ? downloadExcelTemplate() : downloadJsonTemplate()
}

function onSubmit() {
    if (importing.value) return
    const items: AddServerInput[] = validRows.value.map((r) => ({
        name: r.name,
        host: r.host,
        port: r.port,
        // plugin 模式用户名非必填，空值归一化为 '-'（后端导入要求 username 非空）
        username: r.authType === 'plugin' ? (r.username || '-') : r.username,
        authType: r.authType,
        credential: r.credential,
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
  <Modal :open="modelValue" title="批量导入服务器" width="840px" @close="emit('update:modelValue', false)">
    <!-- 未选择文件：文件选择 + 模板下载 -->
    <div v-if="!rows.length" class="import-empty">
      <input
        ref="fileInput"
        type="file"
        :accept="format === 'excel' ? '.xlsx,application/vnd.openxmlformats-officedocument.spreadsheetml.sheet' : '.json,application/json'"
        class="file-input"
        @change="onFileChange"
      />
      <div class="drop-hint">
        <UploadCloud :size="22" class="drop-icon" />
        <span>{{ format === 'excel' ? '选择服务器配置 Excel 文件' : '选择包含服务器列表的 JSON 文件' }}</span>
        <span class="ops-mono-tag drop-sub">{{ format === 'excel' ? '首行使用模板列名；标签用逗号分隔' : '支持 [{ "host", "username", "credential", ... }, ...] 数组' }}</span>
      </div>
      <div class="empty-actions">
        <button class="ops-btn-ghost header-btn" @click="fileInput?.click()">
          <FileJson v-if="format === 'json'" :size="14" />
          <FileSpreadsheet v-else :size="14" /> 选择文件
        </button>
        <button class="ops-btn-ghost header-btn" @click="downloadTemplate">
          <Download :size="14" /> 下载模板
        </button>
      </div>
      <div class="import-tip">
        <template v-if="format === 'excel'">
          Excel 首行为列名：主机名、地址、端口、用户名、认证方式、凭证、标签、位置；也支持对应英文列名 name、host、port、username、authType、credential、tags、location。
          认证方式填写 password / privateKey / plugin，plugin 用户名可留空，标签用逗号分隔。导入后会自动连接测试，凭证直存后端且不会回显。
        </template>
        <template v-else>
          字段说明：host / ip（地址）、username（用户；plugin 可省略，默认 -）、credential（密码 / 私钥 / 授权码，
          也兼容 password / privateKey 字段）、authType（password / privateKey / plugin，默认 password）、
          port（默认 22，plugin 建议 50051）、tags（标签数组或逗号分隔）、location（位置）、name（主机名，选填）。
          导入后会自动连接测试，凭证直存后端且不会回显。
        </template>
      </div>
    </div>

    <!-- 已解析：预览 + 补全凭证 -->
    <div v-else class="import-preview">
      <div class="preview-head">
        <span class="ops-mono-tag">{{ fileName }}</span>
        <span class="preview-count">
          有效 <b class="ok">{{ validRows.length }}</b> 台
          <template v-if="invalidCount"> / 无效 <b class="err">{{ invalidCount }}</b> 条</template>
        </span>
        <button class="ops-btn-ghost header-btn" @click="fileInput?.click()">
          <FileJson v-if="format === 'json'" :size="14" />
          <FileSpreadsheet v-else :size="14" /> 重新选择
        </button>
      </div>
      <div class="preview-table-wrap">
        <table class="preview-table">
          <thead>
            <tr>
              <th class="ops-mono-tag">状态</th>
              <th class="ops-mono-tag">主机名</th>
              <th class="ops-mono-tag">地址</th>
              <th class="ops-mono-tag">用户</th>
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
              <td class="ops-mono">{{ r.host }}:{{ r.port }}</td>
              <td class="ops-mono">{{ r.username }}</td>
              <td>
                <select v-model="r.authType" class="ops-input ops-mono auth-select">
                  <option value="password">密码</option>
                  <option value="privateKey">私钥</option>
                  <option value="plugin">插件</option>
                </select>
              </td>
              <td>
                <input
                  v-model="r.credential"
                  type="password"
                  class="ops-input ops-mono credential-input"
                  :placeholder="r.error || (r.authType === 'plugin' ? '授权码' : r.authType === 'password' ? '密码' : '私钥内容')"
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
          {{ importing ? '导入中…' : `导入 ${validRows.length} 台` }}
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
  min-width: 720px;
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
  width: 64px;
  padding: 4px 6px;
  font-size: 12px;
}

.credential-input {
  width: 180px;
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
