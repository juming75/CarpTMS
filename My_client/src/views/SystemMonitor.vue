<template>
  <div class="system-monitor">
    <!-- 顶部状态卡 -->
    <el-row :gutter="16" class="stat-row">
      <el-col :xs="12" :sm="12" :md="6" v-for="card in statCards" :key="card.key">
        <el-card class="stat-card" :body-style="{ padding: '18px 20px' }">
          <div class="stat-card-inner">
            <div class="stat-icon" :style="{ background: card.color + '22', color: card.color }">
              <el-icon :size="24"><component :is="card.icon" /></el-icon>
            </div>
            <div class="stat-content">
              <div class="stat-title">{{ card.title }}</div>
              <div class="stat-value" :style="{ color: card.color }">
                {{ card.value }}<span class="stat-unit" v-if="card.unit">{{ card.unit }}</span>
              </div>
              <el-tag :type="card.tagType" size="small" effect="dark" class="stat-tag">
                {{ card.tagText }}
              </el-tag>
            </div>
          </div>
        </el-card>
      </el-col>
    </el-row>

    <!-- 图表区 第一行 -->
    <el-row :gutter="16" class="chart-row">
      <el-col :xs="24" :md="12">
        <el-card class="chart-card" shadow="never">
          <template #header>
            <div class="card-header">
              <span class="card-title">端到端延迟 P50/P95/P99</span>
              <el-tag size="small" type="info" effect="dark">每5秒更新</el-tag>
            </div>
          </template>
          <div ref="latencyChartRef" class="chart-box"></div>
        </el-card>
      </el-col>
      <el-col :xs="24" :md="12">
        <el-card class="chart-card" shadow="never">
          <template #header>
            <div class="card-header">
              <span class="card-title">GOP 缓存命中率</span>
              <el-tag size="small" type="info" effect="dark">命中 / 未命中</el-tag>
            </div>
          </template>
          <div ref="gopChartRef" class="chart-box"></div>
        </el-card>
      </el-col>
    </el-row>

    <!-- 图表区 第二行 -->
    <el-row :gutter="16" class="chart-row">
      <el-col :xs="24" :md="8">
        <el-card class="chart-card" shadow="never">
          <template #header>
            <div class="card-header">
              <span class="card-title">UDP 重组成功率</span>
            </div>
          </template>
          <div ref="udpGaugeRef" class="chart-box"></div>
        </el-card>
      </el-col>
      <el-col :xs="24" :md="8">
        <el-card class="chart-card" shadow="never">
          <template #header>
            <div class="card-header">
              <span class="card-title">帧类型分布</span>
            </div>
          </template>
          <div ref="frameChartRef" class="chart-box"></div>
        </el-card>
      </el-col>
      <el-col :xs="24" :md="8">
        <el-card class="chart-card" shadow="never">
          <template #header>
            <div class="card-header">
              <span class="card-title">带宽使用</span>
              <el-tag size="small" type="info" effect="dark">Mbps · 近60秒</el-tag>
            </div>
          </template>
          <div ref="bandwidthChartRef" class="chart-box"></div>
        </el-card>
      </el-col>
    </el-row>

    <!-- 图表区 第三行 -->
    <el-row :gutter="16" class="chart-row">
      <el-col :xs="24" :md="12">
        <el-card class="chart-card" shadow="never">
          <template #header>
            <div class="card-header">
              <span class="card-title">内存使用率</span>
              <el-tag size="small" type="info" effect="dark">近60秒</el-tag>
            </div>
          </template>
          <div ref="memoryChartRef" class="chart-box"></div>
        </el-card>
      </el-col>
      <el-col :xs="24" :md="12">
        <el-card class="chart-card log-card" shadow="never">
          <template #header>
            <div class="card-header">
              <span class="card-title">实时日志</span>
              <el-tag size="small" :type="logs.length > 0 ? 'success' : 'info'" effect="dark">
                {{ logs.length }} 条
              </el-tag>
            </div>
          </template>
          <div class="log-feed" ref="logFeedRef">
            <div v-if="logs.length === 0" class="log-empty">暂无日志</div>
            <div v-for="(log, idx) in logs" :key="idx" class="log-line">
              <span class="log-time">{{ formatLogTime(log.timestamp) }}</span>
              <span class="log-level" :class="levelClass(log.level)">{{ log.level }}</span>
              <span class="log-target">[{{ shortTarget(log.target) }}]</span>
              <span class="log-msg">{{ log.message }}</span>
            </div>
          </div>
        </el-card>
      </el-col>
    </el-row>
  </div>
