const DEFAULT_CONFIG = {
    // 标题
    APP_NAME: import.meta.env.VITE_VUE_APP_TITLE,

    // 首页地址
    DASHBOARD_URL: '/ops',

    //版本号
    APP_VER: '1.1.0',

    //请求超时
    TIMEOUT: 300000,

    //请求是否开启缓存
    REQUEST_CACHE: false,

    //语言
    LANG: 'zh-cn',

    //主题颜色
    COLOR: '#5E17EB',
}

export default DEFAULT_CONFIG
