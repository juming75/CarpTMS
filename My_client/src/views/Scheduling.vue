<template>
  <div class="scheduling-management">
    <div class="scheduling-header">
      <h2>排班管理</h2>
    </div>

    <!-- 查询区域 -->
    <el-card class="query-card" shadow="hover" :body-style="{ padding: '20px' }">
      <el-form
        :model="scheduleQueryForm"
        :inline="true"
        label-position="right"
        label-width="100px"
        size="small"
      >
        <el-form-item label="司机姓名">
          <el-select v-model="scheduleQueryForm.driverId" placeholder="请选择司机">
            <el-option label="全部" value=""></el-option>
            <el-option
              v-for="driver in driverList"
              :key="driver.id"
              :label="driver.name"
              :value="driver.id"
            ></el-option>
          </el-select>
        </el-form-item>
        <el-form-item label="车辆牌号">
          <el-select v-model="scheduleQueryForm.vehicleId" placeholder="请选择车辆">
            <el-option label="全部" value=""></el-option>
            <el-option
              v-for="vehicle in vehicleList"
              :key="vehicle.id"
              :label="vehicle.licensePlate"
              :value="vehicle.id"
            ></el-option>
          </el-select>
        </el-form-item>
        <el-form-item label="排班日期">
          <el-date-picker
            v-model="scheduleQueryForm.date"
            type="date"
            placeholder="请选择日期"
            size="small"
          ></el-date-picker>
        </el-form-item>
        <el-form-item label="班次">
          <el-select v-model="scheduleQueryForm.shift" placeholder="请选择班次" clearable>
            <el-option label="全部" value=""></el-option>
            <el-option label="早班" value="morning"></el-option>
            <el-option label="晚班" value="evening"></el-option>
          </el-select>
        </el-form-item>
        <el-form-item>
          <el-button type="primary" @click="handleQuery">
            <el-icon><Search /></el-icon>
            查询
          </el-button>
          <el-button @click="handleReset">
            <el-icon><Refresh /></el-icon>
            重置
          </el-button>
          <el-button type="primary" @click="handleAdd">
            <el-icon><Plus /></el-icon>
            新增排班
          </el-button>
        </el-form-item>
      </el-form>
    </el-card>

    <!-- 排班列表 -->
    <el-card class="schedule-list-card" shadow="hover" style="margin-top: 20px">
      <div class="schedule-list">
        <el-table v-loading="loading" :data="filteredScheduleList" stripe size="small">
          <el-table-column prop="id" label="ID" width="60"></el-table-column>
          <el-table-column prop="driverName" label="司机姓名"></el-table-column>
          <el-table-column prop="vehicleLicense" label="车辆牌号" width="120"></el-table-column>
          <el-table-column prop="date" label="排班日期" width="120"></el-table-column>
          <el-table-column prop="shift" label="班次" width="100">
            <template #default="scope">
              <el-tag :type="scope.row.shift === 'morning' ? 'primary' : 'success'" size="small">
                {{ scope.row.shift === 'morning' ? '早班' : '晚班' }}
              </el-tag>
            </template>
          </el-table-column>
          <el-table-column prop="startTime" label="开始时间" width="100"></el-table-column>
          <el-table-column prop="endTime" label="结束时间" width="100"></el-table-column>
          <el-table-column prop="route" label="行驶路线" width="200"></el-table-column>
          <el-table-column prop="status" label="状态" width="80">
            <template #default="scope">
              <el-tag :type="scope.row.status === 'active' ? 'success' : 'info'" size="small">
                {{ scope.row.status === 'active' ? '有效' : '无效' }}
              </el-tag>
            </template>
          </el-table-column>
          <el-table-column label="操作" width="200">
            <template #default="scope">
              <el-button type="primary" link size="small" @click="handleView(scope.row)">
                <el-icon><View /></el-icon>
                查看
              </el-button>
              <el-button type="success" link size="small" @click="handleEdit(scope.row)">
                <el-icon><Edit /></el-icon>
                编辑
              </el-button>
              <el-button type="danger" link size="small" @click="handleDelete(scope.row)">
                <el-icon><Delete /></el-icon>
                删除
              </el-button>
            </template>
          </el-table-column>
        </el-table>

        <!-- 分页 -->
        <div class="pagination-container">
          <el-pagination
            v-model:current-page="currentPage"
            v-model:page-size="pageSize"
            :page-sizes="[10, 20, 50, 100]"
            layout="total, sizes, prev, pager, next, jumper"
            :total="total"
            @size-change="handleSizeChange"
            @current-change="handleCurrentChange"
          ></el-pagination>
        </div>
      </div>
    </el-card>

    <!-- 排班详情对话框 -->
    <el-dialog v-model="detailVisible" title="排班详情" width="600px">
      <div v-if="selectedSchedule" class="schedule-detail">
        <el-descriptions :column="1" border>
          <el-descriptions-item label="基本信息">
            <el-row :gutter="20">
              <el-col :span="12">
                <el-descriptions :column="1" size="small">
                  <el-descriptions-item label="司机姓名">
                    {{ selectedSchedule.driverName }}
                  </el-descriptions-item>
                  <el-descriptions-item label="车辆牌号">
                    {{ selectedSchedule.vehicleLicense }}
                  </el-descriptions-item>
                  <el-descriptions-item label="排班日期">
                    {{ selectedSchedule.date }}
                  </el-descriptions-item>
                </el-descriptions>
              </el-col>
              <el-col :span="12">
                <el-descriptions :column="1" size="small">
                  <el-descriptions-item label="班次">
                    <el-tag :type="selectedSchedule.shift === 'morning' ? 'primary' : 'success'">
                      {{ selectedSchedule.shift === 'morning' ? '早班' : '晚班' }}
                    </el-tag>
                  </el-descriptions-item>
                  <el-descriptions-item label="状态">
                    <el-tag :type="selectedSchedule.status === 'active' ? 'success' : 'info'">
                      {{ selectedSchedule.status === 'active' ? '有效' : '无效' }}
                    </el-tag>
                  </el-descriptions-item>
                </el-descriptions>
              </el-col>
            </el-row>
          </el-descriptions-item>
          <el-descriptions-item label="时间信息">
            <el-row :gutter="20">
              <el-col :span="12">
                <el-descriptions :column="1" size="small">
                  <el-descriptions-item label="开始时间">
                    {{ selectedSchedule.startTime }}
                  </el-descriptions-item>
                </el-descriptions>
              </el-col>
              <el-col :span="12">
                <el-descriptions :column="1" size="small">
                  <el-descriptions-item label="结束时间">
                    {{ selectedSchedule.endTime }}
                  </el-descriptions-item>
                </el-descriptions>
              </el-col>
            </el-row>
          </el-descriptions-item>
          <el-descriptions-item label="行驶路线">
            {{ selectedSchedule.route || '无' }}
          </el-descriptions-item>
          <el-descriptions-item label="备注">
            {{ selectedSchedule.remark || '无' }}
          </el-descriptions-item>
        </el-descriptions>
      </div>
      <template #footer>
        <span class="dialog-footer">
          <el-button @click="detailVisible = false">关闭</el-button>
        </span>
      </template>
    </el-dialog>

    <!-- 排班编辑对话框 -->
    <el-dialog
      v-model="dialogVisible"
      :title="scheduleForm.id ? '编辑排班' : '新增排班'"
      width="600px"
    >
      <el-form :model="scheduleForm" label-position="right" label-width="100px" size="small">
        <el-row :gutter="20">
          <el-col :span="12">
            <el-form-item label="司机" prop="driverId">
              <el-select v-model="scheduleForm.driverId" placeholder="请选择司机">
                <el-option
                  v-for="driver in driverList"
                  :key="driver.id"
                  :label="driver.name"
                  :value="driver.id"
                ></el-option>
              </el-select>
            </el-form-item>
            <el-form-item label="车辆" prop="vehicleId">
              <el-select v-model="scheduleForm.vehicleId" placeholder="请选择车辆">
                <el-option
                  v-for="vehicle in vehicleList"
                  :key="vehicle.id"
                  :label="vehicle.licensePlate"
                  :value="vehicle.id"
                ></el-option>
              </el-select>
            </el-form-item>
            <el-form-item label="排班日期" prop="date">
              <el-date-picker
                v-model="scheduleForm.date"
                type="date"
                placeholder="请选择日期"
              ></el-date-picker>
            </el-form-item>
          </el-col>
          <el-col :span="12">
            <el-form-item label="班次" prop="shift">
              <el-select v-model="scheduleForm.shift" placeholder="请选择班次">
                <el-option label="早班" value="morning"></el-option>
                <el-option label="晚班" value="evening"></el-option>
              </el-select>
            </el-form-item>
            <el-form-item label="开始时间" prop="startTime">
              <el-time-picker
                v-model="scheduleForm.startTime"
                placeholder="请选择开始时间"
              ></el-time-picker>
            </el-form-item>
            <el-form-item label="结束时间" prop="endTime">
              <el-time-picker
                v-model="scheduleForm.endTime"
                placeholder="请选择结束时间"
              ></el-time-picker>
            </el-form-item>
          </el-col>
        </el-row>
        <el-form-item label="行驶路线" prop="route">
          <el-input v-model="scheduleForm.route" placeholder="请输入行驶路线"></el-input>
        </el-form-item>
        <el-form-item label="备注" prop="remark">
          <el-input
            v-model="scheduleForm.remark"
            type="linkarea"
            rows="3"
            placeholder="请输入备注信息"
          ></el-input>
        </el-form-item>
      </el-form>
      <template #footer>
        <span class="dialog-footer">
          <el-button @click="dialogVisible = false">取消</el-button>
          <el-button type="primary" @click="handleSave">确定</el-button>
        </span>
      </template>
    </el-dialog>
  </div>