</template>

<script setup lang="ts">
import { ref, reactive, computed, onMounted, onBeforeUnmount, nextTick } from 'vue'
import * as echarts from 'echarts/core'
import { LineChart, PieChart, GaugeChart, BarChart } from 'echarts/charts'
import {
  TitleComponent,
  TooltipComponent,
  LegendComponent,
  GridComponent,
  DataZoomComponent,
} from 'echarts/components'
import { CanvasRenderer } from 'echarts/renderers'
import { Cpu, Connection, Monitor, VideoCamera } from '@element-plus/icons-vue'
import logger from '@/utils/logger'
import {
  getMetrics,
  getStreamMonitor,
  getRecentLogs,
  findMetricFamilyByKeyword,
  findSampleValue,
  sumMetricFamily,
  safeGet,
  type MetricsResponse,
  type StreamMonitorResponse,
  type LogEntry,
} from '@/api/monitor'

echarts.use([
  LineChart,
  PieChart,
  GaugeChart,
  BarChart,
  TitleComponent,
  TooltipComponent,
  LegendComponent,
  GridComponent,
  DataZoomComponent,
  CanvasRenderer,
])

// ==================== 颜色常量 ====================
const COLOR_GREEN = '#67c23a'
const COLOR_YELLOW = '#e6a23c'
const COLOR_RED = '#f56c6c'
const COLOR_BLUE = '#409eff'
const COLOR_PURPLE = '#b37feb'
const COLOR_CYAN = '#36cfc9'

// ==================== 响应式数据 ====================
const streamData = ref<StreamMonitorResponse | null>(null)
const metricsData = ref<MetricsResponse | null>(null)
const logs = ref<LogEntry[]>([])

// 时间序列历史（最多 12 个点 = 60 秒）
const MAX_HISTORY = 12
const latencyHistory = reactive<{ time: string; p50: number; p95: number; p99: number }[]>([])
const bandwidthHistory = reactive<{ time: string; value: number }[]>([])
const memoryHistory = reactive<{ time: string; value: number }[]>([])

// ==================== ECharts 实例 ====================
const latencyChartRef = ref<HTMLElement>()
const gopChartRef = ref<HTMLElement>()
const udpGaugeRef = ref<HTMLElement>()
const frameChartRef = ref<HTMLElement>()
const bandwidthChartRef = ref<HTMLElement>()
const memoryChartRef = ref<HTMLElement>()
const logFeedRef = ref<HTMLElement>()

let latencyChart: echarts.ECharts | null = null
let gopChart: echarts.ECharts | null = null
let udpGauge: echarts.ECharts | null = null
let frameChart: echarts.ECharts | null = null
let bandwidthChart: echarts.ECharts | null = null
let memoryChart: echarts.ECharts | null = null

let refreshTimer: number | null = null
let resizeObserver: ResizeObserver | null = null

// ==================== 顶部状态卡 ====================
const statCards = computed(() => {
  const m = streamData.value?.metrics
  const activeStreams = m?.active_streams ?? 0
  const onlineDevices = m?.online_devices ?? 0
  const totalFps = m?.total_framerate ?? 0
  const wsConnections = extractWsConnections()

  return [
    {
      key: 'streams',
      title: '实时流数',
      value: activeStreams,
      unit: '',
      icon: VideoCamera,
      color: activeStreams > 0 ? COLOR_GREEN : COLOR_YELLOW,
      tagType: activeStreams > 0 ? 'success' : 'warning',
      tagText: activeStreams > 0 ? '正常' : '空闲',
    },
    {
      key: 'ws',
      title: 'WS 连接数',
      value: wsConnections,
      unit: '',
      icon: Connection,
      color: wsConnections > 0 ? COLOR_GREEN : COLOR_RED,
      tagType: wsConnections > 0 ? 'success' : 'danger',
      tagText: wsConnections > 0 ? '已连接' : '无连接',
    },
    {
      key: 'devices',
      title: '在线设备',
      value: onlineDevices,
      unit: '',
      icon: Monitor,
      color: COLOR_GREEN,
      tagType: 'success',
      tagText: `共 ${m?.total_devices ?? 0} 台`,
    },
    {
      key: 'fps',
      title: '总帧率',
      value: totalFps,
      unit: ' fps',
      icon: Cpu,
      color: totalFps > 0 ? COLOR_GREEN : COLOR_YELLOW,
      tagType: totalFps > 0 ? 'success' : 'warning',
      tagText: totalFps > 0 ? '正常' : '无数据',
    },
  ]
})

