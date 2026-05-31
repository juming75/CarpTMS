<template>
  <div class="system-settings">
    <!-- 基础配置 -->
    <el-card>
      <template #header>
        <div class="card-header">
          <span>基础配置</span>
          <div>
            <el-button type="warning" size="small" @click="handle_reset" :loading="resetLoading">恢复默认</el-button>
            <el-button type="primary" size="small" @click="handle_save" :loading="loading">保存设置</el-button>
          </div>
        </div>
      </template>

      <el-form label-width="120px" style="max-width: 600px">
        <el-form-item label="服务器地址">
          <el-input v-model="settings.serverUrl" placeholder="http://localhost:8081" />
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

    <!-- 通信设置 -->
    <el-card>
      <template #header>
        <div class="card-header">
          <span>通信设置</span>
          <el-button type="success" size="small" @click="test_connection" :loading="testLoading">测试连接</el-button>
        </div>
      </template>

      <el-form label-width="120px" style="max-width: 600px">
        <el-form-item label="服务器IP">
          <el-input v-model="commSettings.serverIp" placeholder="127.0.0.1" />
        </el-form-item>
        <el-form-item label="服务器端口">
          <el-input-number v-model="commSettings.serverPort" :min="1" :max="65535" />
        </el-form-item>
        <el-form-item label="心跳间隔">
          <el-input-number v-model="commSettings.heartbeatInterval" :min="1" :max="300" />
          <span style="margin-left: 10px">秒</span>
        </el-form-item>
        <el-form-item label="超时时间">
          <el-input-number v-model="commSettings.timeout" :min="1" :max="120" />
          <span style="margin-left: 10px">秒</span>
        </el-form-item>
      </el-form>
    </el-card>

    <!-- 服务状态监控 -->
    <el-card>
      <template #header>
        <div class="card-header">
          <span>服务状态监控</span>
          <el-button type="primary" size="small" @click="load_service_status" :loading="serviceLoading">刷新状态</el-button>
        </div>
      </template>

      <el-table :data="serviceList" stripe size="small" v-if="serviceList.length > 0">
        <el-table-column prop="name" label="服务名称" width="120">
          <template #default="scope">
            {{ scope.row.name }}
          </template>
        </el-table-column>
        <el-table-column prop="status" label="状态" width="100">
          <template #default="scope">
            <el-tag
              :type="scope.row.status === 'running' ? 'success' : scope.row.status === 'error' ? 'danger' : 'info'"
              size="small"
            >
              {{ scope.row.status === 'running' ? '运行中' : scope.row.status === 'error' ? '异常' : '已停止' }}
            </el-tag>
          </template>
        </el-table-column>
        <el-table-column prop="error_message" label="错误信息">
          <template #default="scope">
            <span v-if="scope.row.error_message" class="error-text">{{ scope.row.error_message }}</span>
            <span v-else>-</span>
          </template>
        </el-table-column>
        <el-table-column label="操作" width="240">
          <template #default="scope">
            <el-button
              type="success"
              size="small"
              @click="control_service(scope.row.name, 'start')"
              :disabled="scope.row.status === 'running'"
            >启动</el-button>
            <el-button
              type="danger"
              size="small"
              @click="control_service(scope.row.name, 'stop')"
              :disabled="scope.row.status !== 'running'"
            >停止</el-button>
            <el-button
              type="warning"
              size="small"
              @click="control_service(scope.row.name, 'restart')"
            >重启</el-button>
          </template>
        </el-table-column>
      </el-table>
      <el-empty v-else description="暂无服务状态数据" :image-size="60"></el-empty>
    </el-card>
  </div>
</template>

<script setup lang="ts">
import { reactive, ref, onMounted } from 'vue';
import { ElMessage, ElMessageBox } from 'element-plus';
import { settingsApi } from '@/api';

const settings = reactive({
  serverUrl: 'http://127.0.0.1:8081',
  syncInterval: 5,
  autoSync: true,
});

const commSettings = reactive({
  serverIp: '127.0.0.1',
  serverPort: 8988,
  heartbeatInterval: 30,
  timeout: 10,
});

