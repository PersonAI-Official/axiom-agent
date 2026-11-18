import 'vue-router'

declare module 'vue-router' {
    interface RouteMeta {
        /** 仅 Person-AI Provider 选中时可进入 */
        requiresPersonAi?: boolean
    }
}
