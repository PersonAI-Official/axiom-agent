/**
 * Mock 静态数据
 *
 * 为保留的 Tauri IPC 命令提供静态返回数据，供 mock 模式使用。
 * 数据结构与 Rust 端 Res<T>.data 一致（invokeCommand 会自动解包）。
 */

// ============================================================
// 系统配置相关
// ============================================================

export const mockConfigList = [
    { id: '1', configKey: 'baseUrl', configValue: 'http://127.0.0.1:12738' },
    { id: '2', configKey: 'reactMaxIterations', configValue: '50' },
    { id: '3', configKey: 'sessionShortSize', configValue: '12' },
    { id: '4', configKey: 'sessionMinOriWindowSize', configValue: '3' },
    { id: '6', configKey: 'modelVendor', configValue: 'server_remote' },
    { id: '7', configKey: 'embeddingVendor', configValue: 'server_remote' },
    { id: '7-2', configKey: 'embeddingModelCode', configValue: 'bge-m3' },
    { id: '7-3', configKey: 'embeddingModelUrl', configValue: '' },
    { id: '7-4', configKey: 'embeddingApiKey', configValue: '' },
    { id: '7-5', configKey: 'embeddingDimension', configValue: '1024' },
    { id: '8', configKey: 'systemId', configValue: 'mock-system-id' },
    { id: '14', configKey: 'userAgreement', configValue: 'true' },
    { id: '19', configKey: 'serverUrl', configValue: 'https://personai.chat/person-ai-index' },
    { id: '24', configKey: 'appVersion', configValue: '1.1.0' },
    { id: '25', configKey: 'opsCollectIntervalSec', configValue: '60' },
    { id: '26', configKey: 'workspacePath', configValue: '' },
    { id: '28', configKey: 'agentInitialized', configValue: 'false' },
    { id: '30', configKey: 'opsInspectionTimeoutMin', configValue: '30' },
    { id: '32', configKey: 'opsAlertCpuThreshold', configValue: '90' },
    { id: '33', configKey: 'opsAlertMemoryThreshold', configValue: '85' },
    { id: '34', configKey: 'opsAlertDiskThreshold', configValue: '85' },
    { id: '47', configKey: 'opsAlertSpikePercent', configValue: '300' },
    { id: '48', configKey: 'opsAlertNetSpikeFloorKbps', configValue: '1024' },
    { id: '49', configKey: 'opsAlertDiskSpikeFloorKbps', configValue: '5120' },
    { id: '35', configKey: 'opsAlertOfflineFailCount', configValue: '3' },
    { id: '36', configKey: 'opsMetricRetentionHours', configValue: '24' },
    { id: '44', configKey: 'opsPredictionRetentionDays', configValue: '90' },
    { id: '37', configKey: 'opsAnalyzeDebounceMin', configValue: '30' },
    { id: '38', configKey: 'opsAnalyzeConcurrency', configValue: '2' },
    { id: '39', configKey: 'soulContent', configValue: '' },
    { id: '45', configKey: 'opsAggregateHourlyIntervalSec', configValue: '3600' },
    { id: '46', configKey: 'opsAggregateDailyIntervalSec', configValue: '86400' },
    { id: '47', configKey: 'opsPredictionIntervalSec', configValue: '86400' },
    { id: '48', configKey: 'opsReportDailyTime', configValue: '00:05' },
    { id: '49', configKey: 'opsReportWeeklyTime', configValue: '00:10' },
    { id: '50', configKey: 'opsReportMonthlyTime', configValue: '00:15' },
    {
        id: '51',
        configKey: 'localModelProviders',
        configValue: JSON.stringify([
            {
                id: 'mock-provider-local',
                name: '本地部署',
                url: 'http://localhost:11434/v1',
                apiKey: '',
                protocol: 'openai',
                models: [
                    { code: 'qwen2.5:72b', name: 'Qwen2.5 72B', tier: 'high', multimodal: true, contextLength: 32768 },
                    { code: 'qwen2.5:32b', name: 'Qwen2.5 32B', tier: 'low', multimodal: false, contextLength: 32768 },
                ],
            },
        ]),
    },
]

export const mockChatModels = [
    { code: 'deepseek-v3', name: 'DeepSeek V3', contextLength: 65536, multimodal: true, type: 'remote', vendor: 'DeepSeek', rate: 0.39 },
    { code: 'qwen-max', name: '通义千问 Max', contextLength: 32768, multimodal: true, type: 'remote', vendor: '通义千问', rate: 0.77 },
    { code: 'qwen2.5:72b', name: 'Qwen2.5 72B', contextLength: 32768, multimodal: true, type: 'local', vendor: '本地部署', tier: 'high' },
    { code: 'qwen2.5:32b', name: 'Qwen2.5 32B', contextLength: 32768, multimodal: false, type: 'local', vendor: '本地部署', tier: 'low' },
]

export const mockEmbeddingVendors = [
    { code: 'openai', desc: 'OpenAI', embeddingModel: 'text-embedding-3-small' },
    { code: 'doubao', desc: '豆包', embeddingModel: 'doubao-embedding' },
    { code: 'glm', desc: '智谱 GLM', embeddingModel: 'embedding-3' },
]

/** 远程启用中的嵌入模型（getEmbeddingModels 返回结构） */
export const mockEmbeddingModels = [
    { modelId: 'emb-bge-m3', modelCode: 'bge-m3', modelName: 'BGE-M3 文本向量', dimension: 1024 },
    { modelId: 'emb-text-v4', modelCode: 'text-embedding-v4', modelName: '通义 text-embedding-v4', dimension: 1024 },
]

// ============================================================
// 认证相关
// ============================================================

export const mockServerAuthStatus = {
    configured: true,
    loggedIn: true,
    baseUrl: 'http://127.0.0.1:12738',
    clientName: 'mock-client',
    authorizedClientId: 'mock-client-id',
    authorizedClientName: 'Mock 用户',
}

export const mockTokenStatus = {
    hasToken: true,
    valid: true,
    expired: false,
    expiresAt: '2027-01-01T00:00:00',
    expiresIn: 86400 * 365,
    subject: 'mock-user',
    role: 'admin',
}

export const mockAccountInfo = {
    username: 'Mock 用户',
    vipLevel: 1,
    remainingTokens: 999999,
}
