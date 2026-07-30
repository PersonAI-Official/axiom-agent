import { createI18n } from 'vue-i18n'
import zh_CN from './lang/zh_CN'
import en_US from './lang/en_US'

// 注册i8n实例并引入语言文件
const localeData = {
    // composition API
    legacy  : false,
    locale  : 'zh',
    messages: {
        'zh': zh_CN,
        'en': en_US
    }
}

// setup i18n instance with glob
export default function setupI18n (app) {
    const i18n = createI18n(localeData)
    app.use(i18n)
}
