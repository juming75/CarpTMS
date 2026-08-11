// 性能监控服务
export enum PerformanceMetric {
  API_REQUEST = 'api_request',
  PAGE_LOAD = 'page_load',
  LONG_TASK = 'long_task',
  USER_ACTION = 'user_action',
}

export enum UserAction {
  CLICK = 'click',
  INPUT = 'input',
  NAVIGATE = 'navigate',
  SUBMIT = 'submit',
}

interface MetricRecord {
  metric: PerformanceMetric
  duration: number
  metadata?: Record<string, unknown>
  timestamp: number
}

class MonitoringService {
  private records: MetricRecord[] = []
  private observers: PerformanceObserver[] = []
  private initialized = false

  init() {
    if (this.initialized || typeof window === 'undefined') return

    this.initialized = true
    this.monitorNetworkRequests()
    this.monitorLongTasks()
  }

  cleanup() {
    this.observers.forEach((obs) => obs.disconnect())
    this.observers = []
    this.records = []
    this.initialized = false
  }

  recordPerformance(
    metric: PerformanceMetric,
    duration: number,
    metadata?: Record<string, unknown>,
  ) {
    this.records.push({
      metric,
      duration,
      metadata,
      timestamp: Date.now(),
    })

    // 保持最近 1000 条记录
    if (this.records.length > 1000) {
      this.records = this.records.slice(-1000)
    }
  }

  getMetrics(): MetricRecord[] {
    return [...this.records]
  }

  // 兼容测试接口：获取监控数据（别名）
  getMonitorData(): MetricRecord[] {
    return this.getMetrics()
  }

  // 兼容测试接口：记录错误
  recordError(error: Error, context?: Record<string, unknown>) {
    this.recordPerformance(PerformanceMetric.API_REQUEST, 0, {
      error: error.message,
      stack: error.stack,
      ...context,
    })
  }

  // 兼容测试接口：记录用户操作
  recordUserAction(action: UserAction, metadata?: Record<string, unknown>) {
    this.recordPerformance(PerformanceMetric.USER_ACTION, 0, {
      action,
      ...metadata,
    })
  }

  getAverageDuration(metric: PerformanceMetric): number {
    const filtered = this.records.filter((r) => r.metric === metric)
    if (filtered.length === 0) return 0
    return filtered.reduce((sum, r) => sum + r.duration, 0) / filtered.length
  }

  // 监控网络请求
  private monitorNetworkRequests() {
    if (typeof window !== 'undefined' && window.performance && 'measure' in window.performance) {
      const recordPerf = this.recordPerformance.bind(this)

      const originalFetch = window.fetch
      window.fetch = async (...args) => {
        const url = args[0] as string
        const start = window.performance.now()

        try {
          const response = await originalFetch(...args)
          const end = window.performance.now()
          const duration = end - start

          recordPerf(PerformanceMetric.API_REQUEST, duration, {
            url,
            status: response.status,
            statusText: response.statusText,
            method: (args[1] as RequestInit)?.method || 'GET',
          })

          return response
        } catch (error) {
          const end = window.performance.now()
          const duration = end - start

          recordPerf(PerformanceMetric.API_REQUEST, duration, {
            url,
            error: String(error),
            method: (args[1] as RequestInit)?.method || 'GET',
          })

          throw error
        }
      }

      if (window.XMLHttpRequest) {
        const originalXHROpen = window.XMLHttpRequest.prototype.open
        window.XMLHttpRequest.prototype.open = function (
          method: string,
          url: string | URL,
          async: boolean = true,
          username?: string | null,
          password?: string | null,
        ) {
          const start = window.performance.now()

          this.addEventListener('load', () => {
            const end = window.performance.now()
            const duration = end - start

            recordPerf(PerformanceMetric.API_REQUEST, duration, {
              url: url as string,
              status: this.status,
              statusText: this.statusText,
              method,
            })
          })

          this.addEventListener('error', () => {
            const end = window.performance.now()
            const duration = end - start

            recordPerf(PerformanceMetric.API_REQUEST, duration, {
              url: url as string,
              error: 'Network error',
              method,
            })
          })

          return originalXHROpen.call(this, method, url, async, username, password)
        }
      }
    }
  }

  // 监控长任务
  private monitorLongTasks() {
    if (typeof window !== 'undefined' && 'LongTaskTiming' in window && window.PerformanceObserver) {
      const observer = new window.PerformanceObserver((list) => {
        list.getEntries().forEach((entry) => {
          this.recordPerformance(PerformanceMetric.LONG_TASK, entry.duration, {
            name: entry.name,
            startTime: entry.startTime,
            entryType: entry.entryType,
          })
        })
      })

      observer.observe({ entryTypes: ['longtask'] })
      this.observers.push(observer)
    }
  }
}

export const monitoringService = new MonitoringService()
export default monitoringService