// 从 Prometheus 指标中提取 WebSocket 连接数
function extractWsConnections(): number {
  const fam =
    findMetricFamilyByKeyword(metricsData.value, 'websocket') ||
    findMetricFamilyByKeyword(metricsData.value, 'ws_connection')
  return sumMetricFamily(fam)
}

// ==================== 图表初始化 ====================
function initCharts() {
  if (latencyChartRef.value) latencyChart = echarts.init(latencyChartRef.value)
  if (gopChartRef.value) gopChart = echarts.init(gopChartRef.value)
  if (udpGaugeRef.value) udpGauge = echarts.init(udpGaugeRef.value)
  if (frameChartRef.value) frameChart = echarts.init(frameChartRef.value)
  if (bandwidthChartRef.value) bandwidthChart = echarts.init(bandwidthChartRef.value)
  if (memoryChartRef.value) memoryChart = echarts.init(memoryChartRef.value)
  resizeAllCharts()
}

function resizeAllCharts() {
  latencyChart?.resize()
  gopChart?.resize()
  udpGauge?.resize()
  frameChart?.resize()
  bandwidthChart?.resize()
  memoryChart?.resize()
}

// ==================== 图表更新 ====================
function updateLatencyChart() {
  if (!latencyChart) return
  latencyChart.setOption({
    tooltip: { trigger: 'axis' },
    legend: { data: ['P50', 'P95', 'P99'], textStyle: { color: '#c0c4cc' }, top: 0 },
    grid: { left: 50, right: 20, top: 40, bottom: 30 },
    xAxis: {
      type: 'category',
      data: latencyHistory.map((h) => h.time),
      axisLabel: { color: '#909399', fontSize: 10 },
      axisLine: { lineStyle: { color: '#3a3f4b' } },
    },
    yAxis: {
      type: 'value',
      name: 'ms',
      nameTextStyle: { color: '#909399' },
      axisLabel: { color: '#909399' },
      splitLine: { lineStyle: { color: '#2a2f3a' } },
    },
    series: [
      {
        name: 'P50',
        type: 'line',
        smooth: true,
        data: latencyHistory.map((h) => +h.p50.toFixed(1)),
        itemStyle: { color: COLOR_GREEN },
      },
      {
        name: 'P95',
        type: 'line',
        smooth: true,
        data: latencyHistory.map((h) => +h.p95.toFixed(1)),
        itemStyle: { color: COLOR_YELLOW },
      },
      {
        name: 'P99',
        type: 'line',
        smooth: true,
        data: latencyHistory.map((h) => +h.p99.toFixed(1)),
        itemStyle: { color: COLOR_RED },
      },
    ],
  })
}

function updateGopChart() {
  if (!gopChart) return
  const hits = extractGopHits()
  const misses = extractGopMisses()
  const total = hits + misses
  const rate = total > 0 ? ((hits / total) * 100).toFixed(1) : '0.0'
  gopChart.setOption({
    tooltip: { trigger: 'item', formatter: '{b}: {c} ({d}%)' },
    legend: { bottom: 0, textStyle: { color: '#c0c4cc' } },
    title: {
      text: `${rate}%`,
      subtext: '命中率',
      left: 'center',
      top: '38%',
      textStyle: { color: total > 0 ? COLOR_GREEN : COLOR_YELLOW, fontSize: 22 },
      subtextStyle: { color: '#909399', fontSize: 12 },
    },
    series: [
      {
        type: 'pie',
        radius: ['45%', '65%'],
        center: ['50%', '45%'],
        avoidLabelOverlap: false,
        label: { show: false },
        data: [
          { value: hits, name: '命中', itemStyle: { color: COLOR_GREEN } },
          { value: misses, name: '未命中', itemStyle: { color: COLOR_RED } },
        ],
      },
    ],
  })
}

