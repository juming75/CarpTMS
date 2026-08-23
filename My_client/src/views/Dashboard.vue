<template>
  <div class="dashboard">
    <!-- 页面标题 -->
    <div class="dashboard-header">
      <h2>仪表盘</h2>
      <div class="header-actions">
        <el-select
          v-model="selectedDevice"
          placeholder="选择车辆"
          class="device-select"
          filterable
          clearable
        >
          <el-option
            v-for="vehicle in vehicles"
            :key="vehicle.terminal_no"
            :label="vehicle.license_plate"
            :value="vehicle.terminal_no"
          ></el-option>
        </el-select>
        <el-button
          type="primary"
          size="small"
          :loading="queryLoading"
          :disabled="!selectedDevice"
          @click="handleQueryPosition"
        >
          <el-icon><Refresh /></el-icon>
          主动查询位置
        </el-button>
      </div>
    </div>

    <!-- 统计卡片 -->
    <div class="stats-cards">
      <el-row :gutter="20">
        <el-col :span="6">
          <el-card shadow="hover" class="stats-card income-card">
            <div class="stats-content">
              <div class="stats-label">今日订单</div>
              <div class="stats-value">{{ statsData.todayOrders || 0 }}</div>
              <div class="stats-change">
                <span :class="changeClass('todayOrders')">{{ changeText('todayOrders') }}</span>
                较昨日
              </div>
            </div>
          </el-card>
        </el-col>
        <el-col :span="6">
          <el-card shadow="hover" class="stats-card expense-card">
            <div class="stats-content">
              <div class="stats-label">在途车辆</div>
              <div class="stats-value">{{ statsData.onlineVehicles || 0 }}</div>
              <div class="stats-change">
                <span :class="changeClass('onlineVehicles')">
                  {{ changeText('onlineVehicles') }}
                </span>
                较昨日
              </div>
            </div>
          </el-card>
        </el-col>
        <el-col :span="6">
          <el-card shadow="hover" class="stats-card profit-card">
            <div class="stats-content">
              <div class="stats-label">今日收入</div>
              <div class="stats-value">
                ¥{{ statsData.todayIncome ? statsData.todayIncome.toFixed(2) : '0.00' }}
              </div>
              <div class="stats-change">
                <span :class="changeClass('todayIncome')">{{ changeText('todayIncome') }}</span>
                较昨日
              </div>
            </div>
          </el-card>
        </el-col>
        <el-col :span="6">
          <el-card shadow="hover" class="stats-card order-card">
            <div class="stats-content">
              <div class="stats-label">待处理订单</div>
              <div class="stats-value">{{ statsData.pendingOrders || 0 }}</div>
              <div class="stats-change">
                <span :class="changeClass('pendingOrders')">{{ changeText('pendingOrders') }}</span>
                较昨日
              </div>
            </div>
          </el-card>
        </el-col>
      </el-row>
    </div>

    <!-- 图表区域 -->
    <div class="charts-container">
      <el-row :gutter="20">
        <el-col :span="12">
          <el-card shadow="hover" class="chart-card">
            <template #header>
              <div class="card-header">
                <span>订单趋势</span>
              </div>
            </template>
            <div class="chart-content">
              <el-empty description="订单趋势图表"></el-empty>
            </div>
          </el-card>
        </el-col>
        <el-col :span="12">
          <el-card shadow="hover" class="chart-card">
            <template #header>
              <div class="card-header">
                <span>收入统计</span>
              </div>
            </template>
            <div class="chart-content">
              <el-empty description="收入统计图表"></el-empty>
            </div>
          </el-card>
        </el-col>
      </el-row>
    </div>

    <!-- 系统监控状态 -->
    <div class="monitoring-section">
      <el-row :gutter="20">
        <el-col :span="12">
          <el-card shadow="hover" class="monitoring-card">
            <template #header>
              <div class="card-header">
                <span>系统监控状态</span>
                <el-button
                  type="primary"
                  size="small"
                  :loading="monitoringLoading"
                  @click="fetchMonitoringStatus"
                >
                  刷新
                </el-button>
              </div>
            </template>
            <div class="monitoring-content">
              <el-descriptions v-if="monitoringStatus" :column="2" border size="small">
                <el-descriptions-item label="CPU使用率">
                  {{ (monitoringStatus.current_cpu || 0).toFixed(1) }}%
                </el-descriptions-item>
                <el-descriptions-item label="内存使用率">
                  {{ (monitoringStatus.current_memory || 0).toFixed(1) }}%
                </el-descriptions-item>
                <el-descriptions-item label="磁盘使用率">
                  {{ (monitoringStatus.current_disk || 0).toFixed(1) }}%
                </el-descriptions-item>
                <el-descriptions-item label="推荐架构">
                  {{ monitoringStatus.recommended_mode || '-' }}
                </el-descriptions-item>
                <el-descriptions-item label="QPS">
                  {{ monitoringStatus.qps || 0 }}
                </el-descriptions-item>
                <el-descriptions-item label="活跃连接">
                  {{ monitoringStatus.active_connections || 0 }}
                </el-descriptions-item>
              </el-descriptions>
              <el-empty v-else description="暂无监控数据" :image-size="60"></el-empty>
            </div>
          </el-card>
        </el-col>
        <el-col :span="12">
          <el-card shadow="hover" class="monitoring-card">
            <template #header>
              <div class="card-header">
                <span>切换历史</span>
              </div>
            </template>
            <div class="monitoring-content">
              <el-scrollbar height="200px">
                <el-timeline v-if="switchingHistory.length > 0">
                  <el-timeline-item
                    v-for="(item, index) in switchingHistory"
                    :key="index"
                    :timestamp="item.time"
                    :type="item.success ? 'success' : 'danger'"
                  >
                    {{ item.description }}
                  </el-timeline-item>
                </el-timeline>
                <el-empty v-else description="暂无切换记录" :image-size="60"></el-empty>
              </el-scrollbar>
            </div>
          </el-card>
        </el-col>
      </el-row>
    </div>

    <!-- 最新动态和待处理事项 -->
    <div class="bottom-section">
      <el-row :gutter="20">
        <el-col :span="12">
          <el-card shadow="hover" class="dynamic-card">
            <template #header>
              <div class="card-header">
                <span>最新动态</span>
              </div>
            </template>
            <div class="dynamic-content">
              <el-scrollbar height="300px">
                <el-timeline>
                  <el-timeline-item
                    v-for="item in recentDynamics"
                    :key="item.id"
                    :timestamp="item.time"
                    :type="item.type"
                  >
                    <div class="timeline-content">
                      <strong>{{ item.title }}</strong>
                      <p>{{ item.description }}</p>
                    </div>
                  </el-timeline-item>
                </el-timeline>
              </el-scrollbar>
            </div>
          </el-card>
        </el-col>
        <el-col :span="12">
          <el-card shadow="hover" class="pending-card">
            <template #header>
              <div class="card-header">
                <span>待处理事项</span>
              </div>
            </template>
            <div class="pending-content">
              <el-scrollbar height="300px">
                <el-table :data="pendingTasks" stripe size="small">
                  <el-table-column prop="id" label="ID" width="60"></el-table-column>
                  <el-table-column prop="title" label="事项名称"></el-table-column>
                  <el-table-column prop="priority" label="优先级" width="80">
                    <template #default="scope">
                      <el-tag
                        :type="
                          scope.row.priority === 'high'
                            ? 'danger'
                            : scope.row.priority === 'medium'
                              ? 'warning'
                              : 'success'
                        "
                        size="small"
                      >
                        {{
                          scope.row.priority === 'high'
                            ? '高'
                            : scope.row.priority === 'medium'
                              ? '中'
                              : '低'
                        }}
                      </el-tag>
                    </template>
                  </el-table-column>
                  <el-table-column prop="deadline" label="截止时间" width="150"></el-table-column>
                  <el-table-column prop="status" label="状态" width="80">
                    <template #default="scope">
                      <el-tag
                        :type="scope.row.status === 'pending' ? 'warning' : 'success'"
                        size="small"
                      >
                        {{ scope.row.status === 'pending' ? '待处理' : '已完成' }}
                      </el-tag>
                    </template>
                  </el-table-column>
                </el-table>
              </el-scrollbar>
            </div>
          </el-card>
        </el-col>
      </el-row>
    </div>
  </div>
