import { invokeCommand } from '@/utils/invoke'

/**
 * 密钥管理接口（Tauri IPC 版本）
 */
const secretKey = {
    list() {
        return invokeCommand('list_secret_keys')
    },
    async add({ name, content, description, params = {}, config: _config = {} }: any = {}) {
        return await invokeCommand('add_secret_key', {
            name,
            content,
            description,
            ...params,
        })
    },
    async updateBasicInfo({ id, name, description, params = {}, config: _config = {} }: any = {}) {
        return await invokeCommand('update_secret_key_basic', {
            id,
            name,
            description,
            ...params,
        })
    },
    async updateContent({ id, content, params = {}, config: _config = {} }: any = {}) {
        return await invokeCommand('update_secret_key_content', {
            id,
            content,
            ...params,
        })
    },
    async deleteById({ id, params = {}, config: _config = {} }: any = {}) {
        return await invokeCommand('delete_secret_key', { id, ...params })
    }
}

export default secretKey
