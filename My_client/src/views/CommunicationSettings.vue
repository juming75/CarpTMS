<template>
  <div class="communication-settings">
    <el-card>
      <template #header>
        <div class="card-header">
          <span>终端连接参数 (JT808)</span>
          <el-button type="primary" size="small" :loading="loading" @click="handleSave">
            保存设置
          </el-button>
        </div>
      </template>

      <el-form label-width="140px" style="max-width: 650px">
        <el-form-item label="心跳间隔">
          <el-input-number v-model="settings.heartbeatInterval" :min="1" :max="300" />
          <span style="margin-left: 10px">秒</span>
          <div class="field-hint">车载终端心跳上报间隔</div>
        </el-form-item>

        <el-form-item label="连接超时">
          <el-input-number v-model="settings.timeout" :min="1" :max="120" />
          <span style="margin-left: 10px">秒</span>
          <div class="field-hint">单次通信无响应判定超时时间</div>
        </el-form-item>

        <el-form-item label="最大重连次数">
          <el-input-number v-model="settings.reconnectCount" :min="0" :max="10" />
          <span style="margin-left: 10px">次</span>
        </el-form-item>

        <el-divider content-position="left">传输选项</el-divider>

        <el-form-item label="通信协议">
          <el-select v-model="settings.protocol" placeholder="请选择通信协议">
            <el-option label="TCP" value="tcp" />
            <el-option label="UDP" value="udp" />
          </el-select>
        </el-form-item>

        <el-form-item label="数据压缩">
          <el-switch v-model="settings.compression" />
        </el-form-item>

        <el-form-item label="加密通信">
          <el-switch v-model="settings.encryption" />
        </el-form-item>
      </el-form>
    </el-card>

    <el-alert type="info" :closable="false" show-icon style="margin-top: 16px">
      <template #title>端口配置说明</template>
      <p style="margin: 0; font-size: 13px; line-height: 1.8">
        JT808 协议端口 (8988)、HTTP API 端口 (8082) 等服务端口配置已移至
        <strong>系统设置 → 基础要素 → 服务端口一览</strong>
        统一管理。 本页面仅管理终端连接的协议层参数。
      </p>
    </el-alert>
  </div>
</template>

<script setup lang="ts">
import { reactive, ref, onMounted } from 'vue'
import { ElMessage } from 'element-plus'
import api from '@/api'
import logger from '@/utils/logger'

const loading = ref(false)

// 终端连接参数 — 已移除歧义的 serverIp/serverPort 字段
// 端口配置统一在 SystemSettings 的「服务端口一览」表格中展示
const settings = reactive({
  heartbeatInterval: 30,
  timeout: 10,
  reconnectCount: 3,
  protocol: 'tcp',
  compression: true,
  encryption: true,
})

const loadSettings = async () => {
  try {
    const response = (await api.get('/api/settings/communication')) as Record<string, unknown>
    if (response) {
      settings.heartbeatInterval =
        (response.heartbeat_interval as number) ?? settings.heartbeatInterval
      settings.timeout = (response.timeout as number) ?? settings.timeout
      settings.reconnectCount = (response.reconnect_count as number) ?? settings.reconnectCount
      settings.protocol = (response.protocol as string) ?? settings.protocol
      settings.compression = (response.compression as boolean) ?? settings.compression
      settings.encryption = (response.encryption as boolean) ?? settings.encryption
    }
  } catch (error) {
    logger.error('加载终端连接参数失败:', error)
  }
}

const handleSave = async () => {
  loading.value = true
  try {
    await api.put('/api/settings/communication', {
      heartbeat_interval: settings.heartbeatInterval,
      timeout: settings.timeout,
      reconnect_count: settings.reconnectCount,
      protocol: settings.protocol,
      compression: settings.compression,
      encryption: settings.encryption,
    })
    ElMessage.success('设置已保存')
  } catch (error) {
    logger.error('保存设置失败:', error)
    ElMessage.error('保存设置失败')
  } finally {
    loading.value = false
  }
}

onMounted(() => {
  loadSettings()
})
</script>

<style scoped>
.communication-settings {
  padding: 20px;
  background-color: #f5f7fa;
  min-height: 100vh;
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
</style>
