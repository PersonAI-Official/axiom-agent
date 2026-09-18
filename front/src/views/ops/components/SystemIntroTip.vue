<script setup lang="ts">
import { ref, computed, watch, onMounted, onBeforeUnmount } from 'vue'
import {
    disableNotificationDisplay,
    isNotificationDisplayEnabled,
    loadNotificationGroups,
    markNotificationsRead,
    type NotificationGroup,
} from './systemNotifications'

// 弹窗是否展示仅由系统配置「通知显示」决定：显示时每次启动有可展示通知即弹出
// （固定通知常驻返回，未读普通通知弹后标记已读）；隐藏时不拉取、不标记已读

const open = ref(false)
const groups = ref<NotificationGroup[]>([])
const activeGroup = ref(0)
const currentIndex = ref(0)

const currentGroup = computed(() => groups.value[activeGroup.value] ?? null)
const currentTip = computed(() => currentGroup.value?.items[currentIndex.value] ?? null)

// 可展示的插画图标（assets/svg/tips 下，已注册为 icon-tips-* 符号），
// 通知未配图时轮换展示
const TIP_ICONS = [
    'server-2',
    'server-3',
    'server-5',
    'team-11',
    'team-collaboration',
    'team-cooperation',
]

// 每组随机抽取一组插画图标（洗牌后取前 N 个，与组内通知一一对应）
const iconsByGroup = ref<string[][]>([])

function pickRandomIcons(count: number): string[] {
    const arr = [...TIP_ICONS]
    for (let i = arr.length - 1; i > 0; i--) {
        const j = Math.floor(Math.random() * (i + 1))
        ;[arr[i], arr[j]] = [arr[j], arr[i]]
    }
    return Array.from({ length: count }, (_, i) => arr[i % arr.length]!)
}

const currentIcon = computed(
    () => iconsByGroup.value[activeGroup.value]?.[currentIndex.value] ?? TIP_ICONS[0]
)

// 通知配图（签名临时地址，实时加载）；加载失败（如已过期）回退插画图标
const currentImage = computed(() => currentTip.value?.imageUrls?.[0] ?? '')
const imageFailed = ref(false)
watch(currentImage, () => {
    imageFailed.value = false
})

// 切换方向：1 向前 / -1 向后，用于过渡动画方向
const direction = ref(1)
const transitionName = computed(() => (direction.value >= 0 ? 'tip-next' : 'tip-prev'))

// 自动轮播间隔（毫秒）
const CAROUSEL_INTERVAL = 4000
let carouselTimer: ReturnType<typeof setInterval> | undefined

// 下一条：组内循环切换
function next() {
    const items = currentGroup.value?.items ?? []
    if (!items.length) return
    direction.value = 1
    currentIndex.value = (currentIndex.value + 1) % items.length
}

// 上一条：组内循环切换
function prev() {
    const items = currentGroup.value?.items ?? []
    if (!items.length) return
    direction.value = -1
    currentIndex.value = (currentIndex.value - 1 + items.length) % items.length
}

// 点击指示点切换到组内指定条目
function selectTip(index: number) {
    if (index === currentIndex.value) return
    direction.value = index > currentIndex.value ? 1 : -1
    currentIndex.value = index
    restartCarousel()
}

// 切换通知类别页签：从头展示该组第一条
function selectGroup(index: number) {
    if (index === activeGroup.value) return
    direction.value = index > activeGroup.value ? 1 : -1
    activeGroup.value = index
    currentIndex.value = 0
    restartCarousel()
}

function startCarousel() {
    stopCarousel()
    carouselTimer = setInterval(next, CAROUSEL_INTERVAL)
}

function stopCarousel() {
    if (carouselTimer) {
        clearInterval(carouselTimer)
        carouselTimer = undefined
    }
}

function restartCarousel() {
    stopCarousel()
    startCarousel()
}

function onKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') close()
    if (e.key === 'ArrowLeft') prev()
    if (e.key === 'ArrowRight') next()
}

onMounted(async () => {
    window.addEventListener('keydown', onKeydown)
    // 系统配置-系统配置「通知显示」为隐藏时直接跳过（不拉取、不标记已读，
    // 未读保留，重新开启后下次启动继续弹出）
    if (!(await isNotificationDisplayEnabled())) return
    // 拉取未读通知并按固定/全部/指定分类（已加载的通知立即后台标记已读）
    const loaded = await loadNotificationGroups()
    if (!loaded.length) return
    groups.value = loaded
    iconsByGroup.value = loaded.map((group) => pickRandomIcons(group.items.length))
    markNotificationsRead(loaded.flatMap((group) => group.items))
    open.value = true
    startCarousel()
})