function updateUdpGauge() {
  if (!udpGauge) return
  const rate = extractUdpReassemblyRate()
  udpGauge.setOption({
    series: [
      {
        type: 'gauge',
        min: 0,
        max: 100,
        progress: { show: true, width: 14 },
        axisLine: { lineStyle: { width: 14, color: [
          [0.7, COLOR_RED],
          [0.9, COLOR_YELLOW],
          [1, COLOR_GREEN],
        ] } },
        pointer: { itemStyle: { color: 'auto' } },
        axisTick: { distance: -18, length: 6, lineStyle: { color: '#fff', width: 1 } },
        splitLine: { distance: -20, length: 10, lineStyle: { color: '#fff', width: 2 } },
        axisLabel: { color: '#909399', distance: 8, fontSize: 10 },
        detail: {
          valueAnimation: true,
          formatter: '{value}%',
          color: rate >= 90 ? COLOR_GREEN : rate >= 70 ? COLOR_YELLOW : COLOR_RED,
          fontSize: 20,
          offsetCenter: [0, '70%'],
        },
        data: [{ value: +rate.toFixed(1) }],
      },
    ],
  })
}

function updateFrameChart() {
  if (!frameChart) return
  const dist = extractFrameDistribution()
  frameChart.setOption({
    tooltip: { trigger: 'axis' },
    grid: { left: 50, right: 20, top: 20, bottom: 30 },
    xAxis: {
      type: 'category',
      data: ['I 帧', 'P 帧', 'B 帧', '音频'],
      axisLabel: { color: '#909399' },
      axisLine: { lineStyle: { color: '#3a3f4b' } },
    },
    yAxis: {
      type: 'value',
      axisLabel: { color: '#909399' },
      splitLine: { lineStyle: { color: '#2a2f3a' } },
    },
    series: [
      {
        type: 'bar',
        data: [
          { value: dist.iFrame, itemStyle: { color: COLOR_BLUE } },
          { value: dist.pFrame, itemStyle: { color: COLOR_GREEN } },
          { value: dist.bFrame, itemStyle: { color: COLOR_CYAN } },
          { value: dist.audio, itemStyle: { color: COLOR_PURPLE } },
        ],
        barWidth: '40%',
      },
    ],
  })
}

function updateBandwidthChart() {
  if (!bandwidthChart) return
  bandwidthChart.setOption({
    tooltip: { trigger: 'axis' },
    grid: { left: 50, right: 20, top: 20, bottom: 30 },
    xAxis: {
      type: 'category',
      boundaryGap: false,
      data: bandwidthHistory.map((h) => h.time),
      axisLabel: { color: '#909399', fontSize: 10 },
      axisLine: { lineStyle: { color: '#3a3f4b' } },
    },
    yAxis: {
      type: 'value',
      name: 'Mbps',
      nameTextStyle: { color: '#909399' },
      axisLabel: { color: '#909399' },
      splitLine: { lineStyle: { color: '#2a2f3a' } },
    },
    series: [
      {
        type: 'line',
        smooth: true,
        showSymbol: false,
        data: bandwidthHistory.map((h) => +h.value.toFixed(2)),
        itemStyle: { color: COLOR_BLUE },
        areaStyle: {
          color: new echarts.graphic.LinearGradient(0, 0, 0, 1, [
            { offset: 0, color: 'rgba(64,158,255,0.4)' },
            { offset: 1, color: 'rgba(64,158,255,0.02)' },
          ]),
        },
      },
    ],
  })
}

function updateMemoryChart() {
  if (!memoryChart) return
  memoryChart.setOption({
    tooltip: { trigger: 'axis', formatter: (p: unknown) => fmtMemTooltip(p) },
    grid: { left: 50, right: 20, top: 20, bottom: 30 },
    xAxis: {
      type: 'category',
      boundaryGap: false,
      data: memoryHistory.map((h) => h.time),
      axisLabel: { color: '#909399', fontSize: 10 },
      axisLine: { lineStyle: { color: '#3a3f4b' } },
    },
    yAxis: {
      type: 'value',
      max: 100,
      axisLabel: { color: '#909399', formatter: '{value}%' },
      splitLine: { lineStyle: { color: '#2a2f3a' } },
    },
    series: [
      {
        type: 'line',
        smooth: true,
        showSymbol: false,
        data: memoryHistory.map((h) => +h.value.toFixed(1)),
        itemStyle: { color: COLOR_PURPLE },
        areaStyle: {
          color: new echarts.graphic.LinearGradient(0, 0, 0, 1, [
            { offset: 0, color: 'rgba(179,127,235,0.4)' },
            { offset: 1, color: 'rgba(179,127,235,0.02)' },
          ]),
        },
        markLine: {
          silent: true,
          symbol: 'none',
          lineStyle: { color: COLOR_YELLOW, type: 'dashed' },
          data: [{ yAxis: 85, label: { formatter: '告警 85%', color: COLOR_YELLOW } }],
        },
      },
    ],
  })
}

