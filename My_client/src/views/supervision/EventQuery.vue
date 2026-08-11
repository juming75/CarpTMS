<template>
  <div class="event-query">
    <el-breadcrumb separator="/" class="breadcrumb">
      <el-breadcrumb-item><span>调度监管</span></el-breadcrumb-item>
      <el-breadcrumb-item><span>事件查询</span></el-breadcrumb-item>
    </el-breadcrumb>

    <el-card shadow="hover" class="card">
      <template #header>
        <div class="card-header">
          <span>事件查询管理</span>
        </div>
      </template>

      <div class="card-content">
        <div class="search-params">
          <el-date-picker
            v-model="searchForm.dateRange"
            type="daterange"
            range-separator="至"
            start-placeholder="开始日期"
            end-placeholder="结束日期"
            format="YYYY-MM-DD"
            value-format="YYYY-MM-DD"
            style="width: 300px; margin-right: 10px"
          />
          <el-select
            v-model="searchForm.eventType"
            placeholder="事件类型"
            style="width: 150px; margin-right: 10px"
          >
            <el-option label="全部" value="" />
            <el-option label="告警事件" value="alarm" />
            <el-option label="作业事件" value="job" />
            <el-option label="位置事件" value="location" />
            <el-option label="系统事件" value="system" />
          </el-select>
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
          <el-input
            v-model="searchForm.keyword"
            placeholder="关键词搜索"
            style="width: 200px; margin-right: 10px"
          />
          <el-button type="primary" :loading="loading" @click="loadEventQueryData">查询</el-button>
        </div>

        <el-table :data="eventQueryData" style="width: 100%" class="events-table">
          <el-table-column type="index" label="序号" width="80" />
          <el-table-column prop="eventId" label="事件ID" width="120" />
          <el-table-column prop="eventType" label="事件类型" />
          <el-table-column prop="vehiclePlate" label="车牌号" />
          <el-table-column prop="eventTime" label="事件时间" width="180" />
          <el-table-column prop="eventContent" label="事件内容" />
          <el-table-column prop="status" label="状态" />
          <el-table-column prop="operator" label="操作员" />
          <el-table-column label="操作" width="120">
            <template #default="scope">
              <el-button size="small" type="primary" @click="viewEventDetail(scope.row)">
                查看
              </el-button>
            </template>
          </el-table-column>
        </el-table>

        <div class="pagination">
          <el-pagination
            v-model:current-page="currentPage"
            v-model:page-size="pageSize"
            :page-sizes="[10, 20, 50, 100]"
            layout="total, sizes, prev, pager, next, jumper"
            :total="total"
            @size-change="handleSizeChange"
            @current-change="handleCurrentChange"
          />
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

// 事件查询数据接口
interface EventItem {
  eventId: string
  eventType: string
  vehiclePlate: string
  eventTime: string
  eventContent: string
  status: string
  operator: string
}

// 搜索表单
const searchForm = {
  dateRange: [new Date(Date.now() - 30 * 24 * 60 * 60 * 1000), new Date()] as [Date, Date],
  eventType: '',
  vehicleId: '',
  keyword: '',
}

// 数据
const vehicles = ref<VehicleItem[]>([])
const eventQueryData = ref<EventItem[]>([])
const loading = ref(false)

// 分页
const currentPage = ref(1)
const pageSize = ref(10)
const total = ref(100)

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

// 加载事件查询数据
const loadEventQueryData = async () => {
  loading.value = true
  try {
    // 构建查询参数
    const params: Record<string, unknown> = {}
    if (searchForm.dateRange) {
      params.start_date =
        searchForm.dateRange[0] instanceof Date
          ? searchForm.dateRange[0].toISOString().split('T')[0]
          : searchForm.dateRange[0]
      params.end_date =
        searchForm.dateRange[1] instanceof Date
          ? searchForm.dateRange[1].toISOString().split('T')[0]
          : searchForm.dateRange[1]
    }
    if (searchForm.eventType) params.event_type = searchForm.eventType
    // vehicleId 在前端是 string（"全部"或数字 id），后端期望 i32
    if (searchForm.vehicleId) {
      const vid = Number(searchForm.vehicleId)
      if (vid > 0) params.vehicle_id = vid
    }
    if (searchForm.keyword) params.keyword = searchForm.keyword
    params.page = currentPage.value
    params.page_size = pageSize.value

    // 调用实际API获取事件查询数据
    const response = (await api.get('/api/events', { params })) as {
      data?: { items: EventItem[]; total: number }
      items?: EventItem[]
      total?: number
    }
    eventQueryData.value = response.data?.items || response.items || []
    total.value = response.data?.total || response.total || 0
    ElMessage.success('加载事件查询数据成功')
  } catch (error) {
    logger.error('加载事件查询数据失败:', error)
    ElMessage.error('加载事件查询数据失败')
  } finally {
    loading.value = false
  }
}

// 查看事件详情
const viewEventDetail = (row: EventItem) => {
  ElMessage.info(`查看事件详情: ${row.eventId}`)
}

// 分页处理
const handleSizeChange = (size: number) => {
  pageSize.value = size
  loadEventQueryData()
}

const handleCurrentChange = (current: number) => {
  currentPage.value = current
  loadEventQueryData()
}

// 组件挂载时加载数据
onMounted(() => {
  loadVehicles()
  loadEventQueryData()
})
</script>

<style scoped>
.event-query {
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

.events-table {
  max-height: 500px;
  overflow-y: auto;
  margin-bottom: 20px;
}

.pagination {
  display: flex;
  justify-content: flex-end;
  margin-top: 20px;
}
</style>
