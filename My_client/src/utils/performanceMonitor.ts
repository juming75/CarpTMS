export interface PerformanceMetric {
  id: string
  name: string
  value: number
  unit: string
  timestamp: number
  type: 'memory' | 'cpu' | 'network' | 'render' | 'api' | 'storage'
}

export interface APIMetric {
  url: string
  method: string
  duration: number
  status: number
  timestamp: number
  success: boolean
  requestSize?: number
  responseSize?: number
}

export interface MemoryInfo {
  usedJSHeapSize: number
  totalJSHeapSize: number
  jsHeapSizeLimit: number
}

export interface PerformanceSummary {
  memoryUsage: number
  avgAPIDuration: number
  apiSuccessRate: number
  pageLoadTime: number
  fps: number
  connectionType: string
}

export interface LongTaskMetric {
  id: string
  startTime: number
  duration: number
  timestamp: number
}

export interface NetworkRequest {
  url: string
  method: string
  startTime: number
  duration: number
  status: number
  initiatorType: string
}

class PerformanceMonitor {
  private metrics: PerformanceMetric[] = []
  private apiMetrics: APIMetric[] = []
  private longTaskMetrics: LongTaskMetric[] = []
  private networkRequests: NetworkRequest[] = []
  private maxMetrics = 100
  private maxAPIMetrics = 100
  private maxLongTasks = 20
  private maxNetworkRequests = 50
  private intervalId: number | null = null
  private longTaskObserver: PerformanceObserver | null = null
  private networkObserver: PerformanceObserver | null = null
  private listeners: Set<() => void> = new Set()
  private fpsFrames: number[] = []
  private lastFrameTime = 0

