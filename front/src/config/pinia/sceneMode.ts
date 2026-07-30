import { defineStore } from 'pinia'
import { ref } from 'vue'
import { ElMessage } from 'element-plus'
import apiList from '@/api/apiList'
import type opsApi from '@/api/moudels/ops'

export type SceneMode = 'free' | 'ops'

const STORAGE_KEY = 'person-ai-scene-mode'

const $api = apiList as { ops: typeof opsApi }

// 场景模式：free 自由模式（默认） / ops 服务器运维模式
// 持久化以后端 system_config.scene_mode 为准，localStorage 降级为启动缓存
export const useSceneModeStore = defineStore('sceneMode', () => {
    const mode = ref<SceneMode>((localStorage.getItem(STORAGE_KEY) as SceneMode) || 'free')

    // 启动时从后端读取（失败保持本地缓存值）
    $api.ops
        .getSceneMode()
        .then((remote) => {
            if (remote === 'free' || remote === 'ops') {
                mode.value = remote
                localStorage.setItem(STORAGE_KEY, remote)
            }
        })
        .catch(() => {})

    function setMode(value: SceneMode) {
        mode.value = value
        localStorage.setItem(STORAGE_KEY, value)
        $api.ops.setSceneMode(value).catch(() => {
            ElMessage.warning('场景模式已本地保存，同步到后端失败')
        })
    }

    return { mode, setMode }
})
