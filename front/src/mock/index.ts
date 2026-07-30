/**
 * Mock 模式入口
 *
 * 通过环境变量 VITE_MOCK 判断是否启用 Mock 模式。
 * 启用时，所有 Tauri IPC 调用将被静态数据替代。
 */

/** 是否启用 Mock 模式 */
export const isMock = import.meta.env.VITE_MOCK === 'true'

if (isMock) {
     
    console.log(
        '%c[Mock Mode] 已启用 Mock 模式，所有数据来源为静态数据',
        'color: #5E17EB; font-weight: bold; font-size: 14px;'
    )
}
