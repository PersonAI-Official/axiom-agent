<script setup lang="ts">
import { ref, watch } from 'vue'
import { ElMessage, ElMessageBox, ElLoading } from 'element-plus'
import { QuestionFilled } from '@element-plus/icons-vue'
import apiList from '@/api/apiList'
import type configApi from '@/api/moudels/config'
import type datasourceApi from '@/api/moudels/datasource'

/**
 * 数据库安全设置面板（设计文档 13-数据库安全管理设计 §3.5 / §6.2）：
 * - opsDbConfirmLevel：SQL 执行确认等级阈值（达到该等级需人工确认）
 * - opsDbReadOnlyEnabled：默认只读模式（开启后非 select 一律要求确认）
 * - opsDbCollectIntervalSec：数据源指标采集间隔（秒）
 * - 主密钥状态与重置入口（{data_dir}/secret.key，重置后所有加密凭证失效）
 */
const props = defineProps<{
    visible: boolean
    active: boolean
}>()

const $api = apiList as {
    config: typeof configApi
    datasource: typeof datasourceApi
}

const CONFIRM_LEVEL_OPTIONS = [
    { value: 'safe', label: 'safe（全部需确认）' },
    { value: 'low', label: 'low（低危及以上）' },
    { value: 'medium', label: 'medium（中危及以上，默认）' },
    { value: 'high', label: 'high（高危及以上）' },
    { value: 'critical', label: 'critical（仅非常危险）' },
]

const form = ref({
    opsDbConfirmLevel: 'medium',
    opsDbReadOnlyEnabled: true,
    opsDbCollectIntervalSec: 60,
})

const masterKeyInitialized = ref<boolean | null>(null)
const loading = ref(false)
const saving = ref(false)
const resetting = ref(false)
const loaded = ref(false)

const getErrorMessage = (error: any, fallback: string) => {
    return error?.msg || error?.message || fallback
}

const loadData = async (force = false) => {
    if (loading.value) return
    if (!force && loaded.value) return
    loading.value = true
    try {
        const list = await $api.config.getConfigList().catch(() => null)
        if (list && Array.isArray(list)) {
            const map: Record<string, string> = {}
            list.forEach((item) => {
                map[item.configKey] = item.configValue
            })
            form.value = {
                opsDbConfirmLevel: map['opsDbConfirmLevel'] || 'medium',
                opsDbReadOnlyEnabled: map['opsDbReadOnlyEnabled'] !== 'false',
                opsDbCollectIntervalSec: Number(map['opsDbCollectIntervalSec']) || 60,
            }
        }
        const mk = await $api.datasource.masterKeyStatus().catch(() => null)
        masterKeyInitialized.value = mk ? mk.initialized : null
        loaded.value = true
    } catch (error: any) {
        ElMessage.error(getErrorMessage(error, '加载数据库安全配置失败'))
    } finally {
        loading.value = false
    }
}

const save = async () => {
    if (saving.value) return
    saving.value = true
    const loadingInstance = ElLoading.service({
        lock: true,
        text: '正在保存...',
        background: 'rgba(244, 246, 249, 0.78)',
    })
    try {
        // update_system_config 后端逐项 upsert（未知键经 extra 兜底透传落库），仅提交本面板的三个键
        await $api.config.updateSystemConfig({
            opsDbConfirmLevel: form.value.opsDbConfirmLevel,
            opsDbReadOnlyEnabled: form.value.opsDbReadOnlyEnabled,
            opsDbCollectIntervalSec: form.value.opsDbCollectIntervalSec,
        })
        ElMessage.success('数据库安全配置已保存')
    } catch (error: any) {
        ElMessage.error(getErrorMessage(error, '保存失败'))
    } finally {
        loadingInstance.close()
        saving.value = false
    }
}

const resetMasterKey = async () => {
    try {
        await ElMessageBox.confirm(
            '重置主密钥后，所有已加密存储的数据源凭证将无法解密，需要逐个重新录入凭证。确定重置吗？',
            '重置主密钥',
            { type: 'warning', confirmButtonText: '重置', cancelButtonText: '取消' },
        )
    } catch {
        return
    }
    resetting.value = true
    try {
        await $api.datasource.resetMasterKey()
        masterKeyInitialized.value = true
        ElMessage.success('主密钥已重置，请重新录入各数据源凭证')
    } catch (error: any) {
        ElMessage.error(getErrorMessage(error, '重置主密钥失败'))
    } finally {
        resetting.value = false
    }
}

