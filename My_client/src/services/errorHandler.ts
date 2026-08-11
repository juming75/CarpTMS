/**
 * 统一错误处理器
 * 与后端错误响应格式保持一致，提供友好的错误信息和恢复建议
 */

import { logger } from '@/utils/logger'
import { logService } from './logService'
import { ElMessage, ElMessageBox } from 'element-plus'

// 错误类型枚举 - 与后端保持一致
export enum ErrorType {
  SYSTEM = 'system',
  DATABASE = 'database',
  REDIS = 'redis',
  NETWORK = 'network',
  BUSINESS = 'business',
  PERMISSION = 'permission',
  VALIDATION = 'validation',
  EXTERNAL_SERVICE = 'externalService',
  RESOURCE = 'resource',
  UNKNOWN = 'unknown',
}

// 错误代码枚举 - 与后端保持一致
export enum ErrorCode {
  // 系统错误 (1000-1999)
  INTERNAL_ERROR = 1000,
  SERVICE_UNAVAILABLE = 1001,
  GATEWAY_TIMEOUT = 1002,
  TOO_MANY_REQUESTS = 1003,

  // 数据库错误 (2000-2999)
  DB_CONNECTION_ERROR = 2000,
  DB_QUERY_ERROR = 2001,
  DB_TRANSACTION_ERROR = 2002,
  DB_CONSTRAINT_ERROR = 2003,
  DB_TIMEOUT_ERROR = 2004,

  // Redis错误 (3000-3999)
  REDIS_CONNECTION_ERROR = 3000,
  REDIS_OPERATION_ERROR = 3001,
  REDIS_TIMEOUT_ERROR = 3002,

  // 网络错误 (4000-4999)
  NETWORK_CONNECTION_ERROR = 4000,
  NETWORK_TIMEOUT_ERROR = 4001,
  NETWORK_INVALID_RESPONSE = 4002,

  // 业务逻辑错误 (5000-5999)
  BUSINESS_LOGIC_ERROR = 5000,
  RESOURCE_NOT_FOUND = 5001,
  RESOURCE_CONFLICT = 5002,
  OPERATION_FAILED = 5003,

  // 权限错误 (6000-6999)
  UNAUTHORIZED = 6000,
  FORBIDDEN = 6001,
  TOKEN_EXPIRED = 6002,
  TOKEN_INVALID = 6003,

  // 参数错误 (7000-7999)
  INVALID_PARAMETERS = 7000,
  MISSING_PARAMETERS = 7001,
  INVALID_FORMAT = 7002,
  OUT_OF_RANGE = 7003,

  // 外部服务错误 (8000-8999)
  EXTERNAL_SERVICE_ERROR = 8000,
  EXTERNAL_SERVICE_TIMEOUT = 8001,
  EXTERNAL_SERVICE_UNAVAILABLE = 8002,

  // 资源错误 (9000-9999)
  RESOURCE_EXHAUSTED = 9000,
  DISK_FULL = 9001,
}

// 错误严重级别
export enum ErrorSeverity {
  LOW = 'low',
  MEDIUM = 'medium',
  HIGH = 'high',
  CRITICAL = 'critical',
}

// 后端错误响应格式
export interface BackendErrorResponse {
  code: number
  message: string
  error_type: string
  error_code: string
  details?: unknown
  timestamp: string
  request_id?: string
  recovery_suggestion?: string
}

// API 响应格式
export interface ApiResponse<T = unknown> {
  code: number
  message: string
  data?: T
  error?: BackendErrorResponse
}

// 应用错误类
export class AppError extends Error {
  public readonly type: ErrorType
  public readonly severity: ErrorSeverity
  public readonly userMessage: string
  public readonly technicalDetails?: string
  public readonly recoverySuggestion?: string
  public readonly originalError?: Error
  public readonly timestamp: Date
  public readonly requestId: string
  public readonly errorCode: number

