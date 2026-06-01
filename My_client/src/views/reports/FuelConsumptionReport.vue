<template>
  <div class="fuel-consumption-report">
    <el-card shadow="hover">
      <template #header>
        <div class="card-header">
          <span>燃油消耗报表</span>
        </div>
      </template>
      <div class="report-content">
        <div class="search-params">
          <el-date-picker
            v-model="searchForm.dateRange"
            type="daterange"
            range-separator="至"
            start-placeholder="开始日期"
            end-placeholder="结束日期"
            format="YYYY-MM-DD"
            value-format="YYYY-MM-DD"
            style="width: 300px; margin-right: 10px;"
          />
          <el-select
            v-model="searchForm.vehicleId"
            placeholder="选择车辆"
            style="width: 180px; margin-right: 10px;"
          >
            <el-option label="全部" value="" />
            <el-option
              v-for="vehicle in vehicles"
              :key="vehicle.vehicle_id"
              :label="vehicle.license_plate"
              :value="vehicle.vehicle_id"
            />
          </el-select>
          <el-button type="primary" @click="loadReportData" :loading="loading">
            查询
          </el-button>
          <el-button @click="exportReport">
            导出
          </el-button>
        </div>
        <div class="report-table">
          <el-table :data="reportData" style="width: 100%">
            <el-table-column type="index" label="序号" width="80" />
            <el-table-column prop="vehicleId" label="车辆ID" width="120" />
            <el-table-column prop="licensePlate" label="车牌号" />
            <el-table-column prop="driver" label="司机" />
            <el-table-column prop="startTime" label="开始时间" width="180" />
            <el-table-column prop="endTime" label="结束时间" width="180" />
            <el-table-column prop="distance" label="行驶里程(km)" />
            <el-table-column prop="fuelConsumption" label="油耗(L)" />
            <el-table-column prop="fuelEfficiency" label="燃油效率(L/100km)" />
            <el-table-column prop="cost" label="燃油成本(元)" />
          </el-table>
        </div>
      </div>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { ref, onMounted } from 'vue';
import { ElMessage } from 'element-plus';
import api from '@/api';
import { logger } from '@/utils/logger';

interface VehicleItem {
  vehicle_id: number;
  license_plate: string;
}

interface FuelConsumptionReportItem {
  vehicleId: number;
  licensePlate: string;
  driver: string;
  startTime: string;
  endTime: string;
  distance: number;
  fuelConsumption: number;
  fuelEfficiency: number;
  cost: number;
}

const searchForm = ref({
  dateRange: [] as string[],
  vehicleId: ''
});

const vehicles = ref<VehicleItem[]>([]);
const reportData = ref<FuelConsumptionReportItem[]>([]);
const loading = ref(false);

const loadVehicles = async () => {
  try {
    const response = await api.get('/api/vehicles') as Record<string, unknown>;
    vehicles.value = (response?.items as VehicleItem[]) || [];
  } catch (error: unknown) {
    logger.error('加载车辆数据失败:', error);
    ElMessage.error('加载车辆数据失败');
  }
};

const loadReportData = async () => {
  loading.value = true;
  try {
    const params = new URLSearchParams();
    if (searchForm.value.dateRange && searchForm.value.dateRange.length === 2) {
      params.append('start_date', searchForm.value.dateRange[0]);
      params.append('end_date', searchForm.value.dateRange[1]);
    }
    if (searchForm.value.vehicleId) {
      params.append('vehicle_id', searchForm.value.vehicleId);
    }

    const response = await api.get(`/api/reports/fuel-consumption?${params.toString()}`) as Record<string, unknown>;
    reportData.value = (response?.items as FuelConsumptionReportItem[]) || [];
    ElMessage.success('加载报表数据成功');
  } catch (error: unknown) {
    logger.error('加载报表数据失败:', error);
    ElMessage.error('加载报表数据失败');
  } finally {
    loading.value = false;
  }
};

const exportReport = () => {
  ElMessage.info('导出报表功能开发中');
};

onMounted(() => {
  loadVehicles();
});
</script>

<style scoped>
.fuel-consumption-report {
  padding: 20px;
}

.card-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
}

.search-params {
  margin-bottom: 20px;
  display: flex;
  align-items: center;
}

.report-table {
  margin-top: 20px;
}
</style>
