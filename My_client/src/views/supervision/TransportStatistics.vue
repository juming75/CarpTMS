<template>
  <div class="transport-statistics">
    <el-breadcrumb separator="/" class="breadcrumb">
      <el-breadcrumb-item><span>调度监管</span></el-breadcrumb-item>
      <el-breadcrumb-item><span>运输统计</span></el-breadcrumb-item>
    </el-breadcrumb>

    <el-card shadow="hover" class="card">
      <template #header>
        <div class="card-header">
          <span>运输统计分析</span>
        </div>
      </template>

      <div class="card-content">
        <div class="search-params">
          <el-select
            v-model="searchForm.shiftType"
            placeholder="班次类型"
            style="width: 120px; margin-right: 10px"
          >
            <el-option label="全部" value="" />
            <el-option label="早班" value="morning" />
            <el-option label="中班" value="afternoon" />
            <el-option label="晚班" value="night" />
          </el-select>
          <el-select
            v-model="searchForm.cargoType"
            placeholder="货物类型"
            style="width: 120px; margin-right: 10px"
          >
            <el-option label="全部" value="" />
            <el-option label="混凝土" value="concrete" />
            <el-option label="钢材" value="steel" />
            <el-option label="木材" value="wood" />
            <el-option label="其他" value="other" />
          </el-select>
          <el-select
            v-model="searchForm.dateType"
            placeholder="指定日期"
            style="width: 120px; margin-right: 10px"
          >
            <el-option label="今天" value="today" />
            <el-option label="昨天" value="yesterday" />
            <el-option label="本周" value="thisWeek" />
            <el-option label="本月" value="thisMonth" />
            <el-option label="自定义" value="custom" />
          </el-select>
          <el-date-picker
            v-model="searchForm.date"
            type="date"
            placeholder="选择日期"
            style="width: 180px; margin-right: 10px"
          />
          <el-input
            v-model="searchForm.route"
            placeholder="路线"
            style="width: 180px; margin-right: 10px"
          />
          <el-select
            v-model="searchForm.vehicleId"
            placeholder="选择车辆"
            style="width: 180px; margin-right: 10px"
          >
            <el-option label="全部" value="" />
            <el-option
              v-for="vehicle in vehicles"
              :key="vehicle.vehicle_id"
              :label="vehicle.license_plate"
              :value="vehicle.vehicle_id"
            />
          </el-select>
          <el-select
            v-model="searchForm.groupBy"
            placeholder="统计维度"
            style="width: 120px; margin-right: 10px"
          >
            <el-option label="按天" value="day" />
            <el-option label="按周" value="week" />
            <el-option label="按月" value="month" />
          </el-select>
          <el-button type="primary" :loading="loading" @click="loadTransportStatisticsData">
            查询
          </el-button>
        </div>

        <div class="statistics-table">
          <h3>运输统计详情</h3>
          <el-table :data="transportStatisticsData" style="width: 100%">
            <el-table-column type="index" label="序号" width="80" />
            <el-table-column prop="fleet" label="车队" />
            <el-table-column prop="licensePlate" label="车牌号" />
            <el-table-column prop="cargoType" label="货物类型" />
            <el-table-column prop="route" label="运输路线" />
            <el-table-column prop="date" label="日期" width="120" />
            <el-table-column prop="shift" label="班次" width="80" />
            <el-table-column prop="status" label="状态" />
            <el-table-column prop="completion" label="完成度" width="100" />
            <el-table-column prop="loadWeight" label="装货重量(kg)" />
            <el-table-column prop="unloadWeight" label="卸货重量(kg)" />
            <el-table-column label="操作" width="120">
              <template #default="scope">
                <el-button size="small" type="primary" @click="viewStatisticsDetail(scope.row)">
                  查看
                </el-button>
              </template>
            </el-table-column>
          </el-table>
        </div>
      </div>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { ElMessage } from 'element-plus'
import api from '@/api'
import logger from '@/utils/logger'

// 车辆接口
interface VehicleItem {
  vehicle_id: number
  vehicle_name: string
  license_plate: string
  vehicle_type: string
  status: number
}

// 运输统计数据接口
interface TransportStatisticsItem {
  fleet: string
  licensePlate: string
  cargoType: string
  route: string
  date: string
  shift: string
  status: string
  completion: number
  loadWeight: number
  unloadWeight: number
}

// 搜索表单
const searchForm = {
  date: new Date().toISOString().split('T')[0],
  vehicleId: '' as string | number | null,
  groupBy: 'day',
  shiftType: '',
  cargoType: '',
  route: '',
  dateType: '' as string,
}

// 数据
const vehicles = ref<VehicleItem[]>([])
const transportStatisticsData = ref<TransportStatisticsItem[]>([])
const loading = ref(false)

// 图表引用
const volumeChartRef = ref<HTMLElement | null>(null)
const distanceChartRef = ref<HTMLElement | null>(null)
const timeChartRef = ref<HTMLElement | null>(null)

