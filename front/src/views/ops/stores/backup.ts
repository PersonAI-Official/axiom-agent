import { defineStore } from 'pinia'
import { ref, computed } from 'vue'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'
import type { OpsRemoteBackupEntry } from '@/api/moudels/ops'
import type { BackupEntry, BackupChangeType } from '../types'
import { parseMetricTime } from './servers'

const $api = apiList as { ops: typeof opsApi }

/** 后端备份条目 → 前端 BackupEntry（索引不含文件大小，sizeKb 置 0 页面不展示） */
function toBackupEntry(vo: OpsRemoteBackupEntry): BackupEntry {
    return {
        id: vo.fileUuid,
        serverId: vo.serverId,
        server: vo.serverName || vo.serverId,
        filePath: vo.filePath,
        changeType: (vo.changeType || 'modified') as BackupChangeType,
        modifyCount: vo.modifyCount,
        sizeKb: 0,
        lastBackupTime: parseMetricTime(vo.lastBackupTime),
    }
}

/** 恢复/预览取 old 版本（回滚到变更前内容）；added 变更无 old 版本取 new */
export function backupVersionOf(changeType: BackupChangeType): 'old' | 'new' {
    return changeType === 'added' ? 'new' : 'old'
}

// 文件备份：ops_backup_* 命令对接；变更类型/关键字量小走本地过滤
export const useOpsBackupStore = defineStore('opsBackup', () => {
    const entries = ref<BackupEntry[]>([])
    const keyword = ref('')
    const changeTypes = ref<BackupChangeType[]>([])

    const filtered = computed(() => {
        const kw = keyword.value.trim().toLowerCase()
        return entries.value
            .filter(
                (e) =>
                    !kw ||
          e.filePath.toLowerCase().includes(kw) ||
          e.server.toLowerCase().includes(kw)
            )
            .filter((e) => !changeTypes.value.length || changeTypes.value.includes(e.changeType))
            .sort((a, b) => b.lastBackupTime - a.lastBackupTime)
    })

    async function load() {
        const list = await $api.ops.backupList()
        entries.value = list.map(toBackupEntry)
    }

    /** 读取备份版本内容（内容预览弹窗） */
    async function content(e: BackupEntry): Promise<string> {
        return $api.ops.backupContent(e.id, backupVersionOf(e.changeType))
    }

    /** 直连恢复到来源服务器原路径（回滚到变更前内容）；恢复前后端自动再备份当前内容 */
    async function restore(id: string): Promise<boolean> {
        const e = entries.value.find((x) => x.id === id)
        if (!e) return false
        await $api.ops.backupRestore(
            e.id,
            backupVersionOf(e.changeType),
            `恢复 ${e.filePath} 至 ${e.server}`
        )
        return true
    }

    return { entries, keyword, changeTypes, filtered, load, content, restore }
})