  constructor(
    message: string,
    type: ErrorType = ErrorType.UNKNOWN,
    severity: ErrorSeverity = ErrorSeverity.MEDIUM,
    options?: {
      userMessage?: string
      technicalDetails?: string
      recoverySuggestion?: string
      originalError?: Error
      requestId?: string
      errorCode?: number
    },
  ) {
    super(message)
    this.name = 'AppError'
    this.type = type
    this.severity = severity
    this.userMessage = options?.userMessage || message
    this.technicalDetails = options?.technicalDetails
    this.recoverySuggestion = options?.recoverySuggestion
    this.originalError = options?.originalError
    this.timestamp = new Date()
    this.requestId = options?.requestId || logService.generateRequestId()
    this.errorCode = options?.errorCode || ErrorCode.INTERNAL_ERROR

    if ((Error as unknown as Record<string, unknown>).captureStackTrace) {
      ;(
        (Error as unknown as Record<string, unknown>).captureStackTrace as (
          self: unknown,
          constructor: unknown,
        ) => void
      )(this, AppError)
    }
  }

  toJSON() {
    return {
      name: this.name,
      message: this.message,
      type: this.type,
      severity: this.severity,
      userMessage: this.userMessage,
      technicalDetails: this.technicalDetails,
      recoverySuggestion: this.recoverySuggestion,
      originalError: this.originalError?.message,
      timestamp: this.timestamp,
      requestId: this.requestId,
      errorCode: this.errorCode,
    }
  }

  // 从后端错误响应创建 AppError
  static fromBackendResponse(response: BackendErrorResponse): AppError {
    const errorType = ErrorHandler.parseErrorType(response.error_type)
    const severity = ErrorHandler.getSeverity(errorType)

    return new AppError(response.message, errorType, severity, {
      userMessage: ErrorHandler.getUserMessage(response.code, response.message),
      technicalDetails: JSON.stringify(response.details),
      recoverySuggestion: response.recovery_suggestion,
      requestId: response.request_id,
      errorCode: response.code,
    })
  }

  // 从 API 响应创建 AppError
  static fromApiResponse(response: ApiResponse): AppError | null {
    if (!response.error) return null
    return AppError.fromBackendResponse(response.error)
  }
}

// 错误处理器类
export class ErrorHandler {
  // 解析错误类型
  static parseErrorType(typeStr: string): ErrorType {
    const normalized = typeStr.toUpperCase().replace(/-/g, '_')
    return (ErrorType as Record<string, ErrorType>)[normalized] || ErrorType.UNKNOWN
  }

  // 解析错误代码
  static parseErrorCode(codeStr: string): number {
    const normalized = codeStr.toUpperCase().replace(/-/g, '_')
    return (ErrorCode as unknown as Record<string, number>)[normalized] || ErrorCode.INTERNAL_ERROR
  }

  // 获取错误严重级别
  static getSeverity(errorType: ErrorType): ErrorSeverity {
    switch (errorType) {
      case ErrorType.SYSTEM:
      case ErrorType.DATABASE:
      case ErrorType.REDIS:
        return ErrorSeverity.CRITICAL
      case ErrorType.NETWORK:
      case ErrorType.EXTERNAL_SERVICE:
        return ErrorSeverity.HIGH
      case ErrorType.PERMISSION:
      case ErrorType.RESOURCE:
        return ErrorSeverity.MEDIUM
      case ErrorType.VALIDATION:
      case ErrorType.BUSINESS:
        return ErrorSeverity.LOW
      default:
        return ErrorSeverity.MEDIUM
    }
  }

