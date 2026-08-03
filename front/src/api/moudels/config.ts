import { invokeCommand } from '@/utils/invoke'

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
        return invokeCommand('get_config_list', params)
    },
    async updateModelConfig({modelVendor, modelUrl, modelName, apiKey, modelMultimodal, params = {}, config: _config = {}} = {}) {
        return await invokeCommand('update_model_config', {
            modelVendor,
            modelUrl,
            modelName,
            apiKey,
            modelMultimodal,
            ...params,
        })
    },
    async updateWorkspaceConfig({workspacePath, params = {}, config: _config = {}} = {}) {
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
        sessionMinOriWindowSize,
        sessionShortSize,
        sessionMaxWindowToken,
        reactMaxLoopToken,
        userAgreementAccepted,
        opsInspectionEnabled,
        opsInspectionTimeoutMin,
        opsInspectionAutoAlert,
        opsAlertCpuThreshold,
        opsAlertMemoryThreshold,
        opsAlertDiskThreshold,
        opsAlertOfflineFailCount,
        opsCollectIntervalSec,
        opsMetricRetentionHours,
        opsPredictionRetentionDays,
        opsAnalyzeDebounceMin,
        opsAnalyzeConcurrency,
        opsScriptConfirmLevel,
        serverUrl,
        workspacePath,
        appVersion,
        agentInitialized,
        soulContent,
        params = {},
        config: _config = {}
    } = {}) {
        return await invokeCommand('update_system_config', {
            config: {
                baseUrl: agentBaseUrl,
                reactMaxIterations,
                sessionMinOriWindowSize,
                sessionShortSize,
                sessionMaxWindowToken,
                reactMaxLoopToken,
                userAgreementAccepted,
                opsInspectionEnabled,
                opsInspectionTimeoutMin,
                opsInspectionAutoAlert,
                opsAlertCpuThreshold,
                opsAlertMemoryThreshold,
                opsAlertDiskThreshold,
                opsAlertOfflineFailCount,
                opsCollectIntervalSec,
                opsMetricRetentionHours,
                opsPredictionRetentionDays,
                opsAnalyzeDebounceMin,
                opsAnalyzeConcurrency,
                opsScriptConfirmLevel,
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
     * 获取支持的对话模型列表
     */
    getChatModels() {
        return invokeCommand('get_chat_models')
    },
    /**
     * 更新嵌入模型配置
     */
    async updateEmbeddingConfig({vendor, url, customUrl, modelCode, apiKey, dimension, params = {}, config: _config = {}} = {}) {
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
}
export default config
