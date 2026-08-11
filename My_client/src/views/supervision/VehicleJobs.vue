<template>
  <div class="vehicle-jobs">
    <el-breadcrumb separator="/" class="breadcrumb">
      <el-breadcrumb-item><span>调度监管</span></el-breadcrumb-item>
      <el-breadcrumb-item><span>车辆作业</span></el-breadcrumb-item>
    </el-breadcrumb>

    <el-card shadow="hover" class="card">
      <template #header>
        <div class="card-header">
          <span>车辆作业管理</span>
        </div>
      </template>

      <div class="card-content">
        <div class="search-params">
          <el-date-picker
            v-model="searchForm.date"
            type="date"
            placeholder="选择日期"
            format="YYYY-MM-DD"
            value-format="YYYY-MM-DD"
            style="width: 150px; margin-right: 10px"
          />
          <el-select
            v-model="searchForm.vehicleId"
            placeholder="选择车辆"
            style="width: 180px; margin-right: 10px"
          >
            <el-option
              v-for="vehicle in vehicles"
              :key="vehicle.vehicle_id"
              :label="vehicle.license_plate"
              :value="vehicle.vehicle_id"
            />
          </el-select>
          <el-select
            v-model="searchForm.status"
            placeholder="作业状态"
            style="width: 120px; margin-right: 10px"
          >
            <el-option label="全部" value="" />
            <el-option label="进行中" value="in_progress" />
            <el-option label="已完成" value="completed" />
            <el-option label="已取消" value="cancelled" />
          </el-select>
          <el-button type="primary" :loading="loading" @click="loadVehicleJobsData">查询</el-button>
        </div>

        <el-table :data="vehicleJobsData" style="width: 100%" class="jobs-table">
          <el-table-column type="index" label="序号" width="80" />
          <el-table-column prop="fleet" label="车队" />
          <el-table-column prop="licensePlate" label="车牌号" />
          <el-table-column prop="vehicleType" label="车型" />
          <el-table-column prop="date" label="日期" width="120" />
          <el-table-column prop="cargoType" label="货物类型" />
          <el-table-column prop="loadWeight" label="装货重量(kg)" />
          <el-table-column prop="unloadWeight" label="卸货重量(kg)" />
          <el-table-column prop="tripCount" label="趟次" width="80" />
          <el-table-column prop="measurement" label="装货计量" />
          <el-table-column prop="distance" label="里程(km)" />
          <el-table-column prop="duration" label="时长(小时)" width="100" />
          <el-table-column label="操作" width="120">
            <template #default="scope">
              <el-button size="small" type="primary" @click="viewJobDetail(scope.row)">
                查看
              </el-button>
            </template>
          </el-table-column>
        </el-table>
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

// 车辆作业数据接口
interface VehicleJobItem {
  jobId: string
  fleet: string
  licensePlate: string
  vehicleType: string
  date: string
  cargoType: string
  loadWeight: number
  unloadWeight: number
  tripCount: number
  measurement: string
  distance: number
  duration: number
  status: string
}

// 搜索表单
const searchForm = {
  date: new Date().toISOString().split('T')[0],
  vehicleId: null as number | null,
  status: '',
}

// 数据
const vehicles = ref<VehicleItem[]>([])
const vehicleJobsData = ref<VehicleJobItem[]>([])
const loading = ref(false)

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

// 加载车辆作业数据
const loadVehicleJobsData = async () => {
  loading.value = true
  try {
    // 构建查询参数
    const params: Record<string, unknown> = {}
    if (searchForm.date) params.date = searchForm.date
    // vehicleId 是 number|null，需要直接传递（已为 i32）
    if (searchForm.vehicleId) params.vehicle_id = searchForm.vehicleId
    if (searchForm.status) params.status = searchForm.status

    // 调用实际API获取车辆作业数据
    const response = (await api.get('/api/jobs', { params })) as { items: VehicleJobItem[] }
    vehicleJobsData.value = response.items
    ElMessage.success('加载车辆作业数据成功')
  } catch (error) {
    logger.error('加载车辆作业数据失败:', error)
    ElMessage.error('加载车辆作业数据失败')
  } finally {
    loading.value = false
  }
}

// 查看作业详情
const viewJobDetail = (row: VehicleJobItem) => {
  ElMessage.info(`查看作业详情: ${row.jobId}`)
}

// 组件挂载时加载数据
onMounted(() => {
  loadVehicles()
  loadVehicleJobsData()
})
</script>

<style scoped>
.vehicle-jobs {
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

.jobs-table {
  max-height: 600px;
  overflow-y: auto;
}
</style>