  // 获取用户友好的错误信息
  static getUserMessage(code: number, defaultMessage: string): string {
    const messages: Record<number, string> = {
      [ErrorCode.UNAUTHORIZED]: '请先登录',
      [ErrorCode.FORBIDDEN]: '没有权限访问此资源',
      [ErrorCode.TOKEN_EXPIRED]: '会话已过期，请重新登录',
      [ErrorCode.TOKEN_INVALID]: '登录状态无效，请重新登录',
      [ErrorCode.RESOURCE_NOT_FOUND]: '请求的资源不存在',
      [ErrorCode.RESOURCE_CONFLICT]: '资源冲突，请稍后重试',
      [ErrorCode.INVALID_PARAMETERS]: '请检查输入参数',
      [ErrorCode.MISSING_PARAMETERS]: '缺少必要参数',
      [ErrorCode.TOO_MANY_REQUESTS]: '请求过于频繁，请稍后重试',
      [ErrorCode.SERVICE_UNAVAILABLE]: '服务暂时不可用',
      [ErrorCode.GATEWAY_TIMEOUT]: '网关超时',
      [ErrorCode.DB_CONNECTION_ERROR]: '数据库连接失败',
      [ErrorCode.REDIS_CONNECTION_ERROR]: '缓存服务不可用',
      [ErrorCode.NETWORK_CONNECTION_ERROR]: '网络连接失败',
    }
    return messages[code] || defaultMessage
  }

  // 获取恢复建议
  static getRecoverySuggestion(errorCode: number): string | undefined {
    const suggestions: Record<number, string> = {
      [ErrorCode.UNAUTHORIZED]: '请点击登录按钮重新登录',
      [ErrorCode.TOKEN_EXPIRED]: '会话已过期，请重新登录',
      [ErrorCode.DB_CONNECTION_ERROR]: '数据库连接失败，请联系管理员',
      [ErrorCode.REDIS_CONNECTION_ERROR]: '缓存服务不可用，请稍后重试',
      [ErrorCode.NETWORK_CONNECTION_ERROR]: '请检查网络连接',
      [ErrorCode.RESOURCE_EXHAUSTED]: '系统资源不足，请稍后重试',
      [ErrorCode.TOO_MANY_REQUESTS]: '请求过于频繁，请稍后重试',
      [ErrorCode.SERVICE_UNAVAILABLE]: '服务暂时不可用，请稍后重试',
      [ErrorCode.RESOURCE_NOT_FOUND]: '请检查请求地址是否正确',
      [ErrorCode.INVALID_PARAMETERS]: '请检查输入参数是否正确',
    }
    return suggestions[errorCode]
  }

  // 显示错误提示
  static showError(error: AppError | Error | string): void {
    const appError =
      error instanceof AppError
        ? error
        : error instanceof Error
          ? new AppError(error.message, ErrorType.UNKNOWN, ErrorSeverity.MEDIUM)
          : new AppError(error, ErrorType.UNKNOWN, ErrorSeverity.MEDIUM)

    const title = this.getErrorTitle(appError.type)
    const message = appError.recoverySuggestion
      ? `${appError.userMessage}\n\n${appError.recoverySuggestion}`
      : appError.userMessage

    switch (appError.severity) {
      case ErrorSeverity.CRITICAL:
        ElMessageBox.alert(message, title, {
          type: 'error',
          confirmButtonText: '确定',
        })
        break
      case ErrorSeverity.HIGH:
        ElMessage.error({
          message,
          duration: 10000,
          showClose: true,
        })
        break
      case ErrorSeverity.MEDIUM:
        ElMessage.warning({
          message: appError.userMessage,
          duration: 5000,
        })
        break
      case ErrorSeverity.LOW:
        ElMessage.info({
          message: appError.userMessage,
          duration: 3000,
        })
        break
    }
  }

  // 获取错误标题
  static getErrorTitle(errorType: ErrorType): string {
    const titles: Record<ErrorType, string> = {
      [ErrorType.SYSTEM]: '系统错误',
      [ErrorType.DATABASE]: '数据库错误',
      [ErrorType.REDIS]: '缓存错误',
      [ErrorType.NETWORK]: '网络错误',
      [ErrorType.BUSINESS]: '业务错误',
      [ErrorType.PERMISSION]: '权限错误',
      [ErrorType.VALIDATION]: '参数错误',
      [ErrorType.EXTERNAL_SERVICE]: '外部服务错误',
      [ErrorType.RESOURCE]: '资源错误',
      [ErrorType.UNKNOWN]: '未知错误',
    }
    return titles[errorType]
  }

