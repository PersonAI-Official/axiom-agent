// 是否运行在 Tauri 桌面环境（纯浏览器 dev 时走 mock 数据）
export const isDesktop = () =>
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window
