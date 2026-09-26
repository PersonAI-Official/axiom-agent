/**
 * @description 自动import导入所有 api 模块
 */
const files = import.meta.glob<{ default: unknown }>('./moudels/*.ts', {eager: true})
const modules: Record<string, unknown> = {}
Object.keys(files).forEach((key) => {
    modules[key.replace(/(\.\/|\.ts)/g, '').replace('moudels/', '')] = files[key].default
})

export default modules
