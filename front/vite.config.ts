import {defineConfig, loadEnv, type Plugin} from 'vite'
import vue from '@vitejs/plugin-vue'
//导入包
import eslintPlugin from 'vite-plugin-eslint'
import path from 'path'
import fs from 'fs'
import {createSvgIconsPlugin} from 'vite-plugin-svg-icons'
import AutoImport from 'unplugin-auto-import/vite'
import Components from 'unplugin-vue-components/vite'
import {ElementPlusResolver} from 'unplugin-vue-components/resolvers'

/**
 * Vite 启动后，将实际监听端口写入文件，供 Tauri 后端读取并使用正确的 devUrl。
 * 解决端口被占用时 Vite 自动 +1 但 Tauri 仍使用原端口的问题。
 */
function vitePortWriter(): Plugin {
    const portFile = path.resolve(__dirname, '../src-tauri/.vite-dev-port')
    return {
        name: 'vite-port-writer',
        configureServer(server) {
            // 立即写入配置端口，确保文件存在（即使后续被覆盖）
            const configuredPort = Number(server.config.server.port) || 8083
            fs.writeFileSync(portFile, String(configuredPort))
            console.log(`\n  ➜  Configured port: ${configuredPort} (written to ${portFile})\n`)

            // 监听 listening 事件获取实际端口（端口被占用时 Vite 会自动 +1）
            const httpServer = server.httpServer
            if (httpServer) {
                httpServer.once('listening', () => {
                    const addr = httpServer.address()
                    if (addr && typeof addr === 'object') {
                        fs.writeFileSync(portFile, String(addr.port))
                        console.log(`\n  ➜  Actual dev port: ${addr.port} (updated ${portFile})\n`)
                    }
                })
            }
        },
    }
}

export default ({command, mode}) => {
    const env = loadEnv(mode, process.cwd())

    return defineConfig({
        base: './',
        server: {
            host: '127.0.0.1',
            port: env.VITE_VUE_APP_PORT,
            open: false,
            watch: {
                ignored: ['**/src-tauri/target/**']
            },
            // Rust 原生后端通过 Tauri IPC 通信，无需 HTTP 代理
        },
        // 多个 dev server 并行时，默认共享 node_modules/.vite 会互相触发重预构建，
        // 旧页面因此可能加载到两份预构建模块实例（Mermaid 布局注册表会静默失效）。
        // 需要并行时用 VITE_DEV_CACHE_DIR 指向各自目录（如 /tmp/vite-cache-8093）。
        cacheDir: process.env.VITE_DEV_CACHE_DIR || 'node_modules/.vite',
        build: {
        chunkSizeWarningLimit: 2000,
        rollupOptions: {
            input: {
                // 多页构建：主应用 + 看板组件桌面窗口宿主（轻量入口，独立于主 bundle）
                main: path.resolve(__dirname, 'index.html'),
                widgetHost: path.resolve(__dirname, 'widget-host.html'),
            },
            output: {
                // 打包后的 JS 文件路径
                chunkFileNames: 'js/[name]-[hash].js',
                entryFileNames: 'js/[name]-[hash].js',
                // 打包后的 CSS 文件路径（Vite 默认会将 CSS 提取为单独文件）
                assetFileNames: (assetInfo) => {
                    if (assetInfo.name?.endsWith('.css')) {
                        return 'css/[name]-[hash].[ext]'
                    }
                    // 其他静态资源（如图片、字体等）可以放到 assets/other/ 或保持默认
                    return 'assets/[ext]/[name]-[hash].[ext]'
                },
                // 大依赖独立 chunk：并行加载、利于缓存。
                // 未匹配的 node_modules 交给 Rollup 默认策略（随入口/懒加载路由自然分组），
                // 不设兜底 vendor：兜底会把 mermaid 的 d3/cytoscape 等懒加载依赖并入入口必载 chunk。
                manualChunks(id) {
                    // Vite 预加载助手必须单独成 chunk，否则会被 Rollup 并入 markdown 等
                    // 手动 chunk，导致入口静态依赖整个 13MB markdown chunk
                    if (id.includes('preload-helper')) return 'preload-helper'
                    if (!id.includes('node_modules')) return
                    if (id.includes('exceljs')) return 'exceljs'
                    if (id.includes('element-plus') || id.includes('@element-plus')) return 'element-plus'
                    // ELK 布局引擎（含 elkjs）体积大，且只在对话里真正出现图表时才需要：
                    // 独立 chunk，随 MermaidBlock 的懒加载按需下载，不并入 Markdown 主 chunk。
                    if (/@mermaid-js\/layout-elk|node_modules\/elkjs\//.test(id)) return 'mermaid-elk'
                    // shiki 的语言 grammar(@shikijs/langs) 和主题(@shikijs/themes) 采用动态 import 按需加载，
                    // 不能强制归入 markdown chunk，否则 Rollup 无法正确解析动态 import，导致生产环境语言加载失败
                    if (/x-markdown-vue|mermaid|katex|shiki|lowlight|markdown-it/.test(id) && !/@shikijs/.test(id)) return 'markdown'
                    if (/lucide-vue-next/.test(id)) return 'lucide'
                    if (/x-sender/.test(id)) return 'x-sender'
                    if (id.includes('@vueuse')) return 'vueuse'
                    if (/vue-router|pinia|vue-i18n/.test(id)) return 'vue-core'
                },
            },
        },
        },
        plugins: [
            vitePortWriter(),
            vue(),
            // Element Plus 按需引入：模板组件与 API（ElMessage 等）自动导入并按需注入 CSS
            AutoImport({
                resolvers: [ElementPlusResolver()],
            }),
            Components({
                resolvers: [ElementPlusResolver({importStyle: 'css'})],
            }),
            // 增加下面的配置项,这样在运行时就能检查eslint规范
            ...(process.env.AXIOM_SKIP_LINT === '1' ? [] : [eslintPlugin({
                include: ['src/**/*.js', 'src/**/*.vue', 'src/**/*.ts'],    // 指定需要检查的文件
                exclude: ['node_modules/**', 'dist/**'],    // 指定不需要检查的文件
                fix: true,    // 是否自动修复
                cache: false    // 是否启用缓存
            })]),
            createSvgIconsPlugin({
                // 指定需要缓存的图标文件夹
                iconDirs: [path.resolve(process.cwd(), 'src/assets/svg')],
                // 指定symbolId格式
                symbolId: 'icon-[dir]-[name]',

                /**
                 * 自定义插入位置
                 * @default: body-last
                 */
                // inject?: 'body-last' | 'body-first'

                /**
                 * custom dom id
                 * @default: __svg__icons__dom__
                 */
                // customDomId: '__svg__icons__dom__',
            }),
        ],
        resolve: {
            alias: {
                '@': path.resolve(__dirname, './src')
            },
            extensions: ['.js', '.jsx', '.ts', '.tsx', '.json', '.vue'],
        },
    })
}