</template>

<script setup lang="ts">
import { ref, computed, onMounted } from 'vue'
import { ElMessage } from 'element-plus'
import { Plus, Edit, Delete, Search, Refresh, View } from '@element-plus/icons-vue'
import api from '@/api'
import logger from '@/utils/logger'

// 加载状态
const loading = ref(false)

// 查询表单
const scheduleQueryForm = ref({
  driverId: '',
  vehicleId: '',
  date: '',
  shift: '',
})

// 分页
const currentPage = ref(1)
const pageSize = ref(10)
const total = ref(0)

// 司机列表
interface DriverItem {
  id: number
  name: string
}
const driverList = ref<DriverItem[]>([])

// 车辆列表
interface VehicleItem {
  id: number
  licensePlate: string
}
const vehicleList = ref<VehicleItem[]>([])

// 排班类型定义
interface ScheduleItem {
  id: number
  driverId: number
  driverName: string
  vehicleId: number
  vehicleLicense: string
  date: string
  shift: string
  startTime: string
  endTime: string
  route: string
  status: string
  remark: string
}

// 排班列表
const scheduleList = ref<ScheduleItem[]>([])

// 计算过滤后的排班列表
const filteredScheduleList = computed(() => {
  let result = [...scheduleList.value]

  if (scheduleQueryForm.value.driverId) {
    result = result.filter(
      (schedule) => schedule.driverId === Number(scheduleQueryForm.value.driverId),
    )
  }

  if (scheduleQueryForm.value.vehicleId) {
    result = result.filter(
      (schedule) => schedule.vehicleId === Number(scheduleQueryForm.value.vehicleId),
    )
  }

  if (scheduleQueryForm.value.date) {
    const dateStr = new Date(scheduleQueryForm.value.date).toISOString().split('T')[0]
    result = result.filter((schedule) => schedule.date === dateStr)
  }

  if (scheduleQueryForm.value.shift) {
    result = result.filter((schedule) => schedule.shift === scheduleQueryForm.value.shift)
  }

  return result
})

