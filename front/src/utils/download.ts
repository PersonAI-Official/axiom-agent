/**
 * 将文本内容保存为本地文件（供 JSON / Markdown 等导出使用）。
 * Tauri WebView2 不处理 <a download> 下载，优先使用 File System Access API 保存，
 * 用户取消保存对话框或 API 不可用时回退为 Blob 链接下载。
 */
export async function downloadTextFile(fileName: string, content: string, mime = 'text/plain') {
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