function fmtMemTooltip(p: unknown): string {
  const params = p as { name: string; value: number }[]
  if (!params || !params.length) return ''
  return `${params[0].name}<br/>内存: <b>${params[0].value.toFixed(1)}%</b>`
}

// ==================== 指标提取（带兜底）====================
function extractGopHits(): number {
  const fam =
    findMetricFamilyByKeyword(metricsData.value, 'gop_cache_hit') ||
    findMetricFamilyByKeyword(metricsData.value, 'gop_hit')
  return sumMetricFamily(fam)
}
function extractGopMisses(): number {
  const fam =
    findMetricFamilyByKeyword(metricsData.value, 'gop_cache_miss') ||
    findMetricFamilyByKeyword(metricsData.value, 'gop_miss')
  return sumMetricFamily(fam)
}
function extractUdpReassemblyRate(): number {
  // 优先尝试直接的比率/百分比指标
  const rateFam =
    findMetricFamilyByKeyword(metricsData.value, 'udp_reassembly_success_rate') ||
    findMetricFamilyByKeyword(metricsData.value, 'udp_reassembly_rate')
  if (rateFam && rateFam.samples.length > 0) {
    const v = rateFam.samples[0].value ?? 0
    return v <= 1 ? v * 100 : v
  }
  // 否则由成功/总数计算
  const success = sumMetricFamily(findMetricFamilyByKeyword(metricsData.value, 'udp_reassembly_success'))
  const total = sumMetricFamily(findMetricFamilyByKeyword(metricsData.value, 'udp_reassembly_total'))
  if (total > 0) return (success / total) * 100
  return 100
}
function extractFrameDistribution(): { iFrame: number; pFrame: number; bFrame: number; audio: number } {
  const fam =
    findMetricFamilyByKeyword(metricsData.value, 'frame_type') ||
    findMetricFamilyByKeyword(metricsData.value, 'frame_count')
  if (!fam) return { iFrame: 0, pFrame: 0, bFrame: 0, audio: 0 }
  const get = (type: string) => findSampleValue(fam, { type }) || findSampleValue(fam, { frame_type: type })
  return {
    iFrame: get('i') || get('i_frame') || get('iframe') || 0,
    pFrame: get('p') || get('p_frame') || get('pframe') || 0,
    bFrame: get('b') || get('b_frame') || get('bframe') || 0,
    audio: get('audio') || get('aac') || 0,
  }
}

// ==================== 数据刷新 ====================
function nowHHmmss(): string {
  const d = new Date()
  const pad = (n: number) => String(n).padStart(2, '0')
  return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`
}

function pushHistory<T>(arr: T[], item: T) {
  arr.push(item)
  if (arr.length > MAX_HISTORY) arr.shift()
}

async function refreshAll() {
  const [stream, metrics, logsResp] = await Promise.allSettled([
    safeGet(() => getStreamMonitor(), null as StreamMonitorResponse | null),
    safeGet(() => getMetrics(), null as MetricsResponse | null),
    safeGet(() => getRecentLogs(20), { logs: [], count: 0, limit: 20 }),
  ])

  if (stream.status === 'fulfilled' && stream.value) {
    streamData.value = stream.value
    const m = stream.value.metrics
    const t = nowHHmmss()
    pushHistory(latencyHistory, { time: t, p50: m.latency_p50, p95: m.latency_p95, p99: m.latency_p99 })
    pushHistory(bandwidthHistory, { time: t, value: m.bandwidth_usage })
    pushHistory(memoryHistory, { time: t, value: m.memory_usage })
  }

  if (metrics.status === 'fulfilled' && metrics.value) {
    metricsData.value = metrics.value
  }

  if (logsResp.status === 'fulfilled' && logsResp.value) {
    logs.value = logsResp.value.logs
    await nextTick()
    if (logFeedRef.value) logFeedRef.value.scrollTop = logFeedRef.value.scrollHeight
  }

  // 更新所有图表
  updateLatencyChart()
  updateGopChart()
  updateUdpGauge()
  updateFrameChart()
  updateBandwidthChart()
  updateMemoryChart()
}

// ==================== 日志辅助 ====================
function formatLogTime(ts: string): string {
  try {
    const d = new Date(ts)
    const pad = (n: number) => String(n).padStart(2, '0')
    return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`
  } catch {
    return ts
  }
}
function shortTarget(target: string): string {
  const parts = target.split('::')
  return parts[parts.length - 1] || target
}
function levelClass(level: string): string {
  const l = level.toUpperCase()
  if (l === 'ERROR') return 'lvl-error'
  if (l === 'WARN') return 'lvl-warn'
  if (l === 'INFO') return 'lvl-info'
  if (l === 'DEBUG' || l === 'TRACE') return 'lvl-debug'
  return 'lvl-info'
}

