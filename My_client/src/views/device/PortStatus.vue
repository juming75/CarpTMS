<template>
  <div class="port-status-page">
    <el-card class="header-card">
      <div class="header-row">
        <h2>端口状态监控</h2>
        <el-tag :type="overallStatus === 'healthy' ? 'success' : 'warning'" size="large">
          {{
            overallStatus === 'healthy'
              ? '全部正常'
              : overallStatus === 'critical'
                ? '全部离线'
                : '部分异常'
          }}
        </el-tag>
      </div>
      <p class="subtitle">
        实时监控 GPS/BD/视频/物联网 各协议端口数据收发状态，帮助判断硬件数据是否正常接入平台
      </p>
      <div class="stats-summary">
        <el-statistic title="总端口数" :value="ports.length" />
        <el-statistic title="已绑定" :value="boundCount">
          <template #suffix>
            <span style="font-size: 14px">/ {{ ports.length }}</span>
          </template>
        </el-statistic>
        <el-statistic title="运行中" :value="ports.filter((p) => p.state === 'running').length">
          <template #suffix>
            <span style="font-size: 14px">/ {{ ports.length }}</span>
          </template>
        </el-statistic>
        <el-statistic title="总收包数" :value="totalPacketsRx" />
        <el-statistic title="最后更新" :value="lastRefresh" />
        <el-button :loading="loading" type="primary" plain @click="fetchPortStats">刷新</el-button>
      </div>
    </el-card>

    <el-card class="table-card">
      <el-table :data="ports" stripe :default-sort="{ prop: 'port', order: 'ascending' }">
        <el-table-column prop="port" label="端口" width="100" sortable />
        <el-table-column prop="name" label="服务名称" min-width="180" />
        <el-table-column prop="protocol" label="协议" width="80" />
        <el-table-column prop="state" label="监听状态" width="140" align="center">
          <template #default="{ row }: { row: PortEntry }">
            <el-tooltip :content="getStateTooltip(row)" placement="top" :show-after="200">
              <el-tag :type="stateTagType[row.state] || 'info'" effect="dark" size="small">
                {{ getStateIcon(row.state) }} {{ stateLabel[row.state] || row.state }}
              </el-tag>
            </el-tooltip>
          </template>
        </el-table-column>
        <el-table-column prop="connections" label="连接数" width="100" align="center" sortable />
        <el-table-column label="收发统计" min-width="200">
          <template #default="{ row }">
            <div class="packet-stats">
              <span class="rx">↓ {{ row.packets_rx.toLocaleString() }}</span>
              <span class="tx">↑ {{ row.packets_tx.toLocaleString() }}</span>
            </div>
          </template>
        </el-table-column>
        <el-table-column prop="last_data_time" label="最后数据" width="180" sortable>
          <template #default="{ row }">
            <span :class="{ stale: isStale(row.last_data_time) }">
              {{ formatTime(row.last_data_time) }}
            </span>
          </template>
        </el-table-column>
        <el-table-column label="状态" width="100" align="center">
          <template #default="{ row }">
            <el-tooltip :content="getPortDiagnosis(row)" placement="left" :show-after="300">
              <el-icon :size="20" :color="getStatusColor(row)">
                <component :is="getStatusIcon(row)" />
              </el-icon>
            </el-tooltip>
          </template>
        </el-table-column>
      </el-table>
    </el-card>

    <el-card class="diagnosis-card">
      <template #header>
        <span>诊断指南</span>
      </template>
      <el-alert title="GPS/BD 数据未接入排查步骤" type="info" :closable="false" show-icon>
        <ol>
          <li>
            检查
            <b>端口 8988</b>
            状态是否为"已绑定" → 不是则平台端口未启动
          </li>
          <li>
            检查
            <b>连接数</b>
            &gt; 0 → 0 表示硬件未连接到平台
          </li>
          <li>
            检查
            <b>收包数</b>
            是否持续增长 → 不增长表示硬件连接但未发数据
          </li>
          <li>
            检查
            <b>最后数据时间</b>
            → 超过 5 分钟未更新则为离线
          </li>
        </ol>
      </el-alert>
      <el-alert
        title="端口状态含义（四态模型）"
        type="success"
        :closable="false"
        show-icon
        style="margin-top: 12px"
      >
        <ul>
          <li>
            🟢
            <b>启动</b>
            ：端口有连接或数据收发 — 正常运行中
          </li>
          <li>
            🟡
            <b>已绑定</b>
            ：端口在监听但无连接 — 等待硬件接入
          </li>
          <li>
            🔴
            <b>停止</b>
            ：端口曾运行但现在停止 — 服务故障或主动关闭
          </li>
          <li>
            ⚫
            <b>未绑定</b>
            ：端口未监听 — 启动失败或被占用
          </li>
        </ul>
      </el-alert>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted } from 'vue'
import { api } from '@/api/config'
import { ElMessage } from 'element-plus'
import { SuccessFilled, WarningFilled, CircleCloseFilled } from '@element-plus/icons-vue'
import logger from '@/utils/logger'

type PortState = 'unbound' | 'bound' | 'running' | 'stopped'

interface PortEntry {
  port: number
  name: string
  protocol: string
  state: PortState
  bound: boolean // 向后兼容
  connections: number
  packets_rx: number
  packets_tx: number
  last_data_time: string
  started_at: string
}

interface PortStatsResponse {
  ports: [number, PortEntry][]
  total_ports: number
  bound_ports: number
  total_packets_rx: number
  timestamp: string
}

