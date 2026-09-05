import { invokeCommand } from '@/utils/invoke'

export interface UpdateStatus {
    type:
        | 'idle'
        | 'checking'
        | 'upToDate'
        | 'updateAvailable'
        | 'downloading'
        | 'downloaded'
        | 'installing'
        | 'error'
    version?: string
    versionId?: string
    releaseDate?: string
    progress?: number
    filePath?: string
    message?: string
}

const updater = {
    getAppVersion({ params = {}, config: _config = {} } = {}) {
        return invokeCommand<string>('get_app_version', params)
    },
    checkUpdate({ params = {}, config: _config = {} } = {}) {
        return invokeCommand<UpdateStatus>('check_update', params)
    },
    startDownloadUpdate({ params = {}, config: _config = {} } = {}) {
        return invokeCommand<boolean>('start_download_update', params)
    },
    applyUpdate({ params = {}, config: _config = {} } = {}) {
        return invokeCommand<boolean>('apply_update', params)
    },
    getUpdateStatus({ params = {}, config: _config = {} } = {}) {
        return invokeCommand<UpdateStatus>('get_update_status', params)
    },
}

export default updater
