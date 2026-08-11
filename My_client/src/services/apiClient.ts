import axios, {
  type AxiosRequestConfig,
  type AxiosResponse,
  type AxiosError,
  type AxiosInstance,
} from 'axios'
import { ElMessage } from 'element-plus'
import type { ApiResponse } from '@/types'
import { apiCache } from './apiCache'
import { forceLogout } from './authService'
import { trackAPICall } from '@/utils/performanceMonitor'
import { logger } from '@/utils/logger'
import { ErrorHandler } from './errorHandler'
import { isRetryableError, queueRequest, replayPendingRequests } from '@/utils/requestRetry'

declare module 'axios' {
  interface AxiosRequestConfig {
    retry?: number
    retryDelay?: number
    retryableStatusCodes?: number[]
    retryCount?: number
    _isRefreshRequest?: boolean
    _isAuthEndpoint?: boolean
    _retry?: boolean
    _startTime?: number
    _retryCount?: number
    _retryStartTime?: number
  }
}

const LOGIN_ENDPOINT = '/api/auth/login'
const REFRESH_ENDPOINT = '/api/auth/refresh'

const isLoginRequest = (url?: string): boolean => {
  if (!url) return false
  return url.includes(LOGIN_ENDPOINT)
}

const isRefreshRequest = (url?: string): boolean => {
  if (!url) return false
  return url.includes(REFRESH_ENDPOINT)
}

const isAuthEndpoint = (url?: string): boolean => {
  return isLoginRequest(url) || isRefreshRequest(url)
}

const api = axios.create({
  baseURL: '',
  timeout: 15000,
  headers: {
    'Content-Type': 'application/json',
  },
  withCredentials: true,
})

const isApiResponse = <T>(value: unknown): value is ApiResponse<T> => {
  return (
    typeof value === 'object' &&
    value !== null &&
    'code' in value &&
    'message' in value &&
    'data' in value
  )
}

const shouldCache = (config?: AxiosRequestConfig): boolean => {
  return (
    !!config?.method &&
    config.method.toString().toUpperCase() === 'GET' &&
    config.responseType !== 'blob'
  )
}

const cacheResponse = (config: AxiosRequestConfig | undefined, responseData: unknown): void => {
  if (shouldCache(config)) {
    apiCache.set(config as AxiosRequestConfig, responseData)
  }
}

const rejectWith = (message: string): Promise<never> => {
  return Promise.reject(new Error(message))
}

const clearClientSessionData = (): void => {
  localStorage.removeItem('access_token')
  localStorage.removeItem('refresh_token')
  localStorage.removeItem('userInfo')
}

const refreshToken = async (): Promise<boolean> => {
  try {
    const storedRefreshToken = localStorage.getItem('refresh_token')
    if (!storedRefreshToken) {
      return false
    }

    const response = await api.post(
      REFRESH_ENDPOINT,
      { refresh_token: storedRefreshToken },
      {
        withCredentials: true,
        _isRefreshRequest: true,
        _isAuthEndpoint: true,
      },
    )

    if (response && typeof response === 'object') {
      const resp = response as unknown as Record<string, unknown>
      const newAccessToken = resp.access_token as string | undefined
      const newRefreshToken = resp.refresh_token as string | undefined
      if (newAccessToken) {
        localStorage.setItem('access_token', newAccessToken)
      }
      if (newRefreshToken) {
        localStorage.setItem('refresh_token', newRefreshToken)
      }
    }

    return true
  } catch {
    return false
  }
}

/**
 * 检查当前是否在登录页（避免 401 处理时产生无限重定向循环）
 */
const isOnLoginPage = (): boolean => {
  if (typeof window === 'undefined') return false
  const hash = window.location.hash || ''
  const path = window.location.pathname || ''
  return hash.includes('/login') || path.includes('/login')
}

const handle401 = async (config?: AxiosRequestConfig): Promise<never> => {
  const url = config?.url || ''
  const onLoginPage = isOnLoginPage()

  // 1. 登录请求本身返回401：用户名或密码错误
  if (isLoginRequest(url)) {
    clearClientSessionData()
    return rejectWith('用户名或密码错误')
  }

  // 2. 已在登录页面：静默清理，不弹窗不重定向
  //    避免其他请求的401在登录页造成"登录已过期"弹窗干扰
  if (onLoginPage) {
    clearClientSessionData()
    return rejectWith('会话已过期，请重新登录')
  }

  // 3. 刷新token请求本身返回401：强制登出
  if (isRefreshRequest(url) || config?._isRefreshRequest || config?._retry) {
    clearClientSessionData()
    forceLogout()
    ElMessage.error('登录已过期，请重新登录')
    return rejectWith('登录已过期，请重新登录')
  }

  // 4. 尝试刷新token并重发原始请求
  const retryConfig: AxiosRequestConfig = config ?? {}
  retryConfig._retry = true
  const refreshed = await refreshToken()
  if (refreshed) {
    const token = localStorage.getItem('access_token')
    if (token && retryConfig.headers) {
      retryConfig.headers['Authorization'] = `Bearer ${token}`
    }
    return api(retryConfig)
  }

  // 5. Token刷新失败，强制登出
  clearClientSessionData()
  forceLogout()
  ElMessage.error('登录已过期，请重新登录')
  return rejectWith('登录已过期，请重新登录')
}

