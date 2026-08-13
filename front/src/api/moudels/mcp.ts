import { invokeCommand } from '@/utils/invoke'

export interface McpServerItem {
    id: string
    name: string
    rawConfig: string
    transportType: string
    enabled: boolean
    connected: boolean
    toolCount: number
    createTime?: string
    updateTime?: string
}

export interface McpServerSaveParams {
    id?: string
    rawConfig: string
    enabled?: boolean
}

export interface McpToolItem {
    name: string
    description?: string
}

export interface McpRuntimeStatus {
    nodeVersion?: string
    npmReady: boolean
    pythonVersion?: string
    uvVersion?: string
}

/**
 * MCP Server 管理接口（Tauri IPC 版本）
 */
const mcp = {
    list(): Promise<McpServerItem[]> {
        return invokeCommand('list_mcp_servers')
    },
    add(params: McpServerSaveParams): Promise<McpServerItem> {
        return invokeCommand('add_mcp_server', { params })
    },
    update(params: McpServerSaveParams): Promise<McpServerItem> {
        return invokeCommand('update_mcp_server', { params })
    },
    deleteById(id: string): Promise<void> {
        return invokeCommand('delete_mcp_server', { id })
    },
    setEnabled(id: string, enabled: boolean): Promise<McpServerItem> {
        return invokeCommand('set_mcp_server_enabled', { id, enabled })
    },
    testConnection(rawConfig: string): Promise<McpToolItem[]> {
        return invokeCommand('test_mcp_connection', { rawConfig })
    },
    refresh(id: string): Promise<McpToolItem[]> {
        return invokeCommand('refresh_mcp_server', { id })
    },
    authorize(id: string): Promise<McpToolItem[]> {
        return invokeCommand('authorize_mcp_server', { id })
    },
    cancelAuthorize(id: string): Promise<void> {
        return invokeCommand('cancel_mcp_authorize', { id })
    },
    listTools(id: string): Promise<McpToolItem[]> {
        return invokeCommand('list_mcp_server_tools', { id })
    },
    getRuntimeStatus(): Promise<McpRuntimeStatus> {
        return invokeCommand('get_mcp_runtime_status')
    },
    installNpm(): Promise<McpRuntimeStatus> {
        return invokeCommand('install_mcp_npm')
    },
    installUv(): Promise<McpRuntimeStatus> {
        return invokeCommand('install_mcp_uv')
    }
}

export default mcp
