import { invokeCommand, invokeRaw } from '@/utils/invoke'
import { ElMessage } from 'element-plus'

/** 皮肤已存在（后端返回 409），调用方确认后携带 overwrite 重试 */
export class SkinExistsError extends Error {
    constructor(message: string) {
        super(message)
        this.name = 'SkinExistsError'
    }
}

const invokeInstall = async (command: string, args: Record<string, unknown>): Promise<SkinInfo> => {
    const res = await invokeRaw<SkinInfo>(command, args)
    if (res.code === 200) return res.data as SkinInfo
    if (res.code === 409) throw new SkinExistsError(res.msg)
    ElMessage.error(res.msg || '皮肤安装失败')
    throw new Error(res.msg || '皮肤安装失败')
}

export interface SkinInfo {
    id: string
    name: string
    version: string
    author?: string
    description?: string
    tags: string[]
    tagline?: string | null
    hasPreview: boolean
    isBuiltin: boolean
    isActive: boolean
    previewUrl?: string
    error?: string | null
}

export interface SkinFont {
    name: string
    file: string
    target?: string
}

export interface SkinResources {
    backgrounds?: Record<string, string>
    fonts?: SkinFont[]
    sounds?: Record<string, string>
    icons?: Record<string, string>
    /** 品牌图片资源：banner（首页横幅）、polaroid（角落拍立得照片） */
    images?: Record<string, string>
}

export interface SkinJson {
    id: string
    name: string
    version: string
    author?: string
    description?: string
    tags?: string[]
    schemaVersion?: number
    preview?: string
    colors?: Record<string, string>
    layout?: Record<string, string>
    resources?: SkinResources
    /** 品牌文案：heroTitle/heroSubtitle（首页横幅标语）、slogan（右上口号）、tagline（皮肤副标题）、inputPlaceholder（输入框占位）、watermark（平铺水印）、polaroidCaption（拍立得题字） */
    texts?: Record<string, string>
}

export interface SkinData {
    info: SkinInfo
    skinJson: SkinJson
}

export interface MarketSkin {
    id: string
    name: string
    version: string
    author?: string
    description?: string
    tags: string[]
    previewUrl?: string
    downloadUrl?: string
    fileSize: number
    downloadCount: number
}

export interface MarketSkinPage {
    list: MarketSkin[]
    total: number
    page: number
    size: number
}

/**
 * 皮肤管理接口（Tauri IPC 版本）
 */
const skin = {
    list() {
        return invokeCommand<SkinInfo[]>('list_skins')
    },
    get(id: string) {
        return invokeCommand<SkinData>('get_skin', { id })
    },
    getActive() {
        return invokeCommand<SkinData>('get_active_skin')
    },
    activate(id: string) {
        return invokeCommand<null>('activate_skin', { id })
    },
    install(zipBytes: number[], overwrite = false) {
        return invokeInstall('install_skin', { zipBytes, overwrite })
    },
    importFromPath(zipPath: string, overwrite = false) {
        return invokeInstall('import_skin', { zipPath, overwrite })
    },
    installFiles(params: { skinJson: string, previewPng?: number[] }) {
        return invokeCommand<SkinInfo>('install_skin_files', params)
    },
    save(params: { id: string, skinJson: string }) {
        return invokeCommand<SkinInfo>('save_skin', params)
    },
    create(params: { name: string, skinJson?: string }) {
        return invokeCommand<SkinInfo>('create_skin', params)
    },
    uninstall(id: string) {
        return invokeCommand<null>('uninstall_skin', { id })
    },
    /** 导出皮肤 zip；传入 savePath 时由后端直接写入该路径（返回的字节可忽略） */
    exportZip(id: string, savePath?: string) {
        return invokeCommand<number[]>('export_skin', { id, savePath })
    },
    readResource(id: string, path: string) {
        return invokeCommand<number[]>('read_skin_resource', { id, path })
    },
    writeResource(params: { id: string, path: string, bytes: number[] }) {
        return invokeCommand<null>('write_skin_resource', params)
    },
    listMarket(params: { tags?: string[], keyword?: string, page?: number, size?: number } = {}) {
        const { tags, keyword, ...rest } = params
        return invokeCommand<MarketSkinPage>('list_market_skins', {
            ...rest,
            ...(keyword ? { keyword } : {}),
            ...(tags && tags.length ? { tags: tags.join(',') } : {})
        })
    },
    getMarket(id: string) {
        return invokeCommand<MarketSkin>('get_market_skin', { id })
    },
    downloadMarket(id: string) {
        return invokeCommand<number[]>('download_market_skin', { id })
    },
    aiGenerate(params: { description: string }) {
        return invokeCommand<SkinInfo>('ai_generate_skin', params)
    }
}

export default skin
