import { onActivated, onBeforeUnmount, onDeactivated, ref, shallowRef, watchEffect, type Ref } from 'vue'

/** 当前可见页面中需要给反馈入口留出空间的输入框。 */
export const feedbackAvoidanceTarget = shallowRef<HTMLElement | null>(null)

export function useFeedbackAvoidanceTarget(target: Ref<HTMLElement | null>) {
    const active = ref(true)
    onActivated(() => { active.value = true })
    onDeactivated(() => { active.value = false })
    watchEffect(() => {
        feedbackAvoidanceTarget.value = active.value ? target.value : null
    }, { flush: 'post' })
    onBeforeUnmount(() => { feedbackAvoidanceTarget.value = null })
}