interface ServiceItem {
  name: string;
  status: string;
  error_message: string | null;
}

const loading = ref(false);
const resetLoading = ref(false);
const testLoading = ref(false);
const serviceLoading = ref(false);
const serviceList = ref<ServiceItem[]>([]);

const load_settings = async () => {
  try {
    const response = await settingsApi.getSettings() as Record<string, unknown>;
    if (response) {
      settings.serverUrl = response.server_url ?? settings.serverUrl;
      settings.syncInterval = response.sync_interval ?? settings.syncInterval;
      settings.autoSync = response.auto_sync ?? settings.autoSync;
    }
  } catch (error) {
    logger.error('加载系统设置失败:', error);
  }
};

const load_comm_settings = async () => {
  try {
    const response = await settingsApi.getCommunicationSettings() as Record<string, unknown>;
    if (response) {
      commSettings.serverIp = response.server_ip ?? commSettings.serverIp;
      commSettings.serverPort = response.server_port ?? commSettings.serverPort;
      commSettings.heartbeatInterval = response.heartbeat_interval ?? commSettings.heartbeatInterval;
      commSettings.timeout = response.timeout ?? commSettings.timeout;
    }
  } catch (error) {
    logger.error('加载通信设置失败:', error);
  }
};

const load_service_status = async () => {
  serviceLoading.value = true;
  try {
    const response = await settingsApi.checkServiceStatus() as Record<string, unknown>;
    if (response && Array.isArray((response as Record<string, unknown>).services)) {
      serviceList.value = ((response as Record<string, unknown>).services as ServiceItem[]);
    }
  } catch (error) {
    logger.error('获取服务状态失败:', error);
  } finally {
    serviceLoading.value = false;
  }
};

const handle_save = async () => {
  loading.value = true;
  try {
    const payload = {
      server_url: settings.serverUrl,
      sync_interval: settings.syncInterval,
      auto_sync: settings.autoSync,
    };
    await settingsApi.updateSettings(payload);
    ElMessage.success('设置已保存');
  } catch (error) {
    logger.error('保存设置失败:', error);
    ElMessage.error('保存设置失败');
  } finally {
    loading.value = false;
  }
};

const handle_reset = async () => {
  try {
    await ElMessageBox.confirm('确定要将所有设置恢复为默认值吗？此操作不可撤销。', '确认重置', {
      confirmButtonText: '确定',
      cancelButtonText: '取消',
      type: 'warning',
    });
  } catch {
    return;
  }
  resetLoading.value = true;
  try {
    await settingsApi.resetSettings?.();
    await load_settings();
    await load_comm_settings();
    ElMessage.success('设置已恢复默认');
  } catch (error) {
    logger.error('恢复默认设置失败:', error);
    ElMessage.error('恢复默认设置失败');
  } finally {
    resetLoading.value = false;
  }
};

const test_connection = async () => {
  testLoading.value = true;
  try {
    await settingsApi.checkServiceStatus();
    ElMessage.success('连接测试成功');
  } catch (error) {
    logger.error('连接测试失败:', error);
    ElMessage.error('连接测试失败');
  } finally {
    testLoading.value = false;
  }
};

const control_service = async (serviceName: string, action: 'start' | 'stop' | 'restart') => {
  try {
    if (action === 'start') {
      await settingsApi.startService(serviceName);
    } else if (action === 'stop') {
      await settingsApi.stopService(serviceName);
    } else {
      await settingsApi.restartService(serviceName);
    }
    ElMessage.success(`服务 ${serviceName} ${action === 'start' ? '启动' : action === 'stop' ? '停止' : '重启'}请求已发送`);
    await load_service_status();
  } catch (error) {
    logger.error(`服务控制失败:`, error);
    ElMessage.error(`服务控制失败`);
  }
};

onMounted(() => {
  load_settings();
  load_comm_settings();
  load_service_status();
});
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

.error-text {
  color: #f56c6c;
  font-size: 12px;
}
</style>