</template>

<script setup lang="ts">
import { ref, onMounted, onUnmounted, onErrorCaptured } from 'vue'
import { monitoringApi, videoApi } from '@/api'
import api from '@/api'
import { logger } from '@/utils/logger'
import { logService } from '@/services/logService'
import { webSocketService } from '@/services/websocket'
import { ElMessage } from 'element-plus'
import { Refresh } from '@element-plus/icons-vue'

// 统计数据类型
interface StatsData {
  todayOrders: number
  onlineVehicles: number
  todayIncome: number
  pendingOrders: number
}

// 动态项类型
interface DynamicItem {
  id: string
  title: string
  description: string
  time: string
  type: string
}

// 待处理事项类型
interface PendingTask {
  id: string
  title: string
  priority: 'high' | 'medium' | 'low'
  deadline: string
  status: 'pending' | 'completed'
}

// 统计数据
const statsData = ref<StatsData>({
  todayOrders: 0,
  onlineVehicles: 0,
  todayIncome: 0,
  pendingOrders: 0,
})

// 环比变化率（后端 /api/dashboard/stats 的 changes 字段，null 表示无基线数据）
const statsChanges = ref<Record<string, number | null>>({})

const changeText = (key: string): string => {
  const v = statsChanges.value[key]
  if (v == null || Number.isNaN(v)) return '--'
  return `${v > 0 ? '+' : ''}${v}%`
}

