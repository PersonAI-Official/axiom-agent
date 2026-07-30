import { invokeCommand } from '@/utils/invoke'
import router from '@/config/router'

const resolveAgentId = () => {
    const routeParam = router.currentRoute.value?.params?.agentId
    if (Array.isArray(routeParam)) {
        return routeParam[0] ? String(routeParam[0]) : ''
    }
    if (routeParam) {
        return String(routeParam)
    }
    return ''
}

/**
 * 系统配置接口（Tauri IPC 版本）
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
    getAgentInitializedStatus({agentId, params = {}, config: _config = {}}: {agentId?: string, params?: Record<string, unknown>, config?: Record<string, unknown>} = {}) {
        const resolvedAgentId = agentId || resolveAgentId()
        return invokeCommand<boolean>('get_agent_initialized_status', { agentId: resolvedAgentId, ...params })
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
    async updateWorkspaceConfig({agentId, workspacePath, params = {}, config: _config = {}} = {}) {
        const resolvedAgentId = agentId || resolveAgentId()
        return await invokeCommand('update_workspace_config', {
            agentId: resolvedAgentId,
            workspacePath,
            ...params,
        })
    },
    getWorkspaceConfig({agentId, params = {}, config: _config = {}}: {agentId?: string, params?: Record<string, unknown>, config?: Record<string, unknown>} = {}) {
        const resolvedAgentId = agentId || resolveAgentId()
        return invokeCommand('get_workspace_config', { agentId: resolvedAgentId, ...params })
    },
    getSoulContent({agentId, params = {}, config: _config = {}}: {agentId?: string, params?: Record<string, unknown>, config?: Record<string, unknown>} = {}) {
        const resolvedAgentId = agentId || resolveAgentId()
        return invokeCommand('get_agent_soul_content', { agentId: resolvedAgentId, ...params })
    },
    async updateSoulContent({agentId, content, params = {}, config: _config = {}}: {agentId?: string, content: string, params?: Record<string, unknown>, config?: Record<string, unknown>} = {}) {
        const resolvedAgentId = agentId || resolveAgentId()
        return await invokeCommand('update_agent_soul_content', {
            agentId: resolvedAgentId,
            content,
            ...params,
        })
    },
    async setInitialized(initialized: boolean, {agentId, params = {}, config: _config = {}}: {agentId?: string, params?: Record<string, unknown>, config?: Record<string, unknown>} = {}) {
        const resolvedAgentId = agentId || resolveAgentId()
        return await invokeCommand('set_agent_initialized', {
            agentId: resolvedAgentId,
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
                userAgreement: userAgreementAccepted,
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
    /**
     * 获取工具分类树（大类-工具），供前端渲染权限配置树
     */
    getToolCategories({agentId, params = {}, config: _config = {}}: {agentId?: string, params?: Record<string, unknown>, config?: Record<string, unknown>} = {}) {
        const resolvedAgentId = agentId || resolveAgentId()
        return invokeCommand('get_tool_categories', { agentId: resolvedAgentId, ...params })
    },
    /**
     * 获取工具权限配置
     */
    getToolPermissions({agentId, params = {}, config: _config = {}}: {agentId?: string, params?: Record<string, unknown>, config?: Record<string, unknown>} = {}) {
        const resolvedAgentId = agentId || resolveAgentId()
        return invokeCommand('get_tool_permissions', { agentId: resolvedAgentId, ...params })
    },
    /**
     * 更新工具权限配置（整体覆盖）
     */
    async updateToolPermissions({agentId, permissions, params = {}, config: _config = {}} = {}) {
        const resolvedAgentId = agentId || resolveAgentId()
        return await invokeCommand('update_tool_permissions', {
            agentId: resolvedAgentId,
            permissions,
            ...params,
        })
    },
}
export default config
