import { defineConfig, loadEnv } from 'vite';
import vue from '@vitejs/plugin-vue';
//导入包
import eslintPlugin from 'vite-plugin-eslint';
import path from 'path';
import { createSvgIconsPlugin } from 'vite-plugin-svg-icons';
import AutoImport from 'unplugin-auto-import/vite';
import Components from 'unplugin-vue-components/vite';
import { ElementPlusResolver } from 'unplugin-vue-components/resolvers';
export default ({ command, mode }) => {
    const env = loadEnv(mode, process.cwd());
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
        build: {
            rollupOptions: {
                output: {
                    // 打包后的 JS 文件路径
                    chunkFileNames: 'js/[name]-[hash].js',
                    entryFileNames: 'js/[name]-[hash].js',
                    // 打包后的 CSS 文件路径（Vite 默认会将 CSS 提取为单独文件）
                    assetFileNames: (assetInfo) => {
                        if (assetInfo.name?.endsWith('.css')) {
                            return 'css/[name]-[hash].[ext]';
                        }
                        // 其他静态资源（如图片、字体等）可以放到 assets/other/ 或保持默认
                        return 'assets/[ext]/[name]-[hash].[ext]';
                    },
                    // 大依赖独立 chunk：并行加载、利于缓存（@antv 判断须先于其它规则）。
                    // 未匹配的 node_modules 交给 Rollup 默认策略（随入口/懒加载路由自然分组），
                    // 不设兜底 vendor：兜底会把 mermaid 的 d3/cytoscape 等懒加载依赖并入入口必载 chunk。
                    manualChunks(id) {
                        // Vite 预加载助手必须单独成 chunk，否则会被 Rollup 并入 markdown 等
                        // 手动 chunk，导致入口静态依赖整个 13MB markdown chunk
                        if (id.includes('preload-helper'))
                            return 'preload-helper';
                        if (!id.includes('node_modules'))
                            return;
                        if (id.includes('@antv/x6'))
                            return 'x6';
                        if (id.includes('@antv/g6'))
                            return 'g6';
                        if (id.includes('exceljs'))
                            return 'exceljs';
                        if (id.includes('element-plus') || id.includes('@element-plus'))
                            return 'element-plus';
                        if (/x-markdown-vue|mermaid|katex|shiki|lowlight|markdown-it/.test(id))
                            return 'markdown';
                    },
                },
            },
        },
        plugins: [
            vue(),
            // Element Plus 按需引入：模板组件与 API（ElMessage 等）自动导入并按需注入 CSS
            AutoImport({
                resolvers: [ElementPlusResolver()],
            }),
            Components({
                resolvers: [ElementPlusResolver({ importStyle: 'css' })],
            }),
            // 增加下面的配置项,这样在运行时就能检查eslint规范
            eslintPlugin({
                include: ['src/**/*.js', 'src/**/*.vue', 'src/**/*.ts'], // 指定需要检查的文件
                exclude: ['node_modules/**', 'dist/**'], // 指定不需要检查的文件
                fix: true, // 是否自动修复
                cache: false // 是否启用缓存
            }),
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
        // css: {
        // 	preprocessorOptions: {
        // 		scss: {
        // 			// 注入变量覆盖文件
        // 			additionalData: `@use "@/assets/style/index.scss" as *;`,
        // 		},
        // 	},
        // },
        // css: {
        //     postcss: {
        //         plugins: [postCssPxToRem({
        //             // UI设计稿宽度/10
        //             rootValue ({ file }) {
        //                 console.log(file)
        //                 return file.indexOf('vant') !== -1 ? 37.5 : 144
        //             },
        //             // 允许 px 转换为 rem 精确到小数点后几位
        //             unitPrecision: 5,
        //             // 存储哪些将被转换的属性列表，这里设置为 ['*'] 全部。
        //             propList: ['*'],
        //             // eg: 除 border和font-size外 所有px均转化为rem
        //             // propList: ["*", "!border","!font-size"],
        //             // 对 css 选择器进行忽略的数组。
        //             // 比如你设置为 ['el-']，那所有el-类名里面有关 px 的样式将不被转换
        //             selectorBlackList: [],
        //             // 媒体查询( @media screen 之类的)中不生效
        //             mediaQuery: false,
        //             // px 绝对值小于 0 的不会被转换
        //             minPixelValue: 0,
        //             // 忽略转换的文件路径
        //             exclude: /node_modules/i
        //         })]
        //     }
        // }
    });
};