const changeClass = (key: string): string => {
  const v = statsChanges.value[key] ?? 0
  return v >= 0 ? 'change-positive' : 'change-negative'
}

// 最新动态
const recentDynamics = ref<DynamicItem[]>([])

// 待处理事项
const pendingTasks = ref<PendingTask[]>([])

interface MonitoringStatus {
  current_cpu: number
  current_memory: number
  current_disk: number
  avg_response_time_ms: number
  error_rate: number
  qps: number
  active_connections: number
  load_score: number
  recommended_mode: string
}

interface SwitchingHistoryItem {
  time: string
  description: string
  success: boolean
}

const monitoringStatus = ref<MonitoringStatus | null>(null)
const switchingHistory = ref<SwitchingHistoryItem[]>([])
const monitoringLoading = ref(false)

interface VehicleOption {
  terminal_no: string
  license_plate: string
}

const vehicles = ref<VehicleOption[]>([])
const selectedDevice = ref('')
const queryLoading = ref(false)

onErrorCaptured((err, instance, info) => {
  logger.error('[Dashboard] Component error:', err)
  logService.error(
    '[Dashboard] Component error captured',
    {
      errorMessage: err.message,
      componentName: instance?.$options?.name || 'Unknown',
      info,
    },
    err,
  )
  return false
})

