<template>
  <div class="file-record-report">
    <el-card>
      <template #header>
        <div class="card-header">
          <span>文件记录报表</span>
        </div>
      </template>
      <div class="report-content">
        <el-form :model="searchForm" label-width="100px" class="search-form">
          <el-form-item label="日期范围">
            <el-date-picker
              v-model="searchForm.dateRange"
              type="daterange"
              range-separator="至"
              start-placeholder="开始日期"
              end-placeholder="结束日期"
              style="width: 300px"
            />
          </el-form-item>
          <el-form-item label="文件类型">
            <el-select
              v-model="searchForm.fileType"
              placeholder="请选择文件类型"
              style="width: 200px"
            >
              <el-option label="所有类型" value="" />
              <el-option label="图片" value="image" />
              <el-option label="视频" value="video" />
              <el-option label="文档" value="document" />
              <el-option label="其他" value="other" />
            </el-select>
          </el-form-item>
          <el-form-item>
            <el-button type="primary" @click="search">查询</el-button>
            <el-button @click="reset">重置</el-button>
            <el-button type="success" @click="exportReport">导出报表</el-button>
          </el-form-item>
        </el-form>

        <el-table :data="fileRecordsData" style="width: 100%" border>
          <el-table-column prop="id" label="文件ID" width="100" />
          <el-table-column prop="fileName" label="文件名称" />
          <el-table-column prop="fileType" label="文件类型" width="100" />
          <el-table-column prop="fileSize" label="文件大小" width="120" />
          <el-table-column prop="uploadTime" label="上传时间" width="180" />
          <el-table-column prop="uploadUser" label="上传用户" width="120" />
          <el-table-column prop="vehicleId" label="关联车辆" width="100" />
          <el-table-column prop="description" label="文件描述" />
          <el-table-column label="操作" width="150" fixed="right">
            <template #default="scope">
              <el-button type="primary" size="small" @click="viewFile(scope.row)">查看</el-button>
              <el-button size="small" @click="downloadFile(scope.row)">下载</el-button>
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
import { logger } from '@/utils/logger'

const searchForm = ref({
  dateRange: null as [Date, Date] | null,
  fileType: '',
})

const fileRecordsData = ref<Record<string, unknown>[]>([])
const total = ref(0)
const currentPage = ref(1)
const pageSize = ref(10)

const loadFileRecordsData = async () => {
  try {
    const params: Record<string, unknown> = {
      page: currentPage.value,
      page_size: pageSize.value,
    }

    if (searchForm.value.dateRange) {
      params.start_date =
        searchForm.value.dateRange[0] instanceof Date
          ? searchForm.value.dateRange[0].toISOString().split('T')[0]
          : searchForm.value.dateRange[0]
      params.end_date =
        searchForm.value.dateRange[1] instanceof Date
          ? searchForm.value.dateRange[1].toISOString().split('T')[0]
          : searchForm.value.dateRange[1]
    }

    if (searchForm.value.fileType) {
      params.file_type = searchForm.value.fileType
    }

    const response = (await api.get('/api/reports/file-records', { params })) as Record<
      string,
      unknown
    >
    fileRecordsData.value = (response?.items as Record<string, unknown>[]) || []
    total.value = (response?.total as number) || 0
  } catch (error: unknown) {
    logger.error('加载文件记录数据失败:', error)
    ElMessage.error('加载文件记录数据失败')
  }
}

const search = () => {
  currentPage.value = 1
  loadFileRecordsData()
}

const reset = () => {
  searchForm.value.dateRange = null
  searchForm.value.fileType = ''
  currentPage.value = 1
  loadFileRecordsData()
}

const exportReport = async () => {
  try {
    const params: Record<string, unknown> = {}

    if (searchForm.value.dateRange) {
      params.start_date =
        searchForm.value.dateRange[0] instanceof Date
          ? searchForm.value.dateRange[0].toISOString().split('T')[0]
          : searchForm.value.dateRange[0]
      params.end_date =
        searchForm.value.dateRange[1] instanceof Date
          ? searchForm.value.dateRange[1].toISOString().split('T')[0]
          : searchForm.value.dateRange[1]
    }

    if (searchForm.value.fileType) {
      params.file_type = searchForm.value.fileType
    }

    const response = (await api.get('/api/reports/file-records/export', {
      params,
      responseType: 'blob',
    })) as Blob

    const blob = new Blob([response], { type: 'application/vnd.ms-excel' })
    const url = URL.createObjectURL(blob)
    const link = document.createElement('a')
    link.href = url
    link.download = `文件记录报表_${new Date().toISOString().split('T')[0]}.xlsx`
    link.click()
    URL.revokeObjectURL(url)

    ElMessage.success('导出报表成功')
  } catch (error: unknown) {
    logger.error('导出报表失败:', error)
    ElMessage.error('导出报表失败')
  }
}

const viewFile = (row: Record<string, unknown>) => {
  logger.debug('查看文件:', row)
  ElMessage.info('查看文件功能开发中')
}

const downloadFile = (_row: Record<string, unknown>) => {
  ElMessage.info('下载文件功能开发中')
}

const handleSizeChange = (size: number) => {
  pageSize.value = size
  loadFileRecordsData()
}

const handleCurrentChange = (current: number) => {
  currentPage.value = current
  loadFileRecordsData()
}

onMounted(() => {
  loadFileRecordsData()
})
</script>

<style scoped>
.file-record-report {
  padding: 20px;
}

.card-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
}

.search-form {
  margin-bottom: 20px;
  padding: 20px;
  background-color: #f9f9f9;
  border-radius: 4px;
}

.report-content {
  min-height: 500px;
}

.pagination {
  margin-top: 20px;
  display: flex;
  justify-content: flex-end;
}
</style>
