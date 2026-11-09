<script setup lang="ts">
/**
 * 「消息展示（对所有渠道生效）」小节（task-85）。
 *
 * 用户语义：「这两个开关是**针对所有渠道**的，而不是微信的配置」⇒ 从微信面板移出，
 * 放到通道配置页顶部的**通用**位置（与各渠道分组并列，不隶属任何具体渠道）。
 * 接口为 task-84 冻结契约：`get_channel_display_config` / `update_channel_display_config`
 * （wire 名 `showThinkingSummary` / `showToolProgress`；`=== true` 回读，字段缺失＝false）。
 *
 * 保存：并入通道配置页**既有**保存流程（`SettingsPage.saveChannelSettings` 里调用本组件的
 * `getPayload()`），**不自带第二个保存按钮** —— 与微信面板 `getPayload()` 同一种接入方式。
 */
import { ref } from 'vue'
import apiList from '@/api/apiList'
import type configApi from '@/api/moudels/config'

const $api = apiList as {
    config: typeof configApi
}

// 两个开关相互独立、互不联动；默认关闭（后端未返回该字段时按 false）
const showThinkingSummary = ref(false)
const showToolProgress = ref(false)
const loaded = ref(false)

/** 进入通道配置页时以后端值为准（严格 `=== true`：缺失 / null / 非布尔一律按 false） */
const load = async () => {
    loaded.value = false
    const res = await $api.config.getChannelDisplayConfig()
    showThinkingSummary.value = res?.showThinkingSummary === true
    showToolProgress.value = res?.showToolProgress === true
    loaded.value = true
}

/**
 * 保存载荷：字段名与后端 wire 名一致。
 * `false` 是**有效值**（＝关闭），因此这里总是显式上报两个键，交由既有保存流程提交；
 * 「缺失＝不覆盖」是后端对**未传字段**的语义，不影响本载荷。
 */
const getPayload = () => loaded.value ? ({
    showThinkingSummary: showThinkingSummary.value,
    showToolProgress: showToolProgress.value
}) : undefined

defineExpose({
    load,
    getPayload
})
</script>

<template>
    <div class="channel-display-panel">
        <div class="section-grid">
            <el-form-item label="展示思考摘要" class="span-2 compact-switch">
                <el-switch v-model="showThinkingSummary" />
                <span class="hint inline-hint">关闭后不向渠道发送「💭 思考摘要」，仅发送最终答案。</span>
            </el-form-item>

            <el-form-item label="展示工具调用过程" class="span-2 compact-switch">
                <el-switch v-model="showToolProgress" />
                <span class="hint inline-hint">关闭后不向渠道发送「🔧 调用工具…」与「✅ 执行完成…」进度消息。</span>
            </el-form-item>
        </div>
    </div>
</template>