const fetchMonitoringStatus = async () => {
  monitoringLoading.value = true
  try {
    const statusResponse = (await monitoringApi.getStatus()) as Record<string, unknown>
    if (statusResponse && typeof statusResponse === 'object') {
      // 后端返回 { success: true, data: {...} }，提取 data 字段
      const raw = statusResponse.data || statusResponse
      const data = raw && typeof raw === 'object' ? raw : {}
      monitoringStatus.value = data as unknown as MonitoringStatus
    }
    try {
      const historyResponse = (await monitoringApi.getSwitchingHistory()) as unknown
      if (Array.isArray(historyResponse)) {
        switchingHistory.value = historyResponse as SwitchingHistoryItem[]
      } else if (historyResponse && typeof historyResponse === 'object') {
        const histData = (historyResponse as Record<string, unknown>).data
        if (Array.isArray(histData)) {
          switchingHistory.value = histData as SwitchingHistoryItem[]
        }
      }
    } catch {
      // 切换历史获取失败不影响主流程
    }
  } catch (error) {
    logger.error('获取监控状态失败:', error)
  } finally {
    monitoringLoading.value = false
  }
}

// 从API获取仪表盘数据（并行请求优化）
const fetchDashboardData = async () => {
  try {
    // 3个API调用改为Promise.all并行
    const [statsResponse, dynamicsResponse, tasksResponse] = await Promise.all([
      api.get('/api/dashboard/stats') as Promise<Record<string, unknown>>,
      api.get('/api/dashboard/dynamics') as Promise<unknown>,
      api.get('/api/dashboard/tasks') as Promise<unknown>,
    ])

    // 获取统计数据
    if (statsResponse && typeof statsResponse === 'object') {
      Object.assign(statsData.value, statsResponse)
      const changes = (statsResponse as { changes?: Record<string, number | null> }).changes
      if (changes && typeof changes === 'object') {
        statsChanges.value = changes
      }
    }

    // 获取最新动态（后端返回宽松对象数组，映射为 DynamicItem）
    recentDynamics.value = Array.isArray(dynamicsResponse)
      ? (dynamicsResponse as Record<string, unknown>[]).map((d, idx) => ({
          id: String(d.id ?? idx),
          title: String(d.title ?? ''),
          description: String(d.description ?? ''),
          time: String(d.time ?? ''),
          type: String(d.type ?? 'info'),
        }))
      : []

    // 获取待处理事项（映射为 PendingTask，priority 收敛到合法枚举）
    pendingTasks.value = Array.isArray(tasksResponse)
      ? (tasksResponse as Record<string, unknown>[]).map((t, idx) => ({
          id: String(t.id ?? idx),
          title: String(t.title ?? ''),
          priority: (['high', 'medium', 'low'].includes(String(t.priority))
            ? String(t.priority)
            : 'medium') as PendingTask['priority'],
          deadline: String(t.deadline ?? ''),
          status: (t.status === 'completed' ? 'completed' : 'pending') as PendingTask['status'],
        }))
      : []

    logger.debug('仪表盘数据加载成功')
  } catch (error) {
    logger.error('获取仪表盘数据失败:', error)
  }
}

let pollingTimer: number | null = null
let wsMessageHandler: ((data: Record<string, unknown>) => void) | null = null

const fetchVehicles = async () => {
  try {
    const response = (await api.get('/api/vehicles')) as Record<string, unknown>
    const data = (response.data as Record<string, unknown>) || response
    const list = ((data?.list || data?.items) as unknown[]) || []
    if (Array.isArray(list)) {
      vehicles.value = list
        .filter((v) => v && typeof v === 'object')
        .map((v) => ({
          terminal_no: ((v as Record<string, unknown>).terminal_no as string) || '',
          license_plate: ((v as Record<string, unknown>).license_plate as string) || '未知',
        }))
        .filter((v) => v.terminal_no)
    }
  } catch (error) {
    logger.error('获取车辆列表失败:', error)
  }
}

const handleQueryPosition = async () => {
  if (!selectedDevice.value) {
    ElMessage.warning('请先选择车辆')
    return
  }

  queryLoading.value = true
  try {
    // 位置查询指令(0x8201)由视频/指令通道提供，dispatchApi 无此方法
    const response = (await videoApi.queryPosition({ target: selectedDevice.value })) as Record<
      string,
      unknown
    >
    if (response.status === 'sent') {
      ElMessage.success(`已向 ${selectedDevice.value} 下发位置查询指令(0x8201)`)
    } else {
      ElMessage.warning(response.message || '指令下发失败')
    }
  } catch (error) {
    logger.error('位置查询失败:', error)
    ElMessage.error('位置查询失败，请检查网络连接')
  } finally {
    queryLoading.value = false
  }
}

