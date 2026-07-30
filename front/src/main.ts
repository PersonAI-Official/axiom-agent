import {createApp} from 'vue'
import {createPinia} from 'pinia'
import i18n from './config/i18n/index'
import './assets/style/style.css'
import App from './App.vue'
// Element Plus 按需引入由 unplugin-vue-components/unplugin-auto-import 完成；
// 以下为脚本 API 式调用（ElMessage/ElMessageBox/ElNotification/ElLoading、v-loading）所需的样式
import 'element-plus/es/components/message/style/css'
import 'element-plus/es/components/message-box/style/css'
import 'element-plus/es/components/notification/style/css'
import 'element-plus/es/components/loading/style/css'
import router from './config/router'
import api from '@/api/apiList'
import 'virtual:svg-icons-register'
// 加载字体
import '@/assets/fonts/fonts.css';
import '@/assets/style/index.scss';
import config from '@/config/index'
// Tauri 桌面环境工具
import {isTauri, markDesktopReady, setCachedSystemId} from '@/utils/tauri'
import {ensureBootstrapStatus} from '@/utils/bootstrap'
import {useSkinStore} from '@/config/pinia/skin'
// px转rem
// import 'amfe-flexible'

const pinia = createPinia()

const app = createApp(App)

app.use(pinia)
app.use(i18n)
app.use(router)
app.config.globalProperties.$api = api
app.config.globalProperties.$CONFIG = config;

// 仅生产环境禁用鼠标右键与 F1-F12 快捷键（输入框/文本域/可编辑区域保留右键，方便复制粘贴）
if (import.meta.env.PROD) {
    document.addEventListener('contextmenu', (e) => {
        const target = e.target as HTMLElement
        if (target.isContentEditable ||
            target.tagName === 'INPUT' ||
            target.tagName === 'TEXTAREA') {
            return
        }
        e.preventDefault()
    })

    document.addEventListener('keydown', (e) => {
        if (/^F([1-9]|1[0-2])$/.test(e.key)) {
            e.preventDefault()
        }
    })
}

// 立即挂载前端：Tauri 模式下获取 systemId 后标记就绪，浏览器模式直接就绪
app.mount('#app')

// 启动时应用已激活的皮肤，失败时静默回退到默认外观
useSkinStore().initActiveSkin()

if (isTauri) {
    // 监听后端皮肤变更（LLM 皮肤工具 / 设置面板操作），实时应用新皮肤
    useSkinStore().listenSkinChanged()
    // systemId 用于受保护接口的标识（Tauri IPC 模式下仍保留以便路由守卫使用）
    // 优先从 URL 参数读取（新窗口快速初始化），否则通过 invoke 获取
    const urlParams = new URLSearchParams(window.location.search)
    const urlSid = urlParams.get('_sid')

    if (urlSid) {
        // 新窗口从主窗口继承了 systemId，直接使用
        setCachedSystemId(urlSid)
        markDesktopReady()
    } else {
        // 一次 IPC 聚合返回 systemId + 登录态 + token 状态并缓存，
        // 后续路由守卫与首页直接读缓存，避免串行 IPC 瀑布
        ensureBootstrapStatus()
            .then((status) => {
                if (status?.systemId) {
                    setCachedSystemId(status.systemId)
                }
            })
            .finally(() => {
                // 即使失败也标记就绪，让用户看到错误信息而非无限等待
                markDesktopReady()
            })
    }
}
