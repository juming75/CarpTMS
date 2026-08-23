// 系统监控大屏 API（对接后端 /api/admin/* 端点）
//
// 复用全局 typedApi 实例（拦截器已自动解包 ApiResponse.data），
// 与项目其他 api/*.ts 保持一致的导入模式。
import { typedApi as api } from '@/services/apiClient'
import logger from '@/utils/logger'

// ==================== Prometheus 指标（JSON 解析后）====================
export interface MetricSample {
  labels: Record<string, string>
  /** 计数器/仪表值；histogram/summary 时为 null */
  value: number | null
  histogram: {
    sample_count: number
    sample_sum: number
    /** [上界, 累计计数] */
    buckets: [string, number][]
  } | null
  summary: {
    sample_count: number
    sample_sum: number
    /** [分位数, 值] */
    quantiles: [number, number][]
  } | null
}

export interface MetricFamily {
  name: string
  help: string
  metric_type: string
  samples: MetricSample[]
}

export interface MetricsResponse {
  metrics: MetricFamily[]
  timestamp: string
}

// ==================== 流媒体监控汇总 ====================
export interface StreamMonitorMetrics {
  device_online_rate: number
  latency_p50: number
  latency_p95: number
  latency_p99: number
  stream_success_rate: number
  cpu_usage: number
  memory_usage: number
  bandwidth_usage: number
  active_streams: number
  total_devices: number
  online_devices: number
  total_framerate: number
  error_rate: number
}

export interface StreamAlert {
  level: string
  metric: string
  message: string
  value: number
  threshold: number
}

export interface StreamMonitorResponse {
  metrics: StreamMonitorMetrics
  alerts: StreamAlert[]
}

// ==================== 服务端日志 ====================
export interface LogEntry {
  timestamp: string
  level: string
  target: string
  message: string
}

export interface LogsResponse {
  logs: LogEntry[]
  count: number
  limit: number
}

// 获取 Prometheus 指标（JSON 格式）
export function getMetrics(): Promise<MetricsResponse> {
  return api.get<MetricsResponse>('/api/admin/metrics')
}

// 获取流媒体监控汇总
export function getStreamMonitor(): Promise<StreamMonitorResponse> {
  return api.get<StreamMonitorResponse>('/api/admin/stream-monitor')
}

// 获取最近服务端日志
export function getRecentLogs(limit = 50): Promise<LogsResponse> {
  return api.get<LogsResponse>(`/api/admin/logs?limit=${limit}`)
}

// ==================== 工具：从 Prometheus 指标族中按名称提取数值 ====================
/** 查找指定名称的指标族 */
export function findMetricFamily(
  metrics: MetricsResponse | null | undefined,
  name: string,
): MetricFamily | undefined {
  if (!metrics) return undefined
  return metrics.metrics.find((m) => m.name === name)
}

/** 查找名称包含 keyword 的指标族（首个命中） */
export function findMetricFamilyByKeyword(
  metrics: MetricsResponse | null | undefined,
  keyword: string,
): MetricFamily | undefined {
  if (!metrics) return undefined
  const lower = keyword.toLowerCase()
  return metrics.metrics.find((m) => m.name.toLowerCase().includes(lower))
}

/** 从指标族中按 labels 子集匹配样本并返回 value（counter/gauge） */
export function findSampleValue(
  family: MetricFamily | undefined,
  labelFilter: Record<string, string> = {},
): number {
  if (!family) return 0
  const sample = family.samples.find((s) => {
    for (const [k, v] of Object.entries(labelFilter)) {
      if (s.labels[k] !== v) return false
    }
    return true
  })
  return sample?.value ?? 0
}

/** 汇总指标族所有样本 value 之和（counter/gauge） */
export function sumMetricFamily(family: MetricFamily | undefined): number {
  if (!family) return 0
  return family.samples.reduce((acc, s) => acc + (s.value ?? 0), 0)
}

/** 安全获取：避免单次请求失败导致整页崩溃 */
export async function safeGet<T>(fn: () => Promise<T>, fallback: T): Promise<T> {
  try {
    return await fn()
  } catch (err) {
    logger.error('[monitor api] 请求失败，使用兜底值', err)
    return fallback
  }
}