const startPolling = () => {
  pollingTimer = window.setInterval(() => {
    fetchDashboardData()
    fetchMonitoringStatus()
  }, 30000)
}

const stopPolling = () => {
  if (pollingTimer) {
    window.clearInterval(pollingTimer)
    pollingTimer = null
  }
}

const handleWsMessage = (data: Record<string, unknown>) => {
  const msgType = data.msg_type as string
  if (msgType === 'vehicle_location') {
    logger.debug('[Dashboard] Received vehicle_location via WebSocket, refreshing data')
    fetchDashboardData()
  }
}

onMounted(() => {
  fetchDashboardData()
  fetchMonitoringStatus()
  fetchVehicles()

  startPolling()

  webSocketService.connect()
  wsMessageHandler = handleWsMessage
  webSocketService.on('message', handleWsMessage)

  logger.debug('Dashboard 初始化完成')
})

onUnmounted(() => {
  stopPolling()
  if (wsMessageHandler) {
    webSocketService.off('message', wsMessageHandler)
    wsMessageHandler = null
  }
})
</script>

<style scoped>
.dashboard {
  padding: 20px;
  width: 100%;
  height: 100%;
  overflow-y: auto;
}

.dashboard-header {
  margin-bottom: 20px;
  display: flex;
  justify-content: space-between;
  align-items: center;
}

.dashboard-header h2 {
  margin: 0;
  font-size: 20px;
  color: #303133;
}

.header-actions {
  display: flex;
  gap: 12px;
  align-items: center;
}

.device-select {
  width: 200px;
}

/* 统计卡片样式 */
.stats-cards {
  margin-bottom: 20px;
}

.stats-card {
  height: 120px;
  display: flex;
  align-items: center;
  justify-content: center;
  transition: all 0.3s ease;
}

.stats-card:hover {
  transform: translateY(-5px);
  box-shadow: 0 10px 20px rgba(0, 0, 0, 0.12);
}

.income-card {
  border-left: 4px solid #67c23a;
}

.expense-card {
  border-left: 4px solid #f56c6c;
}

.profit-card {
  border-left: 4px solid #409eff;
}

.order-card {
  border-left: 4px solid #e6a23c;
}

.stats-content {
  text-align: center;
}

.stats-label {
  font-size: 14px;
  color: #606266;
  margin-bottom: 8px;
}

.stats-value {
  font-size: 24px;
  font-weight: bold;
  color: #303133;
  margin-bottom: 4px;
}

.change-positive {
  color: #67c23a;
  font-size: 12px;
}

.change-negative {
  color: #f56c6c;
  font-size: 12px;
}

/* 图表区域 */
.charts-container {
  margin-bottom: 20px;
}

.chart-card {
  height: 300px;
  display: flex;
  flex-direction: column;
}

.chart-content {
  flex: 1;
  display: flex;
  align-items: center;
  justify-content: center;
  background: #fafafa;
}

/* 底部区域 */
.bottom-section {
  margin-bottom: 20px;
}

/* 监控区域 */
.monitoring-section {
  margin-bottom: 20px;
}

.monitoring-card {
  height: 300px;
  display: flex;
  flex-direction: column;
}

.monitoring-content {
  flex: 1;
  overflow: hidden;
}

.dynamic-card,
.pending-card {
  height: 400px;
  display: flex;
  flex-direction: column;
}

.dynamic-content,
.pending-content {
  flex: 1;
  overflow: hidden;
}

.card-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
}

.timeline-content {
  font-size: 13px;
}

.timeline-content p {
  margin: 5px 0 0 0;
  color: #606266;
}
</style>
