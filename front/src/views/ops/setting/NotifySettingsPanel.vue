<script setup lang="ts">
import { ref, onMounted, computed } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import { Plus, Edit, Delete, VideoPlay, Star, StarFilled } from '@element-plus/icons-vue'
import opsApi from '@/api/moudels/ops'
import type {
    OpsNotifyChannel,
    CreateNotifyChannelPayload,
    UpdateNotifyChannelPayload,
} from '@/api/moudels/ops'

// ─── 渠道列表 ────────────────────────────────────────────────

const channels = ref<OpsNotifyChannel[]>([])
const loading = ref(false)

async function loadChannels() {
    loading.value = true
    try {
        channels.value = await opsApi.notifyChannelList()
    } catch (e: unknown) {
        ElMessage.error('加载通知渠道失败')
    } finally {
        loading.value = false
    }
}

const channelTypeLabel: Record<string, string> = {
    desktop: '桌面通知',
    webhook: 'Webhook',
    email: '邮件',
    relay: '移动端中继',
}

const channelTypeTag: Record<string, string> = {
    desktop: 'info',
    webhook: 'success',
    email: 'warning',
    relay: 'primary',
}

// ─── 启用/停用 ───────────────────────────────────────────────

async function handleToggleEnabled(ch: OpsNotifyChannel) {
    try {
        await opsApi.notifyChannelSetEnabled(ch.id, !ch.enabled)
        ch.enabled = !ch.enabled
        ElMessage.success(`${ch.name} 已${ch.enabled ? '启用' : '停用'}`)
    } catch {
        // invokeCommand 已弹错误提示
    }
}

// ─── 测试 ────────────────────────────────────────────────────

const testingId = ref<string>('')

async function handleTest(ch: OpsNotifyChannel) {
    testingId.value = ch.id
    try {
        await opsApi.notifyChannelTest({
            channelType: ch.channelType,
            config: ch.config,
        })
        ElMessage.success(`${ch.name} 测试通知已发送`)
    } catch {
        // invokeCommand 已弹错误提示
    } finally {
        testingId.value = ''
    }
}

// ─── 删除 ────────────────────────────────────────────────────

async function handleDelete(ch: OpsNotifyChannel) {
    try {
        await ElMessageBox.confirm(`确定删除通知渠道「${ch.name}」吗？`, '删除确认', {
            type: 'warning',
        })
        await opsApi.notifyChannelDelete(ch.id)
        ElMessage.success('已删除')
        await loadChannels()
    } catch {
        // 用户取消或删除失败
    }
}

// ─── 新增/编辑弹窗 ───────────────────────────────────────────

const dialogVisible = ref(false)
const dialogMode = ref<'create' | 'edit'>('create')
const dialogLoading = ref(false)
const form = ref({
    id: '',
    name: '',
    channelType: 'webhook',
    config: '',
    enabled: true,
    rateLimitPerMin: 10,
    silentPeriods: '',
    // Webhook 配置
    webhookUrl: '',
    webhookSecret: '',
    // 邮件配置
    emailSmtpHost: '',
    emailSmtpPort: 587,
    emailUsername: '',
    emailPassword: '',
    emailFrom: '',
    emailTo: '',
})

function openCreate() {
    dialogMode.value = 'create'
    form.value = {
        id: '',
        name: '',
        channelType: 'webhook',
        config: '',
        enabled: true,
        rateLimitPerMin: 10,
        silentPeriods: '',
        webhookUrl: '',
        webhookSecret: '',
        emailSmtpHost: '',
        emailSmtpPort: 587,
        emailUsername: '',
        emailPassword: '',
        emailFrom: '',
        emailTo: '',
    }
    dialogVisible.value = true
}

