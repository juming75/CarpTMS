import { defineStore } from 'pinia'
import { ref, computed } from 'vue'
import { jwtBlacklist } from '../services/jwtBlacklist'
import logger from '@/utils/logger'

interface User {
  id: number
  username: string
  role: string
  permissions: string[]
}

export const useAuthStore = defineStore('auth', () => {
  // 完全使用 HttpOnly Cookie 方案，前端不再存储 token
  // token 由后端通过 HttpOnly Cookie 管理，前端只存用户基本信息（非敏感）
  const user = ref<User | null>(JSON.parse(localStorage.getItem('user') || 'null'))
  // access_token 和 refresh_token 不再由前端管理，完全依赖后端 Cookie
  const is_authenticated = computed(() => !!user.value)

  const login = (new_user: User) => {
    user.value = new_user
    localStorage.setItem('user', JSON.stringify(new_user))
    // 注意：token 由后端通过 HttpOnly Cookie 设置，前端不触碰
  }

  const logout = async () => {
    try {
      const { authApi } = await import('../api/index')
      await authApi.logout()
    } catch (error) {
      logger.error('Logout error:', error)
    }
    user.value = null
    localStorage.removeItem('user')
    localStorage.removeItem('userId')
    // Cookie 由后端清除或自然过期
  }

  const update_user = (updated_user: Partial<User>) => {
    if (user.value) {
      user.value = { ...user.value, ...updated_user }
      localStorage.setItem('user', JSON.stringify(user.value))
    }
  }

  const restore_session = async () => {
    try {
      const userId = localStorage.getItem('userId')
      if (!userId) {
        user.value = null
        localStorage.removeItem('user')
        return
      }
      // 无 userId 时无需加载重型 api 模块，故动态导入置于检查之后
      const { default: api } = await import('../api/index')
      const response = (await api.get(`/api/auth/user/${userId}`)) as
        | Record<string, unknown>
        | null
        | undefined
      // 拦截器可能已解包：兼容 {data:{user}} / {data} / 直接返回 user 三种形态
      const payload = (response?.data ?? response) as Record<string, unknown> | null | undefined
      const userData = (payload?.user as Record<string, unknown> | undefined) ?? payload ?? null
      if (userData && typeof userData === 'object' && 'username' in userData) {
        user.value = userData as unknown as User
        localStorage.setItem('user', JSON.stringify(userData))
      }
    } catch {
      user.value = null
      localStorage.removeItem('user')
      localStorage.removeItem('userId')
    }
  }

  const clear_auth = () => {
    user.value = null
    localStorage.removeItem('user')
    localStorage.removeItem('userId')
    // 清理所有可能的token存储
    localStorage.removeItem('access_token')
    localStorage.removeItem('refresh_token')
    localStorage.removeItem('userInfo')
    // 清理JWT黑名单
    jwtBlacklist.clearAll()
  }

  return {
    user,
    is_authenticated,
    login,
    logout,
    update_user,
    restore_session,
    clear_auth,
  }
})
