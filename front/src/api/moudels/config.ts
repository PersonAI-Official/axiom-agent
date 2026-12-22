import { invokeCommand } from '@/utils/invoke'

/** 系统配置项（对应后端 SystemConfigItem） */
export interface SystemConfigItem {
    id: string
    configKey: string
    configValue: string
    configDesc?: string
}

/**
 * 模型列表项（getChatModels 返回结构）
 * `type`: remote=远程高质量模型 / local=用户本地配置模型
 */
export interface ChatModelOption {
    code: string
    name: string
    /** 模型最大上下文长度（Token 数），服务器返回或本地配置 */
    contextLength: number
    /** 是否支持多模态（远程高质量模型视为支持；本地模型按用户配置） */
    multimodal: boolean
    type: 'remote' | 'local'
    /** 厂商展示名：远程为服务端下发（缺展示名回退编码），本地按接入地址识别；无法识别时不携带 */
    vendor?: string
    /** 厂商编码（仅远程模型，服务端 provider_code）：与 code 组成网关限定编码，用于跨厂商同编码精确路由 */
    providerCode?: string
    /** 计费倍率（仅远程模型由服务端下发，如 0.77 表示 0.77x） */
    rate?: number
    /** 本地模型档位（high/middle/low；远程模型不携带） */
    tier?: LocalModelTier
}

/** 本地模型档位：高档（主对话）/ 中档 / 低档（摘要、标题、风险判定等轻量任务） */
export type LocalModelTier = 'high' | 'middle' | 'low'

/** 供应商下的模型（设置页编辑态） */
export interface LocalProviderModelFormItem {
    /** 模型编码（OpenAI 兼容接口 model 字段） */
    code: string
    /** 展示名称（空则回退编码） */
    name: string
    /** 档位 */
    tier: LocalModelTier
    /** 是否支持多模态 */
    multimodal: boolean
    /** 上下文窗口（Token，0 = 未设置） */
    contextLength: number
}

/** 本地模型供应商（设置页编辑态） */
export interface LocalProviderFormItem {
    /** 稳定标识（uuid），用于编辑/删除与密钥沿用 */
    id: string
    /** 内置供应商目录 id；空 = 自定义供应商 */
    builtinId: string
    /** 显示名称（空则按地址推导） */
    name: string
    /** OpenAI 兼容服务地址 */
    url: string
    /** API Key（读取时已掩码） */
    apiKey: string
    /** 密钥此前已配置：留空保存表示沿用旧密钥 */
    apiKeySet: boolean
    /** 内置目录声明的环境变量名（apiKey 留空时运行时回退） */
    envKey: string
    /** 接口协议：当前仅支持 openai */
    protocol: 'openai'
    /** 模型目录 */
    models: LocalProviderModelFormItem[]
}

/** 供应商下的模型（updateModelConfig 提交项） */
export interface LocalProviderModelVo {
    code: string
    name: string
    tier: LocalModelTier
    multimodal: boolean
    contextLength: number
}

/** 本地模型供应商（updateModelConfig 提交项） */
export interface LocalProviderVo {
    id: string
    builtinId: string
    name: string
    url: string
    apiKey: string
    apiKeyConfigured: boolean
    envKey: string
    protocol: string
    models: LocalProviderModelVo[]
}

/**
 * 本地高档模型表单项（配置页编辑器使用）
 * `apiKeySet`: 该模型密钥此前已配置（读取时 apiKey 已掩码，保存时传空且 apiKeySet=true 表示保留旧密钥）
 */
export interface LocalHighModelFormItem {
    name: string
    url: string
    apiKey: string
    apiKeySet: boolean
    multimodal: boolean
    contextLength: number
}

/**
 * 本地高档模型提交项（updateModelConfig 的 localModelHighList 元素）
 * `apiKeyConfigured`: 该项密钥此前已配置且本次未输入新密钥 → 后端沿用旧密钥
 */
export interface LocalHighModelVo {
    name: string
    url: string
    apiKey: string
    apiKeyConfigured: boolean
    multimodal: boolean
    contextLength: number
}

/**
 * 自定义模型连通性测试结果（testLocalModel 返回结构）
 */