function openEdit(ch: OpsNotifyChannel) {
    dialogMode.value = 'edit'
    form.value = {
        id: ch.id,
        name: ch.name,
        channelType: ch.channelType,
        config: ch.config ?? '',
        enabled: ch.enabled,
        rateLimitPerMin: ch.rateLimitPerMin,
        silentPeriods: ch.silentPeriods ?? '',
        webhookUrl: '',
        webhookSecret: '',
        emailSmtpHost: '',
        emailSmtpPort: 587,
        emailUsername: '',
        emailPassword: '',
        emailFrom: '',
        emailTo: '',
    }
    // 解析已有配置
    if (ch.config) {
        try {
            const cfg = JSON.parse(ch.config)
            if (ch.channelType === 'webhook') {
                form.value.webhookUrl = cfg.url ?? ''
                form.value.webhookSecret = cfg.secret ?? ''
            } else if (ch.channelType === 'email') {
                form.value.emailSmtpHost = cfg.smtpHost ?? ''
                form.value.emailSmtpPort = cfg.smtpPort ?? 587
                form.value.emailUsername = cfg.username ?? ''
                form.value.emailPassword = cfg.password ?? ''
                form.value.emailFrom = cfg.from ?? ''
                form.value.emailTo = cfg.to ?? ''
            }
        } catch {
            // 配置解析失败，使用空值
        }
    }
    dialogVisible.value = true
}

/** 根据渠道类型组装 config JSON */
function buildConfigJson(): string {
    switch (form.value.channelType) {
    case 'webhook':
        return JSON.stringify({
            url: form.value.webhookUrl,
            secret: form.value.webhookSecret || undefined,
        })
    case 'email':
        return JSON.stringify({
            smtpHost: form.value.emailSmtpHost,
            smtpPort: form.value.emailSmtpPort,
            username: form.value.emailUsername,
            password: form.value.emailPassword,
            from: form.value.emailFrom,
            to: form.value.emailTo,
        })
    default:
        return ''
    }
}

async function handleSave() {
    if (!form.value.name.trim()) {
        ElMessage.warning('请输入渠道名称')
        return
    }
    if (form.value.channelType === 'webhook' && !form.value.webhookUrl.trim()) {
        ElMessage.warning('请输入 Webhook URL')
        return
    }
    if (form.value.channelType === 'email' && !form.value.emailSmtpHost.trim()) {
        ElMessage.warning('请输入 SMTP 主机')
        return
    }

    dialogLoading.value = true
    const configJson = buildConfigJson()
    try {
        if (dialogMode.value === 'create') {
            const payload: CreateNotifyChannelPayload = {
                name: form.value.name.trim(),
                channelType: form.value.channelType,
                config: configJson || undefined,
                enabled: form.value.enabled,
                rateLimitPerMin: form.value.rateLimitPerMin,
                silentPeriods: form.value.silentPeriods || undefined,
            }
            await opsApi.notifyChannelCreate(payload)
            ElMessage.success('渠道创建成功')
        } else {
            const payload: UpdateNotifyChannelPayload = {
                id: form.value.id,
                name: form.value.name.trim(),
                channelType: form.value.channelType,
                config: configJson || undefined,
                enabled: form.value.enabled,
                rateLimitPerMin: form.value.rateLimitPerMin,
                silentPeriods: form.value.silentPeriods || undefined,
            }
            await opsApi.notifyChannelUpdate(payload)
            ElMessage.success('渠道更新成功')
        }
        dialogVisible.value = false
        await loadChannels()
    } catch {
        // invokeCommand 已弹错误提示
    } finally {
        dialogLoading.value = false
    }
}

// ─── 路由配置（告警级别 → 渠道 ID 列表）─────────────────────

const routeCritical = ref<string[]>([])
const routeWarning = ref<string[]>([])
const routeInfo = ref<string[]>([])
const routeLoading = ref(false)

async function loadRouteConfig() {
    routeLoading.value = true
    try {
        const { default: apiList } = await import('@/api/apiList')
        const configApi = apiList as any
        // 读取全局路由配置
        const [critical, warning, info] = await Promise.all([
            configApi.config?.getConfigValue?.('opsNotifyRouteCritical'),
            configApi.config?.getConfigValue?.('opsNotifyRouteWarning'),
            configApi.config?.getConfigValue?.('opsNotifyRouteInfo'),
        ])
        routeCritical.value = parseChannelIds(critical)
        routeWarning.value = parseChannelIds(warning)
        routeInfo.value = parseChannelIds(info)
    } catch {
        // 配置读取失败，使用空数组
    } finally {
        routeLoading.value = false
    }
}

function parseChannelIds(value: unknown): string[] {
    if (!value || typeof value !== 'string') return []
    try {
        const arr = JSON.parse(value)
        return Array.isArray(arr) ? arr.map(String) : []
    } catch {
        return []
    }
}