onBeforeUnmount(() => {
    window.removeEventListener('keydown', onKeydown)
    stopCarousel()
})

// 关闭：隐藏本次弹窗
function close() {
    open.value = false
}

// 永久关闭：置系统配置「通知显示」为隐藏（后续启动不再弹窗），成功后关闭弹窗；
// 失败时 invoke 层已弹出错误提示，弹窗保持打开，可重试或用「关闭」仅收起本次
const closingForever = ref(false)
async function closeForever() {
    if (closingForever.value) return
    closingForever.value = true
    try {
        await disableNotificationDisplay()
        close()
    } catch {
        /* 错误提示已由 invoke 层统一弹出 */
    } finally {
        closingForever.value = false
    }
}
</script>

<template>
  <Teleport to="body">
    <Transition name="intro-fade">
      <div v-if="open" class="intro-layer" @click.self="close">
        <div class="intro-panel">
          <!-- 喜庆装饰：飘落的彩带与光点 -->
          <span class="confetti confetti--1" />
          <span class="confetti confetti--2" />
          <span class="confetti confetti--3" />
          <span class="confetti confetti--4" />
          <span class="confetti confetti--5" />
          <span class="confetti confetti--6" />

          <!-- 顶部暖光晕 -->
          <div class="intro-glow" />

          <div class="intro-header">
            <div class="intro-brand">
              <span class="intro-logo">A</span>
              <div class="intro-brand-text">
                <span class="intro-title">系统通知</span>
                <span class="intro-subtitle">Axiom Agent 通知中心</span>
              </div>
            </div>
            <button class="intro-close" title="关闭" @click="close">
              <span>×</span>
            </button>
          </div>

          <div class="intro-body">
            <!-- 类别页签：固定通知 / 全部通知 / 指定通知（仅一类时隐藏） -->
            <div v-if="groups.length > 1" class="tip-tabs">
              <button
                v-for="(group, i) in groups"
                :key="group.category"
                class="tip-tab"
                :class="{ 'tip-tab--active': activeGroup === i }"
                @click="selectGroup(i)"
              >
                {{ group.label }}
              </button>
            </div>

            <div class="tip-image">
              <!-- 通知配图为带时效的签名临时地址，实时加载展示，失败回退插画 -->
              <img
                v-if="currentImage && !imageFailed"
                :src="currentImage"
                alt=""
                @error="imageFailed = true"
              />
              <svg v-else aria-hidden="true">
                <use :href="`#icon-tips-${currentIcon}`" />
              </svg>
            </div>
            <div class="tip-main">
              <div class="tip-content">
                <Transition :name="transitionName" mode="out-in">
                  <div :key="`${activeGroup}-${currentIndex}`" class="tip-item">
                    <span class="tip-module">{{ currentGroup?.label }}</span>
                    <p class="intro-text">{{ currentTip?.content }}</p>
                  </div>
                </Transition>
              </div>
              <div class="tip-indicator">
                <button
                  v-for="(_, i) in currentGroup?.items"
                  :key="i"
                  class="tip-dot"
                  :class="{ 'tip-dot--active': currentIndex === i }"
                  :title="`第 ${i + 1} 条`"
                  @click="selectTip(i)"
                />
              </div>
            </div>
          </div>

          <div class="intro-footer">
            <button class="intro-btn intro-btn--muted" :disabled="closingForever" @click="closeForever">
              永久关闭
            </button>
            <button class="intro-btn intro-btn--ghost" @click="close">关闭</button>
          </div>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped lang="scss">
/* 全部使用皮肤公共 CSS 变量（--app-*），随当前皮肤自动切换 */

/* 遮罩：半透明，用于聚焦弹窗并拦截点击 */
.intro-layer {
  position: fixed;
  inset: 0;
  z-index: 2000;
  display: grid;
  place-items: center;
  padding: 16px;
  background: var(--app-mask);
}

/* 毛玻璃卡片：高度始终为视口 70% */
.intro-panel {
  position: relative;
  width: 680px;
  height: 70vh;
  max-width: 100%;
  max-height: 100%;
  display: flex;
  flex-direction: column;
  overflow: hidden;
  border-radius: var(--app-radius-xl);
  background:
    radial-gradient(120% 90% at 100% 0%, rgba(var(--app-accent-rgb), 0.12), transparent 55%),
    radial-gradient(100% 80% at 0% 100%, rgba(var(--app-danger-rgb), 0.08), transparent 55%),
    rgba(var(--app-bg-rgb), 0.72);
  backdrop-filter: blur(24px) saturate(180%);
  -webkit-backdrop-filter: blur(24px) saturate(180%);
  border: 1px solid rgba(var(--app-text-rgb), 0.1);
  box-shadow: var(--app-shadow-card-hover);
  animation: intro-pop 0.32s cubic-bezier(0.22, 1, 0.36, 1) both;
}

