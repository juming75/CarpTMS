<template>
  <div class="area-statistics-report">
    <el-card shadow="hover">
      <template #header>
        <div class="card-header">
          <span>区域统计报表</span>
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
            v-model="searchForm.areaId"
            placeholder="选择区域"
            style="width: 180px; margin-right: 10px;"
          >
            <el-option label="全部" value="" />
            <el-option
              v-for="area in areas"
              :key="area.id"
              :label="area.name"
              :value="area.id"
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
            <el-table-column prop="areaId" label="区域ID" width="120" />
            <el-table-column prop="areaName" label="区域名称" />
            <el-table-column prop="vehicleCount" label="车辆数" />
            <el-table-column prop="jobCount" label="作业次数" />
            <el-table-column prop="totalDistance" label="总里程(km)" />
            <el-table-column prop="totalTime" label="总时间(h)" />
            <el-table-column prop="totalWeight" label="总载量(kg)" />
            <el-table-column prop="averageSpeed" label="平均速度(km/h)" />
            <el-table-column prop="efficiency" label="作业效率" />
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

interface AreaItem {
  id: number;
  name: string;
}

interface AreaStatisticsReportItem {
  areaId: number;
  areaName: string;
  vehicleCount: number;
  jobCount: number;
  totalDistance: number;
  totalTime: number;
  totalWeight: number;
  averageSpeed: number;
  efficiency: number;
}

const searchForm = ref({
  dateRange: [] as string[],
  areaId: ''
});

const areas = ref<AreaItem[]>([]);
const reportData = ref<AreaStatisticsReportItem[]>([]);
const loading = ref(false);

const loadAreas = async () => {
  try {
    const response = await api.get('/api/areas') as Record<string, unknown>;
    areas.value = (response?.items as AreaItem[]) || [];
  } catch (error: unknown) {
    logger.error('加载区域数据失败:', error);
    ElMessage.error('加载区域数据失败');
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
    if (searchForm.value.areaId) {
      params.append('area_id', searchForm.value.areaId);
    }

    const response = await api.get(`/api/reports/area-statistics?${params.toString()}`) as Record<string, unknown>;
    reportData.value = (response?.items as AreaStatisticsReportItem[]) || [];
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
  loadAreas();
});
</script>

<style scoped>
.area-statistics-report {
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