// 对话框状态
const detailVisible = ref(false)
const dialogVisible = ref(false)

// 选中的排班
const selectedSchedule = ref<ScheduleItem | null>(null)

// 排班表单数据
const scheduleForm = ref({
  id: '',
  driverId: '',
  vehicleId: '',
  date: new Date().toISOString().split('T')[0],
  shift: 'morning',
  startTime: '08:00:00',
  endTime: '18:00:00',
  route: '',
  remark: '',
  // 排班启用状态（active/inactive，提交时映射为 1/0）
  status: 'active',
})

// 加载司机列表
const fetchDrivers = async () => {
  try {
    const response = (await api.get('/api/drivers', {
      params: { page: 1, page_size: 100 },
    })) as Record<string, unknown>
    let driverData = response as Record<string, unknown>
    if (response && response.data) {
      driverData = response.data as Record<string, unknown>
    }
    if (driverData && driverData.list) {
      driverList.value = (driverData.list as Array<Record<string, unknown>>).map(
        (item: Record<string, unknown>) => ({
          id: item.driver_id as number,
          name: item.driver_name as string,
        }),
      ) as { id: number; name: string }[]
    }
  } catch (error) {
    logger.error('获取司机列表失败:', error)
  }
}

// 加载车辆列表
const fetchVehicles = async () => {
  try {
    const response = (await api.get('/api/vehicles', {
      params: { page: 1, page_size: 100 },
    })) as Record<string, unknown>
    let vehicleData = response as Record<string, unknown>
    if (response && response.data) {
      vehicleData = response.data as Record<string, unknown>
    }
    if (vehicleData && vehicleData.list) {
      vehicleList.value = (vehicleData.list as Array<Record<string, unknown>>).map(
        (item: Record<string, unknown>) => ({
          id: item.vehicle_id as number,
          licensePlate: (item.license_plate as string) || '',
        }),
      ) as { id: number; licensePlate: string }[]
    }
  } catch (error) {
    logger.error('获取车辆列表失败:', error)
  }
}