/* 顶部光晕 */
.intro-glow {
  position: absolute;
  top: -110px;
  right: -80px;
  width: 260px;
  height: 260px;
  border-radius: 50%;
  background: radial-gradient(
    circle,
    rgba(var(--app-accent-rgb), 0.2),
    rgba(var(--app-danger-rgb), 0.06) 55%,
    transparent 75%
  );
  pointer-events: none;
}

/* 飘落彩带 */
.confetti {
  position: absolute;
  top: -8px;
  width: 8px;
  height: 14px;
  border-radius: 2px;
  opacity: 0.85;
  pointer-events: none;
  animation: confetti-fall 2.6s ease-in infinite;

  &--1 { left: 12%; background: var(--app-danger); }
  &--2 { left: 30%; background: var(--app-warning); animation-delay: 0.7s; }
  &--3 { left: 48%; background: var(--app-accent); animation-delay: 1.2s; }
  &--4 { left: 66%; background: var(--app-danger); animation-delay: 0.4s; }
  &--5 { left: 82%; background: var(--app-warning); animation-delay: 1.6s; }
  &--6 { left: 92%; background: var(--app-success); animation-delay: 0.9s; }
}

@keyframes confetti-fall {
  0% {
    transform: translateY(-12px) rotate(0deg);
    opacity: 0;
  }
  12% {
    opacity: 0.9;
  }
  100% {
    transform: translateY(360px) rotate(320deg);
    opacity: 0;
  }
}

.intro-header {
  position: relative;
  display: flex;
  flex-shrink: 0;
  align-items: center;
  justify-content: space-between;
  padding: 28px 28px 18px;
}

.intro-brand {
  display: flex;
  align-items: center;
  gap: 14px;
}

.intro-logo {
  display: flex;
  align-items: center;
  justify-content: center;
  width: 48px;
  height: 48px;
  flex-shrink: 0;
  border-radius: 50%;
  background: linear-gradient(135deg, var(--app-accent), var(--app-accent-3));
  color: var(--app-white);
  font-size: 22px;
  font-weight: 800;
  border: 2px solid rgba(var(--app-accent-rgb), 0.6);
  box-shadow: 0 6px 16px rgba(var(--app-accent-rgb), 0.4);
  user-select: none;
}

