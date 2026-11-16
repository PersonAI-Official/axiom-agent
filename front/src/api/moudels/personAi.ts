import { invokeCommand } from '@/utils/invoke'

/** Person-AI Provider 能力编码（与后端 ALL_CAPABILITIES 对齐） */
export type PersonAiCapability =
    | 'modelGateway'
    | 'embedding'
    | 'search'
    | 'multimedia'
    | 'agentSite'
    | 'voice'
    | 'skinMarket'
    | 'remoteSkills'
    | 'serverNotifications'
    | 'feedback'
    | 'credits'

export interface PersonAiStatus {
    /** 是否选中 Person-AI Provider */
    enabled: boolean
    /** 是否具备完整登录凭据 */
    loggedIn: boolean
    baseUrl: string
    name: string
    clientName: string
    capabilities: PersonAiCapability[]
}

export interface PersonAiProviderUpdate {
    enabled?: boolean
    baseUrl?: string
}

const personAi = {
    getStatus() {
        return invokeCommand<PersonAiStatus>('get_person_ai_status')
    },
    updateProvider(payload: PersonAiProviderUpdate) {
        return invokeCommand<PersonAiStatus>('update_person_ai_provider', { req: payload })
    },
}

export default personAi