// 加载排班列表
const fetchSchedules = async () => {
  loading.value = true
  try {
    const params: Record<string, unknown> = {
      page: currentPage.value,
      page_size: pageSize.value,
    }
    if (scheduleQueryForm.value.driverId) {
      params.driver_id = scheduleQueryForm.value.driverId
    }
    if (scheduleQueryForm.value.vehicleId) {
      params.vehicle_id = scheduleQueryForm.value.vehicleId
    }
    if (scheduleQueryForm.value.date) {
      params.schedule_date = scheduleQueryForm.value.date
    }
    if (scheduleQueryForm.value.shift) {
      params.shift = scheduleQueryForm.value.shift
    }

    const response = (await api.get('/api/schedules', { params })) as Record<string, unknown>

    let scheduleData = response as Record<string, unknown>
    if (response && response.data) {
      scheduleData = response.data as Record<string, unknown>
    }

    if (scheduleData && scheduleData.list) {
      scheduleList.value = (scheduleData.list as Array<Record<string, unknown>>).map(
        (item: Record<string, unknown>) => ({
          id: item.schedule_id as number,
          driverId: item.driver_id as number,
          driverName: (item.driver_name as string) || '',
          vehicleId: item.vehicle_id as number,
          vehicleLicense: (item.license_plate as string) || '',
          date: (item.schedule_date as string) || '',
          shift: (item.shift as string) || 'morning',
          startTime: (item.start_time as string) || '',
          endTime: (item.end_time as string) || '',
          route: (item.route as string) || '',
          status: item.status === 1 ? 'active' : 'inactive',
          remark: (item.remark as string) || '',
        }),
      ) as ScheduleItem[]
      total.value = Number(scheduleData.total) || 0
    } else {
      scheduleList.value = []
      total.value = 0
    }
  } catch (error) {
    logger.error('获取排班列表失败:', error)
    ElMessage.error('获取排班列表失败')
  } finally {
    loading.value = false
  }
}