// ==================== 生命周期 ====================
onMounted(async () => {
  await nextTick()
  initCharts()
  // ResizeObserver 监听容器尺寸变化
  resizeObserver = new ResizeObserver(() => resizeAllCharts())
  if (latencyChartRef.value) resizeObserver.observe(latencyChartRef.value)
  // 首次拉取
  await refreshAll().catch((e) => logger.error('[SystemMonitor] 首次刷新失败', e))
  // 定时刷新（5 秒）
  refreshTimer = window.setInterval(() => {
    refreshAll().catch((e) => logger.error('[SystemMonitor] 定时刷新失败', e))
  }, 5000)
})

onBeforeUnmount(() => {
  if (refreshTimer) clearInterval(refreshTimer)
  resizeObserver?.disconnect()
  latencyChart?.dispose()
  gopChart?.dispose()
  udpGauge?.dispose()
  frameChart?.dispose()
  bandwidthChart?.dispose()
  memoryChart?.dispose()
})
</script>

<style scoped>
.system-monitor {
  background: #0e1525;
  min-height: 100%;
  padding: 16px;
  color: #e0e0e0;
}

.stat-row {
  margin-bottom: 4px;
}
.chart-row {
  margin-bottom: 4px;
}

/* 状态卡 */
.stat-card {
  background: #1a2332;
  border: 1px solid #2a3447;
  border-radius: 8px;
  margin-bottom: 12px;
}
.stat-card-inner {
  display: flex;
  align-items: center;
  gap: 14px;
}
.stat-icon {
  width: 48px;
  height: 48px;
  border-radius: 10px;
  display: flex;
  align-items: center;
  justify-content: center;
  flex-shrink: 0;
}
.stat-content {
  flex: 1;
  min-width: 0;
}
.stat-title {
  font-size: 13px;
  color: #909399;
  margin-bottom: 4px;
}
.stat-value {
  font-size: 26px;
  font-weight: 700;
  line-height: 1.2;
}
.stat-unit {
  font-size: 13px;
  font-weight: 400;
  margin-left: 2px;
  color: #909399;
}
.stat-tag {
  margin-top: 4px;
}

/* 图表卡 */
.chart-card {
  background: #1a2332;
  border: 1px solid #2a3447;
  border-radius: 8px;
  margin-bottom: 12px;
  color: #e0e0e0;
}
.chart-card :deep(.el-card__header) {
  background: #16203a;
  border-bottom: 1px solid #2a3447;
  padding: 10px 16px;
}
.chart-card :deep(.el-card__body) {
  padding: 8px;
}
.card-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
}
.card-title {
  font-size: 14px;
  font-weight: 600;
  color: #e0e0e0;
}
.chart-box {
  width: 100%;
  height: 240px;
}

/* 日志卡 */
.log-card :deep(.el-card__body) {
  padding: 0;
}
.log-feed {
  height: 240px;
  overflow-y: auto;
  padding: 8px 12px;
  font-family: 'Consolas', 'Monaco', monospace;
  font-size: 12px;
  line-height: 1.7;
  background: #11192a;
}
.log-feed::-webkit-scrollbar {
  width: 6px;
}
.log-feed::-webkit-scrollbar-thumb {
  background: #2a3447;
  border-radius: 3px;
}
.log-line {
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.log-time {
  color: #606266;
  margin-right: 6px;
}
.log-level {
  display: inline-block;
  min-width: 44px;
  font-weight: 700;
  margin-right: 6px;
}
.lvl-error {
  color: #f56c6c;
}
.lvl-warn {
  color: #e6a23c;
}
.lvl-info {
  color: #67c23a;
}
.lvl-debug {
  color: #909399;
}
.log-target {
  color: #409eff;
  margin-right: 6px;
}
.log-msg {
  color: #c0c4cc;
}
.log-empty {
  color: #606266;
  text-align: center;
  padding: 40px 0;
}
</style>
