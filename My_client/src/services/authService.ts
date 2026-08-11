/**
 * 统一认证服务
 *
 * 认证策略：
 * 1. 优先使用 HttpOnly Cookie 方案（安全）
 * 2. localStorage 作为降级/同步检查方案
 * 3. Pinia Store 作为状态管理
 */

import { useAuthStore } from '@/stores/useAuthStore'
import logger from '@/utils/logger'

// Cookie 名称
const AUTH_CHECK_COOKIE = 'auth_check'
const REDIRECT_QUERY = 'redirect'

/**
 * 获取 Cookie 值
 */
function getCookie(name: string): string | null {
  if (typeof document === 'undefined') {
    return null
  }
  const match = document.cookie.match(new RegExp(`(?:^|; )${name}=([^;]*)`))
  return match ? decodeURIComponent(match[1]) : null
}

/**
 * 统一认证检查
 * 优先检查 HttpOnly Cookie，确保与后端一致
 */
export function isAuthenticated(): boolean {
  // 1. 首先检查 HttpOnly Cookie（主要方式）
  if (getCookie(AUTH_CHECK_COOKIE) === '1') {
    return true
  }

  // 2. 降级检查：检查 localStorage token（仅用于快速同步检查）
  // 注意：这只是辅助检查，实际认证由 Cookie 决定
  const hasLocalToken = !!(
    localStorage.getItem('access_token') || sessionStorage.getItem('access_token')
  )

  // 如果有 localStorage token 但没有 Cookie，可能是 Cookie 未设置
  // 这种情况下允许请求继续，让后端验证
  if (hasLocalToken) {
    // 添加调试日志（生产环境可移除）
    if (import.meta.env.DEV) {
      logger.warn('认证检查：localStorage 有 token 但 Cookie 未设置')
    }
    return true
  }

  // 3. 最后尝试 Pinia store
  try {
    const authStore = useAuthStore()
    if (authStore.is_authenticated) {
      return true
    }
  } catch {
    // Pinia store 未初始化，忽略
  }

  return false
}

/**
 * 获取认证 Token（优先从 Cookie 获取）
 */
export function getAuthToken(): string | null {
  // 1. 优先从 Cookie 获取
  const cookieToken = getCookie('access_token')
  if (cookieToken) {
    return cookieToken
  }

  // 2. 降级从 localStorage 获取
  return localStorage.getItem('access_token')
}

/**
 * 设置认证 Token
 *
 * P0 安全修复 (S1.3): Token 不再存入 localStorage（防 XSS 窃取）
 * 后端已通过 HttpOnly Cookie 自动管理 access_token 和 refresh_token
 * 前端仅设置非敏感的 auth_check Cookie 作为快速检查标记
 */
export function setAuthToken(_token: string, _refreshToken?: string): void {
  // P0: 不再存储 token 到 localStorage（HttpOnly Cookie 由后端自动管理）
  // localStorage.setItem('access_token', token)  ← 已移除，防 XSS
  // if (refreshToken) localStorage.setItem('refresh_token', refreshToken)  ← 已移除
  if (typeof document !== 'undefined') {
    document.cookie = `${AUTH_CHECK_COOKIE}=1; path=/; max-age=86400; SameSite=Lax`
  }
}

/**
 * 清除认证状态
 */
export function clearAuthentication(): void {
  // 清除 Pinia store
  try {
    const authStore = useAuthStore()
    authStore.clear_auth()
  } catch {
    // ignore if store is not available yet
  }

  // P0: 清除旧版 localStorage token（兼容清理，不再写入也不会读取）
  localStorage.removeItem('access_token')
  localStorage.removeItem('refresh_token')
  sessionStorage.removeItem('access_token')
  sessionStorage.removeItem('refresh_token')

  // 清除 Cookie
  if (typeof document !== 'undefined') {
    document.cookie = `${AUTH_CHECK_COOKIE}=; path=/; expires=Thu, 01 Jan 1970 00:00:00 GMT; SameSite=Lax`
    document.cookie = `access_token=; path=/; expires=Thu, 01 Jan 1970 00:00:00 GMT; SameSite=Lax`
  }
}

/**
 * 重定向到登录页
 * 使用 hash 模式兼容的路径格式
 */
export function redirectToLogin(redirectPath = window.location.hash.slice(1) || '/home'): void {
  const encoded = encodeURIComponent(redirectPath)
  // hash 模式下使用 hash 路径
  window.location.hash = `#/login?${REDIRECT_QUERY}=${encoded}`
}

/**
 * 强制登出
 */
export function forceLogout(redirectPath = window.location.pathname): void {
  clearAuthentication()
  redirectToLogin(redirectPath)
}

/**
 * 验证认证状态（异步）
 */
export async function validateAuth(): Promise<boolean> {
  // 如果 Cookie 检查已通过，认为已认证
  if (getCookie(AUTH_CHECK_COOKIE) === '1') {
    return true
  }

  // 否则清除状态并返回 false
  if (isAuthenticated()) {
    // 有 localStorage token 但无 Cookie，可能是状态不同步
    // 清除本地状态，让用户重新登录
    clearAuthentication()
  }

  return false
}

/**
 * 获取当前用户角色列表
 * 从 Pinia store 或 localStorage 中获取用户角色信息
 */
export function getUserRoles(): string[] {
  // 1. 尝试从 Pinia store 获取
  try {
    const authStore = useAuthStore()
    if (authStore.user) {
      // 优先使用 roles (数组)，否则将 role (字符串) 转为数组
      const roles = (authStore.user as { roles?: string[] }).roles
      if (roles && roles.length > 0) {
        return roles
      }
      if (authStore.user.role) {
        return [authStore.user.role]
      }
    }
  } catch {
    // store 未初始化
  }

  // 2. 从 localStorage 回退获取 (key: 'user')
  try {
    const userStr = localStorage.getItem('user')
    if (userStr) {
      const parsed = JSON.parse(userStr)
      if (parsed.roles && Array.isArray(parsed.roles) && parsed.roles.length > 0) {
        return parsed.roles
      }
      if (parsed.role && typeof parsed.role === 'string') {
        return [parsed.role]
      }
    }
  } catch {
    // 解析失败
  }

  // 3. 从 userInfo 回退获取 (key: 'userInfo')
  try {
    const userInfo = localStorage.getItem('userInfo')
    if (userInfo) {
      const parsed = JSON.parse(userInfo)
      if (parsed.role && typeof parsed.role === 'string') {
        return [parsed.role]
      }
      if (parsed.roles && Array.isArray(parsed.roles)) {
        return parsed.roles
      }
    }
  } catch {
    // 解析失败
  }

  // 4. 默认返回空数组 (不强制 viewer 角色)
  return []
}