const ports = ref<PortEntry[]>([])
const loading = ref(false)
const lastRefresh = ref('—')
let timer: ReturnType<typeof setInterval> | null = null

const stateLabel: Record<PortState, string> = {
  unbound: '未绑定',
  bound: '已绑定',
  running: '启动',
  stopped: '停止',
}
const stateTagType: Record<PortState, string> = {
  unbound: 'danger',
  bound: 'info',
  running: 'success',
  stopped: 'warning',
}
const boundCount = computed(
  () => ports.value.filter((p) => p.state !== 'unbound' && p.state !== 'stopped').length,
)
const totalPacketsRx = computed(() => ports.value.reduce((sum, p) => sum + p.packets_rx, 0))
const overallStatus = computed(() => {
  const all = ports.value.length
  const running = ports.value.filter((p) => p.state === 'running').length
  if (all === 0) return 'unknown'
  if (running === all) return 'healthy'
  if (ports.value.some((p) => p.state === 'stopped')) return 'degraded'
  if (ports.value.every((p) => p.state === 'unbound')) return 'critical'
  return 'degraded'
})

function formatTime(iso: string): string {
  if (!iso) return '—'
  try {
    const d = new Date(iso)
    return d.toLocaleString('zh-CN', {
      month: '2-digit',
      day: '2-digit',
      hour: '2-digit',
      minute: '2-digit',
      second: '2-digit',
    })
  } catch {
    return iso
  }
}

function isStale(iso: string): boolean {
  if (!iso) return true
  try {
    return Date.now() - new Date(iso).getTime() > 5 * 60 * 1000
  } catch {
    return true
  }
}

function getStateIcon(state: PortState): string {
  const icons: Record<PortState, string> = {
    unbound: '⚫',
    bound: '🟡',
    running: '🟢',
    stopped: '🔴',
  }
  return icons[state] || '⚫'
}

function getStateTooltip(row: PortEntry): string {
  const tips: Record<PortState, string> = {
    unbound: '端口未绑定：服务未启动或端口被占用',
    bound: '已绑定等待连接：端口在监听，但无设备连接',
    running: '运行中：端口有连接或数据收发',
    stopped: '已停止：端口曾运行但现在停止（故障或主动关闭）',
  }
  return tips[row.state] || '未知状态'
}

function getStatusColor(row: PortEntry): string {
  if (row.state === 'stopped' || row.state === 'unbound') return '#f56c6c'
  if (isStale(row.last_data_time)) return '#e6a23c'
  if (row.packets_rx > 0) return '#67c23a'
  return '#e6a23c'
}

function getStatusIcon(row: PortEntry) {
  if (row.state === 'stopped' || row.state === 'unbound') return CircleCloseFilled
  if (isStale(row.last_data_time)) return WarningFilled
  if (row.packets_rx > 0) return SuccessFilled
  return WarningFilled
}

function getPortDiagnosis(row: PortEntry): string {
  if (row.state === 'stopped') return '端口已停止：服务曾启动但现在停止，检查是否崩溃或被手动关闭'
  if (row.state === 'unbound') return '端口未绑定：启动失败或被占用，检查 netstat'
  if (row.state === 'bound') return '已绑定等待连接：端口在监听，但硬件未连接到该端口'
  if (row.connections === 0 && row.packets_rx === 0) return '无连接无数据：端口在监听，但硬件未连接'
  if (row.packets_rx === 0) return '已连接但无数据：硬件连接成功但未发送数据包'
  if (isStale(row.last_data_time)) return '数据超时：超过5分钟未收到新数据，硬件可能离线'
  return '正常：端口活跃，数据持续接收中'
}

async function fetchPortStats() {
  loading.value = true
  try {
    const resp = (await api.get('/api/ports/stats')) as PortStatsResponse
    if (resp && Array.isArray(resp.ports)) {
      // entry 已含 port 字段，直接展开即可（显式 port 会被 spread 覆盖，属冗余写法）
      ports.value = resp.ports.map(([, entry]) => ({
        ...entry,
      }))
    }
    lastRefresh.value = new Date().toLocaleTimeString('zh-CN')
  } catch (e) {
    logger.error('获取端口状态失败:', e)
    ElMessage.error('获取端口状态失败')
  } finally {
    loading.value = false
  }
}

onMounted(() => {
  fetchPortStats()
  timer = setInterval(fetchPortStats, 10_000) // 每10秒自动刷新
})

onUnmounted(() => {
  if (timer) {
    clearInterval(timer)
    timer = null
  }
})
</script>

<style scoped>
.port-status-page {
  padding: 16px;
}
.header-row {
  display: flex;
  align-items: center;
  gap: 12px;
}
.header-row h2 {
  margin: 0;
}
.subtitle {
  color: #909399;
  margin: 8px 0 16px;
}
.stats-summary {
  display: flex;
  align-items: center;
  gap: 40px;
  flex-wrap: wrap;
}
.table-card {
  margin-top: 16px;
}
.packet-stats {
  display: flex;
  gap: 16px;
}
.rx {
  color: #67c23a;
  font-weight: bold;
}
.tx {
  color: #409eff;
  font-weight: bold;
}
.stale {
  color: #f56c6c;
}
.diagnosis-card {
  margin-top: 16px;
}
.diagnosis-card ol,
.diagnosis-card ul {
  padding-left: 20px;
  line-height: 1.8;
}
</style>
