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
    create(payload: { name: string; description?: string; content?: string }) {
        return invokeCommand<string>('create_skill', { req: payload })
    },
    update(payload: { id: string; name?: string; description?: string }) {
        return invokeCommand<void>('update_skill', { req: payload })
    },
    updateContent(payload: { id: string; content: string }) {
        return invokeCommand<void>('update_skill_content', { req: payload })
    },
    remove(id: string) {
        return invokeCommand<void>('delete_skill', { id })
    },
}

export default skill
