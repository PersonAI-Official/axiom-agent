import { defineStore } from "pinia"
import { ref, computed } from "vue"

export const useAuthStore = defineStore("auth", () => {
  const token = ref<string | null>(localStorage.getItem("mc_token"))
  const username = ref<string | null>(localStorage.getItem("mc_user"))

  const isAuthed = computed(() => !!token.value)

  function login(user: string, _pass: string) {
    // 静态演示：任意非空账号密码即可登录
    token.value = "mock-" + Math.random().toString(36).slice(2)
    username.value = user
    localStorage.setItem("mc_token", token.value)
    localStorage.setItem("mc_user", user)
  }

  function logout() {
    token.value = null
    username.value = null
    localStorage.removeItem("mc_token")
    localStorage.removeItem("mc_user")
  }

  return { token, username, isAuthed, login, logout }
})