export interface TestLocalModelResult {
    success: boolean
    /** 请求耗时（毫秒） */
    latencyMs: number
    /** 成功为服务端信息摘要（可含模型名称核对提醒），失败为原因说明 */
    message: string
    /** 服务端返回的可用模型编码（用于「获取可用模型」） */
    models: string[]
}

/** 嵌入模型来源：远程网关（服务端托管，默认）/ 自定义直连（OpenAI 兼容接口） */
export type EmbeddingVendor = 'server_remote' | 'openai'

/**
 * 远程嵌入模型下拉项（getEmbeddingModels 返回结构）
 * `modelCode` 为投递到网关的模型编码；`dimension` 由服务端仅对嵌入模型下发
 */
export interface EmbeddingModelOption {
    modelId: string
    modelCode: string
    modelName: string
    dimension?: number
}

/**
 * 嵌入模型连通性测试结果（testEmbeddingConfig 返回结构）
 */
export interface TestEmbeddingResult {
    success: boolean
    /** 请求耗时（毫秒） */
    latencyMs: number
    /** 成功为向量维度摘要（维度与向量表不一致时含提示），失败为错误原文 */
    message: string
}

/**
 * 系统配置接口（Tauri IPC 版本）
 *
 * 单智能体（内置「运维助手」）：agentId 参数已移除，
 * workspacePath / soulContent / agentInitialized 均由后端读写 system_config；
 * 工具权限已写死，不再提供 toolPermissions / toolCategories API。
 */