// 查询操作
const handleQuery = () => {
  currentPage.value = 1
  fetchSchedules()
}

const handleReset = () => {
  scheduleQueryForm.value = {
    driverId: '',
    vehicleId: '',
    date: '',
    shift: '',
  }
  currentPage.value = 1
  fetchSchedules()
}

const handleSizeChange = (size: number) => {
  pageSize.value = size
  currentPage.value = 1
  fetchSchedules()
}

const handleCurrentChange = (page: number) => {
  currentPage.value = page
  fetchSchedules()
}

// 新增排班
const handleAdd = () => {
  scheduleForm.value = {
    id: '',
    driverId: '',
    vehicleId: '',
    date: new Date().toISOString().split('T')[0],
    shift: 'morning',
    startTime: '08:00:00',
    endTime: '18:00:00',
    route: '',
    remark: '',
    status: 'active',
  }
  dialogVisible.value = true
}

// 查看排班详情
const handleView = async (row: ScheduleItem) => {
  selectedSchedule.value = { ...row }
  detailVisible.value = true
}

// 编辑排班
const handleEdit = (row: ScheduleItem) => {
  scheduleForm.value = {
    ...row,
    id: String(row.id),
    driverId: String(row.driverId),
    vehicleId: String(row.vehicleId),
  }
  dialogVisible.value = true
}

// 删除排班
const handleDelete = async (row: ScheduleItem) => {
  try {
    await api.delete(`/api/schedules/${row.id}`)
    ElMessage.success('排班删除成功')
    fetchSchedules()
  } catch (error) {
    logger.error('删除排班失败:', error)
    ElMessage.error('删除排班失败')
  }
}

// 保存排班
const handleSave = async () => {
  if (!scheduleForm.value.driverId) {
    ElMessage.warning('请选择司机')
    return
  }
  if (!scheduleForm.value.vehicleId) {
    ElMessage.warning('请选择车辆')
    return
  }

  try {
    const statusMap: Record<string, number> = {
      active: 1,
      inactive: 0,
    }

    // 后端期望 driver_id/vehicle_id 是 i32，表单中是字符串
    const driverId = Number(scheduleForm.value.driverId) || 0
    const vehicleId = Number(scheduleForm.value.vehicleId) || 0
    const scheduleData: Record<string, unknown> = {
      driver_id: driverId,
      vehicle_id: vehicleId,
      schedule_date: scheduleForm.value.date,
      shift: scheduleForm.value.shift,
      start_time: scheduleForm.value.startTime,
      end_time: scheduleForm.value.endTime,
      route: scheduleForm.value.route,
      remark: scheduleForm.value.remark,
      status: statusMap[scheduleForm.value.status] ?? 1,
    }

    if (scheduleForm.value.id) {
      await api.put(`/api/schedules/${scheduleForm.value.id}`, scheduleData)
      ElMessage.success('排班更新成功')
    } else {
      await api.post('/api/schedules', scheduleData)
      ElMessage.success('排班创建成功')
    }
    dialogVisible.value = false
    fetchSchedules()
  } catch (error) {
    logger.error('保存排班失败:', error)
    ElMessage.error('保存排班失败')
  }
}

onMounted(() => {
  logger.debug('Scheduling 初始化完成')
  fetchDrivers()
  fetchVehicles()
  fetchSchedules()
})
</script>

<style scoped>
.scheduling-management {
  padding: 20px;
}

.scheduling-header {
  margin-bottom: 20px;
}

.scheduling-header h2 {
  margin: 0;
  font-size: 20px;
  color: #303133;
}

.query-card {
  margin-bottom: 20px;
}

.schedule-list {
  margin-top: 10px;
}

.pagination-container {
  margin-top: 20px;
  display: flex;
  justify-content: flex-end;
}

.schedule-detail {
  padding: 10px 0;
}

.dialog-footer {
  display: flex;
  justify-content: flex-end;
  gap: 10px;
}
</style>
