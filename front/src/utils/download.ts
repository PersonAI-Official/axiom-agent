/**
 * 将文本内容保存为本地文件（供 JSON / Markdown 等导出使用）。
 * Tauri 桌面端使用原生保存对话框 + 后端写文件（WebView2 的 File System Access API
 * 在系统目录下会被 tauri.localhost 源拒绝）；浏览器环境优先 File System Access API，
 * 用户取消保存对话框或 API 不可用时回退为 Blob 链接下载。
 */
import { save as saveDialog } from '@tauri-apps/plugin-dialog'
import { invokeCommand } from '@/utils/invoke'
import { isTauri } from '@/utils/tauri'

export async function downloadTextFile(fileName: string, content: string, mime = 'text/plain') {
    if (isTauri) {
        const ext = fileName.includes('.') ? fileName.split('.').pop()! : 'txt'
        const savePath = await saveDialog({
            title: '导出文件',
            defaultPath: fileName,
            filters: [{ name: '导出文件', extensions: [ext] }],
        })
        if (!savePath) return // 用户取消
        await invokeCommand<string>('save_text_to_path', { savePath, content })
        return
    }
    if (typeof window.showSaveFilePicker === 'function') {
        try {
            const handle = await window.showSaveFilePicker({
                suggestedName: fileName,
                types: [{ description: '导出文件', accept: { [mime]: ['.json', '.md', '.txt'] } }],
            })
            const writable = await handle.createWritable()
            await writable.write(content)
            await writable.close()
            return
        } catch (e) {
            // 用户取消保存对话框，不视为错误
            if (e instanceof DOMException && e.name === 'AbortError') return
            // 其他异常回退到 Blob 下载
        }
    }
    const blob = new Blob([content], { type: `${mime};charset=utf-8` })
    const url = URL.createObjectURL(blob)
    const a = document.createElement('a')
    a.href = url
    a.download = fileName
    document.body.appendChild(a)
    a.click()
    document.body.removeChild(a)
    URL.revokeObjectURL(url)
}