const config = {
    /**
     * 查询系统初始化状态（模型配置是否完整）
     */
    getInitializedStatus() {
        return invokeCommand<boolean>('get_initialized_status')
    },
    /**
     * 查询智能体初始化状态
     */
    getAgentInitializedStatus({params = {}, config: _config = {}}: {params?: Record<string, unknown>, config?: Record<string, unknown>} = {}) {
        return invokeCommand<boolean>('get_agent_initialized_status', { ...params })
    },
    getConfigList({params = {}, config: _config = {}} = {}) {
        return invokeCommand<SystemConfigItem[]>('get_config_list', params)
    },
    async updateModelConfig({useRemoteModel, modelVendor, modelUrl, modelName, apiKey, modelMultimodal, localModelProviders, localModelHighList, params = {}, config: _config = {}}: {useRemoteModel?: boolean, modelVendor?: string, modelUrl?: string, modelName?: string, apiKey?: string, modelMultimodal?: boolean, localModelProviders?: LocalProviderVo[], localModelHighList?: LocalHighModelVo[], params?: Record<string, unknown>, config?: Record<string, unknown>} = {}) {
        return await invokeCommand('update_model_config', {
            useRemoteModel,
            modelVendor,
            modelUrl,
            modelName,
            apiKey,
            modelMultimodal,
            localModelProviders,
            localModelHighList,
            ...params,
        })
    },
    async updateWorkspaceConfig({workspacePath, params = {}, config: _config = {}}: {workspacePath?: string, params?: Record<string, unknown>, config?: Record<string, unknown>} = {}) {
        return await invokeCommand('update_workspace_config', {
            workspacePath,
            ...params,
        })
    },
    getWorkspaceConfig({params = {}, config: _config = {}}: {params?: Record<string, unknown>, config?: Record<string, unknown>} = {}) {
        return invokeCommand('get_workspace_config', { ...params })
    },
    getSoulContent({params = {}, config: _config = {}}: {params?: Record<string, unknown>, config?: Record<string, unknown>} = {}) {
        return invokeCommand('get_agent_soul_content', { ...params })
    },
    async updateSoulContent({content, params = {}, config: _config = {}}: {content: string, params?: Record<string, unknown>, config?: Record<string, unknown>}) {
        return await invokeCommand('update_agent_soul_content', {
            content,
            ...params,
        })
    },
    async setInitialized(initialized: boolean, {params = {}, config: _config = {}}: {params?: Record<string, unknown>, config?: Record<string, unknown>} = {}) {
        return await invokeCommand('set_agent_initialized', {
            initialized,
            ...params,
        })
    },
    /**
     * 更新系统配置（ReAct、定时任务等）
     */
    async updateSystemConfig({
        baseUrl: agentBaseUrl,
        reactMaxIterations,
        loopRepeatWarnAfter,
        loopRepeatStopAfter,
        loopRepeatIntervalMs,
        loopFailureWarnAfter,
        loopFailureStopAfter,
        loopIgnoreTools,
        loopRestartTools,
        sessionMinOriWindowSize,
        sessionShortSize,
        userAgreement,
        notifyDisplayEnabled,
        usageLevel,
        keyboardShortcuts,
        opsInspectionTimeoutMin,
        opsAlertCpuThreshold,
        opsAlertMemoryThreshold,
        opsAlertDiskThreshold,
        opsAlertConnThreshold,
        opsAlertThreadThreshold,
        opsAlertBandwidthThreshold,
        opsAlertSpikePercent,
        opsAlertNetSpikeFloorKbps,
        opsAlertDiskSpikeFloorKbps,
        opsAlertOfflineFailCount,
        opsAlertAutoHandle,
        opsAlertAutoFixScope,
        opsAlertFixRejectLevel,
        opsAlertAnalyzeRejectLevel,
        opsDbAutoHandle,
        opsDbAutoFixScope,
        opsDbFixRejectLevel,
        opsDbAnalyzeRejectLevel,
        opsCollectIntervalSec,
        opsUrlProbeEnabled,
        opsUrlProbeTimeoutSec,
        opsAggregateHourlyIntervalSec,
        opsAggregateDailyIntervalSec,
        opsPredictionIntervalSec,
        opsReportDailyTime,
        opsReportWeeklyTime,
        opsReportMonthlyTime,
        opsMetricRetentionHours,
        opsPredictionRetentionDays,
        opsAnalyzeDebounceMin,
        opsAnalyzeConcurrency,
        opsVirusProcFp,
        opsVirusLkmFp,
        opsVirusFilePattern,
        widgetHttpHeaderAllowlist,
        opsNotifyRouteCritical,
        opsNotifyRouteWarning,
        opsNotifyRouteInfo,
        opsDbConfirmLevel,
        opsDbReadOnlyEnabled,
        opsDbCollectIntervalSec,
        serverUrl,
        workspacePath,
        appVersion,
        agentInitialized,
        soulContent,
        params = {},
        config: _config = {}
    }: Record<string, any> = {}) {
        return await invokeCommand('update_system_config', {
            config: {
                baseUrl: agentBaseUrl,
                reactMaxIterations,
                loopRepeatWarnAfter,
                loopRepeatStopAfter,
                loopRepeatIntervalMs,
                loopFailureWarnAfter,
                loopFailureStopAfter,
                loopIgnoreTools,
                loopRestartTools,
                sessionMinOriWindowSize,
                sessionShortSize,
                userAgreement,
                notifyDisplayEnabled,
                usageLevel,
                keyboardShortcuts,
                opsInspectionTimeoutMin,
                opsAlertCpuThreshold,
                opsAlertMemoryThreshold,
                opsAlertDiskThreshold,
                opsAlertConnThreshold,
                opsAlertThreadThreshold,
                opsAlertBandwidthThreshold,
                opsAlertSpikePercent,
                opsAlertNetSpikeFloorKbps,
                opsAlertDiskSpikeFloorKbps,
                opsAlertOfflineFailCount,
                opsAlertAutoHandle,
                opsAlertAutoFixScope,
                opsAlertFixRejectLevel,
                opsAlertAnalyzeRejectLevel,
                opsDbAutoHandle,
                opsDbAutoFixScope,
                opsDbFixRejectLevel,
                opsDbAnalyzeRejectLevel,
                opsCollectIntervalSec,
                opsUrlProbeEnabled,
                opsUrlProbeTimeoutSec,
                opsAggregateHourlyIntervalSec,
                opsAggregateDailyIntervalSec,
                opsPredictionIntervalSec,
                opsReportDailyTime,
                opsReportWeeklyTime,
                opsReportMonthlyTime,
                opsMetricRetentionHours,
                opsPredictionRetentionDays,
                opsAnalyzeDebounceMin,
                opsAnalyzeConcurrency,
                opsVirusProcFp,
                opsVirusLkmFp,
                opsVirusFilePattern,
                widgetHttpHeaderAllowlist,
                opsNotifyRouteCritical,
                opsNotifyRouteWarning,
                opsNotifyRouteInfo,
                opsDbConfirmLevel,
                opsDbReadOnlyEnabled,
                opsDbCollectIntervalSec,
                serverUrl,
                workspacePath,
                appVersion,
                agentInitialized,
                soulContent,
            },
            ...params,
        })
    },
    /**
     * 获取支持的嵌入模型厂商列表
     */
    getEmbeddingVendors() {
        return invokeCommand('get_embedding_vendors')
    },
    /**
     * 查询远程网关启用中的嵌入模型列表（嵌入模型来源选「远程」时的下拉数据源）
     */
    getEmbeddingModels(): Promise<EmbeddingModelOption[]> {
        return invokeCommand<EmbeddingModelOption[]>('get_embedding_models')
    },
    /**
     * 测试嵌入模型连通性（发送测试文本，返回向量即成功；
     * 使用表单当前值，未保存也可测试；apiKey 留空时后端沿用已存密钥）
     */
    async testEmbeddingConfig({vendor, modelCode, modelUrl, apiKey, dimension, params = {}, config: _config = {}}: {vendor?: string, modelCode?: string, modelUrl?: string, apiKey?: string, dimension?: number, params?: Record<string, unknown>, config?: Record<string, unknown>} = {}) {
        return await invokeCommand<TestEmbeddingResult>('test_embedding_config', {
            config: {
                vendor,
                modelCode,
                modelUrl,
                apiKey,
                dimension,
            },
            ...params,
        })
    },
    /**
     * 获取可选择的对话模型列表（远程高质量模型 + 本地高档模型）
     */
    getChatModels(): Promise<ChatModelOption[]> {
        return invokeCommand<ChatModelOption[]>('get_chat_models')
    },
    /**
     * 测试自定义模型连通性（GET {url}/models，轻量无推理耗时；
     * 使用表单当前值，未保存也可测试；apiKey 留空且 apiKeySet=true 时后端按名称沿用已存密钥）
     */
    async testLocalModel({name, url, apiKey, apiKeySet, providerId, envKey, params = {}, config: _config = {}}: {name?: string, url?: string, apiKey?: string, apiKeySet?: boolean, providerId?: string, envKey?: string, params?: Record<string, unknown>, config?: Record<string, unknown>} = {}) {
        return await invokeCommand<TestLocalModelResult>('test_local_model', {
            config: {
                name,
                url,
                apiKey,
                apiKeyConfigured: Boolean(apiKeySet),
                providerId,
                envKey,
            },
            ...params,
        })
    },
    /**
     * 检查环境变量是否存在（内置供应商「留空使用环境认证」提示；仅返回变量名，不读值）
     */
    checkEnvKeys(keys: string[]): Promise<string[]> {
        return invokeCommand<string[]>('check_env_keys', { keys })
    },
    /**
     * 更新嵌入模型配置
     */
    async updateEmbeddingConfig({vendor, url, customUrl, modelCode, apiKey, dimension, params = {}, config: _config = {}}: {vendor?: string, url?: string, customUrl?: string, modelCode?: string, apiKey?: string, dimension?: number, params?: Record<string, unknown>, config?: Record<string, unknown>} = {}) {
        return await invokeCommand('update_embedding_config', {
            config: {
                vendor,
                modelUrl: customUrl ?? url,
                modelCode,
                apiKey,
                dimension,
            },
            ...params,
        })
    },
    // ---- 渠道配置（企微/飞书/微信），后端命令在 agent_config.rs ----
    async getWeComConfig() {
        const res: any = await invokeCommand('get_wecom_config')
        return {
            enabled: !!res?.enabled,
            botId: res?.agentId || res?.corpId || '',
            secretConfigured: !!res?.configured,
        }
    },
    async updateWeComConfig({enabled, botId, secret}: {enabled?: boolean, botId?: string, secret?: string}) {
        return await invokeCommand('update_wecom_config', {
            config: { enabled, agentId: botId, secret },
        })
    },
    async getFeishuConfig() {
        const res: any = await invokeCommand('get_feishu_config')
        return {
            enabled: !!res?.enabled,
            appId: res?.appId || '',
            appSecretConfigured: !!res?.configured,
            // 敏感值后端不回显明文：优先专用标志位，其次按回显值非空判断
            verificationTokenConfigured: !!(res?.verificationTokenConfigured ?? res?.verificationToken),
            encryptKeyConfigured: !!(res?.encryptKeyConfigured ?? res?.encryptKey),
            receiveIdType: res?.receiveIdType || 'chat_id',
            receiveId: res?.receiveId || '',
        }
    },
    async updateFeishuConfig({enabled, appId, appSecret, verificationToken, encryptKey, receiveIdType, receiveId}: {enabled?: boolean, appId?: string, appSecret?: string, verificationToken?: string, encryptKey?: string, receiveIdType?: string, receiveId?: string}) {
        return await invokeCommand('update_feishu_config', {
            config: { enabled, appId, appSecret, verificationToken, encryptKey, receiveIdType, receiveId },
        })
    },
    async getWeixinConfig() {
        const res: any = await invokeCommand('get_weixin_config')
        return {
            enabled: !!res?.enabled,
            baseUrl: res?.baseUrl || '',
            accountId: res?.accountId || '',
            userId: res?.userId || '',
            tokenConfigured: !!res?.configured,
            clientRunning: !!res?.clientRunning,
            // 运行期最近一次失败原因（后端 WeixinConfigVo.runtimeError）：此前被硬编码为空串，面板永远看不到
            runtimeError: res?.runtimeError || '',
            // 会话是否已失效（后端类型化标志，网关 errcode=-14）：Token 已保存 ≠ 会话可用
            sessionExpired: !!res?.sessionExpired,
        }
    },
    async updateWeixinConfig({enabled, baseUrl}: {enabled?: boolean, baseUrl?: string}) {
        return await invokeCommand('update_weixin_config', {
            config: { enabled, baseUrl },
        })
    },
    /**
     * 通用「消息展示」配置（task-85）：**对所有渠道生效**，不属于任何单一渠道。
     * 后端 task-84 冻结契约：`get_channel_display_config` → `{showThinkingSummary, showToolProgress}`，
     * `update_channel_display_config` ← 同形（`Option<bool>` + `serde(default)`：缺字段＝不覆盖）。
     * 回读严格 `=== true`：字段缺失 ⇒ false。
     */
    async getChannelDisplayConfig() {
        const res: any = await invokeCommand('get_channel_display_config')
        return {
            showThinkingSummary: res?.showThinkingSummary === true,
            showToolProgress: res?.showToolProgress === true,
        }
    },
    async updateChannelDisplayConfig({showThinkingSummary, showToolProgress}: {showThinkingSummary?: boolean, showToolProgress?: boolean}) {
        return await invokeCommand('update_channel_display_config', {
            config: { showThinkingSummary, showToolProgress },
        })
    },
    async startWeixinQrLogin() {
        const res: any = await invokeCommand('start_weixin_qr_login')
        return {
            status: res?.uuid ? 'waiting' : 'idle',
            qrcode: res?.qrUrl || '',
            qrcodeUrl: res?.qrUrl || '',
            tokenConfigured: false,
        }
    },
    async getWeixinQrLoginStatus() {
        const res: any = await invokeCommand('get_weixin_qr_login_status')
        const statusMap: Record<string, string> = {
            not_started: 'idle',
            waiting: 'waiting',
            scanned: 'scanned',
            success: 'confirmed',
            failed: 'failed',
            cancelled: 'idle',
        }
        return {
            status: statusMap[String(res?.status || 'not_started')] || 'idle',
            qrcode: res?.qrUrl || '',
            qrcodeUrl: res?.qrUrl || '',
            tokenConfigured: String(res?.status) === 'success',
        }
    },
    // ---- 工具权限 ----
    getToolCategories({params = {}}: {params?: Record<string, unknown>} = {}) {
        return invokeCommand('get_tool_categories', { ...params })
    },
    getToolPermissions({params = {}}: {params?: Record<string, unknown>} = {}) {
        return invokeCommand('get_tool_permissions', { ...params })
    },
    async updateToolPermissions({permissions, params = {}}: {permissions: Record<string, unknown>, params?: Record<string, unknown>}) {
        return await invokeCommand('update_tool_permissions', {
            permissions,
            ...params,
        })
    },
}
export default config
