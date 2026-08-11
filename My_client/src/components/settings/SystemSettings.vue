<template>
  <div class="system-settings">
    <!-- 1. 系统基础 -->
    <el-card>
      <template #header>
        <div class="card-header">
          <span>系统基础</span>
          <div>
            <el-button type="warning" size="small" :loading="resetLoading" @click="handle_reset">
              恢复默认
            </el-button>
            <el-button type="primary" size="small" :loading="loading" @click="handle_save">
              保存设置
            </el-button>
          </div>
        </div>
      </template>

      <el-form label-width="140px" style="max-width: 650px">
        <el-form-item label="API 访问地址">
          <el-input v-model="settings.serverUrl" placeholder="http://localhost:8082" />
          <div class="field-hint">前端调用后端 API 的地址（含端口）</div>
        </el-form-item>

        <el-form-item label="数据同步间隔">
          <el-input-number v-model="settings.syncInterval" :min="1" :max="60" />
          <span style="margin-left: 10px">分钟</span>
        </el-form-item>

        <el-form-item label="自动同步">
          <el-switch v-model="settings.autoSync" />
        </el-form-item>
      </el-form>
    </el-card>

    <!-- 2. 服务端口一览表 -->
    <el-card>
      <template #header>
        <div class="card-header">
          <span>服务端口一览</span>
          <el-tag type="info" size="small">只读</el-tag>
        </div>
      </template>

      <el-table :data="servicePorts" stripe size="small" style="max-width: 700px">
        <el-table-column prop="service" label="服务名称" width="130" />
        <el-table-column prop="bind_address" label="监听地址" width="120" />
        <el-table-column prop="port" label="端口" width="80" />
        <el-table-column prop="purpose" label="用途说明" />
        <el-table-column prop="status" label="状态" width="90">
          <template #default="scope">
            <el-tag :type="scope.row.status === 'active' ? 'success' : 'info'" size="small">
              {{ scope.row.status === 'active' ? '运行中' : '未启用' }}
            </el-tag>
          </template>
        </el-table-column>
      </el-table>
    </el-card>

    <!-- 3. 终端连接参数 (JT808) -->
    <el-card>
      <template #header>
        <div class="card-header">
          <span>终端连接参数 (JT808)</span>
          <el-button type="success" size="small" :loading="testLoading" @click="test_connection">
            测试连接
          </el-button>
        </div>
      </template>

      <el-form label-width="140px" style="max-width: 650px">
        <el-form-item label="心跳间隔">
          <el-input-number v-model="commSettings.heartbeatInterval" :min="1" :max="300" />
          <span style="margin-left: 10px">秒</span>
          <div class="field-hint">车载终端心跳上报间隔</div>
        </el-form-item>

        <el-form-item label="连接超时">
          <el-input-number v-model="commSettings.timeout" :min="1" :max="120" />
          <span style="margin-left: 10px">秒</span>
          <div class="field-hint">单次通信无响应判定超时时间</div>
        </el-form-item>

        <el-form-item label="最大重连次数">
          <el-input-number v-model="commSettings.reconnectCount" :min="0" :max="10" />
          <span style="margin-left: 10px">次</span>
          <div class="field-hint">断线后自动重连的最大尝试次数</div>
        </el-form-item>

        <el-divider content-position="left">传输选项</el-divider>

        <el-form-item label="通信协议">
          <el-select v-model="commSettings.protocol" placeholder="请选择通信协议">
            <el-option label="TCP" value="tcp" />
            <el-option label="UDP" value="udp" />
          </el-select>
        </el-form-item>

        <el-form-item label="数据压缩">
          <el-switch v-model="commSettings.compression" />
          <span class="switch-label">{{ commSettings.compression ? '已开启' : '已关闭' }}</span>
        </el-form-item>

        <el-form-item label="加密通信">
          <el-switch v-model="commSettings.encryption" />
          <span class="switch-label">{{ commSettings.encryption ? '已开启' : '已关闭' }}</span>
        </el-form-item>
      </el-form>
    </el-card>

    <!-- 4. 服务状态监控 -->
    <el-card>
      <template #header>
        <div class="card-header">
          <span>服务状态监控</span>
          <el-button
            type="primary"
            size="small"
            :loading="serviceLoading"
            @click="load_service_status"
          >
            刷新状态
          </el-button>
        </div>
      </template>

      <el-table v-if="serviceList.length > 0" :data="serviceList" stripe size="small">
        <el-table-column prop="name" label="服务名称" width="120">
          <template #default="scope">
            {{ scope.row.name }}
          </template>
        </el-table-column>
        <el-table-column prop="status" label="状态" width="100">
          <template #default="scope">
            <el-tag
              :type="
                scope.row.status === 'running'
                  ? 'success'
                  : scope.row.status === 'error'
                    ? 'danger'
                    : 'info'
              "
              size="small"
            >
              {{
                scope.row.status === 'running'
                  ? '运行中'
                  : scope.row.status === 'error'
                    ? '异常'
                    : '已停止'
              }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="error_message" label="错误信息">
          <template #default="scope">
            <span v-if="scope.row.error_message" class="error-text">
              {{ scope.row.error_message }}
            </span>
            <span v-else>-</span>
          </template>
        </el-table-column>
        <el-table-column label="操作" width="240">
          <template #default="scope">
            <el-button
              type="success"
              size="small"
              :disabled="scope.row.status === 'running'"
              @click="control_service(scope.row.name, 'start')"
            >
              启动
            </el-button>
            <el-button
              type="danger"
              size="small"
              :disabled="scope.row.status !== 'running'"
              @click="control_service(scope.row.name, 'stop')"
            >
              停止
            </el-button>
            <el-button
              type="warning"
              size="small"
              @click="control_service(scope.row.name, 'restart')"
            >
              重启
            </el-button>
          </template>
        </el-table-column>
      </el-table>
      <el-empty v-else description="暂无服务状态数据" :image-size="60"></el-empty>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { reactive, ref, onMounted } from 'vue'
import { ElMessage, ElMessageBox } from 'element-plus'
import { settingsApi, checkBackendHealth } from '@/api'
import logger from '@/utils/logger'

const settings = reactive({
  serverUrl: 'http://127.0.0.1:8082',
  syncInterval: 5,
  autoSync: true,
})

// 重构后的终端连接参数 — 不再使用歧义的 serverIp/serverPort
const commSettings = reactive({
  heartbeatInterval: 30,
  timeout: 10,
  reconnectCount: 3,
  protocol: 'tcp',
  compression: true,
  encryption: true,
})

// 服务端口一览表 — 从后端 config 读取或硬编码当前部署值
const servicePorts = ref([
  {
    service: 'HTTP API (Web)',
    bind_address: '0.0.0.0',
    port: 8082,
    purpose: 'Web 管理界面 + REST API + OpenAPI',
    status: 'active',
  },
  {
    service: 'JT808 协议网关',
    bind_address: '0.0.0.0',
    port: 8988,
    purpose: '车载终端 TCP/UDP 接入 + GPS 上报',
    status: 'active',
  },
  {
    service: 'WebSocket',
    bind_address: '0.0.0.0',
    port: 8089,
    purpose: '实时位置推送 + 消息通知',
    status: 'active',
  },
  {
    service: 'JT1078 视频流',
    bind_address: '0.0.0.0',
    port: 1078,
    purpose: '车载视频帧 UDP 接收 (可选)',
    status: 'inactive',
  },
])

interface ServiceItem {
  name: string
  status: string
  error_message: string | null
}

const loading = ref(false)
const resetLoading = ref(false)
const testLoading = ref(false)
const serviceLoading = ref(false)
const serviceList = ref<ServiceItem[]>([])

const load_settings = async () => {
  try {
    const response = (await settingsApi.getSettings()) as Record<string, unknown>
    if (response) {
      settings.serverUrl = (response.server_url as string) ?? settings.serverUrl
      settings.syncInterval = (response.sync_interval as number) ?? settings.syncInterval
      settings.autoSync = (response.auto_sync as boolean) ?? settings.autoSync
    }
  } catch (error) {
    logger.error('加载系统设置失败:', error)
  }
}

const load_comm_settings = async () => {
  try {
    const response = (await settingsApi.getCommunicationSettings()) as Record<string, unknown>
    if (response) {
      // 兼容旧版字段名，同时支持新版字段名
      commSettings.heartbeatInterval =
        (response.heartbeat_interval as number) ?? commSettings.heartbeatInterval
      commSettings.timeout = (response.timeout as number) ?? commSettings.timeout
      commSettings.reconnectCount =
        (response.reconnect_count as number) ?? commSettings.reconnectCount
      commSettings.protocol = (response.protocol as string) ?? commSettings.protocol
      commSettings.compression = (response.compression as boolean) ?? commSettings.compression
      commSettings.encryption = (response.encryption as boolean) ?? commSettings.encryption
    }
  } catch (error) {
    logger.error('加载终端连接参数失败:', error)
  }
}

const load_service_status = async () => {
  serviceLoading.value = true
  try {
    const response = (await settingsApi.checkServiceStatus()) as { services?: ServiceItem[] }
    if (response && Array.isArray(response.services)) {
      serviceList.value = response.services
    }
  } catch (error) {
    logger.error('获取服务状态失败:', error)
  } finally {
    serviceLoading.value = false
  }
}

const handle_save = async () => {
  loading.value = true
  try {
    const payload = {
      server_url: settings.serverUrl,
      sync_interval: settings.syncInterval,
      auto_sync: settings.autoSync,
    }
    await settingsApi.updateSettings(payload)
    ElMessage.success('设置已保存')
  } catch (error) {
    logger.error('保存设置失败:', error)
    ElMessage.error('保存设置失败')
  } finally {
    loading.value = false
  }
}

const handle_reset = async () => {
  try {
    await ElMessageBox.confirm('确定要将所有设置恢复为默认值吗？此操作不可撤销。', '确认重置', {
      confirmButtonText: '确定',
      cancelButtonText: '取消',
      type: 'warning',
    })
  } catch {
    return
  }
  resetLoading.value = true
  try {
    await settingsApi.resetSettings?.()
    await load_settings()
    await load_comm_settings()
    ElMessage.success('设置已恢复默认')
  } catch (error) {
    logger.error('恢复默认设置失败:', error)
    ElMessage.error('恢复默认设置失败')
  } finally {
    resetLoading.value = false
  }
}

const test_connection = async () => {
  testLoading.value = true
  try {
    // 使用轻量级健康检查接口，不依赖 Redis
    const ok = await checkBackendHealth()
    if (ok) {
      ElMessage.success('后端服务连接正常')
    } else {
      ElMessage.warning('后端服务无响应')
    }
  } catch (error: unknown) {
    const err = error as { response?: { status?: number }; message?: string }
    logger.error('连接测试失败:', error)
    const status = err.response?.status
    const detail =
      status === 401
        ? '认证已过期，请重新登录'
        : status === 503
          ? '后端服务不可用(DB或Redis连接失败)'
          : err.message || '未知错误'
    ElMessage.error(`连接测试失败: ${detail}`)
  } finally {
    testLoading.value = false
  }
}

const control_service = async (serviceName: string, action: 'start' | 'stop' | 'restart') => {
  try {
    if (action === 'start') {
      await settingsApi.startService(serviceName)
    } else if (action === 'stop') {
      await settingsApi.stopService(serviceName)
    } else {
      await settingsApi.restartService(serviceName)
    }
    ElMessage.success(
      `服务 ${serviceName} ${action === 'start' ? '启动' : action === 'stop' ? '停止' : '重启'}请求已发送`,
    )
    await load_service_status()
  } catch (error) {
    logger.error(`服务控制失败:`, error)
    ElMessage.error(`服务控制失败`)
  }
}

onMounted(() => {
  load_settings()
  load_comm_settings()
  load_service_status()
})
</script>

<style scoped>
.system-settings {
  display: flex;
  flex-direction: column;
  gap: 20px;
}

.card-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
}

.field-hint {
  font-size: 12px;
  color: #909399;
  margin-top: 4px;
  line-height: 1.4;
}

.switch-label {
  margin-left: 8px;
  font-size: 12px;
  color: #909399;
}

.error-text {
  color: #f56c6c;
  font-size: 12px;
}
</style>