.intro-brand-text {
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.intro-title {
  font-size: 22px;
  font-weight: 800;
  color: var(--app-text);
  letter-spacing: 0.02em;
}

.intro-subtitle {
  font-size: 12px;
  letter-spacing: 0.06em;
  text-transform: uppercase;
  color: var(--app-text-tertiary);
}

.intro-close {
  display: flex;
  align-items: center;
  justify-content: center;
  width: 30px;
  height: 30px;
  border: none;
  border-radius: 50%;
  background: rgba(var(--app-text-rgb), 0.05);
  color: var(--app-text-secondary);
  font-size: 18px;
  line-height: 1;
  cursor: pointer;
  transition: background 0.18s, color 0.18s, transform 0.18s;

  &:hover {
    background: rgba(var(--app-text-rgb), 0.1);
    color: var(--app-text);
    transform: rotate(90deg);
  }
}

.intro-body {
  position: relative;
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  padding: 10px 28px 8px;
}

/* 文字与指示点区域：占据剩余空间并垂直居中，消除文字与按钮间的空白 */
.tip-main {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  justify-content: center;
  gap: 16px;
  padding: 8px 0;
}

/* 类别页签：固定通知 / 全部通知 / 指定通知 */
.tip-tabs {
  display: flex;
  flex-shrink: 0;
  justify-content: center;
  gap: 10px;
  padding: 4px 0 14px;
}

.tip-tab {
  height: 32px;
  padding: 0 18px;
  border: 1px solid var(--app-line-dark);
  border-radius: var(--app-radius-pill);
  background: var(--app-bg-muted);
  color: var(--app-text-secondary);
  font-size: 13px;
  font-weight: 600;
  cursor: pointer;
  transition: background 0.18s, color 0.18s, border-color 0.18s;

  &:hover {
    color: var(--app-text);
    background: var(--app-bg-hover);
  }

  &--active {
    border-color: transparent;
    background: var(--app-accent);
    color: var(--app-white);
    box-shadow: 0 4px 12px rgba(var(--app-accent-rgb), 0.3);

    &:hover {
      background: var(--app-accent);
      color: var(--app-white);
    }
  }
}

/* 插画展示区 */
.tip-image {
  display: flex;
  align-items: center;
  justify-content: center;
  height: 250px;
  margin-bottom: 18px;
  border-radius: var(--app-radius-card);
  background:
    radial-gradient(80% 100% at 50% 0%, rgba(var(--app-accent-rgb), 0.1), transparent 70%),
    rgba(var(--app-text-rgb), 0.02);
  overflow: hidden;

  svg {
    width: 100%;
    height: 100%;
  }

  /* 通知配图（签名临时地址）等比完整展示 */
  img {
    width: 100%;
    height: 100%;
    object-fit: contain;
  }
}

.tip-content {
  flex: 1;
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 10px;
  min-width: 0;
}

.tip-module {
  padding: 4px 16px;
  border-radius: var(--app-radius-pill);
  border: 1px solid rgba(var(--app-accent-rgb), 0.4);
  background: rgba(var(--app-accent-rgb), 0.08);
  color: var(--app-accent);
  font-size: 13px;
  font-weight: 700;
  letter-spacing: 0.04em;
}

.tip-item {
  width: 100%;
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 10px;
}

.intro-text {
  margin: 0;
  font-size: 16px;
  line-height: 1.9;
  text-align: left;
  color: var(--app-text-soft);
  min-height: 60px;
}

/* 切换过渡：向前 / 向后滑动 */
.tip-next-enter-active,
.tip-next-leave-active,
.tip-prev-enter-active,
.tip-prev-leave-active {
  transition: opacity 0.32s ease, transform 0.32s cubic-bezier(0.22, 1, 0.36, 1);
}

/* 向前（下一条）：新内容自右侧进入 */
.tip-next-enter-from {
  opacity: 0;
  transform: translateX(22px);
}
.tip-next-leave-to {
  opacity: 0;
  transform: translateX(-14px);
}

/* 向后（上一条）：新内容自左侧进入 */
.tip-prev-enter-from {
  opacity: 0;
  transform: translateX(-22px);
}
.tip-prev-leave-to {
  opacity: 0;
  transform: translateX(14px);
}

.tip-indicator {
  display: flex;
  justify-content: center;
  gap: 4px;
  margin-top: 16px;
}

.tip-dot {
  position: relative;
  display: grid;
  place-items: center;
  width: 16px;
  height: 16px;
  padding: 0;
  border: none;
  border-radius: 50%;
  background: transparent;
  cursor: pointer;

  &::after {
    content: '';
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: rgba(var(--app-text-rgb), 0.25);
    transition: background 0.2s, transform 0.2s;
  }

  &:hover::after {
    background: rgba(var(--app-accent-rgb), 0.5);
  }

  &--active::after {
    background: var(--app-accent);
    transform: scale(1.3);
  }
}

.intro-footer {
  position: relative;
  display: flex;
  flex-shrink: 0;
  justify-content: flex-end;
  gap: 12px;
  padding: 24px 28px 26px;
}

.intro-btn {
  height: 40px;
  padding: 0 24px;
  border-radius: var(--app-radius-pill);
  font-size: 14px;
  font-weight: 700;
  cursor: pointer;
  transition: background 0.18s, color 0.18s, transform 0.18s, box-shadow 0.18s;

  &:active {
    transform: scale(0.97);
  }
}

.intro-btn--ghost {
  border: 1px solid var(--app-line-dark);
  background: var(--app-bg-muted);
  color: var(--app-text-secondary);

  &:hover {
    background: var(--app-bg-hover);
    color: var(--app-text);
  }
}

/* 次要动作：纯文字弱化样式，避免与主操作抢视觉 */
.intro-btn--muted {
  border: none;
  background: transparent;
  color: var(--app-text-tertiary);

  &:hover:not(:disabled) {
    background: rgba(var(--app-text-rgb), 0.05);
    color: var(--app-text-secondary);
  }

  &:disabled {
    cursor: not-allowed;
    opacity: 0.55;
  }
}

.intro-btn--primary {
  border: none;
  background: var(--app-accent);
  color: var(--app-white);
  box-shadow: 0 6px 16px rgba(var(--app-accent-rgb), 0.32);

  &:hover {
    background: var(--app-accent-dark);
    box-shadow: 0 8px 22px rgba(var(--app-accent-rgb), 0.42);
  }
}

/* 入场动画 */
.intro-fade-enter-active {
  transition: opacity 0.25s ease;
}
.intro-fade-leave-active {
  transition: opacity 0.18s ease;
}
.intro-fade-enter-from,
.intro-fade-leave-to {
  opacity: 0;
}

@keyframes intro-pop {
  0% {
    opacity: 0;
    transform: translateY(14px) scale(0.96);
  }
  100% {
    opacity: 1;
    transform: translateY(0) scale(1);
  }
}
</style>
