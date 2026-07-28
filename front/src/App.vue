<script setup lang="ts">
import { computed } from "vue"
import { useRoute } from "vue-router"
import AppShell from "@/components/AppShell.vue"

const route = useRoute()
const isStandalone = computed(() => route.name === "login")
</script>

<template>
  <AppShell v-if="!isStandalone">
    <router-view />
  </AppShell>
  <router-view v-else />
</template>