const isTokenExpired = (token: string): boolean => {
  try {
    const parts = token.split('.')
    if (parts.length !== 3) return true
    const payload = JSON.parse(atob(parts[1]))
    if (!payload.exp) return false
    return Date.now() >= payload.exp * 1000
  } catch {
    return true
  }
}

api.interceptors.request.use(
  (config) => {
    config._startTime = Date.now()

    const isAuth = isAuthEndpoint(config.url)
    if (isAuth) {
      config._isAuthEndpoint = true
      // 认证端点：清除旧的 Authorization header 和 Cookie header
      // 但保持 withCredentials = true，确保浏览器可以存储后端设置的新 cookies
      delete config.headers['Authorization']
      if (config.headers && config.headers['Cookie']) {
        delete config.headers['Cookie']
      }
    }

    const token = localStorage.getItem('access_token')
    if (token && !config.headers['Authorization'] && !config._isAuthEndpoint) {
      if (isTokenExpired(token)) {
        localStorage.removeItem('access_token')
      } else {
        config.headers['Authorization'] = `Bearer ${token}`
      }
    }

    return config
  },
  (error) => Promise.reject(error),
)

api.interceptors.response.use(
  <T>(response: AxiosResponse<T>): T => {
    if (response.config._startTime) {
      const duration = Date.now() - response.config._startTime
      trackAPICall(
        response.config.url || '',
        response.config.method?.toUpperCase() || 'GET',
        duration,
        response.status,
      )
    }

    if (response.config && response.config.responseType === 'blob') {
      return response as unknown as T
    }

    const data = response.data
    if (isApiResponse<T>(data)) {
      if (data.code !== 200 && data.code !== 201) {
        return rejectWith(data.message || '请求失败') as unknown as T
      }

      cacheResponse(response.config, response.data)
      return data.data as T
    }

    if (data && typeof data === 'object' && 'data' in (data as Record<string, unknown>)) {
      cacheResponse(response.config, response.data)
      return (data as unknown as { data: T }).data
    }

    if (Array.isArray(data)) {
      return { list: data } as unknown as T
    }

    return data as T
  },
  async (error) => {
    const config = error.config as AxiosRequestConfig | undefined
    if (error.response?.status === 401) {
      return handle401(config)
    }

    const data = error.response?.data || {}
    const errMsg =
      data.message ||
      data.error ||
      (typeof data === 'string' ? data : '') ||
      `服务器错误(${error.response?.status || 'unknown'})`
    const errDetail = data.detail || ''
    logger.error('[API Error]', {
      status: error.response?.status,
      url: error.config?.url,
      message: error.message,
      response: data,
    })

    ErrorHandler.handle(new Error(errMsg))

    if (!navigator.onLine && config) {
      return queueRequest(config)
    }

    const axiosError = error as AxiosError
    const retryCount = config?._retryCount || 0
    const maxRetries = 3
    const baseDelay = 1000

    if (retryCount < maxRetries && isRetryableError(axiosError, [500, 502, 503, 504])) {
      const delay = baseDelay * Math.pow(2, retryCount)
      config!._retryCount = retryCount + 1
      logger.warn(`[API Retry] ${delay}ms 后重试 (${retryCount + 1}/${maxRetries})`, {
        url: config?.url,
        status: axiosError.response?.status,
      })
      await new Promise((resolve) => setTimeout(resolve, delay))
      return api(config!)
    }

    ElMessage.error(errDetail ? `${errMsg} | ${errDetail}` : errMsg)
    return rejectWith(errDetail ? `${errMsg} | ${errDetail}` : errMsg)
  },
)

window.addEventListener('online', () => {
  replayPendingRequests()
})

/**
 * 经过拦截器解包后的类型化 axios 实例
 *
 * 拦截器 response.use 已自动将 AxiosResponse<T> 解包为 T：
 *   - ApiResponse<T> 格式 → 自动提取 .data 字段
 *   - 其他格式 → 直接透传
 * 因此 api.get<T>() 实际返回 Promise<T> 而非 Promise<AxiosResponse<T>>
 */
interface UnwrappedAxios extends Omit<
  AxiosInstance,
  'get' | 'post' | 'put' | 'patch' | 'delete' | 'head' | 'options' | 'request' | 'getUri'
> {
  get<T = unknown>(url: string, config?: AxiosRequestConfig): Promise<T>
  post<T = unknown>(url: string, data?: unknown, config?: AxiosRequestConfig): Promise<T>
  put<T = unknown>(url: string, data?: unknown, config?: AxiosRequestConfig): Promise<T>
  patch<T = unknown>(url: string, data?: unknown, config?: AxiosRequestConfig): Promise<T>
  delete<T = unknown>(url: string, config?: AxiosRequestConfig): Promise<T>
  head<T = unknown>(url: string, config?: AxiosRequestConfig): Promise<T>
  options<T = unknown>(url: string, config?: AxiosRequestConfig): Promise<T>
  request<T = unknown>(config: AxiosRequestConfig): Promise<T>
}

const typedApi = api as unknown as UnwrappedAxios

export { api, typedApi }