  subscribe(listener: () => void): () => void {
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  private notify(): void {
    this.listeners.forEach((listener) => listener())
  }

  start(): void {
    if (this.intervalId) return

    // 启动定时指标收集
    this.intervalId = window.setInterval(() => {
      this.collectMetrics()
    }, 2000)

    // 启动长任务监控
    this.startLongTaskMonitoring()

    // 启动网络请求监控
    this.startNetworkMonitoring()

    // 启动FPS监控
    this.startFPSMonitoring()

    this.collectMetrics()
  }

  stop(): void {
    if (this.intervalId) {
      clearInterval(this.intervalId)
      this.intervalId = null
    }

    if (this.longTaskObserver) {
      this.longTaskObserver.disconnect()
      this.longTaskObserver = null
    }

    if (this.networkObserver) {
      this.networkObserver.disconnect()
      this.networkObserver = null
    }
  }

  private collectMetrics(): void {
    this.collectMemoryMetrics()
    this.collectRenderMetrics()
    this.collectStorageMetrics()
    this.notify()
  }

  private collectMemoryMetrics(): void {
    if (window.performance && (window.performance as unknown as { memory: MemoryInfo }).memory) {
      const memory = (window.performance as unknown as { memory: MemoryInfo }).memory
      const usedMB = (memory.usedJSHeapSize / (1024 * 1024)).toFixed(2)
      const totalMB = (memory.totalJSHeapSize / (1024 * 1024)).toFixed(2)
      const limitMB = (memory.jsHeapSizeLimit / (1024 * 1024)).toFixed(2)

      this.addMetric({
        id: `memory-used-${Date.now()}`,
        name: '已用内存',
        value: parseFloat(usedMB),
        unit: 'MB',
        timestamp: Date.now(),
        type: 'memory',
      })

      this.addMetric({
        id: `memory-total-${Date.now()}`,
        name: '总内存',
        value: parseFloat(totalMB),
        unit: 'MB',
        timestamp: Date.now(),
        type: 'memory',
      })

      this.addMetric({
        id: `memory-limit-${Date.now()}`,
        name: '内存限制',
        value: parseFloat(limitMB),
        unit: 'MB',
        timestamp: Date.now(),
        type: 'memory',
      })
    }
  }

  private collectRenderMetrics(): void {
    const timing = window.performance.timing
    const navigationStart = timing.navigationStart

    const paintTiming = (
      window as unknown as {
        performance: {
          getEntriesByType: (
            type: string,
          ) => Array<{ startTime: number; duration: number; name: string }>
        }
      }
    ).performance.getEntriesByType('paint')

    paintTiming.forEach((entry) => {
      const name = entry.name === 'first-paint' ? '首次绘制' : '首次内容绘制'
      this.addMetric({
        id: `render-${entry.name}-${Date.now()}`,
        name,
        value: entry.startTime,
        unit: 'ms',
        timestamp: Date.now(),
        type: 'render',
      })
    })

    const lcpEntries = (
      window as unknown as {
        performance: {
          getEntriesByType: (type: string) => Array<{ startTime: number; duration: number }>
        }
      }
    ).performance.getEntriesByType('largest-contentful-paint')
    lcpEntries.forEach((entry) => {
      this.addMetric({
        id: `lcp-${Date.now()}`,
        name: '最大内容绘制(LCP)',
        value: entry.startTime,
        unit: 'ms',
        timestamp: Date.now(),
        type: 'render',
      })
    })

    if (timing.loadEventEnd - navigationStart > 0) {
      this.addMetric({
        id: `load-time-${Date.now()}`,
        name: '页面加载时间',
        value: timing.loadEventEnd - navigationStart,
        unit: 'ms',
        timestamp: Date.now(),
        type: 'render',
      })
    }
  }

  private collectStorageMetrics(): void {
    if (navigator.storage && navigator.storage.estimate) {
      navigator.storage
        .estimate()
        .then((estimate) => {
          const usedGB = ((estimate?.usage ?? 0) / (1024 * 1024 * 1024)).toFixed(2)
          const quotaGB = ((estimate?.quota ?? 0) / (1024 * 1024 * 1024)).toFixed(2)

          this.addMetric({
            id: `storage-used-${Date.now()}`,
            name: '已用存储',
            value: parseFloat(usedGB),
            unit: 'GB',
            timestamp: Date.now(),
            type: 'storage',
          })

          this.addMetric({
            id: `storage-quota-${Date.now()}`,
            name: '存储配额',
            value: parseFloat(quotaGB),
            unit: 'GB',
            timestamp: Date.now(),
            type: 'storage',
          })
        })
        .catch(() => {})
    }
  }

  private startLongTaskMonitoring(): void {
    if (
      'PerformanceObserver' in window &&
      'LongTaskObserver' in (window as unknown as Record<string, unknown>)
    ) {
      this.longTaskObserver = new PerformanceObserver((entries) => {
        entries.getEntries().forEach((entry) => {
          const longTask = entry as unknown as { startTime: number; duration: number }
          this.longTaskMetrics.unshift({
            id: `longtask-${Date.now()}`,
            startTime: longTask.startTime,
            duration: longTask.duration,
            timestamp: Date.now(),
          })

          if (this.longTaskMetrics.length > this.maxLongTasks) {
            this.longTaskMetrics.pop()
          }
        })
        this.notify()
      })

      this.longTaskObserver?.observe({ entryTypes: ['longtask'] })
    }
  }

  private startNetworkMonitoring(): void {
    if ('PerformanceObserver' in window) {
      this.networkObserver = new PerformanceObserver((entries) => {
        entries.getEntries().forEach((entry) => {
          const request = entry as unknown as {
            name: string
            requestMethod: string
            startTime: number
            duration: number
            responseStatus: number
            initiatorType: string
          }

          this.networkRequests.unshift({
            url: request.name,
            method: request.requestMethod || 'GET',
            startTime: request.startTime,
            duration: request.duration,
            status: request.responseStatus,
            initiatorType: request.initiatorType,
          })

          if (this.networkRequests.length > this.maxNetworkRequests) {
            this.networkRequests.pop()
          }
        })
        this.notify()
      })

      this.networkObserver.observe({ entryTypes: ['resource'] })
    }
  }

  private startFPSMonitoring(): void {
    const animate = (timestamp: number) => {
      if (this.lastFrameTime > 0) {
        const delta = timestamp - this.lastFrameTime
        const fps = 1000 / delta
        this.fpsFrames.push(fps)

        if (this.fpsFrames.length > 60) {
          this.fpsFrames.shift()
        }
      }
      this.lastFrameTime = timestamp

      if (this.intervalId) {
        requestAnimationFrame(animate)
      }
    }

    requestAnimationFrame(animate)
  }

  trackAPI(
    url: string,
    method: string,
    duration: number,
    status: number,
    requestSize?: number,
    responseSize?: number,
  ): void {
    const metric: APIMetric = {
      url,
      method,
      duration,
      status,
      timestamp: Date.now(),
      success: status >= 200 && status < 300,
      requestSize,
      responseSize,
    }

    this.apiMetrics.unshift(metric)
    if (this.apiMetrics.length > this.maxAPIMetrics) {
      this.apiMetrics.pop()
    }
    this.notify()
  }

  private addMetric(metric: PerformanceMetric): void {
    this.metrics.unshift(metric)
    if (this.metrics.length > this.maxMetrics) {
      this.metrics.pop()
    }
  }

  getMetrics(): PerformanceMetric[] {
    return [...this.metrics]
  }

  getAPIMetrics(): APIMetric[] {
    return [...this.apiMetrics]
  }

  getLongTaskMetrics(): LongTaskMetric[] {
    return [...this.longTaskMetrics]
  }

  getNetworkRequests(): NetworkRequest[] {
    return [...this.networkRequests]
  }

  getMemoryMetrics(): PerformanceMetric[] {
    return this.metrics.filter((m) => m.type === 'memory')
  }

  getStorageMetrics(): PerformanceMetric[] {
    return this.metrics.filter((m) => m.type === 'storage')
  }

  getAPISummary(): {
    avgDuration: number
    successRate: number
    count: number
    p95Duration: number
    totalRequestSize: number
    totalResponseSize: number
  } {
    if (this.apiMetrics.length === 0) {
      return {
        avgDuration: 0,
        successRate: 0,
        count: 0,
        p95Duration: 0,
        totalRequestSize: 0,
        totalResponseSize: 0,
      }
    }

    const avgDuration =
      this.apiMetrics.reduce((sum, m) => sum + m.duration, 0) / this.apiMetrics.length
    const successRate =
      (this.apiMetrics.filter((m) => m.success).length / this.apiMetrics.length) * 100

    // 计算P95延迟
    const sortedDurations = [...this.apiMetrics].map((m) => m.duration).sort((a, b) => a - b)
    const p95Index = Math.floor(sortedDurations.length * 0.95)
    const p95Duration = sortedDurations[p95Index] || 0

    const totalRequestSize = this.apiMetrics.reduce((sum, m) => sum + (m.requestSize || 0), 0)
    const totalResponseSize = this.apiMetrics.reduce((sum, m) => sum + (m.responseSize || 0), 0)

    return {
      avgDuration: parseFloat(avgDuration.toFixed(2)),
      successRate: parseFloat(successRate.toFixed(2)),
      count: this.apiMetrics.length,
      p95Duration: parseFloat(p95Duration.toFixed(2)),
      totalRequestSize,
      totalResponseSize,
    }
  }

  getFPS(): number {
    if (this.fpsFrames.length === 0) return 0
    const avgFps = this.fpsFrames.reduce((sum, fps) => sum + fps, 0) / this.fpsFrames.length
    return parseFloat(avgFps.toFixed(1))
  }

  getCurrentMemoryUsage(): number {
    if (window.performance && (window.performance as unknown as { memory: MemoryInfo }).memory) {
      const memory = (window.performance as unknown as { memory: MemoryInfo }).memory
      return parseFloat(((memory.usedJSHeapSize / memory.jsHeapSizeLimit) * 100).toFixed(2))
    }
    return 0
  }

  getConnectionType(): string {
    if ('connection' in navigator) {
      const connection = navigator.connection as unknown as { effectiveType: string }
      return connection.effectiveType || 'unknown'
    }
    return 'unknown'
  }

  getSummary(): PerformanceSummary {
    const apiSummary = this.getAPISummary()
    const memoryUsage = this.getCurrentMemoryUsage()

    // 获取页面加载时间
    const timing = window.performance.timing
    const pageLoadTime = timing.loadEventEnd - timing.navigationStart

    return {
      memoryUsage,
      avgAPIDuration: apiSummary.avgDuration,
      apiSuccessRate: apiSummary.successRate,
      pageLoadTime: pageLoadTime > 0 ? pageLoadTime : 0,
      fps: this.getFPS(),
      connectionType: this.getConnectionType(),
    }
  }

  reset(): void {
    this.metrics = []
    this.apiMetrics = []
    this.longTaskMetrics = []
    this.networkRequests = []
    this.fpsFrames = []
    this.notify()
  }
}

export const performanceMonitor = new PerformanceMonitor()

export function initPerformanceMonitoring(): void {
  performanceMonitor.start()
}

export function trackAPICall(url: string, method: string, duration: number, status: number): void {
  performanceMonitor.trackAPI(url, method, duration, status)
}
