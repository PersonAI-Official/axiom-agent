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

/**
 * 标记最近一次下载是否由左下角更新提示（UpdateNotification）发起。
 * AboutPanel 监听到 downloaded 事件时据此跳过自身的安装确认弹窗，避免双重弹窗。
 */
let toastOwnedDownload = false

export function markToastOwnedDownload(owned: boolean): void {
    toastOwnedDownload = owned
}

export function isToastOwnedDownload(): boolean {
    return toastOwnedDownload
}

export default updater