async function saveRouteConfig() {
    try {
        const { default: apiList } = await import('@/api/apiList')
        const configApi = apiList as any
        const saveKey = configApi.config?.updateSystemConfig
        if (!saveKey) {
            ElMessage.warning('配置保存接口不可用')
            return
        }
        await Promise.all([
            saveKey('opsNotifyRouteCritical', JSON.stringify(routeCritical.value)),
            saveKey('opsNotifyRouteWarning', JSON.stringify(routeWarning.value)),
            saveKey('opsNotifyRouteInfo', JSON.stringify(routeInfo.value)),
        ])
        ElMessage.success('路由配置已保存')
    } catch {
        ElMessage.error('路由配置保存失败')
    }
}

const enabledChannels = computed(() => channels.value.filter((c) => c.enabled))

// ─── 生命周期 ────────────────────────────────────────────────

onMounted(async () => {
    await loadChannels()
    await loadRouteConfig()
})
</script>

<template>
    <section class="section-card">
        <div class="section-header">
            <div class="section-title">通知渠道</div>
            <el-button type="primary" :icon="Plus" size="small" @click="openCreate">新增渠道</el-button>
        </div>
        <el-table :data="channels" v-loading="loading" style="width: 100%" empty-text="暂无通知渠道">
            <el-table-column prop="name" label="名称" min-width="140" />
            <el-table-column prop="channelType" label="类型" width="120">
                <template #default="{ row }">
                    <el-tag :type="channelTypeTag[row.channelType] || 'info'" size="small">
                        {{ channelTypeLabel[row.channelType] || row.channelType }}
                    </el-tag>
                </template>
            </el-table-column>
            <el-table-column prop="enabled" label="状态" width="80">
                <template #default="{ row }">
                    <el-switch :model-value="row.enabled" @change="handleToggleEnabled(row)" size="small" />
                </template>
            </el-table-column>
            <el-table-column prop="rateLimitPerMin" label="限流/分钟" width="100" />
            <el-table-column label="操作" width="200" fixed="right">
                <template #default="{ row }">
                    <el-button
                        size="small"
                        :icon="VideoPlay"
                        :loading="testingId === row.id"
                        @click="handleTest(row)"
                    >测试</el-button>
                    <el-button size="small" :icon="Edit" @click="openEdit(row)">编辑</el-button>
                    <el-button size="small" type="danger" :icon="Delete" @click="handleDelete(row)" />
                </template>
            </el-table-column>
        </el-table>
    </section>

    <section class="section-card">
        <div class="section-header">
            <div class="section-title">告警路由</div>
            <el-button type="primary" size="small" @click="saveRouteConfig" :loading="routeLoading">保存路由</el-button>
        </div>
        <div class="route-hint">为每个告警级别配置通知渠道（留空则使用级别默认：critical → 全部启用渠道，warning → 桌面+中继，info → 仅记录）</div>
        <div class="route-grid">
            <div class="route-item">
                <div class="route-label">
                    <el-tag type="danger" size="small">严重</el-tag>
                    <span>Critical 告警</span>
                </div>
                <el-select v-model="routeCritical" multiple filterable placeholder="全部启用渠道" style="width: 100%">
                    <el-option v-for="ch in enabledChannels" :key="ch.id" :label="ch.name" :value="ch.id" />
                </el-select>
            </div>
            <div class="route-item">
                <div class="route-label">
                    <el-tag type="warning" size="small">警告</el-tag>
                    <span>Warning 告警</span>
                </div>
                <el-select v-model="routeWarning" multiple filterable placeholder="桌面 + 中继" style="width: 100%">
                    <el-option v-for="ch in enabledChannels" :key="ch.id" :label="ch.name" :value="ch.id" />
                </el-select>
            </div>
            <div class="route-item">
                <div class="route-label">
                    <el-tag type="info" size="small">信息</el-tag>
                    <span>Info 告警</span>
                </div>
                <el-select v-model="routeInfo" multiple filterable placeholder="仅记录，不发送" style="width: 100%">
                    <el-option v-for="ch in enabledChannels" :key="ch.id" :label="ch.name" :value="ch.id" />
                </el-select>
            </div>
        </div>
    </section>

    <!-- 新增/编辑渠道弹窗 -->
    <el-dialog
        v-model="dialogVisible"
        :title="dialogMode === 'create' ? '新增通知渠道' : '编辑通知渠道'"
        width="560px"
        :append-to-body="true"
    >
        <el-form :model="form" label-width="120px" label-position="right">
            <el-form-item label="渠道名称" required>
                <el-input v-model="form.name" placeholder="如：运维告警 Webhook" />
            </el-form-item>
            <el-form-item label="渠道类型" required>
                <el-select v-model="form.channelType" :disabled="dialogMode === 'edit'" style="width: 100%">
                    <el-option label="桌面通知" value="desktop" />
                    <el-option label="Webhook" value="webhook" />
                    <el-option label="邮件" value="email" />
                    <el-option label="移动端中继" value="relay" />
                </el-select>
            </el-form-item>

            <!-- Webhook 配置 -->
            <template v-if="form.channelType === 'webhook'">
                <el-form-item label="Webhook URL" required>
                    <el-input v-model="form.webhookUrl" placeholder="https://example.com/hook" />
                </el-form-item>
                <el-form-item label="签名密钥">
                    <el-input v-model="form.webhookSecret" placeholder="HMAC-SHA256 签名密钥（可选）" />
                </el-form-item>
            </template>

            <!-- 邮件配置 -->
            <template v-if="form.channelType === 'email'">
                <el-form-item label="SMTP 主机" required>
                    <el-input v-model="form.emailSmtpHost" placeholder="smtp.example.com" />
                </el-form-item>
                <el-form-item label="SMTP 端口">
                    <el-input-number v-model="form.emailSmtpPort" :min="1" :max="65535" style="width: 100%" />
                </el-form-item>
                <el-form-item label="SMTP 账号" required>
                    <el-input v-model="form.emailUsername" placeholder="user@example.com" />
                </el-form-item>
                <el-form-item label="SMTP 密码" required>
                    <el-input v-model="form.emailPassword" type="password" show-password placeholder="密码或授权码" />
                </el-form-item>
                <el-form-item label="发件人" required>
                    <el-input v-model="form.emailFrom" placeholder="alert@example.com" />
                </el-form-item>
                <el-form-item label="收件人" required>
                    <el-input v-model="form.emailTo" placeholder="ops@example.com（多个用逗号分隔）" />
                </el-form-item>
            </template>

            <!-- 桌面通知 / 中继：无额外配置 -->
            <template v-if="form.channelType === 'desktop'">
                <el-alert type="info" :closable="false" show-icon>
                    桌面通知通过系统通知 API 推送，无需额外配置。
                </el-alert>
            </template>
            <template v-if="form.channelType === 'relay'">
                <el-alert type="info" :closable="false" show-icon>
                    移动端中继通过已连接的手机端推送，无需额外配置。
                </el-alert>
            </template>

            <el-form-item label="启用">
                <el-switch v-model="form.enabled" />
            </el-form-item>
            <el-form-item label="限流（条/分钟）">
                <el-input-number v-model="form.rateLimitPerMin" :min="1" :max="1000" style="width: 100%" />
            </el-form-item>
            <el-form-item label="静默时段">
                <el-input
                    v-model="form.silentPeriods"
                    placeholder='JSON 格式，如 [{"start":"22:00","end":"06:00"}]'
                />
            </el-form-item>
        </el-form>
        <template #footer>
            <el-button @click="dialogVisible = false">取消</el-button>
            <el-button type="primary" @click="handleSave" :loading="dialogLoading">保存</el-button>
        </template>
    </el-dialog>
</template>

<style scoped>
.section-card {
    margin-bottom: 24px;
}
.section-header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    margin-bottom: 16px;
}
.section-title {
    font-size: 16px;
    font-weight: 600;
    color: var(--el-text-color-primary);
}
.route-hint {
    font-size: 13px;
    color: var(--el-text-color-secondary);
    margin-bottom: 16px;
    line-height: 1.5;
}
.route-grid {
    display: flex;
    flex-direction: column;
    gap: 16px;
}
.route-item {
    display: flex;
    flex-direction: column;
    gap: 8px;
}
.route-label {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 14px;
    color: var(--el-text-color-regular);
}
</style>
