import { invokeCommand } from '@/utils/invoke'

export interface SkillListItem {
    id: string
    name: string
    description: string
    createTime?: string
    updateTime?: string
}

export interface SkillPage {
    records: SkillListItem[]
    total: number
    page: number
    size: number
}

export interface SkillDetail {
    id: string
    name: string
    description: string
    content: string
    resources: string[]
    createTime?: string
    updateTime?: string
}

export interface RemoteSkillItem {
    id: string
    skillName: string
    description?: string
    tags?: string
    sourceType?: string
    sourceGitUrl?: string
    downloadCount?: number
    installed?: boolean
}

export interface RemoteSkillPage {
    records: RemoteSkillItem[]
    total: number
    page: number
    size: number
}

export interface LocalSkillImportResult {
    imported: string[]
    skipped: string[]
}

const skill = {
    page(params: { keyword?: string; page?: number; size?: number } = {}) {
        return invokeCommand<SkillPage>('page_skills', params)
    },
    list() {
        return invokeCommand<SkillListItem[]>('list_skills')
    },
    getById(id: string) {
        return invokeCommand<SkillDetail>('get_skill_by_id', { id })
    },
    remove(id: string) {
        return invokeCommand<void>('delete_skill', { id })
    },
    searchRemote(params: { keyword?: string; page?: number; size?: number } = {}) {
        return invokeCommand<RemoteSkillPage>('search_remote_skills', params)
    },
    installRemote(skillId: string) {
        return invokeCommand<string>('install_remote_skill', { skillId })
    },
    importLocal(params: { path: string }) {
        return invokeCommand<LocalSkillImportResult>('import_local_skill', params)
    },
}

export default skill
