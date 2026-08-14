<script setup lang="ts">
import { ref } from 'vue'
import { Wrench, Sparkles } from 'lucide-vue-next'
import McpSettingsPanel from '../setting/McpSettingsPanel.vue'
import SkillPage from './SkillPage.vue'

// 技能与工具：页内 tab 切换 MCP 服务 / 技能管理
const activeTab = ref<'mcp' | 'skill'>('mcp')
</script>

<template>
  <div class="skill-tools-page">
    <div class="tab-bar">
      <button
        class="tab-item"
        :class="{ 'tab-item--active': activeTab === 'mcp' }"
        @click="activeTab = 'mcp'"
      >
        <Wrench :size="14" :stroke-width="1.75" />
        <span>MCP 服务</span>
      </button>
      <button
        class="tab-item"
        :class="{ 'tab-item--active': activeTab === 'skill' }"
        @click="activeTab = 'skill'"
      >
        <Sparkles :size="14" :stroke-width="1.75" />
        <span>技能管理</span>
      </button>
    </div>

    <div v-show="activeTab === 'mcp'" class="tab-panel">
      <McpSettingsPanel :visible="true" :active="activeTab === 'mcp'" />
    </div>
    <div v-show="activeTab === 'skill'" class="tab-panel">
      <SkillPage />
    </div>
  </div>
</template>

<style lang="scss">
.skill-tools-page {
  .tab-bar {
    display: flex;
    gap: 4px;
    margin-bottom: 20px;
    border-bottom: 1px solid var(--app-line-dark);
  }

  .tab-item {
    display: flex;
    align-items: center;
    gap: 6px;
    border: none;
    border-bottom: 2px solid transparent;
    background: transparent;
    padding: 8px 14px;
    font-size: 13px;
    font-weight: 600;
    color: var(--app-text-tertiary);
    cursor: pointer;
    transition: color 0.2s, border-color 0.2s;

    &:hover {
      color: var(--app-text);
    }

    &--active {
      color: var(--app-accent);
      border-bottom-color: var(--app-accent);
    }
  }

  /* 复用设置面板内的通用样式（原定义在系统配置中） */
  .section-title {
    color: var(--app-text);
    font-size: 16px;
    font-weight: 700;
    margin: 0 0 14px;
  }

  .hint {
    margin-top: 6px;
    font-size: 12px;
    color: rgba(var(--app-text-rgb), 0.48);
  }
}
</style>
