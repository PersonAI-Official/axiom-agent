import { invokeCommand } from '@/utils/invoke'

/** 插件客户端 Linux/Windows 安装包（与后端 PluginClientPackage serde camelCase 一致） */
export interface PluginClientPackage {
    /** 平台编码（110: Windows x86 / 120: Windows x86_64 / 130: Windows arm64 /
     *  310: Linux x86 / 320: Linux x86_64 / 330: Linux arm64） */
    osType: number
    /** 平台展示名：Windows x86 / Windows x86_64 / Windows ARM64 / Linux x86 / Linux x86_64 / Linux ARM64 */
    osName: string
    /** 安装包原始文件名（可为空） */
    fileName: string
}

/** 插件客户端检查结果（与后端 PluginClientInfo serde camelCase 一致；
 * available=false 表示无可下载版本（未登录 / 404 / 网络异常），下载区隐藏 */
export interface PluginClientInfo {
    available: boolean
    /** 版本号（已去 v 前缀） */
    version: string
    /** 版本 ID（下载时按此实时查询签名下载地址） */
    versionId: string
    packages: PluginClientPackage[]
}

const pluginClient = {
    /** 检查插件客户端最新版本（服务端无可查版本时返回 available=false，不报错） */
    check({ params = {}, config: _config = {} } = {}) {
        return invokeCommand<PluginClientInfo>('plugin_client_check', params)
    },
    /** 按版本 + 平台实时获取签名下载地址（临时地址，须立即使用） */
    downloadUrl({ params = {}, config: _config = {} } = {}) {
        return invokeCommand<string>('plugin_client_download_url', params)
    },
}

export default pluginClient