  // 处理 Axios 错误
  static handleAxiosError(error: unknown): AppError {
    const axiosError = error as { response?: { data?: unknown; status?: number } }

    if (axiosError.response) {
      // 响应体可能为 null（后端无 body），需守卫后再访问字段
      const responseData = axiosError.response.data as ApiResponse | null | undefined

      if (responseData && responseData.error) {
        return AppError.fromBackendResponse(responseData.error)
      }

      if (responseData && responseData.message) {
        return new AppError(
          responseData.message,
          ErrorHandler.getErrorTypeFromStatusCode(axiosError.response.status || 500),
          ErrorSeverity.HIGH,
          {
            errorCode: responseData.code,
          },
        )
      }
    }

    return new AppError('网络请求失败', ErrorType.NETWORK, ErrorSeverity.HIGH, {
      recoverySuggestion: '请检查网络连接后重试',
    })
  }

  // 从 HTTP 状态码获取错误类型
  static getErrorTypeFromStatusCode(statusCode: number): ErrorType {
    if (statusCode >= 500) return ErrorType.SYSTEM
    if (statusCode === 401) return ErrorType.PERMISSION
    if (statusCode === 403) return ErrorType.PERMISSION
    if (statusCode === 404) return ErrorType.RESOURCE
    if (statusCode >= 400) return ErrorType.VALIDATION
    return ErrorType.UNKNOWN
  }

  // 记录错误日志
  static logError(error: AppError, context?: string): void {
    logger.error({
      message: error.message,
      type: error.type,
      severity: error.severity,
      requestId: error.requestId,
      errorCode: error.errorCode,
      context,
      timestamp: error.timestamp,
      technicalDetails: error.technicalDetails,
    })
  }

  // 全局错误处理
  static handle(error: unknown, context?: string): AppError {
    let appError: AppError

    if (error instanceof AppError) {
      appError = error
    } else if (error instanceof Error) {
      appError = new AppError(error.message, ErrorType.UNKNOWN, ErrorSeverity.MEDIUM, {
        originalError: error,
      })
    } else {
      appError = new AppError(String(error), ErrorType.UNKNOWN, ErrorSeverity.MEDIUM)
    }

    // 记录日志
    this.logError(appError, context)

    // 显示错误提示
    this.showError(appError)

    // 处理特殊错误
    if (
      appError.errorCode === ErrorCode.UNAUTHORIZED ||
      appError.errorCode === ErrorCode.TOKEN_EXPIRED
    ) {
      this.handleUnauthorized()
    }

    return appError
  }

  // 处理未授权错误
  static handleUnauthorized(): void {
    setTimeout(() => {
      window.location.href = '/login'
    }, 2000)
  }
}

// 全局错误处理函数
export const handleError = (error: unknown, context?: string): void => {
  ErrorHandler.handle(error, context)
}

export interface SafeResult<T> {
  success: boolean
  data?: T
  error?: unknown
}

export function wrapAsync<T>(fn: () => Promise<T>, context?: string): Promise<SafeResult<T>> {
  return fn()
    .then((data) => ({ success: true, data }))
    .catch((error: unknown) => {
      ErrorHandler.handle(error, context)
      return { success: false, error }
    })
}

export function wrapSync<T>(fn: () => T, context?: string): SafeResult<T> {
  try {
    return { success: true, data: fn() }
  } catch (error: unknown) {
    ErrorHandler.handle(error, context)
    return { success: false, error }
  }
}

export function getUserMessage(error: unknown): string {
  if (error instanceof AppError) {
    return error.userMessage
  }
  if (error instanceof Error) {
    return error.message
  }
  return String(error)
}