// 加载车辆列表
const loadVehicles = async () => {
  try {
    const response = (await api.get('/api/vehicles')) as { items: VehicleItem[] }
    if (response && response.items) {
      vehicles.value = response.items
    }
  } catch (error) {
    logger.error('加载车辆列表失败:', error)
    ElMessage.error('加载车辆列表失败')
  }
}

// 加载运输统计数据
const loadTransportStatisticsData = async () => {
  loading.value = true
  try {
    // 构建查询参数
    const params: Record<string, unknown> = {}
    if (searchForm.date) params.date = searchForm.date
    // vehicleId 是 string|number|null，"全部" 是空串，需要过滤
    if (searchForm.vehicleId && searchForm.vehicleId !== '') {
      const vid = Number(searchForm.vehicleId)
      if (Number.isFinite(vid) && vid > 0) params.vehicle_id = vid
    }
    if (searchForm.groupBy) params.group_by = searchForm.groupBy
    if (searchForm.shiftType) params.shift_type = searchForm.shiftType
    if (searchForm.cargoType) params.cargo_type = searchForm.cargoType
    if (searchForm.route) params.route = searchForm.route

    // 调用实际API获取运输统计数据
    const response = (await api.get('/api/statistics/transport', { params })) as {
      items: TransportStatisticsItem[]
      total: number
    }
    transportStatisticsData.value = response.items
    ElMessage.success('加载运输统计数据成功')
  } catch (error) {
    logger.error('加载运输统计数据失败:', error)
    ElMessage.error('加载运输统计数据失败')
  } finally {
    loading.value = false
  }
}

// 绘制图表
// 查看统计详情
const viewStatisticsDetail = (_row: TransportStatisticsItem) => {
  ElMessage.info('查看统计详情')
}

// Reserved for future chart rendering
const drawCharts = () => {
  // reserved for future use with ECharts charting library
  // 将来使用ECharts绘制图表
  // 目前没有引入图表库，这里只是简单的占位
  if (volumeChartRef.value) {
    const container = document.createElement('div')
    container.style.cssText =
      'height:300px;display:flex;align-items:center;justify-content:center;border:1px solid #e4e7ed;border-radius:4px'
    const title = document.createElement('h4')
    title.textContent = '运输量统计图表'
    const data = document.createElement('p')
    data.textContent =
      '数据: ' + transportStatisticsData.value.map((item) => item.loadWeight).join(', ')
    container.appendChild(title)
    container.appendChild(data)
    volumeChartRef.value.innerHTML = ''
    volumeChartRef.value.appendChild(container)
  }

  if (distanceChartRef.value) {
    const container = document.createElement('div')
    container.style.cssText =
      'height:300px;display:flex;align-items:center;justify-content:center;border:1px solid #e4e7ed;border-radius:4px'
    const title = document.createElement('h4')
    title.textContent = '运输距离统计图表'
    const data = document.createElement('p')
    data.textContent = '路线: ' + transportStatisticsData.value.map((item) => item.route).join(', ')
    container.appendChild(title)
    container.appendChild(data)
    distanceChartRef.value.innerHTML = ''
    distanceChartRef.value.appendChild(container)
  }

  if (timeChartRef.value) {
    const container = document.createElement('div')
    container.style.cssText =
      'height:300px;display:flex;align-items:center;justify-content:center;border:1px solid #e4e7ed;border-radius:4px'
    const title = document.createElement('h4')
    title.textContent = '运输时间统计图表'
    const data = document.createElement('p')
    data.textContent = '共: ' + transportStatisticsData.value.length + ' 条记录'
    container.appendChild(title)
    container.appendChild(data)
    timeChartRef.value.innerHTML = ''
    timeChartRef.value.appendChild(container)
  }
}

// 组件挂载时加载数据
onMounted(() => {
  loadVehicles()
  loadTransportStatisticsData()
  void drawCharts
})
</script>

<style scoped>
.transport-statistics {
  padding: 20px;
}

.breadcrumb {
  margin-bottom: 20px;
}

.card {
  margin-bottom: 20px;
}

.card-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
  font-size: 16px;
  font-weight: bold;
  color: #303133;
}

.card-content {
  padding: 20px;
}

.search-params {
  margin-bottom: 20px;
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 10px;
}

.statistics-charts {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(300px, 1fr));
  gap: 20px;
  margin-bottom: 30px;
}

.chart-item {
  border: 1px solid #e4e7ed;
  border-radius: 4px;
  padding: 15px;
  background-color: #f9f9f9;
}

.chart-item h3 {
  margin-top: 0;
  margin-bottom: 15px;
  font-size: 14px;
  font-weight: bold;
  color: #303133;
}

.chart-container {
  height: 300px;
}

.statistics-table {
  margin-top: 30px;
}

.statistics-table h3 {
  margin-top: 0;
  margin-bottom: 15px;
  font-size: 14px;
  font-weight: bold;
  color: #303133;
}

.statistics-table .el-table {
  max-height: 400px;
  overflow-y: auto;
}
</style>
