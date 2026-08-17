// 侧效样式导入的模块声明（noUncheckedSideEffectImports 下避免 TS2307）
declare module '*.css'
declare module '*.scss'

// Tauri WebView2 下的 File System Access API（导出保存文件用）
interface Window {
    showSaveFilePicker?: (options?: {
        suggestedName?: string
        types?: Array<{ description?: string; accept: Record<string, string[]> }>
    }) => Promise<{
        createWritable: () => Promise<{
            write: (data: string | Blob) => Promise<void>
            close: () => Promise<void>
        }>
    }>
}