watch(
    () => [props.visible, props.active],
    ([visible, active]) => {
        if (visible && active) {
            loadData()
        } else if (!visible) {
            loaded.value = false
        }
    },
    { immediate: true },
)
</script>

<template>
    <div v-loading="loading" class="db-settings-panel">
        <section class="section-card">
            <div class="section-title">SQL 执行安全</div>
            <div class="section-grid">
                <el-form-item>
                    <template #label>
                        <span>SQL 执行确认等级阈值</span>
                        <el-tooltip
                            content="SQL 风险达到该等级时需人工确认后执行（safe/low 只读直跑），默认 medium；execSql 工具可在「工具权限」页按工具单独覆盖。"
                            placement="top"
                        >
                            <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                        </el-tooltip>
                    </template>
                    <el-select v-model="form.opsDbConfirmLevel" style="width: 100%">
                        <el-option
                            v-for="opt in CONFIRM_LEVEL_OPTIONS"
                            :key="opt.value"
                            :label="opt.label"
                            :value="opt.value"
                        />
                    </el-select>
                </el-form-item>
                <el-form-item class="compact-switch">
                    <template #label>
                        <span>默认只读模式</span>
                        <el-tooltip
                            content="开启后非 SELECT 语句一律要求人工确认；高危 DDL / 无 WHERE 的更新删除无论开关均必须确认。"
                            placement="top"
                        >
                            <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                        </el-tooltip>
                    </template>
                    <el-switch v-model="form.opsDbReadOnlyEnabled" />
                    <span class="inline-hint">开启后写操作默认需确认</span>
                </el-form-item>
            </div>
        </section>

        <section class="section-card">
            <div class="section-title">指标采集</div>
            <div class="section-grid">
                <el-form-item>
                    <template #label>
                        <span>数据源指标采集间隔（秒）</span>
                        <el-tooltip
                            content="数据源连接/线程/QPS/慢查询等指标采集间隔，范围 10-3600，默认 60；修改即时生效。"
                            placement="top"
                        >
                            <el-icon class="label-tip-icon"><QuestionFilled /></el-icon>
                        </el-tooltip>
                    </template>
                    <el-input-number
                        v-model="form.opsDbCollectIntervalSec"
                        :min="10"
                        :max="3600"
                        :step="10"
                        style="width: 100%"
                    />
                </el-form-item>
            </div>
        </section>

        <section class="section-card">
            <div class="section-title">凭证主密钥</div>
            <div class="master-key-row">
                <div class="master-key-status">
                    <span class="master-key-dot" :class="masterKeyInitialized ? 'master-key-dot--ok' : 'master-key-dot--off'" />
                    <span class="master-key-text">
                        {{ masterKeyInitialized === null
                            ? '主密钥状态未知（后端命令未就绪）'
                            : masterKeyInitialized
                                ? '主密钥已初始化（secret.key）'
                                : '主密钥未初始化，首次使用数据库功能时自动生成' }}
                    </span>
                </div>
                <el-button type="danger" plain :loading="resetting" @click="resetMasterKey">
                    重置主密钥
                </el-button>
            </div>
            <div class="hint">
                数据源凭证经 AES-256-GCM 加密存储，主密钥仅保存在本地数据目录（secret.key），不落库。
                重置后所有已加密凭证不可恢复，需重新录入；备份数据时请一并备份 secret.key。
            </div>
        </section>

        <div class="panel-actions">
            <el-button :loading="loading" :disabled="saving" @click="loadData(true)">刷新</el-button>
            <el-button type="primary" :loading="saving" :disabled="saving || loading" @click="save">
                保存数据库安全配置
            </el-button>
        </div>
    </div>
</template>

<style scoped lang="scss">
.db-settings-panel {
    min-width: 0;
}

.label-tip-icon {
    margin-left: 4px;
    color: var(--el-text-color-secondary);
    cursor: help;
    vertical-align: -2px;
}

.master-key-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    flex-wrap: wrap;
}

.master-key-status {
    display: flex;
    align-items: center;
    gap: 8px;
}

.master-key-dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--app-gray-3, #c0c4cc);

    &--ok {
        background: var(--app-success, #34c759);
    }

    &--off {
        background: var(--app-gray-3, #c0c4cc);
    }
}

.master-key-text {
    font-size: 13px;
    color: var(--app-text);
}

.panel-actions {
    display: flex;
    justify-content: flex-end;
    gap: 10px;
    padding-top: 8px;
}
</style>
